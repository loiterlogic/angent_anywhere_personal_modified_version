//! `/api/v2/usage/*` settings routes.

use crate::error::ApiError;
use crate::repo::usage_settings;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use serde_json::Value;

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
