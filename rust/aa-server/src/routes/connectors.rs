//! `/api/v2/connectors` control-plane routes (Rust migration slice).

use crate::error::ApiError;
use crate::models::ConnectorView;
use crate::repo::connectors::{self, DeviceSettings};
use crate::routes::projects::ArchiveAllRequest;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const DEVICE_SETTINGS_APPLY_METHOD: &str = "connector.deviceSettings.apply";
const DEVICE_SETTINGS_TIMEOUT: Duration = Duration::from_secs(5);

fn with_effective_status(state: &AppState, connector: &ConnectorView, online: bool) -> Value {
    let mut value = serde_json::to_value(connector).unwrap_or_else(|_| json!({}));
    if let Value::Object(ref mut map) = value {
        map.insert(
            "status".to_string(),
            json!(if online { "online" } else { "offline" }),
        );
    }
    let _ = state;
    value
}

async fn effective(state: &AppState, connector: &ConnectorView) -> Value {
    let online = state.connectors.is_online(&connector.id).await;
    with_effective_status(state, connector, online)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorCreateRequest {
    #[serde(default = "default_connector_name")]
    pub name: String,
    #[serde(default = "default_connector_kind")]
    pub connector_kind: String,
    #[serde(default)]
    pub installation_id: Option<String>,
}

fn default_connector_name() -> String {
    "Codex Connector".to_string()
}

fn default_connector_kind() -> String {
    "cli".to_string()
}

#[derive(Debug, Deserialize)]
pub struct ConnectorUpdateRequest {
    pub name: Option<String>,
}

pub async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let connectors = connectors::list_connectors(&state.pool, &user_id).await?;
    let mut views = Vec::with_capacity(connectors.len());
    for connector in &connectors {
        views.push(effective(&state, connector).await);
    }
    Ok(Json(json!({
        "connectors": views,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ConnectorCreateRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if !matches!(payload.connector_kind.as_str(), "cli" | "desktop") {
        return Err(ApiError::unprocessable("invalid connectorKind"));
    }
    let installation = match payload.installation_id {
        Some(value) if uuid::Uuid::parse_str(&value).is_ok() => Some(value),
        Some(_) => return Err(ApiError::unprocessable("invalid installationId")),
        None => None,
    };
    let created = connectors::create_connector(
        &state.pool,
        &user_id,
        &payload.name,
        &payload.connector_kind,
        installation.as_deref(),
    )
    .await?;
    Ok(Json(json!({
        "connector": effective(&state, &created.connector).await,
        "connectorToken": created.token,
        "tokenPrefix": created.token_prefix,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let connector = connectors::get_connector(&state.pool, &user_id, &connector_id).await?;
    Ok(Json(json!({
        "connector": effective(&state, &connector).await,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn update(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
    Json(payload): Json<ConnectorUpdateRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let connector = connectors::update_connector_name(
        &state.pool,
        &user_id,
        &connector_id,
        payload.name.as_deref(),
    )
    .await?;
    Ok(Json(json!({
        "connector": effective(&state, &connector).await,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Response, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    connectors::delete_connector(&state.pool, &user_id, &connector_id).await?;
    if let Some(connection) = state.connectors.connection_for(&connector_id).await {
        state.connectors.unregister(&connection).await;
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub async fn revoke(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let rotated = connectors::rotate_connector_token(&state.pool, &user_id, &connector_id).await?;
    if let Some(connection) = state.connectors.connection_for(&connector_id).await {
        state.connectors.unregister(&connection).await;
    }
    Ok(Json(json!({
        "connector": effective(&state, &rotated.connector).await,
        "connectorToken": rotated.token,
        "tokenPrefix": rotated.token_prefix,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn preferences(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let preferences = connectors::get_preferences(&state.pool, &user_id, &connector_id).await?;
    Ok(Json(json!({
        "connectorId": connector_id,
        "preferences": preferences,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSettingsPatch {
    #[serde(default)]
    pub confirm_quit_on_shutdown: Option<bool>,
}

pub async fn get_device_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    connectors::get_connector(&state.pool, &user_id, &connector_id).await?;
    let settings = connectors::stored_device_settings(&state.pool, &connector_id).await?;
    Ok(Json(json!({
        "connectorId": connector_id,
        "settings": settings,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn patch_device_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
    Json(payload): Json<DeviceSettingsPatch>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    connectors::get_connector(&state.pool, &user_id, &connector_id).await?;
    let mut settings = connectors::stored_device_settings(&state.pool, &connector_id).await?;
    if let Some(value) = payload.confirm_quit_on_shutdown {
        settings.confirm_quit_on_shutdown = value;
    }
    connectors::update_device_settings(&state.pool, &connector_id, &settings).await?;
    let delivered = deliver_settings(&state, &connector_id, &settings).await;
    Ok(Json(json!({
        "connectorId": connector_id,
        "settings": settings,
        "delivered": delivered,
        "serverTime": crate::time::utc_now(),
    })))
}

async fn deliver_settings(state: &AppState, connector_id: &str, settings: &DeviceSettings) -> bool {
    if !state.connectors.is_online(connector_id).await {
        return false;
    }
    let result = state
        .connectors
        .send_request(
            connector_id,
            DEVICE_SETTINGS_APPLY_METHOD,
            json!({ "settings": settings }),
            DEVICE_SETTINGS_TIMEOUT,
        )
        .await;
    match result {
        Ok(value) => value.get("applied").and_then(Value::as_bool) == Some(true),
        Err(_) => false,
    }
}

pub async fn archive_all_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
    Json(payload): Json<ArchiveAllRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let (sessions, _) = crate::repo::sessions::archive_scope(
        &state.pool,
        &user_id,
        "connector",
        &connector_id,
        payload.archived,
        &payload.scope,
    )
    .await?;
    for session in &sessions {
        state.publish(crate::hub::HubEvent::SessionCommitted {
            user_id: user_id.clone(),
            session_id: session.id.clone(),
            seq: session.updated_seq,
            item_ids: Vec::new(),
        });
    }
    let affected = sessions.len();
    Ok(Json(json!({
        "sessions": sessions,
        "affected": affected,
        "serverTime": crate::time::utc_now(),
    })))
}

/// `GET /api/v2/connectors/{id}/protocol/capabilities` — removed v2 route.
///
/// Mirrors Python: authenticate the owner (unknown/foreign connector → 404),
/// then answer 410 with the replacement route instead of silently 404ing.
pub async fn removed_protocol_capabilities(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    crate::repo::connectors::get_connector(&state.pool, &user_id, &connector_id)
        .await
        .map_err(|_| ApiError::not_found("connector not found"))?;
    Err(ApiError::new(
        axum::http::StatusCode::GONE,
        json!({
            "code": "connector_protocol_capabilities_route_removed",
            "message": "Connector protocol capability reads were removed from the v2 target API.",
            "use": format!("/connectors/{connector_id}/runtimes/{{runtimeId}}/capabilities"),
        }),
    ))
}
