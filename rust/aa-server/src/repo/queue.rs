//! Per-session message queue owned by the Server.
//!
//! Mirrors the Python `session_queued_messages` / `session_queue_state`
//! persistence: every mutation locks the session's queue-state row, bumps its
//! revision, and returns the whole queue snapshot ordered by position.
//! The background dispatcher that sends the head once the session is idle is
//! not migrated yet; `enqueue` and the queue read/change routes are.

use crate::error::ApiError;
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Row, Transaction};

/// Serializes send eligibility checks and RPC dispatch for one session across
/// all aa-server instances. A transaction-scoped advisory lock is held on a
/// dedicated connection; `release` or dropping the future rolls it back.
pub struct SessionSendLock {
    transaction: Transaction<'static, Postgres>,
}

impl SessionSendLock {
    pub async fn try_acquire(pool: &PgPool, session_id: &str) -> Result<Option<Self>, ApiError> {
        let mut transaction = pool.begin().await?;
        let lock_id = session_send_lock_id(session_id);
        let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
            .bind(lock_id)
            .fetch_one(&mut *transaction)
            .await?;
        if !acquired {
            transaction.rollback().await?;
            return Ok(None);
        }
        Ok(Some(Self { transaction }))
    }

    pub async fn release(self) -> Result<(), ApiError> {
        self.transaction.rollback().await?;
        Ok(())
    }
}

fn session_send_lock_id(session_id: &str) -> i64 {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    digest.update(b"aa.session.send:");
    digest.update(session_id.as_bytes());
    let digest = digest.finalize();
    i64::from_be_bytes(digest[..8].try_into().expect("sha256 is 32 bytes"))
}

const POSITION_STEP: i64 = 1024;
pub const MAX_ITEMS: i64 = 20;

pub fn is_busy_status(status: &str) -> bool {
    matches!(
        status,
        "running" | "waiting" | "pending" | "waiting_approval" | "blocked" | "stopping"
    )
}

fn queue_error(status: axum::http::StatusCode, code: &str, message: &str) -> ApiError {
    ApiError::coded(status, code, message)
}

fn item_not_found(message: &str) -> ApiError {
    queue_error(
        axum::http::StatusCode::NOT_FOUND,
        "queue_item_not_found",
        message,
    )
}

fn item_sending() -> ApiError {
    queue_error(
        axum::http::StatusCode::CONFLICT,
        "queue_item_sending",
        "the message is being sent",
    )
}

fn parse_error(raw: Option<String>) -> Value {
    raw.and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or(Value::Null)
}

fn attachments(raw: Option<String>) -> Value {
    raw.and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_array)
        .unwrap_or_else(|| json!([]))
}

fn item_view(row: &sqlx::postgres::PgRow, position: i64) -> Value {
    json!({
        "messageId": row.get::<String, _>("id"),
        "sessionId": row.get::<String, _>("session_id"),
        "clientMessageId": row.get::<String, _>("client_message_id"),
        "content": row.get::<String, _>("content"),
        "attachments": attachments(row.get("attachments_json")),
        "status": row.get::<String, _>("status"),
        "position": position,
        "interruptRequested": row.get::<bool, _>("interrupt_requested"),
        "createdBy": row.get::<String, _>("created_by"),
        "createdAt": row.get::<String, _>("created_at"),
        "updatedAt": row.get::<String, _>("updated_at"),
        "error": parse_error(row.get("error_json")),
    })
}

async fn lock_queue(tx: &mut Transaction<'_, Postgres>, session_id: &str) -> Result<(), ApiError> {
    let now = crate::time::utc_now();
    sqlx::query(
        "INSERT INTO session_queue_state (session_id, revision, updated_at) \
         VALUES ($1, 0, $2) ON CONFLICT (session_id) DO NOTHING",
    )
    .bind(session_id)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    sqlx::query("SELECT revision FROM session_queue_state WHERE session_id = $1 FOR UPDATE")
        .bind(session_id)
        .fetch_one(&mut **tx)
        .await?;
    Ok(())
}

async fn bump_queue(tx: &mut Transaction<'_, Postgres>, session_id: &str) -> Result<(), ApiError> {
    let now = crate::time::utc_now();
    sqlx::query(
        "UPDATE session_queue_state SET revision = revision + 1, updated_at = $2 \
         WHERE session_id = $1",
    )
    .bind(session_id)
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn queue_snapshot(
    tx: &mut Transaction<'_, Postgres>,
    session_id: &str,
) -> Result<Value, ApiError> {
    let revision: Option<i64> =
        sqlx::query_scalar("SELECT revision FROM session_queue_state WHERE session_id = $1")
            .bind(session_id)
            .fetch_optional(&mut **tx)
            .await?;
    let rows = sqlx::query(
        "SELECT id, session_id, client_message_id, content, attachments_json, status, \
         position, interrupt_requested, created_by, created_at, updated_at, error_json \
         FROM session_queued_messages WHERE session_id = $1 \
         ORDER BY position ASC, created_at ASC",
    )
    .bind(session_id)
    .fetch_all(&mut **tx)
    .await?;
    let items: Vec<Value> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| item_view(row, index as i64 + 1))
        .collect();
    Ok(json!({
        "sessionId": session_id,
        "revision": revision.unwrap_or(0),
        "items": items,
    }))
}

async fn snapshot_read(pool: &PgPool, session_id: &str) -> Result<Value, ApiError> {
    let revision: Option<i64> =
        sqlx::query_scalar("SELECT revision FROM session_queue_state WHERE session_id = $1")
            .bind(session_id)
            .fetch_optional(pool)
            .await?;
    let rows = sqlx::query(
        "SELECT id, session_id, client_message_id, content, attachments_json, status, \
         position, interrupt_requested, created_by, created_at, updated_at, error_json \
         FROM session_queued_messages WHERE session_id = $1 \
         ORDER BY position ASC, created_at ASC",
    )
    .bind(session_id)
    .fetch_all(pool)
    .await?;
    let items: Vec<Value> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| item_view(row, index as i64 + 1))
        .collect();
    Ok(json!({
        "sessionId": session_id,
        "revision": revision.unwrap_or(0),
        "items": items,
    }))
}

async fn owned_session(pool: &PgPool, user_id: &str, session_id: &str) -> Result<(), ApiError> {
    let exists: Option<String> = sqlx::query_scalar(
        "SELECT s.id FROM sessions s JOIN connectors c ON c.id = s.connector_id \
         WHERE s.id = $1 AND c.user_id = $2 AND c.revoked = 0 LIMIT 1",
    )
    .bind(session_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await?;
    exists
        .map(|_| ())
        .ok_or_else(|| item_not_found("session not found"))
}

/// Ensure the row exists and is not currently being sent before editing.
async fn editable_row(
    tx: &mut Transaction<'_, Postgres>,
    session_id: &str,
    message_id: &str,
) -> Result<(), ApiError> {
    let status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM session_queued_messages WHERE id = $1 AND session_id = $2",
    )
    .bind(message_id)
    .bind(session_id)
    .fetch_optional(&mut **tx)
    .await?;
    match status.as_deref() {
        None => Err(item_not_found("queued message not found")),
        Some("sending") => Err(item_sending()),
        Some(_) => Ok(()),
    }
}

async fn head_position(
    tx: &mut Transaction<'_, Postgres>,
    session_id: &str,
    exclude: Option<&str>,
) -> Result<i64, ApiError> {
    let sending: Option<i64> = sqlx::query_scalar(
        "SELECT max(position) FROM session_queued_messages \
         WHERE session_id = $1 AND status = 'sending' \
         AND ($2::text IS NULL OR id <> $2)",
    )
    .bind(session_id)
    .bind(exclude)
    .fetch_one(&mut **tx)
    .await?;
    let low: Option<i64> = sqlx::query_scalar(
        "SELECT min(position) FROM session_queued_messages \
         WHERE session_id = $1 AND ($2::text IS NULL OR id <> $2)",
    )
    .bind(session_id)
    .bind(exclude)
    .fetch_one(&mut **tx)
    .await?;
    if let Some(sending) = sending {
        let following: Option<i64> = sqlx::query_scalar(
            "SELECT min(position) FROM session_queued_messages \
             WHERE session_id = $1 AND position > $2 \
             AND ($3::text IS NULL OR id <> $3)",
        )
        .bind(session_id)
        .bind(sending)
        .bind(exclude)
        .fetch_one(&mut **tx)
        .await?;
        if let Some(following) = following {
            return Ok((sending + following) / 2);
        }
        return Ok(sending + POSITION_STEP);
    }
    Ok(match low {
        Some(low) => low - POSITION_STEP,
        None => 0,
    })
}

pub async fn read_queue(pool: &PgPool, user_id: &str, session_id: &str) -> Result<Value, ApiError> {
    owned_session(pool, user_id, session_id).await?;
    snapshot_read(pool, session_id).await
}

pub async fn clear_queue(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    owned_session(pool, user_id, session_id).await?;
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    let removed = sqlx::query(
        "DELETE FROM session_queued_messages WHERE session_id = $1 AND status <> 'sending'",
    )
    .bind(session_id)
    .execute(&mut *tx)
    .await?;
    if removed.rows_affected() > 0 {
        bump_queue(&mut tx, session_id).await?;
    }
    let snapshot = queue_snapshot(&mut tx, session_id).await?;
    tx.commit().await?;
    Ok(snapshot)
}

pub async fn resume_queue(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    owned_session(pool, user_id, session_id).await?;
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    let head: Option<String> = sqlx::query_scalar(
        "SELECT id FROM session_queued_messages WHERE session_id = $1 \
         ORDER BY position ASC, created_at ASC LIMIT 1",
    )
    .bind(session_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(head) = head {
        let updated = sqlx::query(
            "UPDATE session_queued_messages SET resume_requested = TRUE, updated_at = $2 \
             WHERE id = $1 AND status = 'queued'",
        )
        .bind(&head)
        .bind(crate::time::utc_now())
        .execute(&mut *tx)
        .await?;
        if updated.rows_affected() > 0 {
            bump_queue(&mut tx, session_id).await?;
        }
    }
    let snapshot = queue_snapshot(&mut tx, session_id).await?;
    tx.commit().await?;
    Ok(snapshot)
}

pub async fn delete_item(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
    message_id: &str,
) -> Result<Value, ApiError> {
    owned_session(pool, user_id, session_id).await?;
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    editable_row(&mut tx, session_id, message_id).await?;
    sqlx::query("DELETE FROM session_queued_messages WHERE id = $1")
        .bind(message_id)
        .execute(&mut *tx)
        .await?;
    bump_queue(&mut tx, session_id).await?;
    let snapshot = queue_snapshot(&mut tx, session_id).await?;
    tx.commit().await?;
    Ok(snapshot)
}

pub async fn retry_item(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
    message_id: &str,
) -> Result<Value, ApiError> {
    owned_session(pool, user_id, session_id).await?;
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    editable_row(&mut tx, session_id, message_id).await?;
    sqlx::query(
        "UPDATE session_queued_messages SET status = 'queued', error_json = NULL, \
         resume_requested = TRUE, claim_owner = NULL, claimed_at = NULL, updated_at = $2 \
         WHERE id = $1",
    )
    .bind(message_id)
    .bind(crate::time::utc_now())
    .execute(&mut *tx)
    .await?;
    bump_queue(&mut tx, session_id).await?;
    let snapshot = queue_snapshot(&mut tx, session_id).await?;
    tx.commit().await?;
    Ok(snapshot)
}

pub async fn send_item_now(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
    message_id: &str,
) -> Result<Value, ApiError> {
    owned_session(pool, user_id, session_id).await?;
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    editable_row(&mut tx, session_id, message_id).await?;
    let position = head_position(&mut tx, session_id, Some(message_id)).await?;
    sqlx::query(
        "UPDATE session_queued_messages SET position = $2, status = 'queued', \
         error_json = NULL, interrupt_requested = TRUE, interrupt_attempted_at = NULL, \
         resume_requested = TRUE, updated_at = $3 WHERE id = $1",
    )
    .bind(message_id)
    .bind(position)
    .bind(crate::time::utc_now())
    .execute(&mut *tx)
    .await?;
    bump_queue(&mut tx, session_id).await?;
    let snapshot = queue_snapshot(&mut tx, session_id).await?;
    tx.commit().await?;
    Ok(snapshot)
}

pub async fn reorder_queue(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
    message_ids: &[String],
) -> Result<Value, ApiError> {
    owned_session(pool, user_id, session_id).await?;
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    let rows = sqlx::query(
        "SELECT id, status FROM session_queued_messages WHERE session_id = $1 \
         ORDER BY position ASC, created_at ASC",
    )
    .bind(session_id)
    .fetch_all(&mut *tx)
    .await?;
    let current: Vec<String> = rows.iter().map(|row| row.get("id")).collect();
    let mut sorted_current = current.clone();
    let mut sorted_requested = message_ids.to_vec();
    sorted_current.sort();
    sorted_requested.sort();
    let unique: std::collections::HashSet<&String> = message_ids.iter().collect();
    if sorted_current != sorted_requested || unique.len() != message_ids.len() {
        return Err(queue_error(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "queue_order_mismatch",
            "the order must list every queued message once",
        ));
    }
    let sending: Vec<String> = rows
        .iter()
        .filter(|row| row.get::<String, _>("status") == "sending")
        .map(|row| row.get::<String, _>("id"))
        .collect();
    if let Some(first_sending) = sending.first() {
        if message_ids.first().map(String::as_str) != Some(first_sending.as_str()) {
            return Err(item_sending());
        }
    }
    let now = crate::time::utc_now();
    for (index, message_id) in message_ids.iter().enumerate() {
        sqlx::query(
            "UPDATE session_queued_messages SET position = $2, updated_at = $3 WHERE id = $1",
        )
        .bind(message_id)
        .bind(index as i64 * POSITION_STEP)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }
    bump_queue(&mut tx, session_id).await?;
    let snapshot = queue_snapshot(&mut tx, session_id).await?;
    tx.commit().await?;
    Ok(snapshot)
}

pub async fn update_item(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
    message_id: &str,
    content: Option<&str>,
    attachments: Option<&[Value]>,
) -> Result<Value, ApiError> {
    owned_session(pool, user_id, session_id).await?;
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    editable_row(&mut tx, session_id, message_id).await?;
    let now = crate::time::utc_now();
    if let Some(content) = content {
        sqlx::query(
            "UPDATE session_queued_messages SET content = $2, updated_at = $3 WHERE id = $1",
        )
        .bind(message_id)
        .bind(content)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }
    if let Some(attachments) = attachments {
        sqlx::query(
            "UPDATE session_queued_messages SET attachments_json = $2, updated_at = $3 WHERE id = $1",
        )
        .bind(message_id)
        .bind(serde_json::to_string(attachments).unwrap_or_else(|_| "[]".to_string()))
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }
    bump_queue(&mut tx, session_id).await?;
    let snapshot = queue_snapshot(&mut tx, session_id).await?;
    tx.commit().await?;
    Ok(snapshot)
}

/// Enqueue a message while the session is busy. Mirrors
/// `enqueue_session_message` idempotency via `client_message_id` and returns
/// `(item, queue_snapshot, created)`. `head=true` prepends the message.
pub async fn enqueue(
    pool: &PgPool,
    session_id: &str,
    user_id: &str,
    client_message_id: &str,
    content: &str,
    head: bool,
    attachments: &[Value],
) -> Result<(Value, Value, bool), ApiError> {
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    if let Some(existing) = sqlx::query(
        "SELECT id, session_id, client_message_id, content, attachments_json, status, \
         position, interrupt_requested, created_by, created_at, updated_at, error_json \
         FROM session_queued_messages WHERE session_id = $1 AND client_message_id = $2",
    )
    .bind(session_id)
    .bind(client_message_id)
    .fetch_optional(&mut *tx)
    .await?
    {
        let snapshot = queue_snapshot(&mut tx, session_id).await?;
        let existing_id: String = existing.get("id");
        let position: i64 = existing.get("position");
        let item = item_view(&existing, position);
        tx.commit().await?;
        let _ = existing_id;
        return Ok((item, snapshot, false));
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM session_queued_messages WHERE session_id = $1")
            .bind(session_id)
            .fetch_one(&mut *tx)
            .await?;
    if count >= MAX_ITEMS {
        return Err(queue_error(
            axum::http::StatusCode::CONFLICT,
            "queue_full",
            "at most 20 messages can wait in a session queue",
        ));
    }
    let position = if head {
        head_position(&mut tx, session_id, None).await?
    } else {
        let high: Option<i64> = sqlx::query_scalar(
            "SELECT max(position) FROM session_queued_messages WHERE session_id = $1",
        )
        .bind(session_id)
        .fetch_one(&mut *tx)
        .await?;
        high.map(|value| value + POSITION_STEP).unwrap_or(0)
    };
    let now = crate::time::utc_now();
    let message_id = format!("qmsg_{}", crate::repo::accounts::random_hex(16));
    let attachments_json = serde_json::to_string(attachments).unwrap_or_else(|_| "[]".to_string());
    sqlx::query(
        "INSERT INTO session_queued_messages (id, session_id, created_by, client_message_id, \
         content, attachments_json, status, position, interrupt_requested, resume_requested, \
         created_at, updated_at) VALUES ($1, $2, $3, $4, $5, $6, 'queued', $7, $8, $8, $9, $9)",
    )
    .bind(&message_id)
    .bind(session_id)
    .bind(user_id)
    .bind(client_message_id)
    .bind(content)
    .bind(&attachments_json)
    .bind(position)
    .bind(head)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    bump_queue(&mut tx, session_id).await?;
    let snapshot = queue_snapshot(&mut tx, session_id).await?;
    let position_in_snapshot = snapshot
        .get("items")
        .and_then(Value::as_array)
        .and_then(|items| {
            items.iter().position(|item| {
                item.get("messageId").and_then(Value::as_str) == Some(message_id.as_str())
            })
        })
        .map(|index| index as i64 + 1)
        .unwrap_or(1);
    let item = json!({
        "messageId": message_id,
        "sessionId": session_id,
        "clientMessageId": client_message_id,
        "content": content,
        "attachments": attachments,
        "status": "queued",
        "position": position_in_snapshot,
        "interruptRequested": head,
        "createdBy": user_id,
        "createdAt": now,
        "updatedAt": now,
        "error": null,
    });
    tx.commit().await?;
    Ok((item, snapshot, true))
}

pub async fn has_items(pool: &PgPool, session_id: &str) -> Result<bool, ApiError> {
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM session_queued_messages WHERE session_id = $1")
            .bind(session_id)
            .fetch_one(pool)
            .await?;
    Ok(count > 0)
}

// ---------------------------------------------------------------------------
// Dispatcher support
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct QueueHead {
    pub message_id: String,
    pub session_id: String,
    pub client_message_id: String,
    pub content: String,
    pub attachments_json: String,
    pub status: String,
    pub created_by: String,
    pub interrupt_requested: bool,
    pub resume_requested: bool,
}

pub async fn list_sessions_with_queue(pool: &PgPool, limit: i64) -> Result<Vec<String>, ApiError> {
    let rows = sqlx::query_scalar(
        "SELECT DISTINCT session_id FROM session_queued_messages \
         ORDER BY session_id LIMIT $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn head(pool: &PgPool, session_id: &str) -> Result<Option<QueueHead>, ApiError> {
    let row = sqlx::query(
        "SELECT id, session_id, client_message_id, content, attachments_json, status, \
         created_by, interrupt_requested, resume_requested FROM session_queued_messages \
         WHERE session_id = $1 ORDER BY position ASC, created_at ASC LIMIT 1",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(|row| QueueHead {
        message_id: row.get("id"),
        session_id: row.get("session_id"),
        client_message_id: row.get("client_message_id"),
        content: row.get("content"),
        attachments_json: row.get("attachments_json"),
        status: row.get("status"),
        created_by: row.get("created_by"),
        interrupt_requested: row.get("interrupt_requested"),
        resume_requested: row.get("resume_requested"),
    }))
}

/// `queued` → `sending` for the current head only.
pub async fn claim_head(
    pool: &PgPool,
    session_id: &str,
    message_id: &str,
    owner: &str,
) -> Result<bool, ApiError> {
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    let now = crate::time::utc_now();
    let updated = sqlx::query(
        "UPDATE session_queued_messages SET status = 'sending', claim_owner = $3, \
         claimed_at = $4, updated_at = $4 WHERE id = $1 AND session_id = $2 \
         AND status = 'queued' AND id = (SELECT id FROM session_queued_messages \
         WHERE session_id = $2 ORDER BY position ASC, created_at ASC LIMIT 1)",
    )
    .bind(message_id)
    .bind(session_id)
    .bind(owner)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() > 0 {
        bump_queue(&mut tx, session_id).await?;
    }
    tx.commit().await?;
    Ok(updated.rows_affected() > 0)
}

pub async fn finish_item(
    pool: &PgPool,
    session_id: &str,
    message_id: &str,
    owner: &str,
) -> Result<bool, ApiError> {
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    let removed =
        sqlx::query("DELETE FROM session_queued_messages WHERE id = $1 AND claim_owner = $2")
            .bind(message_id)
            .bind(owner)
            .execute(&mut *tx)
            .await?;
    if removed.rows_affected() > 0 {
        bump_queue(&mut tx, session_id).await?;
    }
    tx.commit().await?;
    Ok(removed.rows_affected() > 0)
}

pub async fn release_claim(
    pool: &PgPool,
    session_id: &str,
    message_id: &str,
    owner: &str,
) -> Result<bool, ApiError> {
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    let updated = sqlx::query(
        "UPDATE session_queued_messages SET status = 'queued', claim_owner = NULL, \
         claimed_at = NULL, updated_at = $3 WHERE id = $1 AND claim_owner = $2",
    )
    .bind(message_id)
    .bind(owner)
    .bind(crate::time::utc_now())
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() > 0 {
        bump_queue(&mut tx, session_id).await?;
    }
    tx.commit().await?;
    Ok(updated.rows_affected() > 0)
}

pub async fn fail_item(
    pool: &PgPool,
    session_id: &str,
    message_id: &str,
    owner: Option<&str>,
    code: &str,
    message: &str,
) -> Result<bool, ApiError> {
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    let error_json = json!({"code": code, "message": message}).to_string();
    let updated = sqlx::query(
        "UPDATE session_queued_messages SET status = 'failed', error_json = $3, \
         claim_owner = NULL, claimed_at = NULL, interrupt_requested = FALSE, \
         resume_requested = FALSE, updated_at = $4 \
         WHERE id = $1 AND ($2::text IS NULL OR claim_owner = $2)",
    )
    .bind(message_id)
    .bind(owner)
    .bind(&error_json)
    .bind(crate::time::utc_now())
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() > 0 {
        bump_queue(&mut tx, session_id).await?;
    }
    tx.commit().await?;
    Ok(updated.rows_affected() > 0)
}

pub async fn mark_interrupt_attempted(
    pool: &PgPool,
    session_id: &str,
    message_id: &str,
) -> Result<bool, ApiError> {
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    let updated = sqlx::query(
        "UPDATE session_queued_messages SET interrupt_attempted_at = $2 \
         WHERE id = $1 AND interrupt_attempted_at IS NULL",
    )
    .bind(message_id)
    .bind(crate::time::utc_now())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(updated.rows_affected() > 0)
}

pub async fn cancel_interrupt(
    pool: &PgPool,
    session_id: &str,
    message_id: &str,
) -> Result<(), ApiError> {
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    sqlx::query(
        "UPDATE session_queued_messages SET interrupt_requested = FALSE, updated_at = $2 \
         WHERE id = $1",
    )
    .bind(message_id)
    .bind(crate::time::utc_now())
    .execute(&mut *tx)
    .await?;
    bump_queue(&mut tx, session_id).await?;
    tx.commit().await?;
    Ok(())
}

/// Turn sends whose dispatcher vanished into visible failures; never resend.
pub async fn fail_stale_sends(
    pool: &PgPool,
    older_than_seconds: i64,
) -> Result<Vec<String>, ApiError> {
    let deadline = chrono::Utc::now() - chrono::Duration::seconds(older_than_seconds);
    let deadline = crate::time::format_utc(deadline);
    let rows = sqlx::query(
        "SELECT id, session_id FROM session_queued_messages \
         WHERE status = 'sending' AND claimed_at < $1",
    )
    .bind(&deadline)
    .fetch_all(pool)
    .await?;
    let mut failed = Vec::new();
    for row in rows {
        let id: String = row.get("id");
        let session_id: String = row.get("session_id");
        if fail_item(
            pool,
            &session_id,
            &id,
            None,
            "queue_dispatch_unknown",
            "The message may not have been delivered. Check the conversation, then retry or delete it.",
        )
        .await?
        {
            failed.push(session_id);
        }
    }
    Ok(failed)
}

/// Drop every non-sending message without an ownership check (dispatcher use).
pub async fn clear_queue_unowned(pool: &PgPool, session_id: &str) -> Result<(), ApiError> {
    let mut tx = pool.begin().await?;
    lock_queue(&mut tx, session_id).await?;
    let removed = sqlx::query(
        "DELETE FROM session_queued_messages WHERE session_id = $1 AND status <> 'sending'",
    )
    .bind(session_id)
    .execute(&mut *tx)
    .await?;
    if removed.rows_affected() > 0 {
        bump_queue(&mut tx, session_id).await?;
    }
    tx.commit().await?;
    Ok(())
}
