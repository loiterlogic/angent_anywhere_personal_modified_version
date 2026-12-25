//! In-process broadcast hub. PostgreSQL remains the sole authority: hints only
//! wake subscribers, which then read committed rows.

use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::broadcast;

#[derive(Debug, Clone)]
pub enum HubEvent {
    /// A committed session revision. `item_ids` lists timeline items changed in
    /// the same transaction (or is empty for a metadata-only change).
    SessionCommitted {
        user_id: String,
        session_id: String,
        seq: i64,
        item_ids: Vec<String>,
    },
    /// A non-durable RuntimeLive notice changed. Subscribers answer by reading
    /// the notice projection; this never advances a session sequence.
    RuntimeNoticeChanged {
        user_id: String,
        session_id: String,
        notice_id: String,
    },
    /// The Server-owned message queue changed. Subscribers answer by reading
    /// the whole queue projection; this is live state and does not advance the
    /// durable session sequence.
    SessionQueueChanged { user_id: String, session_id: String },
    /// A live Connector projection (capabilities, catalog, planning, goal)
    /// was persisted. Subscribers read the stored payload and push its typed
    /// event without advancing the durable session sequence.
    RuntimeProjectionChanged {
        user_id: String,
        session_id: String,
        kind: String,
    },
    /// Live context usage (`session.usage.updated`) was persisted for a
    /// session. Subscribers read the stored snapshot and push
    /// `runtime.usage.updated`; no durable session sequence advances.
    RuntimeUsageChanged { user_id: String, session_id: String },
}

#[derive(Debug)]
pub struct Hub {
    sender: broadcast::Sender<HubEvent>,
    /// Bumped on every published hint. Shared snapshot caches compare this to
    /// avoid serving a snapshot built before a commit they have not seen.
    epoch: AtomicU64,
    pub lagged_total: AtomicU64,
    pub emitted_total: AtomicU64,
    pub ws_connections: AtomicU64,
    pub ws_bytes_sent: AtomicU64,
}

impl Hub {
    pub fn new(capacity: usize) -> Arc<Self> {
        let (sender, _) = broadcast::channel(capacity.max(16));
        Arc::new(Self {
            sender,
            epoch: AtomicU64::new(0),
            lagged_total: AtomicU64::new(0),
            emitted_total: AtomicU64::new(0),
            ws_connections: AtomicU64::new(0),
            ws_bytes_sent: AtomicU64::new(0),
        })
    }

    pub fn publish(&self, event: HubEvent) {
        self.epoch.fetch_add(1, Ordering::Release);
        self.emitted_total.fetch_add(1, Ordering::Relaxed);
        let _ = self.sender.send(event);
    }

    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<HubEvent> {
        self.sender.subscribe()
    }

    pub fn subscriber_count(&self) -> usize {
        self.sender.receiver_count()
    }

    pub fn record_lag(&self) {
        self.lagged_total.fetch_add(1, Ordering::Relaxed);
    }

    pub fn add_connection(&self) {
        self.ws_connections.fetch_add(1, Ordering::Relaxed);
    }

    #[allow(deprecated)]
    pub fn remove_connection(&self) {
        let _ = self
            .ws_connections
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                Some(value.saturating_sub(1))
            });
    }

    pub fn record_bytes(&self, bytes: usize) {
        self.ws_bytes_sent
            .fetch_add(bytes as u64, Ordering::Relaxed);
    }
}

/// Event payloads are serialized once per subscriber; this helper keeps the
/// JSON compact like the Python server's `separators=(",", ":")`.
pub fn encode_json(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "{}".to_string())
}
