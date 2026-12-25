//! In-process Connector WebSocket registry.
//!
//! The Rust server owns the authenticated connector WebSocket at
//! `/api/v2/connector/ws`. Each connector has at most one live connection; the
//! registry sends JSON-RPC requests to it and matches the response frames.
//! Notifications and HTTP ingest share the same `IngestRequest` handling.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, Mutex};

use crate::error::ApiError;

#[derive(Debug, Clone)]
pub enum ConnectorOutbound {
    Text(String),
    Pong(Vec<u8>),
    Close { code: u16, reason: String },
}

#[derive(Debug, thiserror::Error)]
pub enum ConnectorRpcError {
    #[error("connector is offline")]
    Offline,
    #[error("connector is already connected")]
    Duplicate,
    #[error("connector RPC timed out")]
    Timeout,
    #[error("connector RPC failed: {message}")]
    Remote { code: String, message: String },
    #[error("{0}")]
    OfflineReason(String),
}

impl ConnectorRpcError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Offline | Self::OfflineReason(_) => "connector_offline",
            Self::Duplicate => "connector_already_connected",
            Self::Timeout => "connector_timeout",
            Self::Remote { .. } => "connector_error",
        }
    }
}

pub struct ConnectorConnection {
    pub connector_id: String,
    pub connection_id: String,
    pub sender: mpsc::Sender<ConnectorOutbound>,
    pub pending: Mutex<HashMap<String, oneshot::Sender<Value>>>,
    last_seen_ms: AtomicU64,
    ready: AtomicU64,
    closed: AtomicU64,
}

impl ConnectorConnection {
    fn new(
        connector_id: String,
        connection_id: String,
        sender: mpsc::Sender<ConnectorOutbound>,
        now_ms: u64,
    ) -> Self {
        Self {
            connector_id,
            connection_id,
            sender,
            pending: Mutex::new(HashMap::new()),
            last_seen_ms: AtomicU64::new(now_ms),
            ready: AtomicU64::new(0),
            closed: AtomicU64::new(0),
        }
    }

    pub fn touch(&self, now_ms: u64) {
        self.last_seen_ms.store(now_ms, Ordering::Relaxed);
    }

    pub fn mark_ready(&self) {
        self.ready.store(1, Ordering::Release);
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire) == 1 && self.closed.load(Ordering::Acquire) == 0
    }

    pub fn last_seen_ms(&self) -> u64 {
        self.last_seen_ms.load(Ordering::Relaxed)
    }

    pub fn close(&self) {
        self.closed.store(1, Ordering::Release);
    }

    /// Wake every pending RPC waiter with `Offline` by dropping its channel.
    pub async fn fail_pending(&self) {
        self.pending.lock().await.clear();
    }

    /// Best-effort close frame without waiting for a stalled outbound queue.
    fn try_close(&self, code: u16, reason: &str) {
        let _ = self.sender.try_send(ConnectorOutbound::Close {
            code,
            reason: reason.to_string(),
        });
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire) == 1
    }
}

type ConnectionMap = Arc<Mutex<HashMap<String, Arc<ConnectorConnection>>>>;

#[derive(Clone)]
pub struct ConnectorRegistry {
    connections: ConnectionMap,
    next_id: Arc<AtomicU64>,
    heartbeat_timeout_ms: u64,
}

impl Default for ConnectorRegistry {
    fn default() -> Self {
        Self::new(Duration::from_secs(60))
    }
}

impl ConnectorRegistry {
    pub fn new(heartbeat_timeout: Duration) -> Self {
        Self {
            connections: Arc::new(Mutex::new(HashMap::new())),
            next_id: Arc::new(AtomicU64::new(1)),
            heartbeat_timeout_ms: heartbeat_timeout.as_millis().max(1) as u64,
        }
    }

    pub fn heartbeat_timeout(&self) -> Duration {
        Duration::from_millis(self.heartbeat_timeout_ms)
    }

    pub fn heartbeat_timeout_secs(&self) -> f64 {
        self.heartbeat_timeout_ms as f64 / 1000.0
    }

    pub async fn register(
        &self,
        connector_id: &str,
        sender: mpsc::Sender<ConnectorOutbound>,
    ) -> Result<Arc<ConnectorConnection>, ConnectorRpcError> {
        let replaced = {
            let mut connections = self.connections.lock().await;
            if let Some(existing) = connections.get(connector_id) {
                if !existing.is_closed() && existing.is_ready() {
                    return Err(ConnectorRpcError::Duplicate);
                }
                existing.close();
                connections.remove(connector_id)
            } else {
                None
            }
        };
        if let Some(existing) = replaced {
            // Drop waiters and send a best-effort close outside the registry
            // lock: a stalled outbound queue must not block new connections.
            existing.fail_pending().await;
            existing.try_close(1012, "connector reconnected");
        }
        let connection = {
            let mut connections = self.connections.lock().await;
            if connections
                .get(connector_id)
                .is_some_and(|current| !current.is_closed())
            {
                return Err(ConnectorRpcError::Duplicate);
            }
            let id = format!("cnx_{}", self.next_id.fetch_add(1, Ordering::Relaxed));
            let connection = Arc::new(ConnectorConnection::new(
                connector_id.to_string(),
                id,
                sender,
                now_ms(),
            ));
            connections.insert(connector_id.to_string(), connection.clone());
            connection
        };
        Ok(connection)
    }

    pub async fn mark_ready(&self, connection: &Arc<ConnectorConnection>) -> bool {
        let connections = self.connections.lock().await;
        match connections.get(&connection.connector_id) {
            Some(current) if Arc::ptr_eq(current, connection) && !connection.is_closed() => {
                connection.mark_ready();
                true
            }
            _ => false,
        }
    }

    pub async fn unregister(&self, connection: &Arc<ConnectorConnection>) -> bool {
        connection.close();
        let removed = {
            let mut connections = self.connections.lock().await;
            match connections.get(&connection.connector_id) {
                Some(current) if Arc::ptr_eq(current, connection) => {
                    connections.remove(&connection.connector_id);
                    true
                }
                _ => false,
            }
        };
        connection.fail_pending().await;
        removed
    }

    pub async fn resolve_response(&self, connector_id: &str, message: &Value) {
        let connection = {
            let connections = self.connections.lock().await;
            connections.get(connector_id).cloned()
        };
        let Some(connection) = connection else {
            return;
        };
        let Some(request_id) = message.get("id").and_then(Value::as_str) else {
            return;
        };
        let waiter = connection.pending.lock().await.remove(request_id);
        if let Some(waiter) = waiter {
            let _ = waiter.send(message.clone());
        }
    }

    pub async fn is_online(&self, connector_id: &str) -> bool {
        let connections = self.connections.lock().await;
        connections
            .get(connector_id)
            .is_some_and(|connection| connection.is_ready())
    }

    pub async fn connection_for(&self, connector_id: &str) -> Option<Arc<ConnectorConnection>> {
        let connections = self.connections.lock().await;
        connections
            .get(connector_id)
            .filter(|connection| connection.is_ready())
            .cloned()
    }

    pub async fn send_request(
        &self,
        connector_id: &str,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, ConnectorRpcError> {
        let deadline = tokio::time::Instant::now() + timeout;
        let connection = self
            .connection_for(connector_id)
            .await
            .ok_or(ConnectorRpcError::Offline)?;
        let request_id = format!("rpc_{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let (sender, receiver) = oneshot::channel::<Value>();
        connection
            .pending
            .lock()
            .await
            .insert(request_id.clone(), sender);
        let frame = json!({
            "type": "request",
            "id": request_id,
            "method": method,
            "params": params,
        });
        let sent = tokio::time::timeout_at(
            deadline,
            connection
                .sender
                .send(ConnectorOutbound::Text(frame.to_string())),
        )
        .await;
        match sent {
            Ok(Ok(())) => {}
            Ok(Err(_)) => {
                connection.pending.lock().await.remove(&request_id);
                return Err(ConnectorRpcError::Offline);
            }
            Err(_) => {
                connection.pending.lock().await.remove(&request_id);
                return Err(ConnectorRpcError::Timeout);
            }
        }
        let response = match tokio::time::timeout_at(deadline, receiver).await {
            Ok(Ok(response)) => response,
            Ok(Err(_)) => return Err(ConnectorRpcError::Offline),
            Err(_) => {
                connection.pending.lock().await.remove(&request_id);
                return Err(ConnectorRpcError::Timeout);
            }
        };
        if response.get("ok").and_then(Value::as_bool) == Some(true) {
            Ok(response.get("result").cloned().unwrap_or(Value::Null))
        } else {
            let error = response.get("error").cloned().unwrap_or(Value::Null);
            Err(ConnectorRpcError::Remote {
                code: error
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("error")
                    .to_string(),
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("connector error")
                    .to_string(),
            })
        }
    }

    /// Drop connections whose last activity is older than the heartbeat timeout.
    pub async fn sweep_expired(&self) -> Vec<Arc<ConnectorConnection>> {
        let now = now_ms();
        let mut dropped = Vec::new();
        {
            let mut connections = self.connections.lock().await;
            let expired: Vec<String> = connections
                .iter()
                .filter(|(_, connection)| {
                    connection.is_ready()
                        && now.saturating_sub(connection.last_seen_ms()) > self.heartbeat_timeout_ms
                })
                .map(|(id, _)| id.clone())
                .collect();
            for connector_id in expired {
                if let Some(connection) = connections.remove(&connector_id) {
                    connection.close();
                    dropped.push(connection);
                }
            }
        }
        for connection in &dropped {
            connection.fail_pending().await;
            connection.try_close(1012, "connector heartbeat timed out");
        }
        dropped
    }

    pub async fn active_count(&self) -> usize {
        let connections = self.connections.lock().await;
        connections
            .values()
            .filter(|connection| connection.is_ready())
            .count()
    }
}

pub fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

fn now_ms() -> u64 {
    now_millis()
}

pub fn connection_refusal(error: &ConnectorRpcError) -> ApiError {
    let status = match error {
        ConnectorRpcError::Timeout => axum::http::StatusCode::GATEWAY_TIMEOUT,
        _ => axum::http::StatusCode::BAD_GATEWAY,
    };
    ApiError::coded(status, error.code(), &error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel() -> (
        mpsc::Sender<ConnectorOutbound>,
        mpsc::Receiver<ConnectorOutbound>,
    ) {
        mpsc::channel(4)
    }

    async fn ready_registry(
        capacity: usize,
    ) -> (
        ConnectorRegistry,
        Arc<ConnectorConnection>,
        mpsc::Receiver<ConnectorOutbound>,
    ) {
        let registry = ConnectorRegistry::new(Duration::from_secs(60));
        let (tx, rx) = mpsc::channel(capacity);
        let connection = registry.register("conn-1", tx).await.unwrap();
        assert!(registry.mark_ready(&connection).await);
        (registry, connection, rx)
    }

    #[tokio::test]
    async fn send_request_timeout_includes_waiting_for_capacity() {
        let (registry, _connection, _rx) = ready_registry(1).await;
        // The first frame fills the outbound channel and is never drained.
        registry
            .send_request("conn-1", "first", json!({}), Duration::from_millis(10))
            .await
            .unwrap_err();
        let started = tokio::time::Instant::now();
        let error = registry
            .send_request("conn-1", "second", json!({}), Duration::from_millis(50))
            .await
            .unwrap_err();
        assert!(matches!(error, ConnectorRpcError::Timeout));
        assert!(started.elapsed() < Duration::from_millis(500));
        assert!(registry.connection_for("conn-1").await.is_some());
    }

    #[tokio::test]
    async fn unregister_wakes_pending_waiters_immediately() {
        let (registry, connection, _rx) = ready_registry(4).await;
        let waiting = {
            let registry = registry.clone();
            tokio::spawn(async move {
                registry
                    .send_request("conn-1", "slow", json!({}), Duration::from_secs(30))
                    .await
            })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(registry.unregister(&connection).await);
        let result = tokio::time::timeout(Duration::from_secs(2), waiting)
            .await
            .expect("pending waiter was not woken");
        assert!(matches!(
            result.unwrap().unwrap_err(),
            ConnectorRpcError::Offline
        ));
    }

    #[tokio::test]
    async fn replacement_with_stalled_old_connection_does_not_block_registration() {
        let (registry, old, mut old_rx) = ready_registry(1).await;
        old.close();
        // Fill the old queue so a blocking close frame would wait forever.
        old.sender
            .try_send(ConnectorOutbound::Text("stalled".to_string()))
            .unwrap();
        let (new_tx, mut new_rx) = channel();
        let replacement = tokio::time::timeout(
            Duration::from_millis(200),
            registry.register("conn-1", new_tx),
        )
        .await
        .expect("registration waited for the old connection")
        .unwrap();
        assert_ne!(old.connection_id, replacement.connection_id);
        assert!(old.is_closed());
        assert!(new_rx.try_recv().is_err());
        assert!(old_rx.try_recv().is_ok());
    }
}
