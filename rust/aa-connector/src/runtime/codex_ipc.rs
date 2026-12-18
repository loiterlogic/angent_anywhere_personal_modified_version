//! Client for the Codex IPC owner/follower protocol.
//!
//! Codex Desktop (and the IDE extension) coordinate thread ownership over a
//! length-prefixed JSON socket at `$CODEX_HOME/ipc/ipc.sock`. A thread opened
//! by the desktop holds a writer lock, so a second app-server cannot resume it
//! (`thread ... already has an active writer`). A follower instead asks the
//! router who owns the thread, announces that it follows it, receives
//! `conversationState` snapshots/patches and drives the thread through
//! `thread-follower-*` requests answered by the owner.
//!
//! This module only implements the wire protocol. Projection of the owner's
//! state into runtime notifications lives in `codex.rs`.

use super::RuntimeFailure;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot, Mutex, RwLock};

const MAX_FRAME_BYTES: usize = 256 * 1024 * 1024;
const RECONNECT_DELAY: Duration = Duration::from_secs(1);
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct IpcResponse {
    pub ok: bool,
    pub error: Option<String>,
    pub result: Value,
    pub handled_by: Option<String>,
}

#[derive(Debug, Clone)]
pub enum IpcEvent {
    Connected,
    Disconnected,
    Broadcast {
        method: String,
        params: Value,
        source: Option<String>,
    },
}

pub struct CodexIpc {
    path: std::path::PathBuf,
    writer: Mutex<Option<Arc<Mutex<OwnedWriteHalf>>>>,
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<IpcResponse>>>>,
    next_id: AtomicU64,
    client_id: RwLock<Option<String>>,
    events: mpsc::UnboundedSender<IpcEvent>,
    stopping: AtomicBool,
    task: Mutex<Option<tokio::task::AbortHandle>>,
}

/// Version table of the Codex IPC owner/follower protocol. Methods not listed
/// here use version 0.
pub fn method_version(method: &str) -> u32 {
    match method {
        "thread-stream-state-changed" => 13,
        "thread-stream-following-changed" => 1,
        "thread-stream-following-status-requested" => 1,
        "ipc-connection-reset" => 1,
        "thread-read-state-changed" => 3,
        "thread-archived" => 2,
        "thread-unarchived" => 1,
        "thread-owner-discovery" => 1,
        "thread-follower-start-turn" => 2,
        "thread-follower-load-complete-history" => 1,
        "thread-follower-compact-thread" => 1,
        "thread-follower-steer-turn" => 1,
        "thread-follower-interrupt-turn" => 4,
        "thread-follower-update-thread-settings" => 2,
        "thread-follower-update-daybreak" => 1,
        "thread-follower-read-model-settings" => 1,
        "thread-follower-edit-last-user-turn" => 2,
        "thread-follower-command-approval-decision" => 1,
        "thread-follower-file-approval-decision" => 1,
        "thread-follower-permissions-request-approval-response" => 1,
        "thread-follower-submit-user-input" => 1,
        "thread-follower-submit-mcp-server-elicitation-response" => 1,
        "thread-follower-set-queued-follow-ups-state" => 3,
        "thread-follower-remove-queued-message" => 1,
        "thread-follower-clear-queued-messages" => 1,
        "thread-queued-followups-changed" => 3,
        _ => 0,
    }
}

fn frame(payload: &Value) -> Result<Vec<u8>, RuntimeFailure> {
    let bytes = serde_json::to_vec(payload).map_err(|error| {
        RuntimeFailure::new(
            "codex_ipc_error",
            format!("无法编码 Codex IPC 消息：{error}"),
        )
    })?;
    if bytes.is_empty() || bytes.len() > MAX_FRAME_BYTES {
        return Err(RuntimeFailure::new(
            "codex_ipc_error",
            "Codex IPC 消息大小无效",
        ));
    }
    let mut output = Vec::with_capacity(bytes.len() + 4);
    output.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    output.extend_from_slice(&bytes);
    Ok(output)
}

impl CodexIpc {
    pub async fn start(home: &Path) -> (Arc<Self>, mpsc::UnboundedReceiver<IpcEvent>) {
        let (events, receiver) = mpsc::unbounded_channel();
        let ipc = Arc::new(Self {
            path: home.join("ipc").join("ipc.sock"),
            writer: Mutex::new(None),
            pending: Arc::new(Mutex::new(HashMap::new())),
            next_id: AtomicU64::new(1),
            client_id: RwLock::new(None),
            events,
            stopping: AtomicBool::new(false),
            task: Mutex::new(None),
        });
        let task_ipc = ipc.clone();
        let handle = tokio::spawn(async move {
            task_ipc.run().await;
        });
        *ipc.task.lock().await = Some(handle.abort_handle());
        (ipc, receiver)
    }

    pub async fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(task) = self.task.lock().await.take() {
            task.abort();
        }
        *self.writer.lock().await = None;
        self.fail_pending("stopped");
    }

    pub async fn client_id(&self) -> Option<String> {
        self.client_id.read().await.clone()
    }

    pub fn socket_path(&self) -> &Path {
        &self.path
    }

    fn fail_pending(&self, reason: &str) {
        let pending = self.pending.clone();
        let reason = reason.to_string();
        tokio::spawn(async move {
            let mut pending = pending.lock().await;
            for (_, sender) in pending.drain() {
                let _ = sender.send(IpcResponse {
                    ok: false,
                    error: Some(reason.clone()),
                    result: Value::Null,
                    handled_by: None,
                });
            }
        });
    }

    async fn run(self: Arc<Self>) {
        while !self.stopping.load(Ordering::SeqCst) {
            let stream = match UnixStream::connect(&self.path).await {
                Ok(stream) => stream,
                Err(_) => {
                    tokio::time::sleep(RECONNECT_DELAY).await;
                    continue;
                }
            };
            let (read_half, write_half) = stream.into_split();
            let writer = Arc::new(Mutex::new(write_half));
            *self.writer.lock().await = Some(writer.clone());
            let reader = self.clone();
            let read_task = tokio::spawn(async move {
                reader.read_loop(read_half).await;
            });

            let initialized = match self
                .request_raw(
                    "initialize",
                    json!({"clientType": "agents-anywhere"}),
                    None,
                    INITIALIZE_TIMEOUT,
                    "initializing-client",
                )
                .await
            {
                Ok(response) if response.ok => {
                    let client_id = response
                        .result
                        .get("clientId")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    match client_id {
                        Some(client_id) => {
                            *self.client_id.write().await = Some(client_id);
                            true
                        }
                        None => false,
                    }
                }
                _ => false,
            };
            if initialized {
                let _ = self.events.send(IpcEvent::Connected);
                let _ = read_task.await;
            } else {
                read_task.abort();
            }

            *self.writer.lock().await = None;
            *self.client_id.write().await = None;
            self.fail_pending("connection-closed");
            let _ = self.events.send(IpcEvent::Disconnected);
            if !self.stopping.load(Ordering::SeqCst) {
                tokio::time::sleep(RECONNECT_DELAY).await;
            }
        }
    }

    async fn read_loop(self: Arc<Self>, mut read_half: tokio::net::unix::OwnedReadHalf) {
        let mut buffer: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 65536];
        loop {
            let read = match read_half.read(&mut chunk).await {
                Ok(0) | Err(_) => return,
                Ok(read) => read,
            };
            buffer.extend_from_slice(&chunk[..read]);
            loop {
                if buffer.len() < 4 {
                    break;
                }
                let length =
                    u32::from_le_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]) as usize;
                if length == 0 || length > MAX_FRAME_BYTES {
                    return;
                }
                if buffer.len() < 4 + length {
                    break;
                }
                let payload: Vec<u8> = buffer[4..4 + length].to_vec();
                buffer.drain(..4 + length);
                let Ok(message) = serde_json::from_slice::<Value>(&payload) else {
                    continue;
                };
                self.dispatch(message).await;
            }
        }
    }

    async fn dispatch(&self, message: Value) {
        match message.get("type").and_then(Value::as_str) {
            Some("response") => {
                let Some(request_id) = message.get("requestId").and_then(Value::as_str) else {
                    return;
                };
                let sender = self.pending.lock().await.remove(request_id);
                if let Some(sender) = sender {
                    let ok = message.get("resultType").and_then(Value::as_str) == Some("success");
                    let _ = sender.send(IpcResponse {
                        ok,
                        error: message
                            .get("error")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        result: message.get("result").cloned().unwrap_or(Value::Null),
                        handled_by: message
                            .get("handledByClientId")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    });
                }
            }
            Some("broadcast") => {
                let method = message
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let _ = self.events.send(IpcEvent::Broadcast {
                    method,
                    params: message.get("params").cloned().unwrap_or(Value::Null),
                    source: message
                        .get("sourceClientId")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                });
            }
            _ => {}
        }
    }

    async fn write_message(&self, message: &Value) -> Result<(), RuntimeFailure> {
        let writer = self
            .writer
            .lock()
            .await
            .clone()
            .ok_or_else(|| RuntimeFailure::new("codex_ipc_offline", "Codex IPC 未连接"))?;
        let bytes = frame(message)?;
        let mut writer = writer.lock().await;
        writer.write_all(&bytes).await.map_err(|error| {
            RuntimeFailure::new("codex_ipc_offline", format!("写入 Codex IPC 失败：{error}"))
        })?;
        writer.flush().await.map_err(|error| {
            RuntimeFailure::new("codex_ipc_offline", format!("刷新 Codex IPC 失败：{error}"))
        })
    }

    async fn request_raw(
        &self,
        method: &str,
        params: Value,
        target: Option<String>,
        timeout: Duration,
        source: &str,
    ) -> Result<IpcResponse, RuntimeFailure> {
        let request_id = format!("aa-{}", self.next_id.fetch_add(1, Ordering::SeqCst));
        let message = json!({
            "type": "request",
            "requestId": request_id,
            "sourceClientId": source,
            "version": method_version(method),
            "method": method,
            "params": params,
            "targetClientId": target,
            "hostId": null,
            "timeoutMs": timeout.as_millis() as u64,
        });
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().await.insert(request_id.clone(), sender);
        if let Err(error) = self.write_message(&message).await {
            self.pending.lock().await.remove(&request_id);
            return Err(error);
        }
        match tokio::time::timeout(timeout, receiver).await {
            Ok(Ok(response)) => Ok(response),
            Ok(Err(_)) => Err(RuntimeFailure::new(
                "codex_ipc_offline",
                "Codex IPC 连接已关闭",
            )),
            Err(_) => {
                self.pending.lock().await.remove(&request_id);
                Err(RuntimeFailure::new(
                    "codex_ipc_timeout",
                    format!("Codex IPC 请求超时（{method}）"),
                ))
            }
        }
    }

    pub async fn request(
        &self,
        method: &str,
        params: Value,
        target: Option<String>,
        timeout: Duration,
    ) -> Result<IpcResponse, RuntimeFailure> {
        let source = self
            .client_id
            .read()
            .await
            .clone()
            .unwrap_or_else(|| "initializing-client".to_string());
        self.request_raw(method, params, target, timeout, &source)
            .await
    }

    pub async fn broadcast(
        &self,
        method: &str,
        params: Value,
        target: Option<String>,
    ) -> Result<(), RuntimeFailure> {
        let source = self
            .client_id
            .read()
            .await
            .clone()
            .unwrap_or_else(|| "initializing-client".to_string());
        self.write_message(&json!({
            "type": "broadcast",
            "method": method,
            "sourceClientId": source,
            "targetClientIds": target.map(|target| vec![target]),
            "params": params,
            "version": method_version(method),
        }))
        .await
    }
}
