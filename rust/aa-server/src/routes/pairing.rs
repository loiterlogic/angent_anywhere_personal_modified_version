//! Device pairing routes: `/api/v2/pairing/{start,claim,poll}`.
//!
//! Mirrors the Python pairing flow: a browser starts a pairing code, the
//! Connector claims it with its name (or existing credentials) and the browser
//! polls until it receives the connector config bundle once.

use crate::error::ApiError;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingStartRequest {
    #[serde(default)]
    pub server_url: Option<String>,
    #[serde(default = "default_ttl")]
    pub ttl_seconds: i64,
}

fn default_ttl() -> i64 {
    600
}

pub async fn start(
    State(state): State<AppState>,
    Json(payload): Json<PairingStartRequest>,
) -> Result<Json<Value>, ApiError> {
    let started = crate::repo::connectors::create_pairing(
        &state.pool,
        payload.server_url.as_deref(),
        payload.ttl_seconds,
    )
    .await?;
    Ok(Json(json!({
        "pairingId": started.pairing_id,
        "code": started.code,
        "expiresAt": started.expires_at,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingClaimRequest {
    pub code: String,
    #[serde(default = "default_connector_name")]
    pub name: String,
    #[serde(default)]
    pub server_url: Option<String>,
    #[serde(default)]
    pub connector_id: Option<String>,
    #[serde(default)]
    pub connector_token: Option<String>,
}

fn default_connector_name() -> String {
    "Codex Connector".to_string()
}

pub async fn claim(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<PairingClaimRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let claimed = crate::repo::connectors::claim_pairing(
        &state.pool,
        &user_id,
        &payload.code,
        &payload.name,
        payload.server_url.as_deref(),
        payload.connector_id.as_deref(),
        payload.connector_token.as_deref(),
    )
    .await?;
    let online = state.connectors.is_online(&claimed.connector.id).await;
    let mut connector = serde_json::to_value(&claimed.connector).unwrap_or_else(|_| json!({}));
    if let Value::Object(ref mut map) = connector {
        map.insert(
            "status".to_string(),
            json!(if online { "online" } else { "offline" }),
        );
    }
    Ok(Json(json!({"status": "claimed", "connector": connector})))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingPollRequest {
    pub pairing_id: String,
}

pub async fn poll(
    State(state): State<AppState>,
    Json(payload): Json<PairingPollRequest>,
) -> Result<Json<Value>, ApiError> {
    crate::repo::connectors::poll_pairing(&state.pool, &payload.pairing_id)
        .await
        .map(Json)
}
