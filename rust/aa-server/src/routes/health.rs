use crate::state::{AppState, READY_CACHE_TTL};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use std::time::Instant;

pub async fn health(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(json!({
        "status": "ok",
        "version": state.version,
        "serverTime": crate::time::utc_now(),
    }))
}

pub async fn ready(State(state): State<AppState>) -> Response {
    let result = match state.ready_cache.get(Instant::now(), READY_CACHE_TTL) {
        Some(cached) => cached,
        None => {
            let result = crate::migrations::read_schema_status(&state.pool)
                .await
                .map_err(|error| error.to_string());
            state.ready_cache.set(result.clone(), Instant::now());
            result
        }
    };
    match result {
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
