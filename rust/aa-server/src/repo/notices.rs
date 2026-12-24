//! Persisted RuntimeLive notice projection.
//!
//! The Connector owns notice semantics; the Server keeps the latest payload per
//! `(session_id, notice_id)` so a reconnecting client can see pending approvals
//! and their resolved state without waiting for the runtime to be queried
//! again. Rows are never deleted here: a resolved notice must remain readable so
//! a snapshot cannot resurrect an older open state.

use crate::error::ApiError;
use serde_json::{json, Value};
use sqlx::{PgPool, Row};

pub struct NoticeChange {
    pub session_id: String,
    pub notice_id: String,
}

/// Apply one `notice.upsert` (or the target semantic name
/// `runtime.notice.updated`) notification. Returns `None` when an older
/// revision arrives and the stored row is kept.
pub async fn apply_notification(
    pool: &PgPool,
    connector_id: &str,
    params: &Value,
) -> Result<Option<NoticeChange>, String> {
    let notice_id = params
        .get("noticeId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "noticeId is required".to_string())?;
    let session_id =
        crate::repo::ingest::resolve_or_create_connector_session(pool, connector_id, params)
            .await?;
    let mut payload = params.clone();
    let incoming_revision = params.get("revision").and_then(Value::as_i64);
    let now = crate::time::utc_now();
    let mut tx = pool.begin().await.map_err(|error| error.to_string())?;
    // Serialize writers for the same notice row.
    sqlx::query("SELECT id FROM sessions WHERE id = $1 FOR UPDATE")
        .bind(&session_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    let existing_revision: Option<i64> = sqlx::query_scalar(
        "SELECT revision FROM session_runtime_notices \
         WHERE session_id = $1 AND notice_id = $2 FOR UPDATE",
    )
    .bind(&session_id)
    .bind(notice_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|error| error.to_string())?;
    let revision = match (incoming_revision, existing_revision) {
        (Some(incoming), Some(existing)) if incoming < existing => {
            tx.commit().await.map_err(|error| error.to_string())?;
            return Ok(None);
        }
        (Some(incoming), _) => incoming.max(1),
        (None, Some(existing)) => existing.saturating_add(1),
        (None, None) => 1,
    };
    let updated_seq: i64 = sqlx::query_scalar("SELECT updated_seq FROM sessions WHERE id = $1")
        .bind(&session_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    if let Some(map) = payload.as_object_mut() {
        map.insert("sessionId".into(), json!(session_id));
        map.insert("revision".into(), json!(revision));
        map.insert("updatedSeq".into(), json!(updated_seq));
        map.insert(
            "updatedAt".into(),
            map.get("updatedAt").cloned().unwrap_or_else(|| json!(now)),
        );
    }
    sqlx::query(
        "INSERT INTO session_runtime_notices \
         (session_id, notice_id, payload_json, revision, updated_seq, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (session_id, notice_id) DO UPDATE SET \
         payload_json = EXCLUDED.payload_json, revision = EXCLUDED.revision, \
         updated_seq = EXCLUDED.updated_seq, updated_at = EXCLUDED.updated_at",
    )
    .bind(&session_id)
    .bind(notice_id)
    .bind(aa_contract::canonical_json(&payload).unwrap_or_else(|_| payload.to_string()))
    .bind(revision)
    .bind(updated_seq)
    .bind(&now)
    .execute(&mut *tx)
    .await
    .map_err(|error| error.to_string())?;
    tx.commit().await.map_err(|error| error.to_string())?;
    Ok(Some(NoticeChange {
        session_id,
        notice_id: notice_id.to_string(),
    }))
}

/// Read the current projection for one session, ordered by update time.
pub async fn list_for_session(pool: &PgPool, session_id: &str) -> Result<Vec<Value>, ApiError> {
    let rows = sqlx::query(
        "SELECT payload_json FROM session_runtime_notices WHERE session_id = $1 \
         ORDER BY updated_seq ASC, notice_id ASC",
    )
    .bind(session_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .filter_map(|row| serde_json::from_str::<Value>(row.get("payload_json")).ok())
        .collect())
}

pub async fn snapshot_event(pool: &PgPool, session_id: &str) -> Result<Value, ApiError> {
    let notices = list_for_session(pool, session_id).await?;
    Ok(crate::repo::events::runtime_notice_snapshot_event(
        session_id, &notices,
    ))
}

/// Apply one `session.usage.updated` notification: store the latest live
/// usage snapshot (context tokens, per-turn token usage, model) for a session.
pub async fn apply_usage_notification(
    pool: &PgPool,
    connector_id: &str,
    params: &Value,
) -> Result<Option<NoticeChange>, String> {
    let usage = params
        .get("usage")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(|| "usage is required".to_string())?;
    let session_id =
        crate::repo::ingest::resolve_or_create_connector_session(pool, connector_id, params)
            .await?;
    let now = crate::time::utc_now();
    let mut payload = json!({
        "sessionId": session_id,
        "usage": usage,
    });
    if let Some(model) = params.get("model").cloned() {
        payload["model"] = model;
    }
    if let Some(runtime) = params.get("runtime").cloned() {
        payload["runtime"] = runtime;
    }
    if let Some(runtime_id) = params.get("runtimeId").cloned() {
        payload["runtimeId"] = runtime_id;
    }
    payload["updatedAt"] = json!(now);
    sqlx::query(
        "INSERT INTO session_runtime_usage (session_id, payload_json, updated_at) \
         VALUES ($1, $2, $3) \
         ON CONFLICT (session_id) DO UPDATE SET \
         payload_json = EXCLUDED.payload_json, updated_at = EXCLUDED.updated_at",
    )
    .bind(&session_id)
    .bind(aa_contract::canonical_json(&payload).unwrap_or_else(|_| payload.to_string()))
    .bind(&now)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;
    Ok(None)
}

/// Read the latest live usage projection for one session.
pub async fn usage_for_session(pool: &PgPool, session_id: &str) -> Result<Option<Value>, ApiError> {
    let row = sqlx::query("SELECT payload_json FROM session_runtime_usage WHERE session_id = $1")
        .bind(session_id)
        .fetch_optional(pool)
        .await?;
    Ok(row.and_then(|row| serde_json::from_str::<Value>(row.get("payload_json")).ok()))
}
