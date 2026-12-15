//! `/api/v2/projects` control-plane routes.

use crate::error::ApiError;
use crate::repo::projects::{self, NewProject};
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCreateRequest {
    pub name: String,
    pub connector_id: String,
    pub workspace_path: String,
    #[serde(default = "default_manually_created")]
    pub manually_created: bool,
}

fn default_manually_created() -> bool {
    true
}

#[derive(Debug, Deserialize)]
pub struct ProjectPatchRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub pinned: Option<bool>,
}

pub async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let projects = projects::list_projects(&state.pool, &user_id).await?;
    Ok(Json(json!({
        "projects": projects,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ProjectCreateRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let project = projects::create_project(
        &state.pool,
        NewProject {
            user_id: &user_id,
            connector_id: &payload.connector_id,
            name: &payload.name,
            workspace_path: &payload.workspace_path,
            manually_created: payload.manually_created,
        },
    )
    .await?;
    Ok(Json(json!({
        "project": project,
        "attachedSessions": 0,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn update(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<String>,
    Json(payload): Json<ProjectPatchRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let project = projects::update_project(
        &state.pool,
        &user_id,
        &project_id,
        payload.name.as_deref(),
        payload.pinned,
    )
    .await?;
    Ok(Json(json!({
        "project": project,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    projects::delete_project(&state.pool, &user_id, &project_id).await?;
    Ok(Json(json!({
        "projectId": project_id,
        "detachedSessions": 0,
        "serverTime": crate::time::utc_now(),
    })))
}

#[allow(dead_code)]
fn _unused(_: StatusCode) {}
