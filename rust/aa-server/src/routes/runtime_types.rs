//! Runtime type discovery HTTP endpoints.
//!
//! Mirrors the Python `/connectors/{connector_id}/runtime-types` read and
//! `/runtime-types/discover` routes.

use crate::error::ApiError;
use crate::repo::runtime_types;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::Json;
use serde_json::{json, Value};
use std::time::Duration;

const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(90);

async fn require_owned_connector(
    state: &AppState,
    user_id: &str,
    connector_id: &str,
) -> Result<(), ApiError> {
    let exists: Option<String> = sqlx::query_scalar(
        "SELECT id FROM connectors WHERE id = $1 AND user_id = $2 AND revoked = 0 LIMIT 1",
    )
    .bind(connector_id)
    .bind(user_id)
    .fetch_optional(&state.pool)
    .await?;
    exists
        .map(|_| ())
        .ok_or_else(|| ApiError::not_found("connector not found"))
}

pub async fn list_runtime_types(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    require_owned_connector(&state, &user_id, &connector_id).await?;
    Ok(Json(
        runtime_types::runtime_type_list_response(&state.pool, &connector_id).await?,
    ))
}

pub async fn refresh_discovery(
    state: &AppState,
    user_id: &str,
    connector_id: &str,
) -> Result<(), ApiError> {
    require_owned_connector(state, user_id, connector_id).await?;
    let response = state
        .connectors
        .send_request(
            connector_id,
            "runtime.discover",
            json!({}),
            DISCOVERY_TIMEOUT,
        )
        .await
        .map_err(|error| crate::repo::connector_rpc::connection_refusal(&error))?;
    let descriptors: Vec<Value> = response
        .get("runtimeTypes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(runtime_types::valid_descriptor)
        .collect();
    runtime_types::replace_connector_runtime_types(&state.pool, connector_id, &descriptors).await?;
    Ok(())
}

pub async fn discover_runtime_types(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    refresh_discovery(&state, &user_id, &connector_id).await?;
    Ok(Json(
        runtime_types::runtime_type_list_response(&state.pool, &connector_id).await?,
    ))
}
