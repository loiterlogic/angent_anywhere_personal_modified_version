//! Admin diagnostics: redacted JSON bundle for support and reliability center.

use crate::error::ApiError;
use crate::state::AppState;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use serde_json::{json, Value};
use sqlx::Row;

pub async fn diagnostics(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    crate::routes::admin::require_admin(&state, &headers).await?;
    let status = crate::migrations::read_schema_status(&state.pool)
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?;
    let row = sqlx::query(
        "SELECT \
         (SELECT count(*) FROM users) AS users, \
         (SELECT count(*) FROM connectors WHERE revoked = 0) AS connectors, \
         (SELECT count(*) FROM connectors WHERE revoked = 0 AND status = 'online') AS connectors_online, \
         (SELECT count(*) FROM sessions WHERE archived = 0) AS sessions, \
         (SELECT count(*) FROM session_queued_messages WHERE status = 'queued') AS queue_pending, \
         (SELECT count(*) FROM session_queued_messages WHERE status = 'failed') AS queue_failed, \
         (SELECT count(*) FROM session_active_runs) AS active_runs, \
         (SELECT count(*) FROM tasks WHERE state = 'open') AS tasks_open",
    )
    .fetch_one(&state.pool)
    .await?;
    let database_path = state
        .config
        .database_url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(&state.config.database_url)
        .split('@')
        .next_back()
        .unwrap_or("")
        .to_string();
    let now = chrono::Utc::now();
    let uptime = (now - state.started_at).num_seconds().max(0);
    let pending_bytes: i64 = sqlx::query_scalar(
        "SELECT COALESCE(sum(octet_length(content)), 0)::bigint \
         FROM session_queued_messages WHERE status = 'queued'",
    )
    .fetch_one(&state.pool)
    .await
    .unwrap_or(0);
    let ws_connections = state
        .hub
        .ws_connections
        .load(std::sync::atomic::Ordering::Relaxed);
    let lagged = state
        .hub
        .lagged_total
        .load(std::sync::atomic::Ordering::Relaxed);
    Ok(Json(json!({
        "version": state.version,
        "schema": {
            "version": status.schema_version,
            "revision": status.alembic_revision,
            "applied": status.applied_v3_migrations,
            "current": status.current,
        },
        "database": {
            "engine": "PostgreSQL",
            "path": database_path,
        },
        "coordination": "postgres-advisory",
        "instanceId": state.instance_id.as_str(),
        "startedAt": crate::time::format_utc(state.started_at),
        "uptimeSeconds": uptime,
        "counts": {
            "users": row.get::<i64, _>("users"),
            "connectors": row.get::<i64, _>("connectors"),
            "connectorsOnline": row.get::<i64, _>("connectors_online"),
            "sessions": row.get::<i64, _>("sessions"),
            "activeRuns": row.get::<i64, _>("active_runs"),
            "tasksOpen": row.get::<i64, _>("tasks_open"),
        },
        "queue": {
            "pending": row.get::<i64, _>("queue_pending"),
            "failed": row.get::<i64, _>("queue_failed"),
            "pendingBytes": pending_bytes,
        },
        "realtime": {
            "wsConnections": ws_connections,
            "hubLagged": lagged,
            "protocols": ["v2", "v3"],
        },
        "backup": {
            "command": "aa-server backup --output <dir>",
            "restoreCommand": "aa-server restore --input <file>",
        },
        "serverTime": crate::time::utc_now(),
    })))
}
