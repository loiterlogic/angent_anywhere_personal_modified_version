//! Session-scoped `/api/v2/runtime-workflows/sessions/{id}/*` routes.
//!
//! Mirrors Python `RuntimeWorkflowService.session_action`: read the session's
//! live `session.capabilities`, require the mapped capability, then forward the
//! session RPC (`session.configuration.get/update`, `session.tree`,
//! `session.position.select`, `session.close`, `session.agent.operate`,
//! `session.recover`) with the runtime instance identity. Workspace
//! preparation/creation workflows are not migrated yet.

use crate::error::ApiError;
use crate::models::SessionView;
use crate::state::AppState;
use axum::http::StatusCode;
use serde_json::{json, Map, Value};
use std::time::Duration;

const CALL_TIMEOUT: Duration = Duration::from_secs(20);

fn workflow_error(status: StatusCode, code: &str, message: &str) -> ApiError {
    ApiError::coded(status, code, message)
}

fn unknown_outcome(message: &str) -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        json!({"code": "outcome_unknown", "message": message, "queryBeforeRetry": true}),
    )
}

/// The Connector must have an instance row for the session's runtime.
async fn ensure_runtime_exists(
    state: &AppState,
    user_id: &str,
    session: &SessionView,
) -> Result<(), ApiError> {
    crate::repo::runtime_types::get_runtime(
        &state.pool,
        user_id,
        &session.connector_id,
        &session.runtime_id,
    )
    .await
    .map(|_| ())
    .map_err(|error| {
        if error.status == StatusCode::NOT_FOUND {
            workflow_error(
                StatusCode::NOT_FOUND,
                "runtime_not_found",
                "runtime not found",
            )
        } else {
            error
        }
    })
}

fn rpc_params(session: &SessionView, extra: Map<String, Value>) -> Value {
    let mut params = Map::new();
    params.insert("runtime".into(), json!(session.runtime));
    params.insert("runtimeId".into(), json!(session.runtime_id));
    for (key, value) in extra {
        params.insert(key, value);
    }
    Value::Object(params)
}

async fn call(
    state: &AppState,
    session: &SessionView,
    method: &str,
    values: Map<String, Value>,
) -> Result<Value, ApiError> {
    let mut extra = Map::new();
    extra.insert("sessionId".into(), json!(session.id));
    for (key, value) in values {
        extra.insert(key, value);
    }
    let result = state
        .connectors
        .send_request(
            &session.connector_id,
            method,
            rpc_params(session, extra),
            CALL_TIMEOUT,
        )
        .await
        .map_err(|error| match error {
            crate::repo::connector_rpc::ConnectorRpcError::Offline => {
                let api = crate::repo::connector_rpc::connection_refusal(&error);
                unknown_outcome(unwrap_message(&api))
            }
            crate::repo::connector_rpc::ConnectorRpcError::Timeout => {
                unknown_outcome("connector RPC timed out")
            }
            crate::repo::connector_rpc::ConnectorRpcError::Remote { code, message } => {
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    json!({"code": code, "message": message, "queryBeforeRetry": true}),
                )
            }
            other => unknown_outcome(&other.to_string()),
        })?;
    if !result.is_object() {
        return Err(workflow_error(
            StatusCode::BAD_GATEWAY,
            "invalid_runtime_response",
            "Runtime 返回的操作结果无效。",
        ));
    }
    Ok(result)
}

fn unwrap_message(error: &ApiError) -> &str {
    error.detail.as_str().unwrap_or("connector is offline")
}

async fn live_capabilities(
    state: &AppState,
    session: &SessionView,
) -> Result<Vec<Value>, ApiError> {
    let mut extra = Map::new();
    extra.insert("sessionId".into(), json!(session.id));
    let result = call(state, session, "session.capabilities", extra).await?;
    Ok(result
        .get("capabilitySet")
        .and_then(|set| set.get("capabilities"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

/// Check the required capability; `available` may be false only for
/// `session.close` and `session.recover` (mirrors Python).
fn capability_ok(capabilities: &[Value], required: &str, method: &str) -> bool {
    let relax_available = matches!(method, "session.close" | "session.recover");
    capabilities.iter().any(|capability| {
        capability.get("capabilityId").and_then(Value::as_str) == Some(required)
            && capability.get("supported").and_then(Value::as_bool) == Some(true)
            && capability.get("allowed").and_then(Value::as_bool) == Some(true)
            && (relax_available
                || capability.get("available").and_then(Value::as_bool) == Some(true))
    })
}

/// Forward one session workflow action.
pub async fn session_action(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    method: &str,
    required: Option<&str>,
    values: Map<String, Value>,
) -> Result<Value, ApiError> {
    let session = crate::repo::sessions::get_session(&state.pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "操作不存在。"))?;
    ensure_runtime_exists(state, user_id, &session).await?;
    let capabilities = live_capabilities(state, &session).await?;
    let fallback_required = match method {
        "session.tree" => Some("session.execution_position.read"),
        "session.position.select" => Some("session.execution_position.select"),
        "session.close" => Some("session.close"),
        "session.configuration.get" => Some("session.configuration.read"),
        "session.configuration.update" => Some("session.configuration.update"),
        "session.recover" => Some("session.recover"),
        "session.agent.operate" => None,
        _ => None,
    };
    let required = required.or(fallback_required).unwrap_or("unsupported");
    if !capability_ok(&capabilities, required, method) {
        return Err(workflow_error(
            StatusCode::CONFLICT,
            "capability_unavailable",
            "该会话当前不能执行此操作。",
        ));
    }
    call(state, &session, method, values).await
}

/// Map an `agent.operate` operation name to its required capability.
fn operation_capability(operation: &str) -> &'static str {
    match operation {
        "authentication.status" => "session.authentication.read",
        "resources.get" => "session.resources.read",
        "resources.reload" => "session.resources.update",
        "queue.get" => "session.queue.read",
        "queue.clear" => "session.queue.update",
        "message.follow_up" => "session.follow_up",
        "session.rename" => "session.rename",
        "session.fork" => "session.fork",
        "directories.add" => "session.directories.update",
        "tools.set" => "session.tools.update",
        _ => "unsupported",
    }
}

// ---------------------------------------------------------------------------
// Request validation
// ---------------------------------------------------------------------------

fn operation_id(value: Option<&Value>) -> Result<(), ApiError> {
    let id = value.and_then(Value::as_str);
    if id.is_none_or(|id| id.is_empty() || id.chars().count() > 160) {
        return Err(ApiError::unprocessable(
            "operationId must be 1-160 characters",
        ));
    }
    Ok(())
}

fn generation(value: Option<&Value>, field: &str) -> Result<(), ApiError> {
    let text = value.and_then(Value::as_str);
    if text.is_none_or(|text| text.is_empty() || text.chars().count() > 160) {
        return Err(ApiError::unprocessable(format!(
            "{field} must be 1-160 characters"
        )));
    }
    Ok(())
}

fn unknown_fields(map: &Map<String, Value>, allowed: &[&str]) -> Result<(), ApiError> {
    if map.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(ApiError::unprocessable("payload contains unknown fields"));
    }
    Ok(())
}

/// Validate the `session.agent.operate` payload.
pub fn validate_agent_operation(payload: &Value) -> Result<(Map<String, Value>, String), ApiError> {
    let map = payload
        .as_object()
        .ok_or_else(|| ApiError::unprocessable("payload must be an object"))?;
    unknown_fields(
        map,
        &["operation", "operationId", "expectedGeneration", "values"],
    )?;
    let operation = map
        .get("operation")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let capability = operation_capability(operation);
    if capability == "unsupported" {
        return Err(ApiError::unprocessable("unsupported operation"));
    }
    operation_id(map.get("operationId"))?;
    generation(map.get("expectedGeneration"), "expectedGeneration")?;
    let mut normalized = map.clone();
    if let Some(values) = map.get("values") {
        let values = values
            .as_object()
            .ok_or_else(|| ApiError::unprocessable("values must be an object"))?;
        if values.len() > 128 {
            return Err(ApiError::unprocessable(
                "values must contain at most 128 items",
            ));
        }
    } else {
        normalized.insert("values".into(), json!({}));
    }
    Ok((normalized, capability.to_string()))
}

/// Validate `session.configuration.update`.
pub fn validate_configuration_update(payload: &Value) -> Result<Map<String, Value>, ApiError> {
    let map = payload
        .as_object()
        .ok_or_else(|| ApiError::unprocessable("payload must be an object"))?;
    unknown_fields(map, &["expectedRevision", "operationId", "values"])?;
    if map
        .get("expectedRevision")
        .and_then(Value::as_i64)
        .is_none_or(|value| !(0..=9_007_199_254_740_991).contains(&value))
    {
        return Err(ApiError::unprocessable(
            "expectedRevision must be a non-negative integer",
        ));
    }
    operation_id(map.get("operationId"))?;
    let values = map
        .get("values")
        .and_then(Value::as_object)
        .ok_or_else(|| ApiError::unprocessable("values must be an object"))?;
    if values.len() > 128 {
        return Err(ApiError::unprocessable(
            "values must contain at most 128 items",
        ));
    }
    for value in values.values() {
        if !(value.is_string() || value.is_boolean()) {
            return Err(ApiError::unprocessable(
                "configuration values must be strings or booleans",
            ));
        }
    }
    Ok(map.clone())
}

/// Validate `session.position.select`.
pub fn validate_position(payload: &Value) -> Result<Map<String, Value>, ApiError> {
    let map = payload
        .as_object()
        .ok_or_else(|| ApiError::unprocessable("payload must be an object"))?;
    unknown_fields(
        map,
        &[
            "fileEntriesDigest",
            "sourceEpoch",
            "positionRevision",
            "leafId",
        ],
    )?;
    generation(map.get("fileEntriesDigest"), "fileEntriesDigest")?;
    generation(map.get("sourceEpoch"), "sourceEpoch")?;
    if map
        .get("positionRevision")
        .and_then(Value::as_i64)
        .is_none_or(|value| !(0..=9_007_199_254_740_991).contains(&value))
    {
        return Err(ApiError::unprocessable(
            "positionRevision must be a non-negative integer",
        ));
    }
    if let Some(leaf) = map.get("leafId") {
        if !leaf.is_null() && leaf.as_str().is_none() {
            return Err(ApiError::unprocessable("leafId must be a string"));
        }
    }
    Ok(map.clone())
}

/// Validate `session.close`.
pub fn validate_close(payload: &Value) -> Result<Map<String, Value>, ApiError> {
    let map = payload
        .as_object()
        .ok_or_else(|| ApiError::unprocessable("payload must be an object"))?;
    unknown_fields(map, &["ownerGeneration", "closeOperationId"])?;
    generation(map.get("ownerGeneration"), "ownerGeneration")?;
    operation_id(map.get("closeOperationId"))?;
    Ok(map.clone())
}

/// Validate `session.recover`.
pub fn validate_recover(payload: &Value) -> Result<Map<String, Value>, ApiError> {
    let map = payload
        .as_object()
        .ok_or_else(|| ApiError::unprocessable("payload must be an object"))?;
    unknown_fields(
        map,
        &[
            "operationId",
            "expectedGeneration",
            "cliExited",
            "sourceRevision",
        ],
    )?;
    operation_id(map.get("operationId"))?;
    generation(map.get("expectedGeneration"), "expectedGeneration")?;
    if let Some(flag) = map.get("cliExited") {
        if !flag.is_boolean() {
            return Err(ApiError::unprocessable("cliExited must be a boolean"));
        }
    }
    if let Some(source) = map.get("sourceRevision") {
        if !source.is_null() && source.as_str().is_none() {
            return Err(ApiError::unprocessable("sourceRevision must be a string"));
        }
    }
    Ok(map.clone())
}
