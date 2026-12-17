//! Native ACP (Agent Client Protocol) client over stdio.
//!
//! Used by the `raccoon` and `antigravity` runtime adapters. ACP messages are
//! newline-delimited JSON-RPC; the client owns one child process per runtime
//! instance and routes concurrent requests by id.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, Mutex};

#[derive(Debug, Clone)]
pub struct AcpError {
    pub code: String,
    pub message: String,
}

impl AcpError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

type Pending = Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value, AcpError>>>>>;

pub struct AcpClient {
    stdin: Mutex<ChildStdin>,
    child: Mutex<Child>,
    pending: Pending,
    updates: Arc<Mutex<HashMap<String, Vec<Value>>>>,
    next_id: AtomicU64,
}

impl AcpClient {
    pub async fn spawn(
        program: &str,
        args: &[String],
        env: &HashMap<String, String>,
        cwd: Option<&str>,
    ) -> Result<Arc<Self>, AcpError> {
        let mut command = Command::new(program);
        command
            .args(args)
            .env_remove("LD_LIBRARY_PATH")
            .env_remove("LD_PRELOAD")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in env {
            command.env(key, value);
        }
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        let mut child = command.spawn().map_err(|error| {
            AcpError::new(
                "agent_unavailable",
                format!("failed to start {program}: {error}"),
            )
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AcpError::new("agent_unavailable", "ACP stdin unavailable"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AcpError::new("agent_unavailable", "ACP stdout unavailable"))?;
        let stderr = child.stderr.take();
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let updates: Arc<Mutex<HashMap<String, Vec<Value>>>> = Arc::new(Mutex::new(HashMap::new()));
        let reader_pending = pending.clone();
        let reader_updates = updates.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if value.get("method").and_then(Value::as_str) == Some("session/update")
                    && value.get("id").is_none()
                {
                    if let Some(params) = value.get("params") {
                        if let Some(session_id) = params.get("sessionId").and_then(Value::as_str) {
                            let update = params.get("update").cloned().unwrap_or(Value::Null);
                            reader_updates
                                .lock()
                                .await
                                .entry(session_id.to_string())
                                .or_default()
                                .push(update);
                        }
                    }
                    continue;
                }
                if let Some(id) = value.get("id").cloned() {
                    // Agent -> client request.
                    if value.get("method").is_some() {
                        continue;
                    }
                    let key = id
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| id.to_string());
                    let responder = reader_pending.lock().await.remove(&key);
                    if let Some(responder) = responder {
                        let result = if let Some(error) = value.get("error") {
                            let code = error
                                .get("code")
                                .and_then(Value::as_i64)
                                .map(|value| value.to_string())
                                .unwrap_or_else(|| "agent_error".to_string());
                            let message = error
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("ACP request failed")
                                .to_string();
                            Err(AcpError::new(code, message))
                        } else {
                            Ok(value.get("result").cloned().unwrap_or(Value::Null))
                        };
                        let _ = responder.send(result);
                    }
                }
            }
            let mut map = reader_pending.lock().await;
            for (_, responder) in map.drain() {
                let _ = responder.send(Err(AcpError::new("agent_exited", "ACP agent exited")));
            }
        });
        if let Some(stderr) = stderr {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!(target: "aa_connector::acp", "{line}");
                }
            });
        }
        Ok(Arc::new(Self {
            stdin: Mutex::new(stdin),
            child: Mutex::new(child),
            pending,
            updates,
            next_id: AtomicU64::new(1),
        }))
    }

    async fn send(&self, value: &Value) -> Result<(), AcpError> {
        let mut stdin = self.stdin.lock().await;
        let line = format!("{value}\n");
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|error| AcpError::new("agent_exited", error.to_string()))?;
        stdin
            .flush()
            .await
            .map_err(|error| AcpError::new("agent_exited", error.to_string()))
    }

    pub async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AcpError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let key = id.to_string();
        let (responder, receiver) = oneshot::channel();
        self.pending.lock().await.insert(key.clone(), responder);
        let payload = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Err(error) = self.send(&payload).await {
            self.pending.lock().await.remove(&key);
            return Err(error);
        }
        match tokio::time::timeout(timeout, receiver).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(AcpError::new("agent_exited", "ACP response channel closed")),
            Err(_) => {
                self.pending.lock().await.remove(&key);
                Err(AcpError::new(
                    "agent_timeout",
                    format!("{method} timed out"),
                ))
            }
        }
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<(), AcpError> {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
            .await
    }

    pub async fn initialize(&self) -> Result<Value, AcpError> {
        self.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "elicitation": {"form": {}},
                    "session": {"configOptions": {"boolean": {}}}
                },
                "clientInfo": {"name": "agents-anywhere", "version": "3"}
            }),
            Duration::from_secs(20),
        )
        .await
    }

    pub async fn new_session(&self, cwd: &str, meta: Value) -> Result<Value, AcpError> {
        self.request(
            "session/new",
            json!({
                "cwd": cwd,
                "mcpServers": [],
                "_meta": meta,
            }),
            Duration::from_secs(30),
        )
        .await
    }

    pub async fn prompt(
        &self,
        session_id: &str,
        text: &str,
        client_message_id: Option<&str>,
    ) -> Result<Value, AcpError> {
        let mut params = json!({
            "sessionId": session_id,
            "prompt": [{"type": "text", "text": text}],
        });
        if let Some(client_message_id) = client_message_id {
            params["_meta"] = json!({"aa": {"clientMessageId": client_message_id}});
        }
        self.request("session/prompt", params, Duration::from_secs(3600))
            .await
    }

    pub async fn cancel(&self, session_id: &str) -> Result<(), AcpError> {
        self.notify("session/cancel", json!({"sessionId": session_id}))
            .await
    }

    pub async fn set_config_option(
        &self,
        session_id: &str,
        config_id: &str,
        value: Value,
    ) -> Result<Value, AcpError> {
        self.request(
            "session/set_config_option",
            json!({"sessionId": session_id, "configId": config_id, "value": value}),
            Duration::from_secs(15),
        )
        .await
    }

    pub async fn drain_updates(&self, session_id: &str) -> Vec<Value> {
        self.updates
            .lock()
            .await
            .remove(session_id)
            .unwrap_or_default()
    }

    pub async fn shutdown(&self) {
        let mut child = self.child.lock().await;
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
}
