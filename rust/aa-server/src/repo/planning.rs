//! Session planning (`/api/v2/sessions/{id}/planning`, `/plans`).
//!
//! Mirrors Python `PlanningService` / `PlanningRepositoryMixin`: the Connector
//! owns live plan state via `session.planning.get/execute/operation`; the
//! Server keeps the last snapshot, immutable plan documents and operation
//! receipts. Attachment references are rejected because the Rust server does
//! not own the local file store yet.

use crate::error::ApiError;
use crate::models::SessionView;
use crate::repo::capabilities::require_session_capability;
use crate::state::AppState;
use serde_json::{json, Map, Value};
use sqlx::{PgPool, Row};
use std::time::Duration;

const COMMANDS: [&str; 6] = [
    "enter_plan",
    "exit_plan",
    "submit_task",
    "approve_and_execute",
    "request_revision",
    "dismiss_review",
];
const REVIEW_COMMANDS: [&str; 3] = ["approve_and_execute", "request_revision", "dismiss_review"];

fn scope_for(session: &SessionView) -> Value {
    json!({
        "sessionId": session.id,
        "runtime": session.runtime,
        "runtimeId": session.runtime_id,
        "externalSessionId": session.external_session_id,
        "controlAllowed": !session.archived,
    })
}

async fn owned_session(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
) -> Result<SessionView, ApiError> {
    crate::repo::sessions::get_session(pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))
}

/// Python `json.dumps(value, sort_keys=True, ensure_ascii=False)` compatible
/// serialization so operation fingerprints match receipts written by Python.
fn python_dumps(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|left, right| left.0.cmp(right.0));
            let inner = entries
                .into_iter()
                .map(|(key, item)| format!("{}: {}", json!(key), python_dumps(item)))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{{{inner}}}")
        }
        Value::Array(items) => {
            let inner = items
                .iter()
                .map(python_dumps)
                .collect::<Vec<_>>()
                .join(", ");
            format!("[{inner}]")
        }
        other => serde_json::to_string(other).unwrap_or_else(|_| "null".to_string()),
    }
}

fn fingerprint(request: &Value) -> String {
    crate::repo::auth::sha256_hex(python_dumps(request).as_bytes())
}

fn conflict(message: &str) -> ApiError {
    ApiError::conflict(message)
}

fn unknown_response(operation_id: &str, pending: bool) -> Value {
    json!({
        "operationId": operation_id,
        "outcome": "unknown",
        "ok": false,
        "code": "command_outcome_unknown",
        "message": if pending {
            "操作已受理，正在核对原生结果。"
        } else {
            "原生操作结果尚不确定，请刷新状态；请勿重复执行。"
        },
        "retryable": false,
        "execution": if pending { "not_requested" } else { "unknown" },
        "details": {}
    })
}

fn with_scope(mut state: Value, session: &SessionView) -> Value {
    if let Some(map) = state.as_object_mut() {
        map.insert("sessionId".into(), json!(session.id));
        map.insert("runtime".into(), json!(session.runtime));
        map.insert("runtimeId".into(), json!(session.runtime_id));
    }
    state
}

// ---------------------------------------------------------------------------
// Repository helpers
// ---------------------------------------------------------------------------

async fn read_planning(pool: &PgPool, session_id: &str) -> Result<Option<Value>, ApiError> {
    let row = sqlx::query("SELECT payload FROM session_planning WHERE session_id = $1")
        .bind(session_id)
        .fetch_optional(pool)
        .await?;
    Ok(row.and_then(|row| {
        let payload: String = row.get("payload");
        serde_json::from_str::<Value>(&payload).ok()
    }))
}

async fn list_plan_documents(pool: &PgPool, session_id: &str) -> Result<Vec<Value>, ApiError> {
    let rows = sqlx::query(
        "SELECT payload FROM plan_documents WHERE session_id = $1 \
         ORDER BY created_at, revision",
    )
    .bind(session_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let payload: String = row.get("payload");
            serde_json::from_str::<Value>(&payload).ok()
        })
        .collect())
}

async fn get_plan_document(
    pool: &PgPool,
    session_id: &str,
    plan_id: &str,
    revision: i64,
) -> Result<Value, ApiError> {
    let row = sqlx::query(
        "SELECT payload FROM plan_documents \
         WHERE session_id = $1 AND plan_id = $2 AND revision = $3",
    )
    .bind(session_id)
    .bind(plan_id)
    .bind(revision)
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else {
        return Err(ApiError::not_found("plan not found"));
    };
    let payload: String = row.get("payload");
    serde_json::from_str::<Value>(&payload)
        .map_err(|_| ApiError::internal("stored plan document is invalid"))
}

/// Save the live planning snapshot, keeping plan revisions immutable.
async fn save_planning(pool: &PgPool, session_id: &str, state: &Value) -> Result<(), ApiError> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT id FROM sessions WHERE id = $1 FOR UPDATE")
        .bind(session_id)
        .execute(&mut *tx)
        .await?;
    let old: Option<String> =
        sqlx::query_scalar("SELECT payload FROM session_planning WHERE session_id = $1")
            .bind(session_id)
            .fetch_optional(&mut *tx)
            .await?;
    let documents = state
        .get("proposals")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .chain(
            state
                .get("proposal")
                .filter(|value| !value.is_null())
                .cloned(),
        );
    let now = crate::time::utc_now();
    for document in documents {
        let Some(plan_id) = document.get("planId").and_then(Value::as_str) else {
            continue;
        };
        let Some(revision) = document.get("revision").and_then(Value::as_i64) else {
            continue;
        };
        let Some(content_hash) = document.get("contentHash").and_then(Value::as_str) else {
            continue;
        };
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT content_hash FROM plan_documents \
             WHERE session_id = $1 AND plan_id = $2 AND revision = $3",
        )
        .bind(session_id)
        .bind(plan_id)
        .bind(revision)
        .fetch_optional(&mut *tx)
        .await?;
        match existing {
            Some(existing) if existing != content_hash => {
                return Err(conflict("An immutable plan revision cannot change"));
            }
            Some(_) => {}
            None => {
                sqlx::query(
                    "INSERT INTO plan_documents \
                     (session_id, plan_id, revision, content_hash, payload, created_at) \
                     VALUES ($1, $2, $3, $4, $5, $6)",
                )
                .bind(session_id)
                .bind(plan_id)
                .bind(revision)
                .bind(content_hash)
                .bind(aa_contract::canonical_json(&document).unwrap_or_default())
                .bind(&now)
                .execute(&mut *tx)
                .await?;
            }
        }
    }
    if let Some(old) = old {
        let previous: Value = serde_json::from_str(&old).unwrap_or_else(|_| json!({}));
        let same_epoch = previous.get("epoch") == state.get("epoch");
        let previous_revision = previous
            .get("revision")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let incoming_revision = state.get("revision").and_then(Value::as_i64).unwrap_or(0);
        if same_epoch && previous_revision > incoming_revision {
            tx.commit().await?;
            return Ok(());
        }
    }
    let mut projection = state.clone();
    if let Some(map) = projection.as_object_mut() {
        map.remove("proposals");
    }
    let payload = aa_contract::canonical_json(&projection).unwrap_or_default();
    sqlx::query(
        "INSERT INTO session_planning (session_id, payload) VALUES ($1, $2) \
         ON CONFLICT (session_id) DO UPDATE SET payload = EXCLUDED.payload",
    )
    .bind(session_id)
    .bind(payload)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn get_operation(
    pool: &PgPool,
    session_id: &str,
    operation_id: &str,
) -> Result<Option<Value>, ApiError> {
    let row = sqlx::query(
        "SELECT payload FROM planning_operations \
         WHERE session_id = $1 AND operation_id = $2",
    )
    .bind(session_id)
    .bind(operation_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(|row| {
        let payload: String = row.get("payload");
        serde_json::from_str::<Value>(&payload).ok()
    }))
}

async fn save_operation(
    pool: &PgPool,
    session_id: &str,
    operation_id: &str,
    result: &Value,
) -> Result<(), ApiError> {
    sqlx::query(
        "UPDATE planning_operations SET payload = $3 \
         WHERE session_id = $1 AND operation_id = $2",
    )
    .bind(session_id)
    .bind(operation_id)
    .bind(aa_contract::canonical_json(result).unwrap_or_default())
    .execute(pool)
    .await?;
    Ok(())
}

const STATE_KEYS: [&str; 16] = [
    "sessionId",
    "runtime",
    "runtimeId",
    "effectiveMode",
    "requestedMode",
    "freshness",
    "revision",
    "epoch",
    "draft",
    "proposal",
    "proposals",
    "review",
    "capabilities",
    "operation",
    "execution",
    "executionProgress",
];

fn is_planning_state(raw: &Value) -> bool {
    let Some(map) = raw.as_object() else {
        return false;
    };
    if map.keys().any(|key| !STATE_KEYS.contains(&key.as_str())) {
        return false;
    }
    let enum_ok = |key: &str, allowed: &[&str]| {
        map.get(key)
            .and_then(Value::as_str)
            .is_none_or(|value| allowed.contains(&value))
    };
    enum_ok("effectiveMode", &["plan", "normal", "unknown"])
        && enum_ok("requestedMode", &["plan", "normal"])
        && enum_ok("freshness", &["fresh", "stale", "unknown"])
        && map
            .get("revision")
            .and_then(Value::as_i64)
            .is_none_or(|value| value >= 0)
        && map
            .get("capabilities")
            .is_none_or(|value| value.is_object() || value.is_null())
}

fn fill_defaults(value: &mut Value) {
    let Some(map) = value.as_object_mut() else {
        return;
    };
    map.entry("effectiveMode")
        .or_insert_with(|| json!("unknown"));
    map.entry("freshness").or_insert_with(|| json!("unknown"));
    map.entry("revision").or_insert_with(|| json!(0));
    map.entry("epoch").or_insert_with(|| json!(""));
    map.entry("capabilities").or_insert_with(|| {
        json!({
            "supported": false,
            "actions": [],
            "contentStreaming": "final_only",
            "reason": null,
        })
    });
}

// ---------------------------------------------------------------------------
// Routes
// ---------------------------------------------------------------------------

/// GET /sessions/{id}/planning
pub async fn read(state: &AppState, user_id: &str, session_id: &str) -> Result<Value, ApiError> {
    let session = owned_session(&state.pool, user_id, session_id).await?;
    let mut live: Option<Value> = None;
    if state.connectors.is_online(&session.connector_id).await {
        live = state
            .connectors
            .send_request(
                &session.connector_id,
                "session.planning.get",
                scope_for(&session),
                Duration::from_secs(10),
            )
            .await
            .ok()
            .filter(Value::is_object);
    }
    let live = live.filter(is_planning_state);
    let mut value = match live {
        Some(raw) => {
            let mut value = with_scope(raw, &session);
            fill_defaults(&mut value);
            if session.archived {
                if let Some(capabilities) =
                    value.get_mut("capabilities").and_then(Value::as_object_mut)
                {
                    capabilities.insert("actions".into(), json!([]));
                    capabilities.insert("reason".into(), json!("请先接管有效会话。"));
                }
            }
            save_planning(&state.pool, session_id, &value).await?;
            value
        }
        None => {
            let saved = read_planning(&state.pool, session_id).await?;
            let mut value = with_scope(
                saved.unwrap_or_else(
                    || json!({"sessionId": session.id, "runtime": session.runtime}),
                ),
                &session,
            );
            if let Some(map) = value.as_object_mut() {
                map.insert("freshness".into(), json!("stale"));
                map.insert(
                    "capabilities".into(),
                    json!({
                        "supported": false,
                        "actions": [],
                        "contentStreaming": "final_only",
                        "reason": "原生状态暂不可用；已保存的计划仍可查阅。",
                    }),
                );
            }
            value
        }
    };
    let proposals = list_plan_documents(&state.pool, session_id).await?;
    if let Some(map) = value.as_object_mut() {
        map.insert("proposals".into(), json!(proposals));
    }
    Ok(value)
}

/// Validate a planning request and return the canonical request payload used
/// for fingerprinting and forwarding to the Connector.
pub fn prepare_request(payload: &Value) -> Result<(String, Value), ApiError> {
    let map: &Map<String, Value> = payload
        .as_object()
        .ok_or_else(|| ApiError::unprocessable("planning request must be an object"))?;
    const ALLOWED: [&str; 11] = [
        "command",
        "operationId",
        "content",
        "feedback",
        "attachments",
        "reviewId",
        "planId",
        "planRevision",
        "contentHash",
        "expectedRevision",
        "epoch",
    ];
    if let Some(unknown) = map.keys().find(|key| !ALLOWED.contains(&key.as_str())) {
        return Err(ApiError::unprocessable(format!("unknown field: {unknown}")));
    }
    let command = map
        .get("command")
        .and_then(Value::as_str)
        .filter(|value| COMMANDS.contains(value))
        .ok_or_else(|| ApiError::unprocessable("invalid planning command"))?
        .to_string();
    let operation_id = map
        .get("operationId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && value.chars().count() <= 160)
        .ok_or_else(|| ApiError::unprocessable("operationId must be 1-160 characters"))?
        .to_string();
    let content = map.get("content").and_then(Value::as_str);
    let feedback = map.get("feedback").and_then(Value::as_str);
    if content.is_some_and(|text| text.chars().count() > 2_097_152) {
        return Err(ApiError::unprocessable("content is too long"));
    }
    if feedback.is_some_and(|text| text.chars().count() > 65_536) {
        return Err(ApiError::unprocessable("feedback is too long"));
    }
    let attachments = map
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if attachments.len() > 100 {
        return Err(ApiError::unprocessable("too many attachments"));
    }
    for attachment in &attachments {
        let file_id = attachment.get("fileId").and_then(Value::as_str);
        if file_id.is_none_or(str::is_empty) {
            return Err(ApiError::unprocessable("附件必须引用已上传的 fileId。"));
        }
        if attachment.get("contentBase64").is_some() {
            return Err(ApiError::unprocessable(
                "已存在会话的规划任务不能内联附件。",
            ));
        }
    }
    let require_text = |name: &str| -> Result<String, ApiError> {
        map.get(name)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .ok_or_else(|| ApiError::unprocessable("审阅必须绑定完整计划版本与控制实例。"))
    };
    if REVIEW_COMMANDS.contains(&command.as_str()) {
        require_text("reviewId")?;
        require_text("planId")?;
        let revision = map
            .get("planRevision")
            .and_then(Value::as_i64)
            .filter(|value| *value >= 1)
            .ok_or_else(|| ApiError::unprocessable("审阅必须绑定完整计划版本与控制实例。"))?;
        let _ = revision;
        let hash = require_text("contentHash")?;
        let valid_hash = hash.strip_prefix("sha256:").is_some_and(|rest| {
            rest.len() == 64
                && rest
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        });
        if !valid_hash {
            return Err(ApiError::unprocessable("invalid contentHash"));
        }
        require_text("epoch")?;
    }
    if command == "submit_task"
        && content.map(str::trim).unwrap_or("").is_empty()
        && attachments.is_empty()
    {
        return Err(ApiError::unprocessable("规划任务不能为空。"));
    }
    if command == "request_revision" && feedback.map(str::trim).unwrap_or("").is_empty() {
        return Err(ApiError::unprocessable("请填写修改意见。"));
    }
    if !attachments.is_empty() && command != "submit_task" {
        return Err(ApiError::unprocessable("这个规划命令不接受附件。"));
    }
    if !attachments.is_empty() {
        return Err(ApiError::unprocessable(
            "planning attachments are not supported by the Rust server yet",
        ));
    }
    let mut request = Map::new();
    request.insert("command".into(), json!(command));
    request.insert("operationId".into(), json!(operation_id));
    for key in [
        "content",
        "feedback",
        "reviewId",
        "planId",
        "planRevision",
        "contentHash",
        "expectedRevision",
        "epoch",
    ] {
        if let Some(value) = map.get(key).filter(|value| !value.is_null()) {
            request.insert(key.into(), value.clone());
        }
    }
    request.insert("attachments".into(), json!([]));
    Ok((operation_id, Value::Object(request)))
}

/// POST /sessions/{id}/planning
pub async fn execute(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    payload: &Value,
) -> Result<Value, ApiError> {
    let session = owned_session(&state.pool, user_id, session_id).await?;
    let (operation_id, request) = prepare_request(payload)?;
    if session.archived {
        return Err(ApiError::conflict("会话已归档。"));
    }
    let command = request
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default();
    require_session_capability(state, &session, "session.planning").await?;
    if REVIEW_COMMANDS.contains(&command) {
        require_session_capability(state, &session, "session.plan_review").await?;
    }
    let fingerprint = fingerprint(&request);

    // Reserve under the session row lock; replay an identical operation.
    let mut tx = state.pool.begin().await?;
    sqlx::query("SELECT id FROM sessions WHERE id = $1 FOR UPDATE")
        .bind(session_id)
        .execute(&mut *tx)
        .await?;
    let existing = sqlx::query(
        "SELECT fingerprint, payload FROM planning_operations \
         WHERE session_id = $1 AND operation_id = $2",
    )
    .bind(session_id)
    .bind(&operation_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = existing {
        let stored: String = row.get("fingerprint");
        tx.commit().await?;
        if stored != fingerprint {
            return Err(conflict("同一操作身份不能用于不同请求。"));
        }
        let payload: String = row.get("payload");
        return Ok(serde_json::from_str::<Value>(&payload)
            .unwrap_or_else(|_| unknown_response(&operation_id, true)));
    }
    let pending = unknown_response(&operation_id, true);
    sqlx::query(
        "INSERT INTO planning_operations (session_id, operation_id, fingerprint, payload) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(session_id)
    .bind(&operation_id)
    .bind(&fingerprint)
    .bind(aa_contract::canonical_json(&pending).unwrap_or_default())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut params = scope_for(&session);
    if let Some(map) = params.as_object_mut() {
        map.insert("request".into(), request.clone());
    }
    let result = match state
        .connectors
        .send_request(
            &session.connector_id,
            "session.planning.execute",
            params,
            Duration::from_secs(30),
        )
        .await
    {
        Ok(raw) => {
            let identity_ok =
                raw.get("operationId").and_then(Value::as_str) == Some(operation_id.as_str());
            let valid = raw.is_object()
                && identity_ok
                && raw
                    .get("outcome")
                    .and_then(Value::as_str)
                    .is_some_and(|outcome| {
                        ["applied", "pending", "rejected", "unknown"].contains(&outcome)
                    });
            if valid {
                raw
            } else {
                unknown_response(&operation_id, false)
            }
        }
        Err(_) => unknown_response(&operation_id, false),
    };
    save_operation(&state.pool, session_id, &operation_id, &result).await?;
    Ok(result)
}

/// GET /sessions/{id}/planning/operations/{operation_id}
pub async fn operation(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    operation_id: &str,
) -> Result<Option<Value>, ApiError> {
    let session = owned_session(&state.pool, user_id, session_id).await?;
    let Some(mut saved) = get_operation(&state.pool, session_id, operation_id).await? else {
        return Ok(None);
    };
    if saved.get("outcome").and_then(Value::as_str) == Some("unknown")
        && state.connectors.is_online(&session.connector_id).await
    {
        let mut params = scope_for(&session);
        if let Some(map) = params.as_object_mut() {
            map.insert("operationId".into(), json!(operation_id));
        }
        if let Ok(raw) = state
            .connectors
            .send_request(
                &session.connector_id,
                "session.planning.operation",
                params,
                Duration::from_secs(10),
            )
            .await
        {
            if let Some(current) = raw.get("operation").filter(|value| value.is_object()) {
                let same_id =
                    current.get("operationId").and_then(Value::as_str) == Some(operation_id);
                let not_unknown = current.get("outcome").and_then(Value::as_str) != Some("unknown");
                if same_id && not_unknown {
                    saved = current.clone();
                    save_operation(&state.pool, session_id, operation_id, &saved).await?;
                }
            }
        }
    }
    Ok(Some(saved))
}

/// GET /sessions/{id}/plans
pub async fn plans(
    state: &AppState,
    user_id: &str,
    session_id: &str,
) -> Result<Vec<Value>, ApiError> {
    owned_session(&state.pool, user_id, session_id).await?;
    list_plan_documents(&state.pool, session_id).await
}

/// GET /sessions/{id}/plans/{plan_id}/{revision}
pub async fn plan(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    plan_id: &str,
    revision: i64,
) -> Result<Value, ApiError> {
    owned_session(&state.pool, user_id, session_id).await?;
    get_plan_document(&state.pool, session_id, plan_id, revision).await
}

/// GET /sessions/{id}/plans/{plan_id}/{revision}/markdown
pub async fn plan_markdown(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    plan_id: &str,
    revision: i64,
) -> Result<(String, axum::http::HeaderMap), ApiError> {
    let plan = plan(state, user_id, session_id, plan_id, revision).await?;
    let markdown = plan
        .get("markdown")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("text/markdown; charset=utf-8"),
    );
    headers.insert(
        axum::http::header::CONTENT_DISPOSITION,
        axum::http::HeaderValue::from_static("attachment; filename=\"PLAN.md\""),
    );
    Ok((markdown, headers))
}
