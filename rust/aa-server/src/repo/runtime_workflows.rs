//! Workspace preparation / creation workflows.
//!
//! Mirrors Python `RuntimeWorkflowService` + `RuntimeWorkflowRepositoryMixin`
//! (`/api/v2/runtime-workflows/preparations|creations|{kind}/{id}*`): the
//! server records the intent in `runtime_workflows`, validates the runtime's
//! live capabilities, forwards `workspace.prepare`, `workspace.preparation.*`
//! and `session.creation.*` to the Connector, and materialises the platform
//! session row only after `workspace.preparation.reserve` accepts it.

use crate::error::ApiError;
use crate::state::AppState;
use axum::http::StatusCode;
use serde_json::{json, Map, Value};
use sqlx::{PgPool, Row};
use std::time::Duration;

const CALL_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_ATTACHMENT_TOTAL_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct WorkflowRow {
    pub id: String,
    pub kind: String,
    pub user_id: String,
    pub connector_id: String,
    pub runtime_id: String,
    pub runtime_type: String,
    pub project_id: String,
    pub session_id: Option<String>,
    pub input_digest: String,
    pub request: Value,
    pub result: Value,
    pub consumed_by: Option<String>,
}

fn workflow_error(status: StatusCode, code: &str, message: &str) -> ApiError {
    ApiError::coded(status, code, message)
}

fn operation_not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, json!("操作不存在。"))
}

fn parse_json(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

fn row_from_pg(row: &sqlx::postgres::PgRow) -> WorkflowRow {
    WorkflowRow {
        id: row.get("id"),
        kind: row.get("kind"),
        user_id: row.get("user_id"),
        connector_id: row.get("connector_id"),
        runtime_id: row.get("runtime_id"),
        runtime_type: row.get("runtime_type"),
        project_id: row.get("project_id"),
        session_id: row.get("session_id"),
        input_digest: row.get("input_digest"),
        request: parse_json(&row.get::<String, _>("request_json")),
        result: parse_json(&row.get::<String, _>("result_json")),
        consumed_by: row.get("consumed_by"),
    }
}

/// Python `json.dumps(value, sort_keys=True, separators=(",", ":"),
/// ensure_ascii=False)` so fingerprints match receipts written by Python.
fn python_dumps_compact(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|left, right| left.0.cmp(right.0));
            let inner = entries
                .into_iter()
                .map(|(key, item)| format!("{}:{}", json!(key), python_dumps_compact(item)))
                .collect::<Vec<_>>()
                .join(",");
            format!("{{{inner}}}")
        }
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(python_dumps_compact)
                .collect::<Vec<_>>()
                .join(",")
        ),
        other => serde_json::to_string(other).unwrap_or_else(|_| "null".to_string()),
    }
}

pub fn fingerprint(value: &Value) -> String {
    crate::repo::auth::sha256_hex(python_dumps_compact(value).as_bytes())
}

pub fn is_reservation_rejection(state: &Value) -> bool {
    state.get("failureStage").and_then(Value::as_str) == Some("reservation")
        && state.get("phase").and_then(Value::as_str) == Some("rejected")
        && state.get("platformSessionCreated").and_then(Value::as_bool) == Some(false)
        && state.get("messageAccepted").and_then(Value::as_bool) == Some(false)
}

pub fn reservation_rejection(failure: &Value) -> Value {
    json!({
        "phase": "rejected",
        "revision": 1,
        "failureStage": "reservation",
        "platformSessionCreated": false,
        "created": false,
        "messageAccepted": false,
        "interactions": [],
        "canRespond": false,
        "canCancelInitialization": false,
        "failure": {
            "code": failure.get("code").cloned().unwrap_or(json!("")),
            "message": failure.get("message").cloned().unwrap_or(json!("")),
        },
    })
}

pub async fn load_row(
    pool: &PgPool,
    identifier: &str,
    user_id: &str,
    kind: &str,
) -> Result<WorkflowRow, ApiError> {
    let row = sqlx::query(
        "SELECT id, kind, user_id, connector_id, runtime_id, runtime_type, project_id, \
         session_id, input_digest, request_json, result_json, consumed_by \
         FROM runtime_workflows WHERE id = $1 AND user_id = $2 AND kind = $3 LIMIT 1",
    )
    .bind(identifier)
    .bind(user_id)
    .bind(kind)
    .fetch_optional(pool)
    .await?
    .ok_or_else(operation_not_found)?;
    Ok(row_from_pg(&row))
}

fn value_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

pub struct NewWorkflow<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    pub user_id: &'a str,
    pub connector_id: &'a str,
    pub runtime_id: &'a str,
    pub runtime_type: &'a str,
    pub project_id: &'a str,
    pub session_id: Option<&'a str>,
    pub request: &'a Value,
    pub input_digest: &'a str,
}

pub async fn put_row(pool: &PgPool, new: &NewWorkflow<'_>) -> Result<WorkflowRow, ApiError> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO runtime_workflows (user_id, kind, id, connector_id, runtime_id, \
         runtime_type, project_id, session_id, input_digest, request_json, result_json, \
         consumed_by) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, '{}', NULL) \
         ON CONFLICT (user_id, kind, id) DO NOTHING",
    )
    .bind(new.user_id)
    .bind(new.kind)
    .bind(new.id)
    .bind(new.connector_id)
    .bind(new.runtime_id)
    .bind(new.runtime_type)
    .bind(new.project_id)
    .bind(new.session_id)
    .bind(new.input_digest)
    .bind(new.request.to_string())
    .execute(&mut *tx)
    .await?;
    let row = sqlx::query(
        "SELECT id, kind, user_id, connector_id, runtime_id, runtime_type, project_id, \
         session_id, input_digest, request_json, result_json, consumed_by \
         FROM runtime_workflows WHERE user_id = $1 AND kind = $2 AND id = $3 FOR UPDATE",
    )
    .bind(new.user_id)
    .bind(new.kind)
    .bind(new.id)
    .fetch_one(&mut *tx)
    .await?;
    let current = row_from_pg(&row);
    if current.input_digest != new.input_digest {
        return Err(workflow_error(
            StatusCode::CONFLICT,
            "operation_conflict",
            "操作身份已用于不同请求。",
        ));
    }
    if new.kind == "creation" && !is_reservation_rejection(&current.result) {
        let preparation_id = current
            .request
            .get("preparationId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let preparation = sqlx::query(
            "SELECT id, consumed_by FROM runtime_workflows \
             WHERE user_id = $1 AND kind = 'preparation' AND id = $2 FOR UPDATE",
        )
        .bind(new.user_id)
        .bind(&preparation_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(preparation) = preparation else {
            return Err(operation_not_found());
        };
        let consumed_by: Option<String> = preparation.get("consumed_by");
        if consumed_by.is_some() && consumed_by.as_deref() != Some(current.id.as_str()) {
            return Err(workflow_error(
                StatusCode::CONFLICT,
                "operation_conflict",
                "准备已绑定另一创建操作。",
            ));
        }
        sqlx::query(
            "UPDATE runtime_workflows SET consumed_by = $3 \
             WHERE user_id = $1 AND kind = 'preparation' AND id = $2",
        )
        .bind(new.user_id)
        .bind(&preparation_id)
        .bind(&current.id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    load_row(pool, new.id, new.user_id, new.kind).await
}

pub async fn set_result(
    pool: &PgPool,
    identifier: &str,
    user_id: &str,
    kind: &str,
    result: &Value,
) -> Result<(), ApiError> {
    sqlx::query(
        "UPDATE runtime_workflows SET result_json = $4 \
         WHERE id = $1 AND user_id = $2 AND kind = $3",
    )
    .bind(identifier)
    .bind(user_id)
    .bind(kind)
    .bind(result.to_string())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn reject_unreserved_creation(
    pool: &PgPool,
    identifier: &str,
    user_id: &str,
    result: &Value,
) -> Result<Value, ApiError> {
    if !is_reservation_rejection(result) {
        return Err(workflow_error(
            StatusCode::CONFLICT,
            "operation_conflict",
            "只有明确未预留的拒绝才能释放准备。",
        ));
    }
    let mut tx = pool.begin().await?;
    let row = sqlx::query(
        "SELECT id, kind, user_id, connector_id, runtime_id, runtime_type, project_id, \
         session_id, input_digest, request_json, result_json, consumed_by \
         FROM runtime_workflows WHERE id = $1 AND user_id = $2 AND kind = 'creation' \
         FOR UPDATE",
    )
    .bind(identifier)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(operation_not_found)?;
    let current = row_from_pg(&row);
    if value_truthy(&current.result) && !is_reservation_rejection(&current.result) {
        return Err(workflow_error(
            StatusCode::CONFLICT,
            "operation_conflict",
            "已进入 Runtime 创建阶段，不能释放准备。",
        ));
    }
    let result = if value_truthy(&current.result) {
        current.result.clone()
    } else {
        result.clone()
    };
    let preparation_id = current
        .request
        .get("preparationId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    sqlx::query(
        "SELECT id FROM runtime_workflows \
         WHERE id = $1 AND user_id = $2 AND kind = 'preparation' FOR UPDATE",
    )
    .bind(&preparation_id)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE runtime_workflows SET result_json = $1 \
         WHERE id = $2 AND user_id = $3 AND kind = 'creation'",
    )
    .bind(result.to_string())
    .bind(identifier)
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE runtime_workflows SET consumed_by = NULL \
         WHERE id = $1 AND user_id = $2 AND kind = 'preparation' \
         AND consumed_by = $3",
    )
    .bind(&preparation_id)
    .bind(user_id)
    .bind(identifier)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(result)
}

fn map_rpc_error(error: crate::repo::connector_rpc::ConnectorRpcError) -> ApiError {
    use crate::repo::connector_rpc::ConnectorRpcError;
    match error {
        ConnectorRpcError::Offline | ConnectorRpcError::OfflineReason(_) => ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"code": "outcome_unknown", "message": "connector is offline",
                       "queryBeforeRetry": true}),
        ),
        ConnectorRpcError::Timeout => ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"code": "outcome_unknown", "message": "connector RPC timed out",
                   "queryBeforeRetry": true}),
        ),
        ConnectorRpcError::Remote { code, message } => ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"code": code, "message": message, "queryBeforeRetry": true}),
        ),
        other => ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"code": "outcome_unknown", "message": other.to_string(),
                   "queryBeforeRetry": true}),
        ),
    }
}

async fn runtime_instance(
    state: &AppState,
    user_id: &str,
    connector_id: &str,
    runtime_id: &str,
) -> Result<Value, ApiError> {
    match crate::repo::runtime_types::get_runtime(&state.pool, user_id, connector_id, runtime_id)
        .await
    {
        Ok(runtime) => Ok(runtime),
        Err(error) if error.status == StatusCode::NOT_FOUND => Err(workflow_error(
            StatusCode::NOT_FOUND,
            "runtime_not_found",
            "runtime not found",
        )),
        Err(error) => Err(error),
    }
}

async fn rpc_call(
    state: &AppState,
    connector_id: &str,
    runtime_type: &str,
    runtime_id: &str,
    method: &str,
    values: Map<String, Value>,
) -> Result<Value, ApiError> {
    let mut params = Map::new();
    params.insert("runtime".into(), json!(runtime_type));
    params.insert("runtimeId".into(), json!(runtime_id));
    for (key, value) in values {
        params.insert(key, value);
    }
    let result = state
        .connectors
        .send_request(connector_id, method, Value::Object(params), CALL_TIMEOUT)
        .await
        .map_err(map_rpc_error)?;
    if !result.is_object() {
        return Err(workflow_error(
            StatusCode::BAD_GATEWAY,
            "invalid_runtime_response",
            "Runtime 返回的操作结果无效。",
        ));
    }
    Ok(result)
}

async fn call_workflow(
    state: &AppState,
    row: &WorkflowRow,
    method: &str,
    values: Map<String, Value>,
) -> Result<Value, ApiError> {
    runtime_instance(state, &row.user_id, &row.connector_id, &row.runtime_id).await?;
    rpc_call(
        state,
        &row.connector_id,
        &row.runtime_type,
        &row.runtime_id,
        method,
        values,
    )
    .await
}

fn capability_ok(
    capabilities: &Value,
    capability_id: &str,
    require_prepared_creation: bool,
) -> bool {
    capabilities
        .get("capabilitySet")
        .and_then(|set| set.get("capabilities"))
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items.iter().any(|item| {
                item.get("capabilityId").and_then(Value::as_str) == Some(capability_id)
                    && item.get("supported").and_then(Value::as_bool) == Some(true)
                    && item.get("available").and_then(Value::as_bool) == Some(true)
                    && item.get("allowed").and_then(Value::as_bool) == Some(true)
                    && (!require_prepared_creation
                        || item
                            .get("metadata")
                            .and_then(|metadata| metadata.get("preparedCreation"))
                            .and_then(Value::as_bool)
                            == Some(true))
            })
        })
}

fn view(row: &WorkflowRow, state: &Value) -> Value {
    let protocol_version = if state.get("configuration").is_some()
        || row.request.get("configuration").is_some()
        || row.request.get("planningIntent").is_some()
    {
        "1.2"
    } else {
        "1.1"
    };
    let session_id = if state.get("platformSessionCreated") == Some(&Value::Bool(false)) {
        Value::Null
    } else {
        row.session_id
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null)
    };
    json!({
        "protocolVersion": protocol_version,
        "id": row.id,
        "kind": row.kind,
        "connectorId": row.connector_id,
        "runtimeId": row.runtime_id,
        "projectId": row.project_id,
        "sessionId": session_id,
        "state": state,
    })
}

struct InlineAttachment {
    file_id: String,
    name: String,
    media_type: String,
    data: Vec<u8>,
}

fn decode_inline_attachment(raw: &Value) -> Result<InlineAttachment, ApiError> {
    use base64::Engine;
    let file_id = raw
        .get("fileId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let name = raw
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let media_type = raw
        .get("mediaType")
        .and_then(Value::as_str)
        .unwrap_or("application/octet-stream")
        .to_string();
    let content = raw
        .get("contentBase64")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let data = base64::engine::general_purpose::STANDARD
        .decode(content)
        .map_err(|_| {
            workflow_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_attachment",
                &format!("attachment {file_id} contentBase64 is invalid"),
            )
        })?;
    if let Some(size) = raw.get("size").and_then(Value::as_i64) {
        if size != data.len() as i64 {
            return Err(workflow_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_attachment",
                &format!("attachment {file_id} size does not match content"),
            ));
        }
    }
    if let Some(sha256) = raw.get("sha256").and_then(Value::as_str) {
        if sha256 != crate::files::sha256_hex(&data) {
            return Err(workflow_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_attachment",
                &format!("attachment {file_id} sha256 does not match content"),
            ));
        }
    }
    Ok(InlineAttachment {
        file_id,
        name,
        media_type,
        data,
    })
}

fn truncated_title(title: &str) -> Option<String> {
    let collapsed = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    Some(aa_core::truncate_title(&collapsed))
}

async fn create_session_for_workflow(
    state: &AppState,
    row: &WorkflowRow,
    cwd: &str,
    selections: &Map<String, Value>,
) -> Result<(), ApiError> {
    let session_id = row.session_id.clone().unwrap_or_default();
    let now = crate::time::utc_now();
    let title = row
        .request
        .get("title")
        .and_then(Value::as_str)
        .and_then(truncated_title);
    let model_selection = selections
        .get("model")
        .and_then(Value::as_str)
        .map(str::to_string);
    let permission_selection = selections
        .get("permission")
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut tx = state.pool.begin().await?;
    let connector: Option<(String,)> =
        sqlx::query_as("SELECT user_id FROM connectors WHERE id = $1 AND revoked = 0 LIMIT 1")
            .bind(&row.connector_id)
            .fetch_optional(&mut *tx)
            .await?;
    if connector.as_ref().map(|(owner,)| owner.as_str()) != Some(row.user_id.as_str()) {
        return Err(operation_not_found());
    }
    let project: Option<(String,)> =
        sqlx::query_as("SELECT connector_id FROM projects WHERE id = $1 AND user_id = $2 LIMIT 1")
            .bind(&row.project_id)
            .bind(&row.user_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((project_connector,)) = project else {
        return Err(operation_not_found());
    };
    if project_connector != row.connector_id {
        return Err(workflow_error(
            StatusCode::CONFLICT,
            "operation_conflict",
            "project connector and workspace must match the session",
        ));
    }
    let existing =
        sqlx::query("SELECT connector_id, project_id, runtime_id FROM sessions WHERE id = $1")
            .bind(&session_id)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(existing) = existing {
        let existing_connector: String = existing.get("connector_id");
        let existing_project: Option<String> = existing.get("project_id");
        let existing_runtime: String = existing.get("runtime_id");
        if existing_connector != row.connector_id
            || existing_project.as_deref() != Some(row.project_id.as_str())
            || existing_runtime != row.runtime_id
        {
            return Err(workflow_error(
                StatusCode::CONFLICT,
                "operation_conflict",
                "session identity conflict",
            ));
        }
    } else {
        sqlx::query(
            "INSERT INTO sessions (id, connector_id, project_id, runtime, runtime_id, origin, \
             model_selection_id, permission_selection_id, external_session_id, title, cwd, \
             status, sort_at, seq, seq_allocated_high, updated_seq, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, 'platform', $6, $7, NULL, $8, $9, 'idle', $10, 0, 0, 0, $10, $10)",
        )
        .bind(&session_id)
        .bind(&row.connector_id)
        .bind(&row.project_id)
        .bind(&row.runtime_type)
        .bind(&row.runtime_id)
        .bind(&model_selection)
        .bind(&permission_selection)
        .bind(&title)
        .bind(cwd)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn save_uploaded_file(
    state: &AppState,
    session_id: &str,
    name: &str,
    media_type: &str,
    data: &[u8],
    file_id: &str,
) -> Result<Value, ApiError> {
    let created_at = crate::time::utc_now();
    let mut metadata =
        crate::files::file_metadata(file_id, session_id, name, media_type, "user", &created_at);
    metadata.insert("size".into(), json!(data.len()));
    metadata.insert("sha256".into(), json!(crate::files::sha256_hex(data)));
    let metadata = Value::Object(metadata);
    state
        .files
        .write(session_id, file_id, data, &metadata)
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?;
    Ok(metadata)
}

async fn refresh(
    state: &AppState,
    row: WorkflowRow,
    user_id: &str,
    begin: bool,
) -> Result<Value, ApiError> {
    if is_reservation_rejection(&row.result) {
        return Ok(view(&row, &row.result));
    }
    let method: &str;
    let mut params = Map::new();
    if row.kind == "preparation" {
        if begin {
            method = "workspace.prepare";
            params = row.request.as_object().cloned().unwrap_or_default();
        } else {
            method = "workspace.preparation.get";
            params.insert("preparationId".into(), json!(row.id));
        }
    } else if begin {
        let request = row.request.as_object().cloned().unwrap_or_default();
        let preparation_id = request
            .get("preparationId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let preparation = load_row(&state.pool, &preparation_id, user_id, "preparation").await?;
        if request.get("planningIntent").is_some() {
            let capabilities =
                call_workflow(state, &row, "runtime.capabilities", Map::new()).await?;
            if !capability_ok(&capabilities, "session.planning", true) {
                let rejection = reservation_rejection(&json!({
                    "code": "planning_unavailable",
                    "message": "当前运行时不支持在新建会话时进入规划模式。",
                }));
                let rejected =
                    reject_unreserved_creation(&state.pool, &row.id, user_id, &rejection).await?;
                return Ok(view(&row, &rejected));
            }
        }
        let mut reserve = Map::new();
        reserve.insert("preparationId".into(), json!(preparation.id));
        reserve.insert("createOperationId".into(), json!(row.id));
        reserve.insert("platformSessionId".into(), json!(row.session_id));
        for key in ["expectedRevision", "catalogRevision", "selections"] {
            if let Some(value) = request.get(key) {
                reserve.insert(key.to_string(), value.clone());
            }
        }
        if let Some(value) = request.get("planningIntent") {
            reserve.insert("planningIntent".into(), value.clone());
        }
        if let Some(value) = request.get("configuration") {
            reserve.insert("configuration".into(), value.clone());
        }
        let reservation =
            call_workflow(state, &row, "workspace.preparation.reserve", reserve).await?;
        if reservation.get("reserved") == Some(&Value::Bool(false)) {
            let valid_failure = reservation
                .get("failure")
                .and_then(Value::as_object)
                .is_some_and(|failure| {
                    failure.get("code").and_then(Value::as_str).is_some()
                        && failure.get("message").and_then(Value::as_str).is_some()
                });
            if !valid_failure {
                return Err(workflow_error(
                    StatusCode::BAD_GATEWAY,
                    "invalid_runtime_response",
                    "Runtime 未预留但缺少明确拒绝事实。",
                ));
            }
            let rejection = reservation_rejection(reservation.get("failure").unwrap_or(&json!({})));
            let rejected =
                reject_unreserved_creation(&state.pool, &row.id, user_id, &rejection).await?;
            return Ok(view(&row, &rejected));
        }
        if reservation.get("reserved") != Some(&Value::Bool(true)) {
            return Err(workflow_error(
                StatusCode::BAD_GATEWAY,
                "invalid_runtime_response",
                "Runtime 未确认准备预留。",
            ));
        }
        let selections = request
            .get("selections")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let cwd = preparation
            .request
            .get("cwd")
            .and_then(Value::as_str)
            .unwrap_or_default();
        create_session_for_workflow(state, &row, cwd, &selections).await?;
        method = "session.creation.begin";
        for (key, value) in &request {
            if matches!(
                key.as_str(),
                "expectedRevision" | "catalogRevision" | "attachments"
            ) {
                continue;
            }
            params.insert(key.clone(), value.clone());
        }
        params.insert("sessionId".into(), json!(row.session_id));
        if let Some(attachments) = request
            .get("attachments")
            .and_then(Value::as_array)
            .filter(|items| !items.is_empty())
        {
            let mut refs = Vec::new();
            for raw in attachments {
                let item = decode_inline_attachment(raw)?;
                let digest = fingerprint(&json!([
                    row.id,
                    item.file_id,
                    crate::files::sha256_hex(&item.data),
                    item.name,
                    item.media_type,
                ]));
                let file_id = format!("file_{}", &digest[..40]);
                let saved = save_uploaded_file(
                    state,
                    row.session_id.as_deref().unwrap_or_default(),
                    &item.name,
                    &item.media_type,
                    &item.data,
                    &file_id,
                )
                .await?;
                refs.push(json!({
                    "fileId": saved["fileId"],
                    "name": saved["name"],
                    "mediaType": saved["mediaType"],
                    "size": saved["size"],
                    "sha256": saved["sha256"],
                }));
            }
            params.insert("attachments".into(), json!(refs));
            params.insert("timelineAttachments".into(), json!(refs));
        }
    } else {
        method = "session.creation.get";
        params.insert("createOperationId".into(), json!(row.id));
    }
    let result = call_workflow(state, &row, method, params).await?;
    set_result(&state.pool, &row.id, user_id, &row.kind, &result).await?;
    Ok(view(&row, &result))
}

/// `POST /api/v2/runtime-workflows/preparations`
pub async fn prepare(state: &AppState, user_id: &str, payload: &Value) -> Result<Value, ApiError> {
    let connector_id = payload["connectorId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let runtime_id = payload["runtimeId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let project_id = payload["projectId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let client_preparation_id = payload["clientPreparationId"]
        .as_str()
        .unwrap_or_default()
        .to_string();

    let runtime = runtime_instance(state, user_id, &connector_id, &runtime_id).await?;
    if runtime.get("status").and_then(Value::as_str) != Some("running") {
        return Err(workflow_error(
            StatusCode::CONFLICT,
            "runtime_not_running",
            "请先启动 Runtime。",
        ));
    }
    let runtime_type = runtime
        .get("runtimeType")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let capabilities = rpc_call(
        state,
        &connector_id,
        &runtime_type,
        &runtime_id,
        "runtime.capabilities",
        Map::new(),
    )
    .await?;
    if !capability_ok(&capabilities, "runtime.workspace.prepare", false) {
        return Err(workflow_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "workflow_unsupported",
            "该 Runtime 不支持工作区准备。",
        ));
    }
    let project = crate::repo::projects::get_project(&state.pool, user_id, &project_id)
        .await
        .map_err(|error| {
            if error.status == StatusCode::NOT_FOUND {
                operation_not_found()
            } else {
                error
            }
        })?;
    if project.connector_id != connector_id {
        return Err(workflow_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "project_workspace_mismatch",
            "项目不属于所选设备。",
        ));
    }
    let identifier = format!(
        "prep_{}",
        &fingerprint(&json!([user_id, client_preparation_id]))[..40]
    );
    let request = json!({
        "preparationId": identifier,
        "clientPreparationId": client_preparation_id,
        "cwd": project.workspace_path,
        "projectId": project.id,
    });
    let input_digest = fingerprint(&json!([payload, request]));
    let row = put_row(
        &state.pool,
        &NewWorkflow {
            id: &identifier,
            kind: "preparation",
            user_id,
            connector_id: &connector_id,
            runtime_id: &runtime_id,
            runtime_type: &runtime_type,
            project_id: &project.id,
            session_id: None,
            request: &request,
            input_digest: &input_digest,
        },
    )
    .await?;
    refresh(state, row, user_id, true).await
}

/// `POST /api/v2/runtime-workflows/creations`
pub async fn begin(state: &AppState, user_id: &str, payload: &Value) -> Result<Value, ApiError> {
    let attachments = payload
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut total = 0usize;
    for raw in &attachments {
        let item = decode_inline_attachment(raw)?;
        total += item.data.len();
    }
    if total > MAX_ATTACHMENT_TOTAL_BYTES {
        return Err(workflow_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "attachments_too_large",
            "附件总大小不能超过 32 MiB。",
        ));
    }
    let preparation_id = payload["preparationId"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let preparation = load_row(&state.pool, &preparation_id, user_id, "preparation").await?;
    let session_id = format!("sess_{}", crate::fs_transfers::random_token(16));
    let input_digest = fingerprint(payload);
    let row = put_row(
        &state.pool,
        &NewWorkflow {
            id: payload["createOperationId"].as_str().unwrap_or_default(),
            kind: "creation",
            user_id,
            connector_id: &preparation.connector_id,
            runtime_id: &preparation.runtime_id,
            runtime_type: &preparation.runtime_type,
            project_id: &preparation.project_id,
            session_id: Some(&session_id),
            request: payload,
            input_digest: &input_digest,
        },
    )
    .await?;
    refresh(state, row, user_id, true).await
}

/// `GET /api/v2/runtime-workflows/{kind}/{identifier}`
pub async fn get(
    state: &AppState,
    user_id: &str,
    kind: &str,
    identifier: &str,
) -> Result<Value, ApiError> {
    let row = load_row(&state.pool, identifier, user_id, kind).await?;
    let begin = !value_truthy(&row.result);
    refresh(state, row, user_id, begin).await
}

/// `POST /api/v2/runtime-workflows/{kind}/{identifier}/responses`
pub async fn respond(
    state: &AppState,
    user_id: &str,
    kind: &str,
    identifier: &str,
    payload: &Value,
) -> Result<Value, ApiError> {
    let row = load_row(&state.pool, identifier, user_id, kind).await?;
    if is_reservation_rejection(&row.result) {
        return Err(workflow_error(
            StatusCode::CONFLICT,
            "not_pending",
            "该创建已明确拒绝，没有待回答请求。",
        ));
    }
    let mut params = Map::new();
    if kind == "preparation" {
        params.insert("preparationId".into(), json!(identifier));
    } else {
        params.insert("createOperationId".into(), json!(identifier));
    }
    if let Some(object) = payload.as_object() {
        for (key, value) in object {
            if !value.is_null() {
                params.insert(key.clone(), value.clone());
            }
        }
    }
    let method = if kind == "preparation" {
        "workspace.preparation.respond"
    } else {
        "session.creation.respond"
    };
    call_workflow(state, &row, method, params).await
}

/// `POST /api/v2/runtime-workflows/{kind}/{identifier}/cancel`
pub async fn cancel(
    state: &AppState,
    user_id: &str,
    kind: &str,
    identifier: &str,
    operation_id: &str,
) -> Result<Value, ApiError> {
    let row = load_row(&state.pool, identifier, user_id, kind).await?;
    if is_reservation_rejection(&row.result) {
        return Ok(view(&row, &row.result));
    }
    let mut params = Map::new();
    if kind == "preparation" {
        params.insert("preparationId".into(), json!(identifier));
    } else {
        params.insert("createOperationId".into(), json!(identifier));
        params.insert("cancelOperationId".into(), json!(operation_id));
    }
    let method = if kind == "preparation" {
        "workspace.preparation.cancel"
    } else {
        "session.creation.cancel"
    };
    let result = call_workflow(state, &row, method, params).await?;
    set_result(&state.pool, &row.id, user_id, kind, &result).await?;
    Ok(view(&row, &result))
}
