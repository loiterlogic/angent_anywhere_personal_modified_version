//! `/api/v2/sessions/{id}/runtime/queue` control routes.

use crate::error::ApiError;
use crate::repo::queue;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::Value;

pub async fn read(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        queue::read_queue(&state.pool, &user_id, &session_id).await?,
    ))
}

pub async fn clear(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let snapshot = queue::clear_queue(&state.pool, &user_id, &session_id).await?;
    state.wake_queue();
    Ok(Json(snapshot))
}

pub async fn resume(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let snapshot = queue::resume_queue(&state.pool, &user_id, &session_id).await?;
    state.wake_queue();
    Ok(Json(snapshot))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueOrderRequest {
    pub message_ids: Vec<String>,
}

pub async fn reorder(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<QueueOrderRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if payload.message_ids.is_empty() || payload.message_ids.len() > 20 {
        return Err(ApiError::unprocessable(
            "messageIds must contain between 1 and 20 items",
        ));
    }
    let snapshot =
        queue::reorder_queue(&state.pool, &user_id, &session_id, &payload.message_ids).await?;
    Ok(Json(snapshot))
}

pub async fn delete_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, message_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let snapshot = queue::delete_item(&state.pool, &user_id, &session_id, &message_id).await?;
    Ok(Json(snapshot))
}

pub async fn retry_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, message_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let snapshot = queue::retry_item(&state.pool, &user_id, &session_id, &message_id).await?;
    state.wake_queue();
    Ok(Json(snapshot))
}

pub async fn send_now(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, message_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let snapshot = queue::send_item_now(&state.pool, &user_id, &session_id, &message_id).await?;
    state.wake_queue();
    Ok(Json(snapshot))
}

#[derive(Debug, Deserialize)]
pub struct QueueItemUpdateRequest {
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub attachments: Option<Vec<QueueAttachmentRef>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueAttachmentRef {
    pub file_id: String,
}

pub async fn update_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, message_id)): Path<(String, String)>,
    Json(payload): Json<QueueItemUpdateRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if payload.content.is_none() && payload.attachments.is_none() {
        return Err(ApiError::unprocessable(
            "at least one queue item field is required",
        ));
    }
    let ids: Option<Vec<String>> = payload
        .attachments
        .map(|items| items.into_iter().map(|item| item.file_id).collect());
    let snapshot = queue::update_item(
        &state.pool,
        &user_id,
        &session_id,
        &message_id,
        payload.content.as_deref(),
        ids.as_deref(),
    )
    .await?;
    Ok(Json(snapshot))
}
