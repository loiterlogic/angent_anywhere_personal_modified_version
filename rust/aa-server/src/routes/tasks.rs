//! `/api/v2/tasks` metadata card routes.

use crate::error::ApiError;
use crate::repo::tasks::{self, NewTask, TaskPatch};
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub state: Option<String>,
}

pub async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let tasks = tasks::list_tasks(&state.pool, &user_id, query.state.as_deref()).await?;
    Ok(Json(json!({
        "tasks": tasks,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskCreateRequest {
    pub connector_id: String,
    pub project_id: String,
    pub runtime: String,
    #[serde(default)]
    pub runtime_id: Option<String>,
    pub title: String,
    pub prompt: String,
    #[serde(default = "default_priority")]
    pub priority: String,
}

fn default_priority() -> String {
    "normal".to_string()
}

pub async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<TaskCreateRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let task = tasks::create_task(
        &state.pool,
        NewTask {
            user_id: &user_id,
            connector_id: &payload.connector_id,
            project_id: &payload.project_id,
            runtime: &payload.runtime,
            runtime_id: payload.runtime_id.as_deref(),
            title: &payload.title,
            prompt: &payload.prompt,
            priority: &payload.priority,
        },
    )
    .await?;
    Ok(Json(json!({
        "task": task,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let task = tasks::get_task(&state.pool, &user_id, &task_id).await?;
    Ok(Json(json!({
        "task": task,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct TaskPatchRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub priority: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
}

pub async fn patch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(payload): Json<TaskPatchRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let task = tasks::update_task(
        &state.pool,
        &user_id,
        &task_id,
        TaskPatch {
            title: payload.title.as_deref(),
            priority: payload.priority.as_deref(),
            state: payload.state.as_deref(),
        },
    )
    .await?;
    Ok(Json(json!({
        "task": task,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    tasks::delete_task(&state.pool, &user_id, &task_id).await?;
    Ok(Json(json!({
        "taskId": task_id,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskLinkSessionRequest {
    pub session_id: String,
}

pub async fn link_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(task_id): Path<String>,
    Json(payload): Json<TaskLinkSessionRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if payload.session_id.trim().is_empty() {
        return Err(ApiError::unprocessable("sessionId must not be empty"));
    }
    let task =
        tasks::link_task_session(&state.pool, &user_id, &task_id, &payload.session_id).await?;
    Ok(Json(json!({
        "task": task,
        "serverTime": crate::time::utc_now(),
    })))
}
