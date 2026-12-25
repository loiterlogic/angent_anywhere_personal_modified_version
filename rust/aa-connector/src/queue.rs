//! Bounded, persistent sync outbox backed by SQLite.
//!
//! Every pending/inflight row counts against a byte budget. Leases expire so a
//! crashed process can recover its in-flight rows; acknowledging a row and
//! advancing its sync checkpoint happen in the same transaction.

use crate::error::ConnectorError;
use crate::state::{Checkpoint, StateStore};
use rusqlite::{params, OptionalExtension};
use serde_json::Value;

#[derive(Debug, Clone)]
pub struct QueueItem {
    pub seq: i64,
    pub idempotency_key: String,
    pub kind: String,
    pub payload: Value,
    pub payload_bytes: i64,
    pub attempts: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnqueueOutcome {
    pub seq: i64,
    pub inserted: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueueStats {
    pub pending_count: i64,
    pub inflight_count: i64,
    pub pending_bytes: i64,
    pub total_count: i64,
}

pub fn enqueue(
    state: &StateStore,
    kind: &str,
    payload: &Value,
    idempotency_key: &str,
    now: i64,
    max_bytes: i64,
) -> Result<EnqueueOutcome, ConnectorError> {
    if idempotency_key.trim().is_empty() {
        return Err(ConnectorError::Invalid(
            "idempotency key is required".to_string(),
        ));
    }
    let encoded = serde_json::to_string(payload)?;
    let payload_bytes = encoded.len() as i64;
    state.transaction(|tx| {
        let existing: Option<i64> = tx
            .query_row(
                "SELECT seq FROM sync_queue WHERE idempotency_key = ?1",
                params![idempotency_key],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(seq) = existing {
            return Ok(EnqueueOutcome {
                seq,
                inserted: false,
            });
        }
        let pending_bytes: i64 = tx.query_row(
            "SELECT COALESCE(SUM(payload_bytes), 0) FROM sync_queue \
             WHERE state IN ('pending', 'inflight')",
            [],
            |row| row.get(0),
        )?;
        if pending_bytes + payload_bytes > max_bytes {
            return Err(ConnectorError::QueueFull {
                pending_bytes,
                incoming_bytes: payload_bytes,
                max_bytes,
            });
        }
        tx.execute(
            "INSERT INTO sync_queue \
             (idempotency_key, kind, payload_json, payload_bytes, state, attempts, available_at, created_at) \
             VALUES (?1, ?2, ?3, ?4, 'pending', 0, ?5, ?6)",
            params![
                idempotency_key,
                kind,
                encoded,
                payload_bytes,
                now,
                now
            ],
        )?;
        Ok(EnqueueOutcome {
            seq: tx.last_insert_rowid(),
            inserted: true,
        })
    })
}

/// Replace the newest pending `timeline.itemUpsert` for the same item with a
/// newer streaming preview instead of queueing another row behind it. A
/// streaming turn emits one upsert per delta (each carrying the whole text),
/// and only the latest preview matters: older rows would each cost a POST and
/// a Server transaction. Returns true when an existing row was updated.
pub fn replace_pending_item_upsert(
    state: &StateStore,
    kind: &str,
    payload: &Value,
    max_bytes: i64,
) -> Result<bool, ConnectorError> {
    let session_id = payload
        .pointer("/params/sessionId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let item_id = payload
        .pointer("/params/item/id")
        .and_then(Value::as_str)
        .unwrap_or("");
    if session_id.is_empty() || item_id.is_empty() {
        return Ok(false);
    }
    let encoded = serde_json::to_string(payload)?;
    let new_bytes = encoded.len() as i64;
    state.transaction(|tx| {
        let rows: Vec<(i64, String, i64)> = {
            let mut statement = tx.prepare(
                "SELECT seq, payload_json, payload_bytes FROM sync_queue \
                 WHERE kind = ?1 AND state = 'pending' ORDER BY seq DESC LIMIT 64",
            )?;
            let mapped = statement
                .query_map(params![kind], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            mapped
        };
        for (seq, json, old_bytes) in rows {
            let Ok(existing) = serde_json::from_str::<Value>(&json) else {
                continue;
            };
            if existing.get("method").and_then(Value::as_str) != Some("timeline.itemUpsert") {
                continue;
            }
            // Only supersede a pending *preview*; a pending final row carries the
            // completed text and must reach the Server as-is.
            let existing_is_preview = existing
                .pointer("/params/item/status")
                .and_then(Value::as_str)
                == Some("running")
                || existing
                    .pointer("/params/item/source/streaming")
                    .and_then(Value::as_bool)
                    == Some(true);
            if !existing_is_preview {
                continue;
            }
            if existing
                .pointer("/params/sessionId")
                .and_then(Value::as_str)
                != Some(session_id)
                || existing.pointer("/params/item/id").and_then(Value::as_str) != Some(item_id)
            {
                continue;
            }
            let pending_bytes: i64 = tx.query_row(
                "SELECT COALESCE(SUM(payload_bytes), 0) FROM sync_queue \
                 WHERE state IN ('pending', 'inflight')",
                [],
                |row| row.get(0),
            )?;
            if pending_bytes - old_bytes + new_bytes > max_bytes {
                return Ok(false);
            }
            // Keep the original seq so the item stays ahead of anything enqueued after it.
            tx.execute(
                "UPDATE sync_queue SET payload_json = ?2, payload_bytes = ?3 WHERE seq = ?1",
                params![seq, encoded, new_bytes],
            )?;
            return Ok(true);
        }
        Ok(false)
    })
}

pub fn pending_bytes(state: &StateStore) -> Result<i64, ConnectorError> {
    let connection = state.lock();
    Ok(connection.query_row(
        "SELECT COALESCE(SUM(payload_bytes), 0) FROM sync_queue \
         WHERE state IN ('pending', 'inflight')",
        [],
        |row| row.get(0),
    )?)
}

pub fn lease_batch(
    state: &StateStore,
    now: i64,
    max_count: usize,
    max_bytes: i64,
    lease_seconds: i64,
) -> Result<Vec<QueueItem>, ConnectorError> {
    if max_count == 0 {
        return Ok(Vec::new());
    }
    state.transaction(|tx| {
        let mut statement = tx.prepare(
            "SELECT seq, idempotency_key, kind, payload_json, payload_bytes, attempts \
             FROM sync_queue \
             WHERE (state = 'pending' AND available_at <= ?1) \
                OR (state = 'inflight' AND leased_until IS NOT NULL AND leased_until <= ?1) \
             ORDER BY seq LIMIT ?2",
        )?;
        let candidates = statement
            .query_map(params![now, max_count as i64], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(statement);

        let mut leased = Vec::new();
        let mut used_bytes = 0i64;
        for (seq, idempotency_key, kind, payload_json, payload_bytes, attempts) in candidates {
            if !leased.is_empty() && used_bytes + payload_bytes > max_bytes {
                break;
            }
            used_bytes += payload_bytes;
            tx.execute(
                "UPDATE sync_queue SET state = 'inflight', attempts = attempts + 1, \
                 leased_until = ?2 WHERE seq = ?1",
                params![seq, now + lease_seconds],
            )?;
            let payload: Value = serde_json::from_str(&payload_json)?;
            leased.push(QueueItem {
                seq,
                idempotency_key,
                kind,
                payload,
                payload_bytes,
                attempts: attempts + 1,
            });
        }
        Ok(leased)
    })
}

pub fn acknowledge(state: &StateStore, seq: i64) -> Result<bool, ConnectorError> {
    let connection = state.lock();
    let changed = connection.execute(
        "DELETE FROM sync_queue WHERE seq = ?1 AND state IN ('pending', 'inflight')",
        params![seq],
    )?;
    Ok(changed > 0)
}

/// Acknowledge one outbox item and advance its sync checkpoint in one commit.
pub fn acknowledge_with_checkpoint(
    state: &StateStore,
    seq: i64,
    checkpoint: &Checkpoint,
) -> Result<bool, ConnectorError> {
    let fingerprint = checkpoint
        .fingerprint
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let cursor = checkpoint
        .cursor
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let metadata = checkpoint
        .metadata
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    state.transaction(|tx| {
        let changed = tx.execute(
            "DELETE FROM sync_queue WHERE seq = ?1 AND state IN ('pending', 'inflight')",
            params![seq],
        )?;
        if changed == 0 {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO sync_checkpoints \
             (runtime, connector_id, external_session_id, fingerprint_json, cursor_json, metadata_json, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT (runtime, connector_id, external_session_id) DO UPDATE SET \
             fingerprint_json = excluded.fingerprint_json, cursor_json = excluded.cursor_json, \
             metadata_json = excluded.metadata_json, updated_at = excluded.updated_at",
            params![
                checkpoint.runtime,
                checkpoint.connector_id,
                checkpoint.external_session_id,
                fingerprint,
                cursor,
                metadata,
                checkpoint.updated_at
            ],
        )?;
        Ok(true)
    })
}

pub fn fail(
    state: &StateStore,
    seq: i64,
    error: &str,
    retry_at: i64,
) -> Result<bool, ConnectorError> {
    let connection = state.lock();
    let changed = connection.execute(
        "UPDATE sync_queue SET state = 'pending', available_at = ?2, leased_until = NULL, \
         last_error = ?3 WHERE seq = ?1 AND state IN ('pending', 'inflight')",
        params![seq, retry_at, error],
    )?;
    Ok(changed > 0)
}

pub fn stats(state: &StateStore) -> Result<QueueStats, ConnectorError> {
    let connection = state.lock();
    Ok(connection.query_row(
        "SELECT \
           COALESCE(SUM(CASE WHEN state = 'pending' THEN 1 ELSE 0 END), 0), \
           COALESCE(SUM(CASE WHEN state = 'inflight' THEN 1 ELSE 0 END), 0), \
           COALESCE(SUM(CASE WHEN state IN ('pending', 'inflight') THEN payload_bytes ELSE 0 END), 0), \
           COUNT(*) \
         FROM sync_queue",
        [],
        |row| {
            Ok(QueueStats {
                pending_count: row.get(0)?,
                inflight_count: row.get(1)?,
                pending_bytes: row.get(2)?,
                total_count: row.get(3)?,
            })
        },
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn enqueue_is_idempotent_and_respects_byte_budget() {
        let store = StateStore::open_in_memory().unwrap();
        let payload = json!({"text": "hello"});
        let first = enqueue(&store, "message", &payload, "key-1", 100, 1024).unwrap();
        assert!(first.inserted);
        let second = enqueue(&store, "message", &payload, "key-1", 101, 1024).unwrap();
        assert!(!second.inserted);
        assert_eq!(first.seq, second.seq);

        let too_big = enqueue(&store, "message", &payload, "key-2", 102, 5).unwrap_err();
        assert!(matches!(too_big, ConnectorError::QueueFull { .. }));
        assert_eq!(stats(&store).unwrap().pending_count, 1);
    }

    #[test]
    fn lease_ack_and_expiry_recovery() {
        let store = StateStore::open_in_memory().unwrap();
        enqueue(&store, "a", &json!({"n": 1}), "k1", 100, 10_000).unwrap();
        enqueue(&store, "b", &json!({"n": 2}), "k2", 100, 10_000).unwrap();
        let leased = lease_batch(&store, 100, 10, 10_000, 30).unwrap();
        assert_eq!(leased.len(), 2);
        assert_eq!(lease_batch(&store, 110, 10, 10_000, 30).unwrap().len(), 0);
        assert!(acknowledge(&store, leased[0].seq).unwrap());
        // The second lease expires at t=130; another worker can recover it.
        let recovered = lease_batch(&store, 130, 10, 10_000, 30).unwrap();
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].seq, leased[1].seq);
        assert_eq!(recovered[0].attempts, 2);
    }

    #[test]
    fn ack_and_checkpoint_commit_together() {
        let store = StateStore::open_in_memory().unwrap();
        let outcome = enqueue(&store, "sync", &json!({"n": 1}), "k1", 100, 10_000).unwrap();
        let checkpoint = Checkpoint {
            runtime: "codex".into(),
            connector_id: "conn_1".into(),
            external_session_id: "ext_1".into(),
            fingerprint: None,
            cursor: Some(json!({"seq": 9})),
            metadata: None,
            updated_at: "2026-01-01T00:00:00Z".into(),
        };
        assert!(acknowledge_with_checkpoint(&store, outcome.seq, &checkpoint).unwrap());
        assert_eq!(
            store
                .get_checkpoint("codex", "conn_1", "ext_1")
                .unwrap()
                .unwrap()
                .cursor,
            Some(json!({"seq": 9}))
        );
        assert_eq!(stats(&store).unwrap().total_count, 0);
    }

    fn upsert(session: &str, item: &str, status: &str, text: &str) -> Value {
        json!({
            "method": "timeline.itemUpsert",
            "params": {
                "sessionId": session,
                "item": {
                    "id": item,
                    "status": status,
                    "content": {"text": text},
                },
            },
        })
    }

    #[test]
    fn replacing_a_pending_preview_keeps_one_row_and_its_seq() {
        let store = StateStore::open_in_memory().unwrap();
        let first = upsert("s1", "item-1", "running", "he");
        enqueue(&store, "ingest", &first, "k1", 100, 10_000).unwrap();
        enqueue(
            &store,
            "ingest",
            &json!({"method": "session.state.updated", "params": {}}),
            "k2",
            100,
            10_000,
        )
        .unwrap();
        let newer = upsert("s1", "item-1", "running", "hello world");
        assert!(replace_pending_item_upsert(&store, "ingest", &newer, 10_000).unwrap());
        let leased = lease_batch(&store, 100, 10, 10_000, 30).unwrap();
        assert_eq!(leased.len(), 2);
        assert_eq!(
            leased[0].payload["params"]["item"]["content"]["text"],
            json!("hello world")
        );
        assert_eq!(leased[1].payload["method"], json!("session.state.updated"));
    }

    #[test]
    fn replacing_never_overwrites_a_final_row_or_another_item() {
        let store = StateStore::open_in_memory().unwrap();
        enqueue(
            &store,
            "ingest",
            &upsert("s1", "item-1", "done", "final"),
            "k1",
            100,
            10_000,
        )
        .unwrap();
        let preview = upsert("s1", "item-1", "running", "partial");
        assert!(!replace_pending_item_upsert(&store, "ingest", &preview, 10_000).unwrap());
        enqueue(
            &store,
            "ingest",
            &upsert("s1", "item-2", "running", "other"),
            "k2",
            100,
            10_000,
        )
        .unwrap();
        let preview2 = upsert("s1", "item-1", "running", "partial");
        assert!(!replace_pending_item_upsert(&store, "ingest", &preview2, 10_000).unwrap());
        assert_eq!(stats(&store).unwrap().pending_count, 2);
    }
}
