//! `/api/v2/usage/*` settings routes.

use crate::error::ApiError;
use crate::repo::usage_import;
use crate::repo::usage_ingest;
use crate::repo::usage_settings;
use crate::routes::{require_connector, require_user};
use crate::state::AppState;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;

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
    Ok(Json(
        usage_settings::save_price(&state.pool, &user_id, &payload).await?,
    ))
}

pub async fn save_display(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        usage_settings::save_display(&state.pool, &user_id, payload).await?,
    ))
}

pub async fn save_group(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        usage_settings::save_group(&state.pool, &user_id, &payload).await?,
    ))
}

pub async fn save_channel(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        usage_settings::save_channel(&state.pool, &user_id, &payload).await?,
    ))
}

/// `POST /api/v2/usage/import/{format}` — historical snapshot import.
///
/// Mirrors `server/agent_server/api/model_usage.py:import_usage`: bounded
/// JSON body, strict IANA time zone, deterministic parsers and idempotent
/// ingestion where historical facts use the latest configured price version.
pub async fn import_usage(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(format): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    request: Request,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if !matches!(format.as_str(), "dsh-ledger" | "splitrail" | "synthetic") {
        return Err(ApiError::unprocessable("usage import format"));
    }
    let time_zone = query
        .get("timeZone")
        .cloned()
        .unwrap_or_else(|| "Asia/Shanghai".to_string());
    if time_zone.chars().count() > 100 {
        return Err(ApiError::unprocessable("invalid IANA time zone"));
    }
    let content_type = request
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("application/json")
    {
        return Err(ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            json!("expected an application/json body"),
        ));
    }
    let body = axum::body::to_bytes(request.into_body(), 32 * 1024 * 1024)
        .await
        .map_err(|_| {
            ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                json!("usage request is too large"),
            )
        })?;
    let invalid_json = || ApiError::unprocessable("invalid JSON or IANA time zone");
    let zone = time_zone.parse().map_err(|_| invalid_json())?;
    let document: Value = serde_json::from_slice(&body).map_err(|_| invalid_json())?;
    let parsed = usage_import::parse_import(&format, &document, zone).map_err(|error| {
        let detail: String = error.chars().take(250).collect();
        ApiError::unprocessable(detail)
    })?;
    let inserted =
        usage_ingest::ingest_for_user(&state.pool, &user_id, &parsed.records, true).await?;
    Ok(Json(json!({
        "inserted": inserted,
        "records": parsed.records.len(),
        "notices": parsed.notices,
    })))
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
    let (connector_id, _owner) = require_connector(&state, &headers).await?;
    let records = usage_ingest::parse_ingest(&payload)?;
    let inserted = usage_ingest::ingest(&state.pool, &connector_id, &records).await?;
    Ok((StatusCode::OK, Json(json!({"inserted": inserted}))))
}
