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
    let detached = projects::delete_project(&state.pool, &user_id, &project_id).await?;
    Ok(Json(json!({
        "projectId": project_id,
        "detachedSessions": detached,
        "serverTime": crate::time::utc_now(),
    })))
}

#[allow(dead_code)]
fn _unused(_: StatusCode) {}

#[derive(Debug, Deserialize)]
pub struct ProjectSessionsQuery {
    #[serde(default)]
    pub archived: Option<bool>,
    #[serde(default)]
    pub limit: Option<i64>,
    #[serde(default)]
    pub cursor: Option<String>,
}

pub async fn list_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<String>,
    axum::extract::Query(query): axum::extract::Query<ProjectSessionsQuery>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    crate::repo::projects::get_project(&state.pool, &user_id, &project_id).await?;
    let (sessions, has_more, next_cursor) = crate::repo::sessions::list_sessions_page(
        &state.pool,
        &user_id,
        query.archived.unwrap_or(false),
        query.limit.unwrap_or(100),
        query.cursor.as_deref(),
        Some(&project_id),
    )
    .await?;
    Ok(Json(json!({
        "sessions": sessions,
        "hasMore": has_more,
        "nextCursor": next_cursor,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct ArchiveAllRequest {
    pub archived: bool,
    #[serde(default = "default_scope")]
    pub scope: String,
}

fn default_scope() -> String {
    "active".to_string()
}

pub async fn archive_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(project_id): Path<String>,
    Json(payload): Json<ArchiveAllRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let (sessions, _) = crate::repo::sessions::archive_scope(
        &state.pool,
        &user_id,
        "project",
        &project_id,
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
