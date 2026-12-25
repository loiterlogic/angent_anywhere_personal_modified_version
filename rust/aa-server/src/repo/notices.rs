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
    // Usage is a live projection of an existing session: resolve by the
    // requested id (must belong to this connector) or by the external session
    // binding, and reject unknown ids instead of creating an orphan session.
    let requested_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "sessionId is required".to_string())?;
    let existing: Option<(String, String)> =
        sqlx::query_as("SELECT id, connector_id FROM sessions WHERE id = $1")
            .bind(requested_id)
            .fetch_optional(pool)
            .await
            .map_err(|error| error.to_string())?;
    let session_id = match existing {
        Some((id, owner)) => {
            if owner != connector_id {
                return Err("session belongs to another connector".to_string());
            }
            id
        }
        None => {
            let external = params
                .get("externalSessionId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty());
            let runtime = params
                .get("runtime")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .unwrap_or("codex");
            let runtime_id = params
                .get("runtimeId")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .unwrap_or(runtime);
            match external {
                Some(external) => sqlx::query_scalar(
                    "SELECT id FROM sessions WHERE connector_id = $1 AND runtime_id = $2 \
                     AND external_session_id = $3 ORDER BY created_at ASC LIMIT 1",
                )
                .bind(connector_id)
                .bind(runtime_id)
                .bind(external)
                .fetch_optional(pool)
                .await
                .map_err(|error| error.to_string())?
                .ok_or_else(|| "session not found for usage update".to_string())?,
                None => return Err("session not found for usage update".to_string()),
            }
        }
    };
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
    let encoded = aa_contract::canonical_json(&payload).unwrap_or_else(|_| payload.to_string());
    // Skip the write (and the realtime push) when the snapshot is unchanged;
    // compare everything except `updatedAt`.
    let previous: Option<String> =
        sqlx::query_scalar("SELECT payload_json FROM session_runtime_usage WHERE session_id = $1")
            .bind(&session_id)
            .fetch_optional(pool)
            .await
            .map_err(|error| error.to_string())?;
    if let Some(previous) = previous {
        if let Ok(mut old) = serde_json::from_str::<Value>(&previous) {
            if let Some(map) = old.as_object_mut() {
                map.remove("updatedAt");
            }
            let mut next = payload.clone();
            if let Some(map) = next.as_object_mut() {
                map.remove("updatedAt");
            }
            if old == next {
                return Ok(None);
            }
        }
    }
    sqlx::query(
        "INSERT INTO session_runtime_usage (session_id, payload_json, updated_at) \
         VALUES ($1, $2, $3) \
         ON CONFLICT (session_id) DO UPDATE SET \
         payload_json = EXCLUDED.payload_json, updated_at = EXCLUDED.updated_at",
    )
    .bind(&session_id)
    .bind(&encoded)
    .bind(&now)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;
    Ok(Some(NoticeChange {
        session_id,
        notice_id: String::new(),
    }))
}

/// Read the latest live usage projection for one session.
pub async fn usage_for_session(pool: &PgPool, session_id: &str) -> Result<Option<Value>, ApiError> {
    let row = sqlx::query("SELECT payload_json FROM session_runtime_usage WHERE session_id = $1")
        .bind(session_id)
        .fetch_optional(pool)
        .await?;
    Ok(row.and_then(|row| serde_json::from_str::<Value>(row.get("payload_json")).ok()))
}

/// Persist a Server-issued notice directly for a known `session_id` (used for
/// one-shot `project_untrusted` question cards). Never downgrades revision.
pub async fn put_server_notice(
    pool: &PgPool,
    session_id: &str,
    mut payload: Value,
) -> Result<Option<NoticeChange>, ApiError> {
    let Some(notice_id) = payload
        .get("noticeId")
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT id FROM sessions WHERE id = $1 FOR UPDATE")
        .bind(session_id)
        .execute(&mut *tx)
        .await?;
    let existing: Option<Value> = sqlx::query_scalar::<_, String>(
        "SELECT payload_json FROM session_runtime_notices          WHERE session_id = $1 AND notice_id = $2 FOR UPDATE",
    )
    .bind(session_id)
    .bind(&notice_id)
    .fetch_optional(&mut *tx)
    .await?
    .and_then(|raw| serde_json::from_str(&raw).ok());
    // If an identical open card is already stored, keep it untouched (idempotent).
    if let Some(existing) = &existing {
        if existing.get("status").and_then(Value::as_str) == Some("open")
            && existing
                .get("context")
                .and_then(|c| c.get("requestKind"))
                .and_then(Value::as_str)
                == Some(aa_contract::codex::TRUST_REQUEST_KIND)
            && payload
                .get("context")
                .and_then(|c| c.get("requestKind"))
                .and_then(Value::as_str)
                == Some(aa_contract::codex::TRUST_REQUEST_KIND)
        {
            tx.commit().await?;
            return Ok(None);
        }
    }
    put_server_notice_in_tx(&mut tx, session_id, &mut payload).await?;
    tx.commit().await?;
    Ok(Some(NoticeChange {
        session_id: session_id.to_string(),
        notice_id,
    }))
}

/// Write a notice inside an already-locked session transaction (no open-card
/// idempotency skip) so claim/close transitions cannot race a concurrent write.
pub async fn put_server_notice_in_tx(
    tx: &mut sqlx::PgConnection,
    session_id: &str,
    payload: &mut Value,
) -> Result<(), ApiError> {
    let notice_id = payload["noticeId"].as_str().unwrap_or_default().to_string();
    let now = crate::time::utc_now();
    let existing_revision: Option<i64> = sqlx::query_scalar(
        "SELECT revision FROM session_runtime_notices WHERE session_id = $1 AND notice_id = $2",
    )
    .bind(session_id)
    .bind(&notice_id)
    .fetch_optional(&mut *tx)
    .await?
    .flatten();
    let revision = existing_revision.unwrap_or(0).saturating_add(1);
    let updated_seq: i64 = sqlx::query_scalar("SELECT updated_seq FROM sessions WHERE id = $1")
        .bind(session_id)
        .fetch_one(&mut *tx)
        .await?;
    if let Some(map) = payload.as_object_mut() {
        map.insert("sessionId".into(), json!(session_id));
        map.insert("revision".into(), json!(revision));
        map.insert("updatedSeq".into(), json!(updated_seq));
        map.insert("updatedAt".into(), json!(now));
    }
    sqlx::query(
        "INSERT INTO session_runtime_notices (session_id, notice_id, payload_json, revision, updated_seq, updated_at) VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (session_id, notice_id) DO UPDATE SET payload_json = EXCLUDED.payload_json, revision = EXCLUDED.revision, updated_seq = EXCLUDED.updated_seq, updated_at = EXCLUDED.updated_at",
    )
    .bind(session_id)
    .bind(&notice_id)
    .bind(aa_contract::canonical_json(payload).unwrap_or_else(|_| payload.to_string()))
    .bind(revision)
    .bind(updated_seq)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

pub async fn get_for_session_notice(
    pool: &PgPool,
    session_id: &str,
    notice_id: &str,
) -> Result<Option<Value>, ApiError> {
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT payload_json FROM session_runtime_notices          WHERE session_id = $1 AND notice_id = $2",
    )
    .bind(session_id)
    .bind(notice_id)
    .fetch_optional(pool)
    .await?;
    Ok(raw.and_then(|text| serde_json::from_str::<Value>(&text).ok()))
}

/// Build the one-shot trust question payload from a `project_untrusted` error.
pub fn project_untrusted_notice(
    session_id: &str,
    runtime: &str,
    runtime_id: &str,
    cwd: &str,
    retry: &Value,
) -> Value {
    let prompt = format!("是否信任目录 {cwd} 并继续执行？");
    json!({
        "noticeId": format!("notice_trust_untrusted_{}", &session_id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(24).collect::<String>()),
        "sessionId": session_id,
        "runtime": runtime,
        "runtimeId": runtime_id,
        "type": "interaction",
        "kind": "question",
        "title": "信任此项目目录",
        "message": prompt,
        "severity": "warning",
        "status": "open",
        "interactionType": "input_request",
        "responseRequired": true,
        "blocking": {"scope": "session", "targetId": session_id},
        "actions": [
            {"actionId": "approve", "label": "允许信任并继续", "style": "primary"},
            {"actionId": "reject", "label": "拒绝", "style": "danger"},
        ],
        "context": {
            "kind": "question",
            "noticeKind": "question",
            "requestKind": aa_contract::codex::TRUST_REQUEST_KIND,
            "question": prompt,
            "allowFreeText": false,
            "inputStatus": "pending",
            "trust": {
                "cwd": cwd,
                "source": aa_contract::codex::SERVER_OWNED_TRUST_SOURCE,
                "serverOwned": true,
                "retry": retry,
            },
        },
        "metadata": {"source": aa_contract::codex::SERVER_OWNED_TRUST_SOURCE, "kind": "question"},
    })
}
