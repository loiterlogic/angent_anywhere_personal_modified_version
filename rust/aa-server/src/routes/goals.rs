//! `/api/v2/sessions/{id}/goal` control routes.

use crate::error::ApiError;
use crate::repo::goals;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use serde_json::Value;

pub async fn read(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(goals::read(&state, &user_id, &session_id).await?))
}

pub async fn execute(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        goals::execute(&state, &user_id, &session_id, &payload).await?,
    ))
}

pub async fn operation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, operation_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    goals::operation(&state, &user_id, &session_id, &operation_id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("goal operation not found"))
}
