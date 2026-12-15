//! `/api/v2/sessions/{id}/planning` and `/plans` routes.

use crate::error::ApiError;
use crate::repo::planning;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::Json;
use serde_json::Value;

pub async fn read(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(planning::read(&state, &user_id, &session_id).await?))
}

pub async fn execute(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        planning::execute(&state, &user_id, &session_id, &payload).await?,
    ))
}

pub async fn operation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, operation_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    planning::operation(&state, &user_id, &session_id, &operation_id)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("planning operation not found"))
}

pub async fn plans(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(json_array(
        planning::plans(&state, &user_id, &session_id).await?,
    )))
}

fn json_array(items: Vec<Value>) -> Value {
    Value::Array(items)
}

pub async fn plan(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, plan_id, revision)): Path<(String, String, i64)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        planning::plan(&state, &user_id, &session_id, &plan_id, revision).await?,
    ))
}

pub async fn plan_markdown(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, plan_id, revision)): Path<(String, String, i64)>,
) -> Result<Response, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let (markdown, response_headers) =
        planning::plan_markdown(&state, &user_id, &session_id, &plan_id, revision).await?;
    let mut response = Response::new(axum::body::Body::from(markdown));
    *response.status_mut() = axum::http::StatusCode::OK;
    *response.headers_mut() = response_headers;
    Ok(response)
}
