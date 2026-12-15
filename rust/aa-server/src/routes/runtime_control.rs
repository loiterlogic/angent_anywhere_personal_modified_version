//! Runtime Control sub-routes: capability/catalog/command reads plus the
//! "ensure running" admission shared with runtime activation.
//!
//! Mirrors Python `DeviceRuntimeService.ensure_active_running` and
//! `request_runtime_rpc`: the instance must be active, configured and on an
//! online Connector; a stopped instance is started through `runtime.start`
//! before the read is forwarded.

use crate::error::ApiError;
use crate::repo::runtime_types;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use sqlx::Row;
use std::time::Duration;

const RUNTIME_RPC_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_JAVASCRIPT_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

pub(crate) fn coded(status: StatusCode, code: &str, message: &str) -> ApiError {
    ApiError::coded(status, code, message)
}

fn offline() -> ApiError {
    coded(
        StatusCode::SERVICE_UNAVAILABLE,
        "connector_offline",
        "connector is offline",
    )
}

fn runtime_offline() -> ApiError {
    coded(
        StatusCode::CONFLICT,
        "connector_offline",
        "connector is offline",
    )
}

/// `int(updatedAt.timestamp() * 1000)` clamped to the JS-safe range.
pub fn config_revision(updated_at: &str) -> i64 {
    let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(updated_at) else {
        return 1;
    };
    let millis = parsed.timestamp_millis();
    millis.clamp(1, MAX_JAVASCRIPT_SAFE_INTEGER)
}

fn phase_payload(phase: &Value) -> Option<Value> {
    let object = phase.as_object()?;
    let code = object.get("code").and_then(Value::as_str)?;
    let message = object.get("message").and_then(Value::as_str)?;
    if code.is_empty() || message.is_empty() {
        return None;
    }
    Some(phase.clone())
}

pub(crate) async fn update_status(
    state: &AppState,
    connector_id: &str,
    runtime_id: &str,
    status: &str,
    error: Option<&Value>,
    phase: Option<&Value>,
) -> Result<(), ApiError> {
    let now = crate::time::utc_now();
    sqlx::query(
        "UPDATE device_runtimes SET status = $3, error_json = $4, phase_json = $5, \
         updated_at = $6 WHERE connector_id = $1 AND runtime_id = $2",
    )
    .bind(connector_id)
    .bind(runtime_id)
    .bind(status)
    .bind(error.map(|value| value.to_string()))
    .bind(phase.map(|value| value.to_string()))
    .bind(&now)
    .execute(&state.pool)
    .await?;
    Ok(())
}

/// Mark a stopped/errored instance running via `runtime.start`.
pub(crate) async fn start_runtime(
    state: &AppState,
    user_id: &str,
    connector_id: &str,
    runtime_id: &str,
    runtime: &Value,
) -> Result<Value, ApiError> {
    let runtime_type = runtime
        .get("runtimeType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let name = runtime
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let config = runtime.get("config").cloned().unwrap_or(Value::Null);
    let updated_at = runtime
        .get("updatedAt")
        .and_then(Value::as_str)
        .unwrap_or_default();
    update_status(state, connector_id, runtime_id, "starting", None, None).await?;
    let params = json!({
        "runtime": runtime_type,
        "runtimeId": runtime_id,
        "name": name,
        "config": config,
        "configRevision": config_revision(updated_at),
    });
    match state
        .connectors
        .send_request(connector_id, "runtime.start", params, RUNTIME_RPC_TIMEOUT)
        .await
    {
        Ok(result) => {
            // Older connectors omit status on successful starts.
            let status = result
                .get("status")
                .and_then(Value::as_str)
                .filter(|value| ["starting", "running", "error"].contains(value))
                .unwrap_or("running");
            let error = result.get("error").filter(|value| value.is_object());
            let phase = result.get("phase").and_then(phase_payload);
            update_status(
                state,
                connector_id,
                runtime_id,
                status,
                error,
                phase.as_ref(),
            )
            .await?;
            runtime_types::get_runtime(&state.pool, user_id, connector_id, runtime_id).await
        }
        Err(crate::repo::connector_rpc::ConnectorRpcError::Remote { code, message }) => {
            let error = json!({"code": code, "message": message});
            update_status(state, connector_id, runtime_id, "error", Some(&error), None).await?;
            if code == "runtime_conflict" {
                Err(coded(StatusCode::CONFLICT, &code, &message))
            } else {
                Err(coded(
                    StatusCode::BAD_GATEWAY,
                    "runtime_upstream_error",
                    &message,
                ))
            }
        }
        Err(_) => {
            let error = json!({"code": "connector_offline", "message": "connector is offline"});
            update_status(
                state,
                connector_id,
                runtime_id,
                "unknown",
                Some(&error),
                None,
            )
            .await?;
            Err(offline())
        }
    }
}

/// Mark running sessions of one runtime idle and drop their active runs,
/// mirroring `_settle_runtime_sessions`.
pub(crate) async fn settle_runtime_sessions(
    state: &AppState,
    connector_id: &str,
    runtime_id: &str,
) -> Result<Vec<String>, ApiError> {
    let rows = sqlx::query(
        "SELECT s.id, s.updated_seq, c.user_id FROM sessions s \
         JOIN connectors c ON c.id = s.connector_id \
         WHERE s.connector_id = $1 AND s.runtime_id = $2 AND s.status IN \
         ('waiting','pending','running','stopping','waiting_approval','error','blocked') \
         ORDER BY s.id",
    )
    .bind(connector_id)
    .bind(runtime_id)
    .fetch_all(&state.pool)
    .await?;
    let session_ids: Vec<String> = rows.iter().map(|row| row.get::<String, _>("id")).collect();
    if session_ids.is_empty() {
        return Ok(session_ids);
    }
    let now = crate::time::utc_now();
    let mut tx = state.pool.begin().await?;
    for session_id in &session_ids {
        sqlx::query("DELETE FROM session_active_runs WHERE session_id = $1")
            .bind(session_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE sessions SET status = 'idle', updated_at = $2 WHERE id = $1")
            .bind(session_id)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    for row in &rows {
        state.publish(crate::hub::HubEvent::SessionCommitted {
            user_id: row.get::<String, _>("user_id"),
            session_id: row.get::<String, _>("id"),
            seq: row.get::<i64, _>("updated_seq"),
            item_ids: Vec::new(),
        });
    }
    Ok(session_ids)
}

/// Stop one runtime through `runtime.stop`; `allow_offline` mirrors Python's
/// "a disconnected connector cannot confirm the stop" branch.
pub(crate) async fn stop_runtime(
    state: &AppState,
    connector_id: &str,
    runtime_id: &str,
    runtime: &Value,
    allow_offline: bool,
) -> Result<(), ApiError> {
    let status = runtime
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if status == "stopped" {
        settle_runtime_sessions(state, connector_id, runtime_id).await?;
        return Ok(());
    }
    if status == "stopping" {
        update_status(state, connector_id, runtime_id, "stopping", None, None).await?;
    }
    if !state.connectors.is_online(connector_id).await {
        if allow_offline {
            update_status(state, connector_id, runtime_id, "unknown", None, None).await?;
            return Ok(());
        }
        return Err(offline());
    }
    update_status(state, connector_id, runtime_id, "stopping", None, None).await?;
    let params = json!({
        "runtime": runtime.get("runtimeType").cloned().unwrap_or(Value::Null),
        "runtimeId": runtime_id,
    });
    match state
        .connectors
        .send_request(connector_id, "runtime.stop", params, RUNTIME_RPC_TIMEOUT)
        .await
    {
        Ok(_) => {
            settle_runtime_sessions(state, connector_id, runtime_id).await?;
            update_status(state, connector_id, runtime_id, "stopped", None, None).await?;
            Ok(())
        }
        Err(crate::repo::connector_rpc::ConnectorRpcError::Remote { code, message }) => {
            let error = json!({"code": code, "message": message});
            update_status(state, connector_id, runtime_id, "error", Some(&error), None).await?;
            Err(coded(
                StatusCode::BAD_GATEWAY,
                "runtime_upstream_error",
                &message,
            ))
        }
        Err(_) => {
            update_status(state, connector_id, runtime_id, "unknown", None, None).await?;
            Err(offline())
        }
    }
}

/// Load the instance and make sure it is active, configured, online and
/// running; starts it when necessary.
pub async fn ensure_active_running(
    state: &AppState,
    user_id: &str,
    connector_id: &str,
    runtime_id: &str,
) -> Result<Value, ApiError> {
    let runtime = runtime_types::get_runtime(&state.pool, user_id, connector_id, runtime_id)
        .await
        .map_err(|error| {
            if error.status == StatusCode::NOT_FOUND {
                coded(
                    StatusCode::NOT_FOUND,
                    "runtime_not_found",
                    "runtime not found",
                )
            } else {
                error
            }
        })?;
    if runtime.get("active").and_then(Value::as_bool) != Some(true) {
        return Err(coded(
            StatusCode::CONFLICT,
            "runtime_not_started",
            "runtime is not started",
        ));
    }
    if runtime.get("configured").and_then(Value::as_bool) != Some(true)
        || runtime.get("config").is_none_or(Value::is_null)
    {
        return Err(coded(
            StatusCode::CONFLICT,
            "runtime_not_configured",
            "runtime must be configured before use",
        ));
    }
    if !state.connectors.is_online(connector_id).await {
        return Err(offline());
    }
    let status = runtime
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if status == "running" {
        return Ok(runtime);
    }
    if status == "starting" {
        if let Some(phase) = runtime.get("phase").filter(|value| value.is_object()) {
            let message = phase
                .get("message")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .unwrap_or("runtime is starting");
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                json!({
                    "code": "runtime_starting",
                    "message": message,
                    "retryable": true,
                    "phase": phase,
                }),
            ));
        }
    }
    start_runtime(state, user_id, connector_id, runtime_id, &runtime).await
}

/// Forward one runtime-scoped RPC (`runtime.capabilities`, `runtime.modelCatalog`,
/// `runtime.permissionCatalog`, `runtime.commands`).
async fn request_runtime_rpc(
    state: &AppState,
    connector_id: &str,
    method: &str,
    runtime: &Value,
    limit: Option<i64>,
) -> Result<Value, ApiError> {
    let mut params = json!({
        "runtime": runtime.get("runtimeType").cloned().unwrap_or(Value::Null),
        "runtimeId": runtime.get("runtimeId").cloned().unwrap_or(Value::Null),
    });
    if let Some(limit) = limit {
        if let Some(map) = params.as_object_mut() {
            map.insert("limit".into(), json!(limit));
        }
    }
    state
        .connectors
        .send_request(connector_id, method, params, Duration::from_secs(30))
        .await
        .map_err(|error| match error {
            crate::repo::connector_rpc::ConnectorRpcError::Offline => runtime_offline(),
            crate::repo::connector_rpc::ConnectorRpcError::Remote { code, message } => {
                coded(StatusCode::BAD_GATEWAY, &code, &message)
            }
            other => coded(
                StatusCode::BAD_GATEWAY,
                "connector_error",
                &other.to_string(),
            ),
        })
}

fn invalid_response(code: &str) -> ApiError {
    ApiError::coded(
        StatusCode::BAD_GATEWAY,
        code,
        "connector returned an invalid runtime response",
    )
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// GET /connectors/{connector_id}/runtimes/{runtime_id}/capabilities
pub async fn capabilities(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let runtime = ensure_active_running(&state, &user_id, &connector_id, &runtime_id).await?;
    let result = request_runtime_rpc(
        &state,
        &connector_id,
        "runtime.capabilities",
        &runtime,
        None,
    )
    .await?;
    let capability_set = result
        .get("capabilitySet")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(|| invalid_response("invalid_runtime_capabilities"))?;
    Ok(Json(json!({
        "connectorId": connector_id,
        "capabilitySet": capability_set,
        "serverTime": crate::time::utc_now(),
    })))
}

async fn catalog(
    state: &AppState,
    headers: &HeaderMap,
    connector_id: &str,
    runtime_id: &str,
    method: &str,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(state, headers).await?;
    let runtime = ensure_active_running(state, &user_id, connector_id, runtime_id).await?;
    let result = request_runtime_rpc(state, connector_id, method, &runtime, Some(200)).await?;
    let catalog = result
        .get("catalog")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(|| invalid_response("invalid_runtime_catalog"))?;
    Ok(Json(json!({
        "catalog": catalog,
        "serverTime": crate::time::utc_now(),
    })))
}

/// GET /connectors/{connector_id}/runtimes/{runtime_id}/catalogs/model
pub async fn model_catalog(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    catalog(
        &state,
        &headers,
        &connector_id,
        &runtime_id,
        "runtime.modelCatalog",
    )
    .await
}

/// GET /connectors/{connector_id}/runtimes/{runtime_id}/catalogs/permission
pub async fn permission_catalog(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    catalog(
        &state,
        &headers,
        &connector_id,
        &runtime_id,
        "runtime.permissionCatalog",
    )
    .await
}

/// GET /connectors/{connector_id}/runtimes/{runtime_id}/commands
pub async fn commands(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let runtime = ensure_active_running(&state, &user_id, &connector_id, &runtime_id).await?;
    let result = request_runtime_rpc(
        &state,
        &connector_id,
        "runtime.commands",
        &runtime,
        Some(100),
    )
    .await?;
    let commands = result
        .get("commands")
        .filter(|value| value.is_array())
        .cloned()
        .ok_or_else(|| invalid_response("invalid_runtime_commands"))?;
    Ok(Json(json!({
        "commands": commands,
        "serverTime": crate::time::utc_now(),
    })))
}
