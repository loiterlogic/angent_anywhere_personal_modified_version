//! `/api/v2/runtime-workflows/*` session routes.

use crate::error::ApiError;
use crate::repo::workflows;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::Value;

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
