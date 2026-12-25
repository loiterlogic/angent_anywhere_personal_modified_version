//! `/api/v2/usage/{settings,price}` and `/api/v2/connector/usage` routes.

use crate::error::ApiError;
use crate::repo::usage_ingest;
use crate::repo::usage_settings;
use crate::routes::{require_connector, require_user};
use crate::state::AppState;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};

pub async fn settings(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(usage_settings::settings(&state.pool, &user_id).await?))
}

pub async fn save_price(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let result = usage_settings::save_price(&state.pool, &user_id, &payload).await?;
    state.usage_report_cache.invalidate_user(&user_id);
    Ok(Json(result))
}

/// `POST /api/v2/connector/usage` — Connector usage batch upload.
///
/// Authenticated with the Connector access token (same admission as
/// `/connector/ingest`); every fact is attributed to the Connector's owner.
pub async fn ingest_connector_usage(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let (connector_id, owner) = require_connector(&state, &headers).await?;
    let records = usage_ingest::parse_ingest(&payload)?;
    let inserted = usage_ingest::ingest(&state.pool, &connector_id, &records).await?;
    if inserted > 0 {
        state.usage_report_cache.invalidate_user(&owner);
    }
    Ok((StatusCode::OK, Json(json!({"inserted": inserted}))))
}
