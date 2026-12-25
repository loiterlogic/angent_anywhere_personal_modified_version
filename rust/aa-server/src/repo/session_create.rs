//! Session creation (`POST /api/v2/sessions` and `/sessions/create-and-start`).
//!
//! Mirrors Python `SessionRunService.create_session` /
//! `create_and_start_session` for the core path: project binding, runtime
//! instance routing, `/goal`//plan` prompt intent parsing, goal/planning
//! creation reservations, `session.create` forwarding, active run tracking and
//! failure rollback. Inline attachments and `runtimeOptions` remain
//! unimplemented until the Rust server owns a file store.

use crate::error::ApiError;
use crate::repo::session_runtime::ensure_session_runtime_running;
use crate::state::AppState;
use axum::http::StatusCode;
use serde_json::{json, Map, Value};
use sqlx::{PgPool, Row};
use std::time::Duration;

const CREATE_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_CONTENT: usize = 1_000_000;

fn invalid(message: &str) -> ApiError {
    ApiError::coded(
        StatusCode::UNPROCESSABLE_ENTITY,
        "session_create_invalid",
        message,
    )
}

fn invalid_code(code: &str) -> ApiError {
    ApiError::unprocessable(code)
}

fn project_mismatch() -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        json!({
            "code": "project_workspace_mismatch",
            "message": "project connector and workspace must match the session"
        }),
    )
}

fn unconfirmed(session_id: &str, code: &str, message: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        json!({
            "code": code,
            "message": message,
            "sessionId": session_id,
            "platformSessionCreated": true,
            "resultUnknown": true,
            "retryable": false,
        }),
    )
}

fn truncated_title(title: &str) -> Option<String> {
    let collapsed = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    Some(aa_core::truncate_title(&collapsed))
}

/// Validate a runtime instance id ("rti_" format or the type itself).
fn valid_runtime_identity(runtime: &str, runtime_id: &str) -> bool {
    if runtime_id == runtime {
        return true;
    }
    !runtime_id.contains(char::is_whitespace)
        && runtime_id.starts_with("rti_")
        && runtime_id.chars().count() <= 128
        && runtime_id[4..].chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        })
}

/// Resolve the project and verify the connector/workspace binding.
async fn validate_project(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
    project_id: &str,
    cwd: Option<&str>,
    device_os: Option<&str>,
) -> Result<String, ApiError> {
    let project = crate::repo::projects::get_project(pool, user_id, project_id)
        .await
        .map_err(|error| {
            if error.status == StatusCode::NOT_FOUND {
                ApiError::not_found("project not found")
            } else {
                error
            }
        })?;
    if project.connector_id != connector_id {
        return Err(project_mismatch());
    }
    let project_cwd = project.workspace_path.clone();
    let Some(cwd) = cwd else {
        return Ok(project_cwd);
    };
    let (cleaned, cwd_key) =
        crate::repo::projects::clean_workspace_path(cwd, device_os).unwrap_or_default();
    let (display, project_key) =
        crate::repo::projects::clean_workspace_path(&project_cwd, device_os).unwrap_or_default();
    if cwd_key.is_empty() || cwd_key != project_key {
        return Err(project_mismatch());
    }
    Ok(if project_cwd.is_empty() {
        cleaned
    } else {
        display
    })
}

/// Existing runtime type id for the session's runtime.
fn request_runtime_id(runtime: &str, runtime_id: Option<&str>) -> Result<String, ApiError> {
    let runtime_id = runtime_id.unwrap_or(runtime);
    if !valid_runtime_identity(runtime, runtime_id) {
        return Err(invalid(
            "runtimeId must equal runtime or use the rti_ format",
        ));
    }
    Ok(runtime_id.to_string())
}

#[allow(clippy::too_many_arguments)]
async fn create_session_row(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
    project_id: &str,
    runtime: &str,
    runtime_id: &str,
    external_session_id: Option<&str>,
    title: Option<&str>,
    cwd: Option<&str>,
) -> Result<String, ApiError> {
    let session_id = format!("sess_{}", crate::repo::accounts::random_salt());
    let now = crate::time::utc_now();
    sqlx::query(
        "INSERT INTO sessions (id, connector_id, project_id, runtime, runtime_id, origin, \
         external_session_id, title, cwd, status, sort_at, seq, seq_allocated_high, updated_seq, \
         created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, 'platform', $6, $7, $8, 'idle', $9, 0, 0, 0, $9, $9)",
    )
    .bind(&session_id)
    .bind(connector_id)
    .bind(project_id)
    .bind(runtime)
    .bind(runtime_id)
    .bind(external_session_id)
    .bind(title.and_then(truncated_title))
    .bind(cwd)
    .bind(&now)
    .execute(pool)
    .await?;
    // Touch the owner check so a stale token cannot create orphan sessions.
    let owned: Option<String> =
        sqlx::query_scalar("SELECT user_id FROM connectors WHERE id = $1 AND revoked = 0 LIMIT 1")
            .bind(connector_id)
            .fetch_optional(pool)
            .await?;
    if owned.as_deref() != Some(user_id) {
        sqlx::query("DELETE FROM sessions WHERE id = $1")
            .bind(&session_id)
            .execute(pool)
            .await?;
        return Err(ApiError::not_found("connector not found"));
    }
    Ok(session_id)
}

async fn mark_started(
    pool: &PgPool,
    session_id: &str,
    runtime: &str,
    runtime_id: &str,
    external_session_id: Option<&str>,
    params: &Value,
) -> Result<(), ApiError> {
    let now = crate::time::utc_now();
    sqlx::query(
        "INSERT INTO session_active_runs (session_id, runtime, runtime_id, external_session_id, \
         status, params_json, started_at, updated_at) \
         VALUES ($1, $2, $3, $4, 'running', $5, $6, $6) \
         ON CONFLICT (session_id) DO UPDATE SET runtime = EXCLUDED.runtime, \
         runtime_id = EXCLUDED.runtime_id, external_session_id = EXCLUDED.external_session_id, \
         status = EXCLUDED.status, params_json = EXCLUDED.params_json, \
         started_at = EXCLUDED.started_at, updated_at = EXCLUDED.updated_at",
    )
    .bind(session_id)
    .bind(runtime)
    .bind(runtime_id)
    .bind(external_session_id)
    .bind(params.to_string())
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

async fn clear_active_run(pool: &PgPool, session_id: &str) {
    let _ = sqlx::query("DELETE FROM session_active_runs WHERE session_id = $1")
        .bind(session_id)
        .execute(pool)
        .await;
}

/// Parse a leading `/plan` prompt (mirrors `parse_plan_command`).
fn parse_plan_command(content: &str) -> Option<(String, Option<String>)> {
    let trimmed = content.trim_start();
    let suffix = trimmed.strip_prefix("/plan")?;
    if !suffix.is_empty() && !suffix.chars().next().is_some_and(char::is_whitespace) {
        return None;
    }
    let suffix = if let Some(rest) = suffix.strip_prefix("\r\n") {
        rest
    } else if let Some(rest) = suffix.strip_prefix('\n') {
        rest
    } else if !suffix.is_empty() {
        &suffix[1..]
    } else {
        ""
    };
    if suffix.trim() == "off" {
        Some(("exit_plan".to_string(), None))
    } else if !suffix.trim().is_empty() {
        Some(("submit_task".to_string(), Some(suffix.to_string())))
    } else {
        Some(("enter_plan".to_string(), None))
    }
}

/// Require a capability on the runtime's live `runtime.capabilities`.
async fn require_runtime_capability(
    state: &AppState,
    connector_id: &str,
    runtime: &str,
    runtime_id: &str,
    capability_id: &str,
) -> Result<(), ApiError> {
    let params = json!({"runtime": runtime, "runtimeId": runtime_id});
    let result = state
        .connectors
        .send_request(
            connector_id,
            "runtime.capabilities",
            params,
            Duration::from_secs(10),
        )
        .await
        .map_err(|error| match error {
            crate::repo::connector_rpc::ConnectorRpcError::Offline => ApiError::coded(
                StatusCode::CONFLICT,
                "connector_offline",
                "connector is offline",
            ),
            crate::repo::connector_rpc::ConnectorRpcError::Remote { code, message } => {
                ApiError::coded(StatusCode::BAD_GATEWAY, &code, &message)
            }
            other => ApiError::coded(
                StatusCode::BAD_GATEWAY,
                "connector_error",
                &other.to_string(),
            ),
        })?;
    let capabilities = result
        .get("capabilitySet")
        .and_then(|set| set.get("capabilities"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let matched = capabilities.iter().any(|capability| {
        capability.get("capabilityId").and_then(Value::as_str) == Some(capability_id)
            && capability.get("runtime").and_then(Value::as_str) == Some(runtime)
            && capability.get("scope").and_then(Value::as_str) == Some("runtime")
            && capability
                .get("runtimeId")
                .and_then(Value::as_str)
                .is_none_or(|value| value == runtime_id)
            && capability.get("supported").and_then(Value::as_bool) == Some(true)
            && capability.get("available").and_then(Value::as_bool) == Some(true)
            && capability.get("allowed").and_then(Value::as_bool) == Some(true)
    });
    if !matched {
        return Err(ApiError::conflict(format!(
            "runtime capability is unavailable: {capability_id}"
        )));
    }
    Ok(())
}

/// Parse `{ "mode": "goal"|"plan", "operationId": "..." }`.
fn parse_intent(value: Option<&Value>, mode: &str) -> Result<Option<String>, ApiError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let map = value
        .as_object()
        .ok_or_else(|| invalid(&format!("{mode}Intent must be an object")))?;
    if map.keys().any(|key| key != "mode" && key != "operationId") {
        return Err(invalid(&format!("{mode}Intent contains unknown fields")));
    }
    if map.get("mode").and_then(Value::as_str) != Some(mode) {
        return Err(invalid(&format!("{mode}Intent mode must be {mode}")));
    }
    let operation_id = map.get("operationId").and_then(Value::as_str);
    if operation_id.is_none_or(|id| id.is_empty() || id.chars().count() > 160) {
        return Err(invalid("intent operationId must be 1-160 characters"));
    }
    Ok(operation_id.map(str::to_string))
}

/// Reserved creation payload for goal/planning intents.
#[allow(clippy::too_many_arguments)]
async fn reserve_creation(
    pool: &PgPool,
    table: &str,
    user_id: &str,
    connector_id: &str,
    runtime_type: &str,
    runtime_id: &str,
    operation_id: &str,
    fingerprint: &str,
    request: &Value,
) -> Result<Option<Value>, ApiError> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT id FROM connectors WHERE id = $1 FOR UPDATE")
        .bind(connector_id)
        .execute(&mut *tx)
        .await?;
    let existing: Option<(String, String)> = match table {
        "planning_creations" => {
            sqlx::query_as(
                "SELECT fingerprint, payload FROM planning_creations \
             WHERE connector_id = $1 AND runtime_id = $2 AND operation_id = $3",
            )
            .fetch_optional(&mut *tx)
            .await?
        }
        _ => {
            sqlx::query_as(
                "SELECT fingerprint, result_json FROM runtime_workflows \
             WHERE user_id = $1 AND kind = 'goal_creation' AND id = $2",
            )
            .fetch_optional(&mut *tx)
            .await?
        }
    };
    if let Some((stored, payload)) = existing {
        tx.commit().await?;
        if stored != fingerprint {
            return Err(ApiError::conflict(if table == "planning_creations" {
                "同一创建身份不能用于不同的规划任务。"
            } else {
                "goal_creation_identity_conflict"
            }));
        }
        return Ok(Some(
            serde_json::from_str(&payload).unwrap_or_else(|_| json!({})),
        ));
    }
    if table == "planning_creations" {
        sqlx::query(
            "INSERT INTO planning_creations (connector_id, runtime_id, operation_id, fingerprint, \
             payload) VALUES ($1, $2, $3, $4, '{}')",
        )
        .bind(connector_id)
        .bind(runtime_id)
        .bind(operation_id)
        .bind(fingerprint)
        .execute(&mut *tx)
        .await?;
    } else {
        let mut request = request.clone();
        if let Some(map) = request.as_object_mut() {
            if let Some(attachments) = map.get_mut("attachments").and_then(Value::as_array_mut) {
                for attachment in attachments {
                    if let Some(item) = attachment.as_object_mut() {
                        item.remove("contentBase64");
                    }
                }
            }
            map.insert("runtimeId".into(), json!(runtime_id));
        }
        sqlx::query(
            "INSERT INTO runtime_workflows (user_id, kind, id, connector_id, runtime_id, \
             runtime_type, project_id, input_digest, request_json, result_json) \
             VALUES ($1, 'goal_creation', $2, $3, $4, $5, $6, $7, $8, '{}')",
        )
        .bind(user_id)
        .bind(operation_id)
        .bind(connector_id)
        .bind(runtime_id)
        .bind(runtime_type)
        .bind(
            request
                .get("projectId")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        )
        .bind(fingerprint)
        .bind(aa_contract::canonical_json(&request).unwrap_or_default())
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(None)
}

#[allow(clippy::too_many_arguments)]
async fn save_creation_session(
    pool: &PgPool,
    table: &str,
    user_id: &str,
    connector_id: &str,
    runtime_id: &str,
    operation_id: &str,
    session_id: &str,
    result: Option<&Value>,
) -> Result<(), ApiError> {
    if table == "planning_creations" {
        sqlx::query(
            "UPDATE planning_creations SET payload = $4 WHERE connector_id = $1 \
             AND runtime_id = $2 AND operation_id = $3",
        )
        .bind(connector_id)
        .bind(runtime_id)
        .bind(operation_id)
        .bind(
            aa_contract::canonical_json(&json!({
                "sessionId": session_id,
                "connectorResult": result,
            }))
            .unwrap_or_default(),
        )
        .execute(pool)
        .await?;
    } else {
        sqlx::query(
            "UPDATE runtime_workflows SET session_id = $4, result_json = $5 \
             WHERE user_id = $1 AND kind = 'goal_creation' AND id = $2",
        )
        .bind(user_id)
        .bind(operation_id)
        .bind(connector_id)
        .bind(session_id)
        .bind(
            aa_contract::canonical_json(&json!({
                "sessionId": session_id,
                "connectorResult": result,
            }))
            .unwrap_or_default(),
        )
        .execute(pool)
        .await?;
    }
    Ok(())
}

fn creation_fingerprint(request: &Value) -> String {
    crate::repo::auth::sha256_hex(
        aa_contract::canonical_json(request)
            .unwrap_or_default()
            .as_bytes(),
    )
}

/// Read and validate the `POST /sessions` payload.
pub fn parse_create_payload(payload: &Value) -> Result<Map<String, Value>, ApiError> {
    let map = payload
        .as_object()
        .ok_or_else(|| invalid("payload must be an object"))?;
    let allowed = [
        "connectorId",
        "projectId",
        "runtime",
        "runtimeId",
        "externalSessionId",
        "title",
        "cwd",
        "selections",
    ];
    if map.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(invalid("payload contains unknown fields"));
    }
    let connector_id = map
        .get("connectorId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| invalid("connectorId is required"))?;
    let _ = connector_id;
    let project_id = map
        .get("projectId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| invalid("projectId is required"))?;
    let _ = project_id;
    let runtime = map
        .get("runtime")
        .and_then(Value::as_str)
        .unwrap_or("codex");
    request_runtime_id(runtime, map.get("runtimeId").and_then(Value::as_str))?;
    if let Some(external) = map.get("externalSessionId") {
        if !external.is_null() && external.as_str().is_none() {
            return Err(invalid("externalSessionId must be a string"));
        }
    }
    if let Some(selections) = map.get("selections") {
        let selections = selections
            .as_object()
            .ok_or_else(|| invalid("selections must be an object"))?;
        if selections.len() > 32 {
            return Err(invalid("selections must contain at most 32 entries"));
        }
        for value in selections.values() {
            if !value.is_null() && value.as_str().is_none() {
                return Err(invalid("selection values must be strings or null"));
            }
        }
    }
    Ok(map.clone())
}

/// `POST /api/v2/sessions` — create a session from a known external id.
pub async fn create(state: &AppState, user_id: &str, payload: &Value) -> Result<Value, ApiError> {
    let map = parse_create_payload(payload)?;
    let connector_id = map["connectorId"].as_str().unwrap_or_default();
    let project_id = map["projectId"].as_str().unwrap_or_default();
    let runtime = map
        .get("runtime")
        .and_then(Value::as_str)
        .unwrap_or("codex");
    let runtime_id = request_runtime_id(runtime, map.get("runtimeId").and_then(Value::as_str))?;
    let connector =
        crate::repo::connectors::get_connector(&state.pool, user_id, connector_id).await?;
    let cwd = validate_project(
        &state.pool,
        user_id,
        connector_id,
        project_id,
        map.get("cwd").and_then(Value::as_str),
        connector.device_os.as_deref(),
    )
    .await?;
    if runtime_id != runtime {
        crate::routes::runtime_control::ensure_active_running(
            state,
            user_id,
            connector_id,
            &runtime_id,
        )
        .await?;
    }
    let external = map.get("externalSessionId").and_then(Value::as_str);
    if external.is_none() {
        return Err(ApiError::unprocessable(
            "new sessions must use /sessions/create-and-start",
        ));
    }
    let session_id = create_session_row(
        &state.pool,
        user_id,
        connector_id,
        project_id,
        runtime,
        &runtime_id,
        external,
        map.get("title").and_then(Value::as_str),
        Some(&cwd),
    )
    .await?;
    let session = crate::repo::sessions::get_session(&state.pool, user_id, &session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    state.publish(crate::hub::HubEvent::SessionCommitted {
        user_id: user_id.to_string(),
        session_id: session_id.clone(),
        seq: 0,
        item_ids: Vec::new(),
    });
    Ok(json!({"session": session, "connectorResult": null}))
}

/// `POST /api/v2/sessions/create-and-start`
pub async fn create_and_start(
    state: &AppState,
    user_id: &str,
    payload: &Value,
) -> Result<Value, ApiError> {
    let map = payload
        .as_object()
        .ok_or_else(|| invalid("payload must be an object"))?;
    let allowed = [
        "connectorId",
        "projectId",
        "runtime",
        "runtimeId",
        "title",
        "cwd",
        "content",
        "selections",
        "planningIntent",
        "goalIntent",
        "runtimeOptions",
        "attachments",
        "clientMessageId",
    ];
    if map.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(invalid("payload contains unknown fields"));
    }
    let connector_id = map
        .get("connectorId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| invalid("connectorId is required"))?;
    let project_id = map
        .get("projectId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| invalid("projectId is required"))?;
    let runtime = map
        .get("runtime")
        .and_then(Value::as_str)
        .unwrap_or("codex");
    let runtime_id = request_runtime_id(runtime, map.get("runtimeId").and_then(Value::as_str))?;
    let mut content = map
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("content is required"))?
        .to_string();
    if content.chars().count() > MAX_CONTENT {
        return Err(invalid("content is too long"));
    }
    let client_message_id = map
        .get("clientMessageId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let mut goal_intent = parse_intent(map.get("goalIntent"), "goal")?;
    let mut planning_intent = parse_intent(map.get("planningIntent"), "plan")?;
    if goal_intent.is_some() && planning_intent.is_some() {
        return Err(invalid("goal_and_plan_creation_conflict"));
    }
    if let (Some(goal), Some(client)) = (&goal_intent, &client_message_id) {
        if goal != client {
            return Err(invalid("goal_creation_identity_mismatch"));
        }
    }
    // Leading `/goal` sets a goal intent when none was sent.
    let trimmed = content.trim_start();
    if goal_intent.is_none()
        && trimmed.starts_with("/goal")
        && (trimmed.len() == 5 || trimmed[5..].starts_with(char::is_whitespace))
    {
        let rest = trimmed[5..].trim_start().to_string();
        let operation = client_message_id
            .clone()
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        goal_intent = Some(operation);
        content = rest;
    }
    if goal_intent.is_some() {
        content = content.trim().to_string();
        if content.is_empty() {
            return Err(invalid_code("goal_objective_required"));
        }
    }
    if planning_intent.is_none() && goal_intent.is_none() {
        if let Some((command, rest)) = parse_plan_command(&content) {
            if command != "submit_task" {
                return Err(invalid(
                    "新会话的裸 /plan 只设置客户端意图，请填写规划任务后再发送。",
                ));
            }
            let operation = client_message_id
                .clone()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
            planning_intent = Some(operation);
            content = rest.unwrap_or_default();
        }
    }
    if planning_intent.is_some() && content.trim().is_empty() {
        return Err(invalid(
            "裸 /plan 只设置客户端创建意图，请填写规划任务后再创建会话。",
        ));
    }
    let attachments = map
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if attachments.len() > 10 {
        return Err(invalid("attachments must contain at most 10 items"));
    }
    let mut attachment_fingerprint = Vec::new();
    for attachment in &attachments {
        let object = attachment
            .as_object()
            .ok_or_else(|| invalid("attachment must be an object"))?;
        if let (Some(upload_id), Some(file_id)) = (
            object
                .get("uploadId")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty()),
            object
                .get("fileId")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty()),
        ) {
            crate::repo::attachments::validate_upload_ref(&state.pool, user_id, upload_id, file_id)
                .await?;
            attachment_fingerprint.push(json!({
                "uploadId": upload_id,
                "fileId": file_id,
            }));
        } else if object
            .get("contentBase64")
            .and_then(Value::as_str)
            .is_some()
        {
            attachment_fingerprint.push(json!({
                "name": object.get("name").cloned().unwrap_or(Value::Null),
                "mediaType": object.get("mediaType").cloned().unwrap_or(Value::Null),
                "size": object.get("size").cloned().unwrap_or(Value::Null),
                "sha256": object.get("sha256").cloned().unwrap_or(Value::Null),
            }));
        } else {
            return Err(invalid(
                "attachment must contain uploadId and fileId, or contentBase64",
            ));
        }
    }
    if let Some(options) = map.get("runtimeOptions").and_then(Value::as_object) {
        if options.len() > 16 {
            return Err(invalid("runtimeOptions must contain at most 16 items"));
        }
        if !options.is_empty() {
            return Err(invalid(
                "runtimeOptions are not supported by the Rust server yet",
            ));
        }
    }
    let selections = map
        .get("selections")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if selections.len() > 32 {
        return Err(invalid("selections must contain at most 32 entries"));
    }

    let connector =
        crate::repo::connectors::get_connector(&state.pool, user_id, connector_id).await?;
    let cwd = validate_project(
        &state.pool,
        user_id,
        connector_id,
        project_id,
        map.get("cwd").and_then(Value::as_str),
        connector.device_os.as_deref(),
    )
    .await?;
    if runtime_id != runtime {
        ensure_session_runtime_running(
            state,
            user_id,
            &crate::models::SessionView {
                id: String::new(),
                connector_id: connector_id.to_string(),
                project_id: Some(project_id.to_string()),
                connector_status: connector.status.clone(),
                runtime: runtime.to_string(),
                runtime_id: runtime_id.clone(),
                runtime_type: Some(runtime.to_string()),
                runtime_name: None,
                runtime_type_display_name: None,
                external_session_id: None,
                kind: "chat".into(),
                parent_session_id: None,
                title: None,
                cwd: None,
                status: "idle".into(),
                pinned: false,
                pinned_at: None,
                archived: false,
                archived_at: None,
                user_archived: false,
                source_availability: "visible".into(),
                source_availability_reason: None,
                source_availability_updated_at: None,
                source_observation_origin: None,
                archive_source: None,
                unread: false,
                last_read_seq: 0,
                latest_turn_end_seq: 0,
                last_synced_at: None,
                source_observed_at: None,
                last_activity_at: None,
                last_item_at: None,
                last_item_order_seq: None,
                sort_at: None,
                updated_seq: 0,
            },
        )
        .await?;
    }
    if !state.connectors.is_online(connector_id).await {
        return Err(ApiError::conflict("connector is offline"));
    }
    if goal_intent.is_some() {
        require_runtime_capability(state, connector_id, runtime, &runtime_id, "session.goal")
            .await?;
    }
    if planning_intent.is_some() {
        require_runtime_capability(
            state,
            connector_id,
            runtime,
            &runtime_id,
            "session.planning",
        )
        .await?;
    }
    let normalized = |value: &str| value.split_whitespace().collect::<Vec<_>>().join(" ");
    let fingerprint_base = json!({
        "connectorId": connector_id,
        "projectId": project_id,
        "runtime": runtime,
        "runtimeId": runtime_id,
        "title": map.get("title").cloned().unwrap_or(Value::Null),
        "cwd": map.get("cwd").cloned().unwrap_or(Value::Null),
        "content": content,
        "selections": selections,
        "goalIntent": goal_intent.as_ref().map(|id| json!({"mode": "goal", "operationId": id})),
        "planningIntent": planning_intent.as_ref().map(|id| json!({"mode": "plan", "operationId": id})),
        "attachments": attachment_fingerprint,
        "clientMessageId": client_message_id,
    });
    let _ = normalized("");
    if let Some(operation_id) = &goal_intent {
        if let Some(previous) = reserve_creation(
            &state.pool,
            "runtime_workflows",
            user_id,
            connector_id,
            runtime,
            &runtime_id,
            operation_id,
            &creation_fingerprint(&fingerprint_base),
            &fingerprint_base,
        )
        .await?
        {
            let existing_session = previous.get("sessionId").and_then(Value::as_str);
            let Some(existing_session) = existing_session else {
                return Err(ApiError::conflict("goal_creation_outcome_unknown"));
            };
            let session =
                crate::repo::sessions::get_session(&state.pool, user_id, existing_session)
                    .await?
                    .ok_or_else(|| ApiError::not_found("session not found"))?;
            return Ok(json!({
                "session": session,
                "connectorResult": previous.get("connectorResult").cloned().unwrap_or_else(|| json!({"ok": false, "code": "goal_outcome_unknown"})),
                "attachments": previous.get("attachments").cloned().unwrap_or_else(|| json!([])),
            }));
        }
    }
    if let Some(operation_id) = &planning_intent {
        if let Some(previous) = reserve_creation(
            &state.pool,
            "planning_creations",
            user_id,
            connector_id,
            runtime,
            &runtime_id,
            operation_id,
            &creation_fingerprint(&fingerprint_base),
            &fingerprint_base,
        )
        .await?
        {
            let existing_session = previous.get("sessionId").and_then(Value::as_str);
            let Some(existing_session) = existing_session else {
                return Err(ApiError::conflict(
                    "规划会话创建结果尚不确定，请先刷新设备会话列表；不要重复创建。",
                ));
            };
            let session =
                crate::repo::sessions::get_session(&state.pool, user_id, existing_session)
                    .await?
                    .ok_or_else(|| ApiError::not_found("session not found"))?;
            return Ok(json!({
                "session": session,
                "connectorResult": previous.get("connectorResult").cloned().unwrap_or_else(|| json!({"ok": false, "code": "command_outcome_unknown", "message": "首轮派发结果尚不确定，请查看会话状态。"})),
                "attachments": previous.get("attachments").cloned().unwrap_or_else(|| json!([])),
            }));
        }
    }

    let session_id = create_session_row(
        &state.pool,
        user_id,
        connector_id,
        project_id,
        runtime,
        &runtime_id,
        None,
        map.get("title").and_then(Value::as_str),
        Some(&cwd),
    )
    .await?;
    let persisted_attachments =
        match persist_create_attachments(state, user_id, &session_id, &attachments).await {
            Ok(records) => records,
            Err(error) => {
                let _ = state.files.delete_session(&session_id).await;
                let _ = sqlx::query(
                    "DELETE FROM sessions WHERE id = $1 AND origin = 'platform' \
                     AND external_session_id IS NULL AND seq = 0 \
                     AND NOT EXISTS (SELECT 1 FROM timeline_items WHERE session_id = $1)",
                )
                .bind(&session_id)
                .execute(&state.pool)
                .await;
                return Err(error);
            }
        };
    if let Some(operation_id) = &goal_intent {
        save_creation_session(
            &state.pool,
            "runtime_workflows",
            user_id,
            connector_id,
            &runtime_id,
            operation_id,
            &session_id,
            None,
        )
        .await?;
    }
    if let Some(operation_id) = &planning_intent {
        save_creation_session(
            &state.pool,
            "planning_creations",
            user_id,
            connector_id,
            &runtime_id,
            operation_id,
            &session_id,
            None,
        )
        .await?;
    }
    let mut params = Map::new();
    params.insert("runtime".into(), json!(runtime));
    params.insert("runtimeId".into(), json!(runtime_id));
    params.insert("sessionId".into(), json!(session_id));
    params.insert("content".into(), json!(content));
    if let Some(title) = map.get("title").filter(|value| !value.is_null()) {
        params.insert("title".into(), title.clone());
    }
    if !cwd.is_empty() {
        params.insert("cwd".into(), json!(cwd));
    }
    if !selections.is_empty() {
        params.insert("selections".into(), Value::Object(selections.clone()));
    }
    if let Some(goal) = &goal_intent {
        params.insert(
            "goalIntent".into(),
            json!({"mode": "goal", "operationId": goal}),
        );
    }
    if let Some(planning) = &planning_intent {
        params.insert(
            "planningIntent".into(),
            json!({"mode": "plan", "operationId": planning}),
        );
    }
    if let Some(client) = &client_message_id {
        params.insert("clientMessageId".into(), json!(client));
    }
    params.insert("interactive".into(), json!(true));
    if !persisted_attachments.is_empty() {
        params.insert(
            "attachments".into(),
            json!(crate::repo::attachments::connector_payloads(
                &session_id,
                &persisted_attachments
            )),
        );
        params.insert(
            "timelineAttachments".into(),
            json!(crate::repo::attachments::timeline_payloads(
                &persisted_attachments
            )),
        );
    }
    let params_value = Value::Object(params.clone());
    mark_started(
        &state.pool,
        &session_id,
        runtime,
        &runtime_id,
        None,
        &params_value,
    )
    .await?;
    let result = match state
        .connectors
        .send_request(
            connector_id,
            "session.create",
            params_value.clone(),
            CREATE_TIMEOUT,
        )
        .await
    {
        Ok(result) => result,
        Err(crate::repo::connector_rpc::ConnectorRpcError::Offline) => {
            clear_active_run(&state.pool, &session_id).await;
            return Err(unconfirmed(
                &session_id,
                "connector_offline",
                "connector is offline",
            ));
        }
        Err(crate::repo::connector_rpc::ConnectorRpcError::Timeout) => {
            clear_active_run(&state.pool, &session_id).await;
            return Err(unconfirmed(
                &session_id,
                "connector_timeout",
                "connector RPC timed out",
            ));
        }
        Err(crate::repo::connector_rpc::ConnectorRpcError::Remote { code, message }) => {
            clear_active_run(&state.pool, &session_id).await;
            if code == "project_untrusted" {
                let retry_payload = json!({
                    "kind": "create",
                    "content": content,
                    "clientMessageId": client_message_id,
                    "title": map.get("title").cloned().unwrap_or(Value::Null),
                    "cwd": cwd,
                });
                if let Err(error) = crate::repo::trust_retry::surface_project_untrusted(
                    state,
                    &session_id,
                    retry_payload,
                )
                .await
                {
                    tracing::warn!(%error, %session_id, "failed to persist project_untrusted card");
                }
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    json!({
                        "code": "project_untrusted",
                        "message": message,
                        "sessionId": session_id,
                        "platformSessionCreated": true,
                        "retryable": true,
                    }),
                ));
            }
            return Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                json!({
                    "code": code,
                    "message": message,
                    "sessionId": session_id,
                    "platformSessionCreated": true,
                    "resultUnknown": true,
                    "retryable": false,
                }),
            ));
        }
        Err(other) => {
            clear_active_run(&state.pool, &session_id).await;
            return Err(unconfirmed(
                &session_id,
                "connector_error",
                &other.to_string(),
            ));
        }
    };
    if !result.is_object() {
        clear_active_run(&state.pool, &session_id).await;
        return Err(unconfirmed(
            &session_id,
            "invalid_connector_result",
            "connector did not return a session result",
        ));
    }
    for (field, expected) in [
        ("sessionId", session_id.as_str()),
        ("runtime", runtime),
        ("runtimeId", runtime_id.as_str()),
    ] {
        if let Some(returned) = result.get(field).and_then(Value::as_str) {
            if returned != expected {
                clear_active_run(&state.pool, &session_id).await;
                return Err(ApiError::new(
                    StatusCode::BAD_GATEWAY,
                    json!({
                        "code": "invalid_runtime_binding",
                        "message": format!("connector returned {field} that does not match the session binding"),
                        "sessionId": session_id,
                        "platformSessionCreated": true,
                        "resultUnknown": true,
                        "retryable": false,
                    }),
                ));
            }
        }
    }
    if let Some(external) = result.get("externalSessionId") {
        if !external.is_null() && external.as_str().is_none_or(str::is_empty) {
            clear_active_run(&state.pool, &session_id).await;
            return Err(unconfirmed(
                &session_id,
                "missing_external_session_id",
                "connector returned an invalid external session id",
            ));
        }
    }
    let external = result.get("externalSessionId").and_then(Value::as_str);
    let rejected = result.get("ok").and_then(Value::as_bool) == Some(false)
        || result.get("accepted").and_then(Value::as_bool) == Some(false)
        || result.get("messageAccepted").and_then(Value::as_bool) == Some(false);
    if rejected {
        clear_active_run(&state.pool, &session_id).await;
        let not_started = result.get("created").and_then(Value::as_bool) == Some(false)
            && result.get("messageAccepted").and_then(Value::as_bool) == Some(false)
            && result.get("sessionId").and_then(Value::as_str) == Some(session_id.as_str())
            && result
                .get("runtime")
                .and_then(Value::as_str)
                .is_none_or(|value| value == runtime)
            && result
                .get("runtimeId")
                .and_then(Value::as_str)
                .is_none_or(|value| value == runtime_id);
        let discarded = if not_started {
            sqlx::query(
                "DELETE FROM sessions WHERE id = $1 AND origin = 'platform' \
                 AND external_session_id IS NULL AND seq = 0 \
                 AND NOT EXISTS (SELECT 1 FROM timeline_items WHERE session_id = $1)",
            )
            .bind(&session_id)
            .execute(&state.pool)
            .await
            .map(|result| result.rows_affected() > 0)
            .unwrap_or(false)
        } else {
            false
        };
        if discarded {
            let _ = state.files.delete_session(&session_id).await;
        }
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            json!({
                "code": result.get("code").and_then(Value::as_str).unwrap_or("runtime_operation_failed"),
                "message": result.get("message").and_then(Value::as_str).unwrap_or("runtime rejected session creation"),
                "sessionId": session_id,
                "platformSessionCreated": !discarded,
                "created": result.get("created").cloned().unwrap_or(Value::Null),
                "messageAccepted": result.get("messageAccepted").cloned().unwrap_or(Value::Null),
                "resultUnknown": !discarded,
                "retryable": false,
            }),
        ));
    }
    mark_started(
        &state.pool,
        &session_id,
        runtime,
        &runtime_id,
        external,
        &params_value,
    )
    .await?;
    let now = crate::time::utc_now();
    sqlx::query(
        "UPDATE sessions SET external_session_id = $2, last_synced_at = $3, \
         title = COALESCE(title, $4), cwd = $5 WHERE id = $1",
    )
    .bind(&session_id)
    .bind(external)
    .bind(&now)
    .bind(truncated_title(
        map.get("title").and_then(Value::as_str).unwrap_or_default(),
    ))
    .bind(Some(&cwd))
    .execute(&state.pool)
    .await?;
    if let Some(operation_id) = &goal_intent {
        save_creation_session(
            &state.pool,
            "runtime_workflows",
            user_id,
            connector_id,
            &runtime_id,
            operation_id,
            &session_id,
            Some(&result),
        )
        .await?;
    }
    if let Some(operation_id) = &planning_intent {
        save_creation_session(
            &state.pool,
            "planning_creations",
            user_id,
            connector_id,
            &runtime_id,
            operation_id,
            &session_id,
            Some(&result),
        )
        .await?;
    }
    let session = crate::repo::sessions::get_session(&state.pool, user_id, &session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    state.publish(crate::hub::HubEvent::SessionCommitted {
        user_id: user_id.to_string(),
        session_id: session_id.clone(),
        seq: 0,
        item_ids: Vec::new(),
    });
    Ok(json!({
        "session": session,
        "connectorResult": result,
        "attachments": crate::repo::attachments::timeline_payloads(&persisted_attachments),
    }))
}

async fn persist_create_attachments(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    attachments: &[Value],
) -> Result<Vec<crate::repo::attachments::AttachmentRecord>, ApiError> {
    let mut records = Vec::with_capacity(attachments.len());
    for attachment in attachments {
        let object = attachment
            .as_object()
            .ok_or_else(|| invalid("attachment must be an object"))?;
        if let (Some(upload_id), Some(file_id)) = (
            object
                .get("uploadId")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty()),
            object
                .get("fileId")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty()),
        ) {
            records.push(
                crate::repo::attachments::claim_upload(
                    state, user_id, session_id, upload_id, file_id,
                )
                .await?,
            );
        } else {
            records.push(
                crate::repo::attachments::persist_inline(state, session_id, attachment).await?,
            );
        }
    }
    Ok(records)
}

// Keep `Row` imported for query helpers above.
#[allow(dead_code)]
fn _row_marker(row: &sqlx::postgres::PgRow) -> String {
    row.get::<String, _>(0)
}
