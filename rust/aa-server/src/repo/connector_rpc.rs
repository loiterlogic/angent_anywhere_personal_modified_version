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
        let mut connections = self.connections.lock().await;
        if let Some(existing) = connections.get(connector_id) {
            if !existing.is_closed() && existing.is_ready() {
                return Err(ConnectorRpcError::Duplicate);
            }
            existing.close();
            let _ = existing
                .sender
                .send(ConnectorOutbound::Close {
                    code: 1012,
                    reason: "connector reconnected".to_string(),
                })
                .await;
        }
        let id = format!("cnx_{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let connection = Arc::new(ConnectorConnection::new(
            connector_id.to_string(),
            id,
            sender,
            now_ms(),
        ));
        connections.insert(connector_id.to_string(), connection.clone());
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
        let mut connections = self.connections.lock().await;
        match connections.get(&connection.connector_id) {
            Some(current) if Arc::ptr_eq(current, connection) => {
                connections.remove(&connection.connector_id);
                true
            }
            _ => false,
        }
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
        if connection
            .sender
            .send(ConnectorOutbound::Text(frame.to_string()))
            .await
            .is_err()
        {
            connection.pending.lock().await.remove(&request_id);
            return Err(ConnectorRpcError::Offline);
        }
        let response = match tokio::time::timeout(timeout, receiver).await {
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
                let _ = connection
                    .sender
                    .send(ConnectorOutbound::Close {
                        code: 1012,
                        reason: "connector heartbeat timed out".to_string(),
                    })
                    .await;
                dropped.push(connection);
            }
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
