//! `/api/v2/runtime-workflows/*` session routes.

use crate::error::ApiError;
use crate::repo::workflows;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
pub struct TreeQuery {
    pub cursor: Option<String>,
}

pub async fn get_configuration(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        workflows::session_action(
            &state,
            &user_id,
            &session_id,
            "session.configuration.get",
            None,
            serde_json::Map::new(),
        )
        .await?,
    ))
}

pub async fn update_configuration(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let values = workflows::validate_configuration_update(&payload)?;
    Ok(Json(
        workflows::session_action(
            &state,
            &user_id,
            &session_id,
            "session.configuration.update",
            None,
            values,
        )
        .await?,
    ))
}

pub async fn session_tree(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Query(query): Query<TreeQuery>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let mut values = serde_json::Map::new();
    values.insert("limit".into(), json!(500));
    if let Some(cursor) = query.cursor.filter(|value| !value.is_empty()) {
        values.insert("cursor".into(), json!(cursor));
    }
    Ok(Json(
        workflows::session_action(&state, &user_id, &session_id, "session.tree", None, values)
            .await?,
    ))
}

pub async fn select_position(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let values = workflows::validate_position(&payload)?;
    Ok(Json(
        workflows::session_action(
            &state,
            &user_id,
            &session_id,
            "session.position.select",
            None,
            values,
        )
        .await?,
    ))
}

pub async fn close_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let values = workflows::validate_close(&payload)?;
    Ok(Json(
        workflows::session_action(&state, &user_id, &session_id, "session.close", None, values)
            .await?,
    ))
}

pub async fn agent_operation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let (values, capability) = workflows::validate_agent_operation(&payload)?;
    let result = workflows::session_action(
        &state,
        &user_id,
        &session_id,
        "session.agent.operate",
        Some(&capability),
        values,
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(result)))
}

pub async fn recover_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let values = workflows::validate_recover(&payload)?;
    let result = workflows::session_action(
        &state,
        &user_id,
        &session_id,
        "session.recover",
        None,
        values,
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(result)))
}
