//! Dashboard snapshot and delta projections.

use crate::error::ApiError;
use crate::repo::auth::list_connectors;
use crate::repo::projects::list_projects;
use crate::repo::sessions::{list_session_inventory, list_sessions_by_ids};
use serde_json::{json, Value};
use sqlx::{PgPool, Row};

pub async fn snapshot(pool: &PgPool, user_id: &str) -> Result<Value, ApiError> {
    let connectors = list_connectors(pool, user_id).await?;
    let projects = list_projects(pool, user_id).await?;
    let sessions = list_session_inventory(pool, user_id).await?;
    let session_pages = json!({
        "active": {"hasMore": false, "nextCursor": null},
        "archived": {"hasMore": false, "nextCursor": null},
    });
    Ok(json!({
        "type": "dashboard.snapshot",
        "connectors": connectors,
        "projects": projects,
        "sessions": sessions,
        "runtimes": [],
        "sessionPages": session_pages,
        "serverTime": crate::time::utc_now(),
    }))
}

/// Returns `None` when a full snapshot is required (a removed/changed edge the
/// delta cannot express), matching the Python server's fallback contract.
pub async fn delta(
    pool: &PgPool,
    user_id: &str,
    session_ids: &[String],
    max_bytes: usize,
) -> Result<Option<Value>, ApiError> {
    if session_ids.is_empty() {
        return Ok(Some(json!({
            "type": "dashboard.delta",
            "sessionsUpsert": [],
            "sessionIdsRemoved": [],
            "serverTime": crate::time::utc_now(),
        })));
    }
    let sessions = list_sessions_by_ids(pool, user_id, session_ids).await?;
    let found: std::collections::HashSet<&str> =
        sessions.iter().map(|session| session.id.as_str()).collect();
    let missing: Vec<String> = session_ids
        .iter()
        .filter(|id| !found.contains(id.as_str()))
        .cloned()
        .collect();
    if !missing.is_empty() {
        let hidden = subagent_session_ids(pool, user_id, &missing).await?;
        if hidden.len() != missing.len() {
            return Ok(None);
        }
    }
    let payload = json!({
        "type": "dashboard.delta",
        "sessionsUpsert": sessions,
        "sessionIdsRemoved": [],
        "serverTime": crate::time::utc_now(),
    });
    let encoded = serde_json::to_string(&payload).unwrap_or_default();
    if encoded.len() > max_bytes {
        return Ok(None);
    }
    Ok(Some(payload))
}

async fn subagent_session_ids(
    pool: &PgPool,
    user_id: &str,
    ids: &[String],
) -> Result<Vec<String>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT s.id FROM sessions s JOIN connectors c ON c.id = s.connector_id \
         WHERE s.id = ANY($2) AND s.kind = 'subagent' AND c.revoked = 0 AND c.user_id = $1",
    )
    .bind(user_id)
    .bind(ids.to_vec())
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(|row| row.get::<String, _>("id")).collect())
}
