//! Runtime instance routes under `/api/v2/connectors/{connector_id}/runtimes`.
//!
//! Configuration schema validation and secret redaction are not migrated yet;
//! this slice keeps CRUD, discovery state and active flags compatible.

use crate::error::ApiError;
use crate::repo::runtime_types;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

pub async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let runtimes = runtime_types::list_runtimes(&state.pool, &user_id, &connector_id).await?;
    Ok(Json(json!({
        "connectorId": connector_id,
        "runtimes": runtimes,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn discover(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    crate::routes::runtime_types::refresh_discovery(&state, &user_id, &connector_id).await?;
    let runtimes = runtime_types::list_runtimes(&state.pool, &user_id, &connector_id).await?;
    Ok(Json(json!({
        "connectorId": connector_id,
        "runtimes": runtimes,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCreateRequest {
    pub runtime_type: String,
    pub name: String,
    #[serde(default)]
    pub config: Value,
    #[serde(default)]
    pub active: bool,
}

pub async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
    Json(payload): Json<RuntimeCreateRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let config = if payload.config.is_null() {
        json!({})
    } else {
        payload.config
    };
    let (runtime, created) = runtime_types::create_runtime(
        &state.pool,
        &user_id,
        &connector_id,
        &payload.runtime_type,
        &payload.name,
        &config,
        payload.active,
    )
    .await?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(runtime)))
}

pub async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        runtime_types::get_runtime(&state.pool, &user_id, &connector_id, &runtime_id).await?,
    ))
}

#[derive(Debug, Deserialize)]
pub struct RuntimePatchRequest {
    pub name: String,
}

pub async fn patch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
    Json(payload): Json<RuntimePatchRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        runtime_types::rename_runtime(
            &state.pool,
            &user_id,
            &connector_id,
            &runtime_id,
            &payload.name,
        )
        .await?,
    ))
}

#[derive(Debug, Deserialize)]
pub struct RuntimeConfigPutRequest {
    #[serde(default)]
    pub config: Value,
}

pub async fn put_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
    Json(payload): Json<RuntimeConfigPutRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let config = if payload.config.is_null() {
        json!({})
    } else {
        payload.config
    };
    Ok(Json(
        runtime_types::set_runtime_config(
            &state.pool,
            &user_id,
            &connector_id,
            &runtime_id,
            &config,
        )
        .await?,
    ))
}

#[derive(Debug, Deserialize)]
pub struct RuntimeActivePutRequest {
    pub active: bool,
}

pub async fn put_active(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
    Json(payload): Json<RuntimeActivePutRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if payload.active {
        let runtime =
            runtime_types::get_runtime(&state.pool, &user_id, &connector_id, &runtime_id).await?;
        if runtime.get("config").is_none_or(Value::is_null) {
            return Err(ApiError::conflict(
                "runtime must be configured before activation",
            ));
        }
        if !state.connectors.is_online(&connector_id).await {
            return Err(ApiError::conflict("connector is offline"));
        }
    }
    Ok(Json(
        runtime_types::set_runtime_active(
            &state.pool,
            &user_id,
            &connector_id,
            &runtime_id,
            payload.active,
        )
        .await?,
    ))
}

pub async fn delete_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        runtime_types::clear_runtime_config(&state.pool, &user_id, &connector_id, &runtime_id)
            .await?,
    ))
}
