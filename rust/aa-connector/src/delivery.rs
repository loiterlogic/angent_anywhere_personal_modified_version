//! Durable ordered delivery for Connector ingest notifications.
//!
//! Runtime adapters enqueue notifications instead of waiting on the Server.
//! A single worker sends them one at a time so the on-wire order matches the
//! enqueue order, and every row carries a stable idempotency key so a retry
//! after an ambiguous failure replays the Server's first response instead of
//! applying the notification twice.

use crate::error::ConnectorError;
use crate::ingest::{IngestError, IngestReporter, TokenSource};
use crate::queue;
use crate::state::StateStore;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, Notify};

/// Mirrors the Server ingest body budget with headroom for concurrent kinds.
const MAX_QUEUE_BYTES: i64 = 64 * 1024 * 1024;
const KIND: &str = "ingest.notification";
const LEASE_SECONDS: i64 = 60;
const RETRY_INITIAL: Duration = Duration::from_secs(2);
const RETRY_MAX: Duration = Duration::from_secs(60);
const WAKE_POLL: Duration = Duration::from_millis(500);
/// Hard cap on retries for one queue row. A poisoned payload (for example a
/// multi-megabyte `timeline.sync` whose POST keeps timing out) must not sit
/// at the head of the single-writer lane and stall every later notification.
const MAX_ATTEMPTS: i64 = 12;
/// Largest `timeline.sync` batch the delivery lane sends in one POST. The
/// Server applies one complete timeline in a single transaction; a 10 MB
/// payload (hundreds of thinking/tool items) can outlast the 30 s timeout, so
/// complete syncs are split into ordered chunks that merge by item id.
const MAX_TIMELINE_SYNC_BYTES: usize = 2 * 1024 * 1024;
/// Largest number of queued notifications leased and POSTed together. The
/// Server accepts an array and applies it in one pass, so batching turns a
/// streaming turn's many upserts into a handful of requests.
const MAX_BATCH_ITEMS: usize = 64;
/// Byte budget for one batched ingest POST (the Server caps the body at 32 MB;
/// stay well below it so a retry stays cheap).
const MAX_BATCH_BYTES: i64 = 4 * 1024 * 1024;

pub struct Delivery {
    state: Arc<StateStore>,
    tokens: Arc<TokenSource>,
    wake: Arc<Notify>,
    stopping: Arc<AtomicBool>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Serializes `enqueue_many` against the loop's empty-lease check:
    /// an enqueue that lands while the loop is deciding to park holds this
    /// lock, so the loop cannot miss the wakeup (a `notify_one` fired before
    /// `notified()` is registered would otherwise strand the row until the
    /// 500 ms poll timer).
    enqueue_lock: Arc<Mutex<()>>,
}

impl Delivery {
    pub fn new(state: Arc<StateStore>, tokens: Arc<TokenSource>) -> Arc<Self> {
        Arc::new(Self {
            state,
            tokens,
            wake: Arc::new(Notify::new()),
            stopping: Arc::new(AtomicBool::new(false)),
            task: Mutex::new(None),
            enqueue_lock: Arc::new(Mutex::new(())),
        })
    }

    pub async fn start(self: &Arc<Self>) {
        let mut guard = self.task.lock().await;
        if guard.as_ref().is_some_and(|handle| !handle.is_finished()) {
            return;
        }
        // A previous `stop` (or an idle window) may have left notifications
        // queued; clear the stop flag so the restarted loop drains them.
        self.stopping.store(false, Ordering::SeqCst);
        let state = self.state.clone();
        let tokens = self.tokens.clone();
        let wake = self.wake.clone();
        let stopping = self.stopping.clone();
        let enqueue_lock = self.enqueue_lock.clone();
        *guard = Some(tokio::spawn(async move {
            delivery_loop(state, tokens, wake, stopping, enqueue_lock).await;
        }));
    }

    pub async fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.wake.notify_waiters();
        if let Some(handle) = self.task.lock().await.take() {
            handle.abort();
        }
    }

    /// Enqueue one or more notifications. Returns an error when the queue is
    /// full so the caller can fall back to a direct send; the caller's error
    /// handling decides whether that fallback is acceptable.
    pub fn enqueue_many(&self, notifications: &[Value]) -> Result<(), ConnectorError> {
        if notifications.is_empty() {
            return Ok(());
        }
        // Synchronous API; never awaits a contended lock. When the delivery
        // loop holds the lock it is parked waiting for a notify, so the
        // `notify_one` below either stores a permit or wakes it — both paths
        // end with the new rows leased.
        let _guard = self.enqueue_lock.try_lock();
        let now = now_secs();
        for notification in notifications {
            // A streaming preview carries the whole text so far; only the newest
            // preview of an item matters. Replace the pending row in place so a
            // long turn does not queue one POST per delta behind itself.
            if is_streaming_preview(notification)
                && queue::replace_pending_item_upsert(
                    &self.state,
                    KIND,
                    notification,
                    MAX_QUEUE_BYTES,
                )?
            {
                continue;
            }
            let method = notification
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let key = format!("ingest:{}:{}", method, uuid::Uuid::new_v4());
            queue::enqueue(&self.state, KIND, notification, &key, now, MAX_QUEUE_BYTES)?;
        }
        self.wake.notify_one();
        Ok(())
    }

    /// Nudge the delivery loop after rows were written to the queue.
    pub fn wake(&self) {
        self.wake.notify_one();
    }
}

/// A streaming preview is a `timeline.itemUpsert` for an item that is still
/// running. Only the newest preview of an item is worth sending.
fn is_streaming_preview(notification: &Value) -> bool {
    if notification.get("method").and_then(Value::as_str) != Some("timeline.itemUpsert") {
        return false;
    }
    let item = notification.pointer("/params/item");
    let status = item
        .and_then(|value| value.get("status"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let streaming = item
        .and_then(|value| value.pointer("/source/streaming"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    status == "running" || streaming
}

async fn delivery_loop(
    state: Arc<StateStore>,
    tokens: Arc<TokenSource>,
    wake: Arc<Notify>,
    stopping: Arc<AtomicBool>,
    enqueue_lock: Arc<Mutex<()>>,
) {
    let reporter = IngestReporter::new(tokens);
    while !stopping.load(Ordering::SeqCst) {
        let now = now_secs();
        let leased =
            queue::lease_batch(&state, now, MAX_BATCH_ITEMS, MAX_BATCH_BYTES, LEASE_SECONDS);
        match leased {
            Ok(batch) if batch.is_empty() => {
                // Re-check under the enqueue lock. `enqueue_many` never
                // blocks: if it holds the lock at this instant its rows are
                // already in the queue, so the re-check below finds them.
                let Ok(guard) = enqueue_lock.try_lock() else {
                    continue;
                };
                let recheck = queue::lease_batch(
                    &state,
                    now_secs(),
                    MAX_BATCH_ITEMS,
                    MAX_BATCH_BYTES,
                    LEASE_SECONDS,
                );
                match recheck {
                    Ok(batch) if batch.is_empty() => {
                        // Register the notification before releasing the
                        // lock, then wait without holding it: a `notify_one`
                        // from an enqueue after this point is either stored
                        // as a permit or seen by the pending waiter.
                        let notified = wake.notified();
                        tokio::pin!(notified);
                        let _ = futures_util::poll!(&mut notified);
                        // Drop the lock before parking. Parking while holding
                        // it would make an enqueue's `try_lock` fail; the
                        // `notify_one` still fires, and a wakeup with no
                        // interleaved enqueue must not loop forever on an
                        // empty re-check.
                        drop(guard);
                        tokio::select! {
                            _ = &mut notified => {}
                            _ = tokio::time::sleep(WAKE_POLL) => {}
                        }
                    }
                    Ok(batch) => {
                        drop(guard);
                        let items: Vec<queue::QueueItem> = batch
                            .into_iter()
                            .flat_map(split_oversized_timeline_sync)
                            .collect();
                        deliver_batch(&state, &reporter, &items).await;
                    }
                    Err(error) => {
                        drop(guard);
                        tracing::warn!(%error, "ingest delivery lease failed");
                        tokio::time::sleep(WAKE_POLL).await;
                    }
                }
            }
            Ok(batch) => {
                let items: Vec<queue::QueueItem> = batch
                    .into_iter()
                    .flat_map(split_oversized_timeline_sync)
                    .collect();
                deliver_batch(&state, &reporter, &items).await;
            }
            Err(error) => {
                tracing::warn!(%error, "ingest delivery lease failed");
                tokio::select! {
                    _ = wake.notified() => {}
                    _ = tokio::time::sleep(WAKE_POLL) => {}
                }
            }
        }
    }
}

/// Deliver leased items in one POST (or a few, if the batch is over the byte
/// budget). A single ingest POST carrying N notifications is applied by the
/// Server in one transaction per session instead of N round trips, which is
/// what keeps a streaming turn from queueing behind its own earlier deltas.
async fn deliver_batch(state: &StateStore, reporter: &IngestReporter, items: &[queue::QueueItem]) {
    for chunk in chunk_by_bytes(items, MAX_BATCH_BYTES) {
        if chunk.len() == 1 {
            deliver_one(state, reporter, &chunk[0]).await;
            continue;
        }
        let notifications: Vec<Value> = chunk.iter().map(|item| item.payload.clone()).collect();
        // A multi-notification body cannot reuse one row's key alone: the
        // Server stores the response under the key and replays it only for the
        // same request hash. Hash the exact bodies being sent so a retry of
        // the same rows reuses the key and replays the stored response, while
        // a chunk whose composition changed (a late row inserted in the range
        // after a rejection was requeued) gets a new key instead of a 409
        // idempotency_key_conflict.
        let mut batch_hasher = Sha256::new();
        batch_hasher.update(b"agentary.ingest.batch.v1");
        for item in chunk {
            batch_hasher.update((item.payload.to_string().len() as u64).to_be_bytes());
            batch_hasher.update(item.payload.to_string().as_bytes());
        }
        let batch_key = format!("batch:{:x}", batch_hasher.finalize());
        let result = reporter
            .post_notifications_batch(&notifications, Duration::from_secs(30), Some(&batch_key))
            .await;
        match result {
            Ok(outcome) if outcome.is_clean() => {
                for item in chunk {
                    acknowledge(state, item).await;
                }
            }
            // HTTP 409 `idempotency_key_conflict`: the server has a stored
            // response under this key for a *different* body (a key derived
            // from stale row identity, or a server row written before the
            // content-hashed key). The rows were not applied under this key,
            // so treat the chunk like a retryable rejection: re-enqueue each
            // row with a fresh per-row key instead of dropping it.
            Err(IngestError::Rejected(message)) if message.contains("idempotency_key_conflict") => {
                tracing::warn!(
                    chunk = chunk.len(),
                    "ingest batch idempotency conflict; re-enqueuing rows with fresh keys"
                );
                for item in chunk {
                    requeue_rejected(state, item).await;
                }
            }
            Ok(outcome) => {
                let rejected = outcome.rejected.len();
                tracing::warn!(
                    rejected,
                    total = chunk.len(),
                    "ingest batch partially rejected"
                );
                for (index, item) in chunk.iter().enumerate() {
                    // A rejection without an index rejects the whole batch: retry
                    // every row on its own rather than guessing which one failed.
                    let rejection = if outcome.whole_batch_rejected {
                        outcome.rejected.first().map(|entry| &entry.rejection)
                    } else {
                        outcome
                            .rejected
                            .iter()
                            .find(|entry| entry.index == index)
                            .map(|entry| &entry.rejection)
                    };
                    match rejection {
                        None => acknowledge(state, item).await,
                        Some(rejection) if rejection.retryable => {
                            requeue_rejected(state, item).await;
                        }
                        Some(_) => {
                            let method = item
                                .payload
                                .get("method")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown");
                            tracing::warn!(
                                method,
                                "ingest notification permanently rejected; dropping"
                            );
                            let _ = queue::acknowledge(state, item.seq);
                        }
                    }
                }
            }
            Err(error) => {
                // The batch was not applied (or its outcome is unknown): retry
                // each row on its own so one poisoned payload cannot block the
                // rest of the batch.
                tracing::warn!(%error, "ingest batch delivery failed");
                for item in chunk {
                    deliver_one(state, reporter, item).await;
                }
            }
        }
    }
}

fn chunk_by_bytes(items: &[queue::QueueItem], max_bytes: i64) -> Vec<&[queue::QueueItem]> {
    let mut chunks = Vec::new();
    let mut start = 0;
    let mut used = 0i64;
    for (index, item) in items.iter().enumerate() {
        if index > start && used + item.payload_bytes > max_bytes {
            chunks.push(&items[start..index]);
            start = index;
            used = 0;
        }
        used += item.payload_bytes;
    }
    if start < items.len() {
        chunks.push(&items[start..]);
    }
    chunks
}

async fn acknowledge(state: &StateStore, item: &queue::QueueItem) {
    if let Err(error) = queue::acknowledge(state, item.seq) {
        tracing::warn!(%error, "ingest delivery acknowledge failed");
        queue::fail(
            state,
            item.seq,
            &format!("acknowledge failed: {error}"),
            now_secs() + retry_delay(item.attempts),
        )
        .ok();
    }
}

async fn requeue_rejected(state: &StateStore, item: &queue::QueueItem) {
    let method = item
        .payload
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    // The Server stored the rejection under this key. A fresh key is required
    // for the next attempt to be evaluated again.
    let _ = queue::acknowledge(state, item.seq);
    let fresh = format!("ingest:{}:{}", method, uuid::Uuid::new_v4());
    if let Err(error) = queue::enqueue(
        state,
        KIND,
        &item.payload,
        &fresh,
        now_secs(),
        MAX_QUEUE_BYTES,
    ) {
        tracing::warn!(%error, method, "ingest delivery re-enqueue failed");
    }
}

async fn deliver_one(state: &StateStore, reporter: &IngestReporter, item: &queue::QueueItem) {
    let method = item
        .payload
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let notifications = [item.payload.clone()];
    let result = reporter
        .post_notifications_with_key(
            &notifications,
            Duration::from_secs(30),
            Some(&item.idempotency_key),
        )
        .await;
    match result {
        Ok(()) => {
            tracing::debug!(%method, seq = item.seq, "ingest delivery accepted");
            acknowledge(state, item).await;
        }
        Err(IngestError::NotificationRejected { retryable, .. }) if retryable => {
            requeue_rejected(state, item).await;
        }
        Err(IngestError::NotificationRejected { .. }) => {
            tracing::warn!(
                method,
                "ingest delivery permanently rejected; dropping notification"
            );
            let _ = queue::acknowledge(state, item.seq);
        }
        Err(IngestError::Rejected(message)) if message.contains("HTTP 401") => {
            queue::fail(
                state,
                item.seq,
                &message,
                now_secs() + retry_delay(item.attempts),
            )
            .ok();
        }
        Err(IngestError::Rejected(message)) if message.contains("HTTP 413") => {
            tracing::warn!(method, %message, "ingest delivery rejected as too large; dropping notification");
            let _ = queue::acknowledge(state, item.seq);
        }
        Err(IngestError::Rejected(message)) => {
            tracing::warn!(method, %message, "ingest delivery permanently rejected; dropping notification");
            let _ = queue::acknowledge(state, item.seq);
        }
        Err(error) => {
            if item.attempts >= MAX_ATTEMPTS {
                tracing::warn!(
                    %error,
                    method,
                    attempts = item.attempts,
                    "ingest delivery failed; max attempts reached, dropping notification"
                );
                let _ = queue::acknowledge(state, item.seq);
                return;
            }
            tracing::warn!(%error, method, "ingest delivery failed; will retry");
            if let Err(queue_error) = queue::fail(
                state,
                item.seq,
                &error.to_string(),
                now_secs() + retry_delay(item.attempts),
            ) {
                tracing::warn!(%queue_error, "ingest delivery backoff update failed");
            }
        }
    }
}

/// Split a complete `timeline.sync` notification that is too large for one
/// POST into ordered chunks. Every chunk is sent as a plain upsert
/// (`complete: false`): the Server's `complete: true` path deletes any row not
/// present in the snapshot, so a chunk marked complete would wipe the rows
/// carried by the other chunks. Full delete-reconcile is skipped for split
/// syncs; the next unsplit full sync still reconciles. Non-timeline and
/// non-complete notifications pass through untouched.
fn split_oversized_timeline_sync(item: queue::QueueItem) -> Vec<queue::QueueItem> {
    if item.kind != KIND
        || item.payload.get("method").and_then(Value::as_str) != Some("timeline.sync")
        || item.payload["params"]
            .get("complete")
            .and_then(Value::as_bool)
            != Some(true)
        || item.payload_bytes as usize <= MAX_TIMELINE_SYNC_BYTES
    {
        return vec![item];
    }
    let Some(items) = item.payload["params"]
        .get("items")
        .and_then(Value::as_array)
    else {
        return vec![item];
    };
    if items.is_empty() {
        return vec![item];
    }
    let mut chunks: Vec<Vec<Value>> = Vec::new();
    let mut current: Vec<Value> = Vec::new();
    let mut current_bytes = 0usize;
    for entry in items {
        let entry_bytes = serde_json::to_string(entry)
            .map(|text| text.len())
            .unwrap_or(0);
        if !current.is_empty() && current_bytes + entry_bytes > MAX_TIMELINE_SYNC_BYTES {
            chunks.push(std::mem::take(&mut current));
            current_bytes = 0;
        }
        current_bytes += entry_bytes;
        current.push(entry.clone());
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
        .into_iter()
        .enumerate()
        .map(|(index, chunk)| {
            let mut params = item.payload["params"].clone();
            params["items"] = json!(chunk);
            // Never mark a chunk complete: the Server deletes rows missing
            // from a complete snapshot.
            params["complete"] = json!(false);
            let mut split = item.clone();
            split.payload = json!({"method": "timeline.sync", "params": params});
            split.idempotency_key = format!("{}:chunk{}", item.idempotency_key, index);
            split.payload_bytes = split.payload.to_string().len() as i64;
            split
        })
        .collect()
}

fn retry_delay(attempts: i64) -> i64 {
    let exponent = (attempts.max(1) - 1).min(5) as u32;
    let delay = RETRY_INITIAL
        .saturating_mul(1u32 << exponent)
        .min(RETRY_MAX);
    delay.as_secs() as i64
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// Serialize one notification for the delivery queue.
pub fn notification_envelope(method: &str, params: Value) -> Value {
    json!({"method": method, "params": params})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_delay_is_bounded() {
        assert_eq!(retry_delay(1), 2);
        assert_eq!(retry_delay(2), 4);
        assert_eq!(retry_delay(100), 60);
    }

    fn queue_item(payload: Value) -> queue::QueueItem {
        let payload_bytes = serde_json::to_string(&payload)
            .map(|text| text.len() as i64)
            .unwrap_or(0);
        queue::QueueItem {
            seq: 1,
            idempotency_key: "ingest:timeline.sync:test".into(),
            kind: KIND.into(),
            payload,
            payload_bytes,
            attempts: 1,
        }
    }

    #[test]
    fn oversized_complete_timeline_sync_splits_into_non_complete_chunks() {
        let big = "x".repeat(MAX_TIMELINE_SYNC_BYTES / 3 + 1024);
        let items: Vec<Value> = (0..4)
            .map(|index| json!({"id": format!("item_{index}"), "content": {"text": big}}))
            .collect();
        let item = queue_item(json!({"method": "timeline.sync", "params": {
            "sessionId": "sess", "runtime": "claude", "complete": true, "items": items,
        }}));
        assert!(item.payload_bytes as usize > MAX_TIMELINE_SYNC_BYTES);
        let chunks = split_oversized_timeline_sync(item);
        assert!(chunks.len() > 1);
        for (index, chunk) in chunks.iter().enumerate() {
            let params = &chunk.payload["params"];
            let complete = params
                .get("complete")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            assert!(!complete, "chunk {index} must not be complete");
            assert!(chunk.payload_bytes as usize <= MAX_TIMELINE_SYNC_BYTES);
        }
        let total: usize = chunks
            .iter()
            .map(|chunk| chunk.payload["params"]["items"].as_array().unwrap().len())
            .sum();
        assert_eq!(total, 4);
    }

    #[test]
    fn small_timeline_sync_passes_through_untouched() {
        let item = queue_item(json!({"method": "timeline.sync", "params": {
            "sessionId": "sess", "complete": true,
            "items": [{"id": "item_0", "content": {"text": "hi"}}],
        }}));
        let chunks = split_oversized_timeline_sync(item.clone());
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].payload, item.payload);
    }

    #[test]
    fn streaming_preview_is_recognized_but_final_and_other_methods_are_not() {
        let running = json!({"method": "timeline.itemUpsert", "params": {
            "sessionId": "sess", "item": {"id": "a", "status": "running"},
        }});
        let done = json!({"method": "timeline.itemUpsert", "params": {
            "sessionId": "sess", "item": {"id": "a", "status": "done"},
        }});
        let streaming_flag = json!({"method": "timeline.itemUpsert", "params": {
            "sessionId": "sess", "item": {"id": "a", "status": "done", "source": {"streaming": true}},
        }});
        let state = json!({"method": "session.state.updated", "params": {}});
        assert!(is_streaming_preview(&running));
        assert!(is_streaming_preview(&streaming_flag));
        assert!(!is_streaming_preview(&done));
        assert!(!is_streaming_preview(&state));
    }

    #[test]
    fn chunk_by_bytes_keeps_order_and_splits_on_budget() {
        let mut items: Vec<queue::QueueItem> = (0..5)
            .map(|index| {
                let mut item = queue_item(json!({"n": index}));
                item.seq = index + 1;
                item.payload_bytes = 100;
                item
            })
            .collect();
        items[0].payload_bytes = 100;
        let chunks = chunk_by_bytes(&items, 250);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].len(), 2);
        assert_eq!(chunks[1].len(), 2);
        assert_eq!(chunks[2].len(), 1);
        assert_eq!(chunks.iter().map(|chunk| chunk.len()).sum::<usize>(), 5);
    }
}
