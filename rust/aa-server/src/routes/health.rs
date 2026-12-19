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
