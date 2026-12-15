//! Removed legacy agent catalog routes.
//!
//! The v2 target API moved model/permission catalogs to
//! `/connectors/{connectorId}/runtimes/{runtime}/catalogs/...`. These legacy
//! paths stay registered so older clients get an explicit 410 with the
//! replacement route instead of a bare 404.

use crate::error::ApiError;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};

const RUNTIMES: [&str; 5] = ["codex", "claude", "opencode", "acp", "dsh"];

fn removed(runtime: &str, catalog: &str) -> ApiError {
    ApiError::new(
        StatusCode::GONE,
        json!({
            "code": "agent_catalog_route_removed",
            "message": "Agent catalog query routes were removed from the v2 target API.",
            "use": format!("/connectors/{{connectorId}}/runtimes/{runtime}/catalogs/{catalog}"),
        }),
    )
}

fn validate_runtime(runtime: &str) -> Result<(), ApiError> {
    if RUNTIMES.contains(&runtime) {
        return Ok(());
    }
    Err(ApiError::unprocessable(format!(
        "invalid runtime: {runtime}"
    )))
}

pub async fn model_catalog(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(runtime): Path<String>,
) -> Result<Json<Value>, ApiError> {
    require_user(&state, &headers).await?;
    validate_runtime(&runtime)?;
    Err(removed(&runtime, "model"))
}

pub async fn permission_catalog(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(runtime): Path<String>,
) -> Result<Json<Value>, ApiError> {
    require_user(&state, &headers).await?;
    validate_runtime(&runtime)?;
    Err(removed(&runtime, "permission"))
}
