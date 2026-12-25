//! Durable receipts for ordinary runtime message send / steer requests.
//!
//! Each `clientMessageId` gets at most one accepted response. The record is
//! created as a leased `pending` row, then promoted to `accepted` with the
//! exact response body once the Connector accepts the operation. A repeated
//! request with the same fingerprint replays that response; a different
//! fingerprint is rejected as a conflict. Definitive rejections remove the
//! row (nothing executed). Uncertain outcomes keep it pending with an expired
//! lease so the next retry may take over; the Connector's operation ledger is
//! the authority that prevents a second execution.

use crate::error::ApiError;
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use std::time::Duration;

#[derive(Debug, Clone)]
pub enum BeginOutcome {
    Proceed { owner: String },
    Accepted { status: u16, body: Value },
    InProgress,
    Conflict,
}

/// Stable fingerprint for a send/steer request. Identical content, queue mode
/// and attachment references are required for a replay; the method is part of
/// the hash.
pub fn request_hash(
    method: &str,
    content: &str,
    queue: Option<&str>,
    attachments: &[String],
) -> String {
    let encoded = serde_json::to_vec(&json!({
        "method": method,
        "content": content,
        "queue": queue,
        "attachments": attachments,
    }))
    .unwrap_or_default();
    crate::repo::auth::sha256_hex(&encoded)
}

fn lease_deadline(lease: Duration) -> i64 {
    crate::time::epoch_seconds().saturating_add(lease.as_secs() as i64)
}

/// Claim execution for `(session_id, client_message_id)` or report why it
/// cannot be executed now.
pub async fn begin(
    pool: &PgPool,
    session_id: &str,
    client_message_id: &str,
    method: &str,
    request_hash: &str,
    lease: Duration,
) -> Result<BeginOutcome, ApiError> {
    let owner = format!("msgop_{}", crate::repo::accounts::random_hex(12));
    let now = crate::time::utc_now();
    let now_secs = crate::time::epoch_seconds();
    let lease_until = lease_deadline(lease);
    let mut tx = pool.begin().await?;
    let inserted = sqlx::query(
        "INSERT INTO session_message_operations \
         (session_id, client_message_id, method, request_hash, state, owner_token, \
          lease_until, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, 'pending', $5, $6, $7, $7) \
         ON CONFLICT (session_id, client_message_id) DO NOTHING",
    )
    .bind(session_id)
    .bind(client_message_id)
    .bind(method)
    .bind(request_hash)
    .bind(&owner)
    .bind(lease_until)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    if inserted.rows_affected() == 1 {
        tx.commit().await?;
        return Ok(BeginOutcome::Proceed { owner });
    }
    let row = sqlx::query(
        "SELECT method, request_hash, state, owner_token, lease_until, status_code, \
         response_json \
         FROM session_message_operations \
         WHERE session_id = $1 AND client_message_id = $2 FOR UPDATE",
    )
    .bind(session_id)
    .bind(client_message_id)
    .fetch_one(&mut *tx)
    .await?;
    let existing_method: String = row.get("method");
    let existing_hash: String = row.get("request_hash");
    if existing_method != method || existing_hash != request_hash {
        tx.rollback().await?;
        return Ok(BeginOutcome::Conflict);
    }
    let state: String = row.get("state");
    let existing_owner: Option<String> = row.get("owner_token");
    let existing_lease: i64 = row.get("lease_until");
    if state == "accepted" {
        let status_code: Option<i32> = row.get("status_code");
        let response: Option<String> = row.get("response_json");
        let body = match response {
            Some(text) => serde_json::from_str::<Value>(&text).map_err(|_| {
                ApiError::internal("stored session message operation response is invalid")
            })?,
            None => Value::Null,
        };
        tx.commit().await?;
        return Ok(BeginOutcome::Accepted {
            status: status_code.unwrap_or(200) as u16,
            body,
        });
    }
    let live_lease = existing_owner.is_some() && existing_lease > now_secs;
    if live_lease {
        tx.commit().await?;
        return Ok(BeginOutcome::InProgress);
    }
    sqlx::query(
        "UPDATE session_message_operations \
         SET owner_token = $3, lease_until = $4, updated_at = $5 \
         WHERE session_id = $1 AND client_message_id = $2 AND state = 'pending'",
    )
    .bind(session_id)
    .bind(client_message_id)
    .bind(&owner)
    .bind(lease_until)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(BeginOutcome::Proceed { owner })
}

/// Persist the terminal accepted response. A takeover after lease expiry means
/// this task no longer owns the row; the first winner is kept.
pub async fn complete(
    pool: &PgPool,
    session_id: &str,
    client_message_id: &str,
    owner: &str,
    status: u16,
    body: &Value,
) -> Result<bool, ApiError> {
    let encoded = serde_json::to_string(body).unwrap_or_else(|_| "null".to_string());
    let updated = sqlx::query(
        "UPDATE session_message_operations \
         SET state = 'accepted', status_code = $4, response_json = $5, \
             owner_token = NULL, lease_until = 0, updated_at = $6 \
         WHERE session_id = $1 AND client_message_id = $2 \
           AND owner_token = $3 AND state = 'pending'",
    )
    .bind(session_id)
    .bind(client_message_id)
    .bind(owner)
    .bind(status as i32)
    .bind(encoded)
    .bind(crate::time::utc_now())
    .execute(pool)
    .await?;
    Ok(updated.rows_affected() == 1)
}

/// The outcome may already have reached the Connector. Keep the pending row
/// but drop the live lease immediately so the next request can take over.
pub async fn release_unknown(
    pool: &PgPool,
    session_id: &str,
    client_message_id: &str,
    owner: &str,
) -> Result<(), ApiError> {
    sqlx::query(
        "UPDATE session_message_operations \
         SET owner_token = NULL, lease_until = 0, updated_at = $4 \
         WHERE session_id = $1 AND client_message_id = $2 \
           AND owner_token = $3 AND state = 'pending'",
    )
    .bind(session_id)
    .bind(client_message_id)
    .bind(owner)
    .bind(crate::time::utc_now())
    .execute(pool)
    .await?;
    Ok(())
}

/// The request definitively did not execute. Remove the pending row so the
/// same key may be retried after the cause clears.
pub async fn fail_known(
    pool: &PgPool,
    session_id: &str,
    client_message_id: &str,
    owner: &str,
) -> Result<(), ApiError> {
    sqlx::query(
        "DELETE FROM session_message_operations \
         WHERE session_id = $1 AND client_message_id = $2 \
           AND owner_token = $3 AND state = 'pending'",
    )
    .bind(session_id)
    .bind(client_message_id)
    .bind(owner)
    .execute(pool)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_hash_changes_with_method_content_queue_and_attachments() {
        let base = request_hash("send", "hello", Some("auto"), &[]);
        assert_eq!(base, request_hash("send", "hello", Some("auto"), &[]));
        assert_ne!(base, request_hash("steer", "hello", Some("auto"), &[]));
        assert_ne!(base, request_hash("send", "hello", None, &[]));
        assert_ne!(base, request_hash("send", "hello!", Some("auto"), &[]));
        assert_ne!(
            base,
            request_hash("send", "hello", Some("auto"), &["file_a".to_string()])
        );
    }

    #[test]
    fn lease_deadline_is_in_the_future() {
        let deadline = lease_deadline(Duration::from_secs(120));
        assert!(deadline > crate::time::epoch_seconds());
    }
}
