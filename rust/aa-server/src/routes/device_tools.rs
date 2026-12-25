//! Device health / power / apps routes.
//!
//! The Server authenticates, checks ownership and the Connector's online state,
//! then forwards `system.metrics`, `system.power.*` and `apps.*` to the
//! Connector; sampling and side effects stay on the work device.

use crate::error::ApiError;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::time::Duration;

async fn owned_online_connector(
    state: &AppState,
    user_id: &str,
    connector_id: &str,
) -> Result<(), ApiError> {
    crate::repo::connectors::get_connector(&state.pool, user_id, connector_id)
        .await
        .map_err(|_| ApiError::not_found("connector not found"))?;
    if !state.connectors.is_online(connector_id).await {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "connector_offline",
            "connector is offline",
        ));
    }
    Ok(())
}

fn connector_error(error: crate::repo::connector_rpc::ConnectorRpcError) -> ApiError {
    use crate::repo::connector_rpc::ConnectorRpcError;
    match &error {
        ConnectorRpcError::Offline => ApiError::coded(
            StatusCode::CONFLICT,
            "connector_offline",
            "connector is offline",
        ),
        ConnectorRpcError::Timeout => ApiError::coded(
            StatusCode::GATEWAY_TIMEOUT,
            "connector_timeout",
            "connector RPC timed out",
        ),
        ConnectorRpcError::Remote { message, .. } => {
            ApiError::coded(StatusCode::BAD_GATEWAY, "connector_error", message)
        }
        other => ApiError::coded(
            StatusCode::BAD_GATEWAY,
            "connector_error",
            &other.to_string(),
        ),
    }
}

/// Error handling shared by the device tools: unsupported → 501/409/422, rest 502.
fn device_rpc_error(
    error: crate::repo::connector_rpc::ConnectorRpcError,
    unsupported_status: StatusCode,
    unsupported_message: &str,
    conflict_codes: &[&str],
) -> ApiError {
    use crate::repo::connector_rpc::ConnectorRpcError;
    match error {
        ConnectorRpcError::Offline => ApiError::coded(
            StatusCode::CONFLICT,
            "connector_offline",
            "connector is offline",
        ),
        ConnectorRpcError::Timeout => ApiError::coded(
            StatusCode::GATEWAY_TIMEOUT,
            "connector_timeout",
            "connector RPC timed out",
        ),
        ConnectorRpcError::Remote { code, message } => {
            if code == "unsupported_method" {
                return ApiError::coded(unsupported_status, &code, unsupported_message);
            }
            if conflict_codes.contains(&code.as_str()) {
                return ApiError::coded(StatusCode::CONFLICT, &code, &message);
            }
            if code == "invalid_argument" {
                return ApiError::coded(StatusCode::UNPROCESSABLE_ENTITY, &code, &message);
            }
            ApiError::coded(StatusCode::BAD_GATEWAY, &code, &message)
        }
        other => connector_error(other),
    }
}

fn insert_connector(result: &Value, connector_id: &str) -> Option<Map<String, Value>> {
    let object = result.as_object()?;
    let mut merged = object.clone();
    merged.insert("connectorId".into(), json!(connector_id));
    Some(merged)
}

// ---------------------------------------------------------------------------
// Metrics
// ---------------------------------------------------------------------------

pub async fn metrics(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    owned_online_connector(&state, &user_id, &connector_id).await?;
    let result = state
        .connectors
        .send_request(
            &connector_id,
            "system.metrics",
            json!({}),
            Duration::from_secs(15),
        )
        .await
        .map_err(|error| {
            device_rpc_error(
                error,
                StatusCode::NOT_IMPLEMENTED,
                "connector does not report metrics",
                &[],
            )
        })?;
    let mut merged = insert_connector(&result, &connector_id).ok_or_else(|| {
        ApiError::coded(
            StatusCode::BAD_GATEWAY,
            "invalid_metrics_response",
            "metrics must be an object",
        )
    })?;
    merged.insert("serverTime".into(), json!(crate::time::utc_now()));
    Ok(Json(Value::Object(merged)))
}

// ---------------------------------------------------------------------------
// Power
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct PowerInhibitRequest {
    pub active: bool,
}

#[derive(Debug, Deserialize)]
pub struct PowerProfileRequest {
    pub profile: String,
}

async fn power_rpc(
    state: &AppState,
    connector_id: &str,
    method: &str,
    params: Value,
) -> Result<Value, ApiError> {
    state
        .connectors
        .send_request(connector_id, method, params, Duration::from_secs(15))
        .await
        .map_err(|error| {
            device_rpc_error(
                error,
                StatusCode::NOT_IMPLEMENTED,
                "connector does not support power control",
                &["unsupported_platform", "no_graphical_session"],
            )
        })
}

fn power_state(connector_id: &str, result: &Value) -> Result<Json<Value>, ApiError> {
    insert_connector(result, connector_id)
        .map(|merged| Json(Value::Object(merged)))
        .ok_or_else(|| {
            ApiError::coded(
                StatusCode::BAD_GATEWAY,
                "invalid_power_response",
                "power state must be an object",
            )
        })
}

pub async fn power_state_get(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    owned_online_connector(&state, &user_id, &connector_id).await?;
    let result = power_rpc(&state, &connector_id, "system.power.state", json!({})).await?;
    power_state(&connector_id, &result)
}

pub async fn power_inhibit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
    Json(payload): Json<PowerInhibitRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    owned_online_connector(&state, &user_id, &connector_id).await?;
    let result = power_rpc(
        &state,
        &connector_id,
        "system.power.inhibit",
        json!({"active": payload.active}),
    )
    .await?;
    power_state(&connector_id, &result)
}

pub async fn power_display_off(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    owned_online_connector(&state, &user_id, &connector_id).await?;
    power_rpc(&state, &connector_id, "system.power.displayOff", json!({})).await?;
    let result = power_rpc(&state, &connector_id, "system.power.state", json!({})).await?;
    power_state(&connector_id, &result)
}

pub async fn power_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
    Json(payload): Json<PowerProfileRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if !matches!(
        payload.profile.as_str(),
        "performance" | "balanced" | "power-saver"
    ) {
        return Err(ApiError::unprocessable(
            "profile must be performance, balanced or power-saver",
        ));
    }
    owned_online_connector(&state, &user_id, &connector_id).await?;
    let result = power_rpc(
        &state,
        &connector_id,
        "system.power.profile",
        json!({"profile": payload.profile}),
    )
    .await?;
    power_state(&connector_id, &result)
}

// ---------------------------------------------------------------------------
// Apps
// ---------------------------------------------------------------------------

async fn apps_rpc(
    state: &AppState,
    connector_id: &str,
    method: &str,
    params: Value,
) -> Result<Value, ApiError> {
    state
        .connectors
        .send_request(connector_id, method, params, Duration::from_secs(30))
        .await
        .map_err(|error| device_rpc_error(error, StatusCode::BAD_GATEWAY, "apps unsupported", &[]))
}

pub async fn apps_list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    owned_online_connector(&state, &user_id, &connector_id).await?;
    let result = apps_rpc(&state, &connector_id, "apps.list", json!({})).await?;
    let raw_apps = result
        .get("apps")
        .filter(|value| value.is_array())
        .cloned()
        .ok_or_else(|| {
            ApiError::coded(
                StatusCode::BAD_GATEWAY,
                "invalid_apps_response",
                "apps must be a list",
            )
        })?;
    Ok(Json(json!({
        "connectorId": connector_id,
        "apps": raw_apps,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn apps_launch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, app_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    owned_online_connector(&state, &user_id, &connector_id).await?;
    let result = apps_rpc(
        &state,
        &connector_id,
        "apps.launch",
        json!({"appId": app_id}),
    )
    .await
    .map_err(|error| {
        if error.detail.get("code").and_then(Value::as_str) == Some("app_not_found") {
            ApiError::not_found("app not found")
        } else {
            error
        }
    })?;
    if result.get("launched").and_then(Value::as_bool) != Some(true) {
        return Err(ApiError::coded(
            StatusCode::BAD_GATEWAY,
            "invalid_launch_response",
            "launched must be true",
        ));
    }
    Ok(Json(json!({
        "connectorId": connector_id,
        "appId": app_id,
        "launched": true,
        "alreadyRunning": result.get("alreadyRunning").and_then(Value::as_bool) == Some(true),
        "proxy": result.get("proxy").cloned().unwrap_or(Value::Null),
        "serverTime": crate::time::utc_now(),
    })))
}

/// Stop a whitelisted desktop app on the work device (POST, empty body).
/// `stopped` is true when the app's processes are gone after the call;
/// `wasRunning` is false when nothing needed stopping.
pub async fn apps_stop(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, app_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    owned_online_connector(&state, &user_id, &connector_id).await?;
    let result = apps_rpc(&state, &connector_id, "apps.stop", json!({"appId": app_id}))
        .await
        .map_err(|error| {
            let message = error
                .detail
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("");
            if message.starts_with("invalid input: app not managed") {
                ApiError::coded(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "app_not_managed",
                    "app is not managed by the device",
                )
            } else {
                error
            }
        })?;
    Ok(Json(json!({
        "connectorId": connector_id,
        "appId": app_id,
        "wasRunning": result.get("wasRunning").and_then(Value::as_bool) == Some(true),
        "stopped": result.get("stopped").and_then(Value::as_bool) == Some(true),
        "serverTime": crate::time::utc_now(),
    })))
}
