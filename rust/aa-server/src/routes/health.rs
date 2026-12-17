use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

pub async fn health(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(json!({
        "status": "ok",
        "version": state.version,
        "serverTime": crate::time::utc_now(),
    }))
}

pub async fn ready(State(state): State<AppState>) -> Response {
    match crate::migrations::read_schema_status(&state.pool).await {
        Ok(status) if status.current => (
            StatusCode::OK,
            Json(json!({
                "status": "ready",
                "checks": {
                    "database": {"status": "ok", "schemaVersion": status.schema_version},
                    "redis": {"status": "not_configured"},
                    "realtime": {"status": "ok"},
                },
                "instanceId": state.config.host,
                "serverTime": crate::time::utc_now(),
            })),
        )
            .into_response(),
        Ok(status) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "status": "not_ready",
                "checks": {
                    "database": {
                        "status": "error",
                        "schemaVersion": status.schema_version,
                        "message": if status.alembic_revision.as_deref() == Some(crate::migrations::BASELINE_REVISION) {
                            "schema migrations are not applied; run `aa-server migrate`"
                        } else {
                            "database schema baseline is not current; run `aa-server migrate`"
                        },
                    },
                    "redis": {"status": "not_configured"},
                    "realtime": {"status": "ok"},
                },
                "instanceId": state.config.host,
                "serverTime": crate::time::utc_now(),
            })),
        )
            .into_response(),
        Err(error) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({
                "status": "not_ready",
                "checks": {
                    "database": {"status": "error", "message": error.to_string()},
                    "redis": {"status": "not_configured"},
                    "realtime": {"status": "ok"},
                },
                "instanceId": state.config.host,
                "serverTime": crate::time::utc_now(),
            })),
        )
            .into_response(),
    }
}

pub async fn metrics(State(state): State<AppState>) -> Result<Response, ApiError> {
    let body = crate::metrics::render(&state.hub, &state.metrics, state.version);
    Ok((
        StatusCode::OK,
        [("content-type", "text/plain; version=0.0.4; charset=utf-8")],
        body,
    )
        .into_response())
}

/// `GET /api/v2/admin/service` — runtime and database diagnostics.
pub async fn admin_service(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<serde_json::Value>, ApiError> {
    crate::routes::admin::require_admin(&state, &headers).await?;
    let status = crate::migrations::read_schema_status(&state.pool)
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?;
    let now = chrono::Utc::now();
    let uptime = (now - state.started_at).num_seconds().max(0);
    Ok(axum::Json(serde_json::json!({
        "endpoint": crate::routes::shares::public_origin_for(&headers),
        "version": state.version,
        "database": "PostgreSQL",
        "databasePath": database_path(&state.config.database_url),
        "databaseSchemaVersion": status.schema_version,
        "coordination": "postgres-advisory",
        "instanceId": state.instance_id.as_str(),
        "startedAt": crate::time::format_utc(state.started_at),
        "uptimeSeconds": uptime,
        "serverTime": crate::time::format_utc(now),
    })))
}

fn database_path(database_url: &str) -> Option<String> {
    let body = database_url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(database_url);
    let authority_path = body.split_once('?').map(|(left, _)| left).unwrap_or(body);
    let (authority, database) = authority_path.rsplit_once('/')?;
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, rest)| rest)
        .unwrap_or(authority);
    if host_port.is_empty() || database.is_empty() {
        return None;
    }
    Some(format!("{host_port}/{database}"))
}
