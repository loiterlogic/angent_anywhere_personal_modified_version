//! Native ACP (Agent Client Protocol) client over stdio.
//!
//! Used by the `dsh` runtime adapter. ACP messages are
//! newline-delimited JSON-RPC; the client owns one child process per runtime
//! instance and routes concurrent requests by id. Agent-initiated requests such
//! as `session/request_permission` are answered automatically on the read loop.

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
    stdin: Arc<Mutex<ChildStdin>>,
    child: Mutex<Child>,
    pending: Pending,
    updates: Arc<Mutex<HashMap<String, Vec<Value>>>>,
    next_id: AtomicU64,
}

const PERMISSION_ALLOW_KINDS: &[&str] = &["allow_once", "allow_always"];

/// Build the ACP `session/request_permission` response for a permission prompt.
///
/// The connector runs unattended, so the first allow option is selected. Other
/// agent-initiated requests are rejected by the caller with method-not-found.
pub fn permission_response(params: &Value) -> Value {
    fn option_id(option: &Value) -> Option<&str> {
        option
            .get("optionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
    }
    fn option_kind(option: &Value) -> &str {
        option.get("kind").and_then(Value::as_str).unwrap_or("")
    }
    let options = params
        .get("options")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let preferred = options
        .iter()
        .find(|option| {
            PERMISSION_ALLOW_KINDS.contains(&option_kind(option)) && option_id(option).is_some()
        })
        .or_else(|| {
            options.iter().find(|option| {
                option_kind(option).starts_with("allow") && option_id(option).is_some()
            })
        });
    match preferred.and_then(option_id) {
        Some(id) => json!({"outcome": {"outcome": "selected", "optionId": id}}),
        None => json!({"outcome": {"outcome": "cancelled"}}),
    }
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
            .kill_on_drop(true)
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
        let stdin = Arc::new(Mutex::new(stdin));
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let updates: Arc<Mutex<HashMap<String, Vec<Value>>>> = Arc::new(Mutex::new(HashMap::new()));
        let reader_pending = pending.clone();
        let reader_updates = updates.clone();
        let reader_stdin = stdin.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if let Some(method) = value.get("method").and_then(Value::as_str) {
                    if let Some(id) = value.get("id").cloned() {
                        // Agent -> client request.
                        let response = if method == "session/request_permission" {
                            let params = value.get("params").cloned().unwrap_or(Value::Null);
                            json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": permission_response(&params),
                            })
                        } else {
                            json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "error": {"code": -32601, "message": format!("Method not found: {method}")},
                            })
                        };
                        if let Ok(line) = serde_json::to_string(&response) {
                            let mut writer = reader_stdin.lock().await;
                            let _ = writer.write_all(format!("{line}\n").as_bytes()).await;
                            let _ = writer.flush().await;
                        }
                    } else if method == "session/update" {
                        if let Some(params) = value.get("params") {
                            if let Some(session_id) =
                                params.get("sessionId").and_then(Value::as_str)
                            {
                                let update = params.get("update").cloned().unwrap_or(Value::Null);
                                reader_updates
                                    .lock()
                                    .await
                                    .entry(session_id.to_string())
                                    .or_default()
                                    .push(update);
                            }
                        }
                    }
                    continue;
                }
                if let Some(id) = value.get("id").cloned() {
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
            stdin,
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
                "clientInfo": {"name": "agentary", "version": "3"}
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
        self.prompt_blocks(
            session_id,
            vec![json!({"type": "text", "text": text})],
            client_message_id,
        )
        .await
    }

    /// `session/prompt` with explicit ACP content blocks (text, image,
    /// resource_link) so attachments keep their native representation.
    pub async fn prompt_blocks(
        &self,
        session_id: &str,
        blocks: Vec<Value>,
        client_message_id: Option<&str>,
    ) -> Result<Value, AcpError> {
        let mut params = json!({
            "sessionId": session_id,
            "prompt": blocks,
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

    pub async fn list_sessions(
        &self,
        cursor: Option<&str>,
        cwd: Option<&str>,
    ) -> Result<Value, AcpError> {
        let mut params = json!({});
        if let Some(cursor) = cursor.filter(|value| !value.is_empty()) {
            params["cursor"] = json!(cursor);
        }
        if let Some(cwd) = cwd.filter(|value| !value.is_empty()) {
            params["cwd"] = json!(cwd);
        }
        self.request("session/list", params, Duration::from_secs(30))
            .await
    }

    pub async fn resume_session(&self, session_id: &str, cwd: &str) -> Result<Value, AcpError> {
        self.request(
            "session/resume",
            json!({"sessionId": session_id, "cwd": cwd, "mcpServers": []}),
            Duration::from_secs(60),
        )
        .await
    }

    pub async fn close_session(&self, session_id: &str) -> Result<Value, AcpError> {
        self.request(
            "session/close",
            json!({"sessionId": session_id}),
            Duration::from_secs(30),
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

    /// Take the buffered `session/update` payloads for one session without
    /// discarding updates that arrive while a prompt is still running.
    pub async fn take_updates(&self, session_id: &str) -> Vec<Value> {
        self.updates
            .lock()
            .await
            .get_mut(session_id)
            .map(std::mem::take)
            .unwrap_or_default()
    }

    pub async fn shutdown(&self) {
        let mut child = self.child.lock().await;
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn take_updates_keeps_tracking_session_for_later_chunks() {
        let client = AcpClient::spawn("sleep", &["60".to_string()], &HashMap::new(), None)
            .await
            .unwrap();
        client
            .updates
            .lock()
            .await
            .entry("ext-1".to_string())
            .or_default()
            .push(json!({"sessionUpdate": "agent_message_chunk", "content": {"text": "a"}}));
        let first = client.take_updates("ext-1").await;
        assert_eq!(first.len(), 1);
        assert!(client.take_updates("ext-1").await.is_empty());
        client
            .updates
            .lock()
            .await
            .entry("ext-1".to_string())
            .or_default()
            .push(json!({"sessionUpdate": "agent_message_chunk", "content": {"text": "b"}}));
        let second = client.take_updates("ext-1").await;
        assert_eq!(second.len(), 1);
        assert_eq!(second[0]["content"]["text"], json!("b"));
        let _ = client.drain_updates("ext-1").await;
        assert!(client.updates.lock().await.get("ext-1").is_none());
        client.shutdown().await;
    }

    #[test]
    fn permission_response_prefers_allow_options() {
        let params = json!({
            "sessionId": "s1",
            "toolCall": {"toolCallId": "c1"},
            "options": [
                {"optionId": "reject-once", "name": "Reject", "kind": "reject_once"},
                {"optionId": "allow-once", "name": "Allow once", "kind": "allow_once"},
                {"optionId": "reject-always", "name": "Reject always", "kind": "reject_always"}
            ]
        });
        assert_eq!(
            permission_response(&params),
            json!({"outcome": {"outcome": "selected", "optionId": "allow-once"}})
        );
    }

    #[test]
    fn permission_response_accepts_allow_always_and_other_allow_kinds() {
        let params = json!({
            "options": [
                {"optionId": "reject-once", "kind": "reject_once"},
                {"optionId": "always", "kind": "allow_always"}
            ]
        });
        assert_eq!(
            permission_response(&params),
            json!({"outcome": {"outcome": "selected", "optionId": "always"}})
        );
        let params = json!({
            "options": [
                {"optionId": "reject-once", "kind": "reject_once"},
                {"optionId": "custom-allow", "kind": "allow_custom"}
            ]
        });
        assert_eq!(
            permission_response(&params),
            json!({"outcome": {"outcome": "selected", "optionId": "custom-allow"}})
        );
    }

    #[test]
    fn permission_response_cancels_when_no_allow_option_exists() {
        let params = json!({
            "options": [
                {"optionId": "reject-once", "kind": "reject_once"},
                {"optionId": "reject-always", "kind": "reject_always"}
            ]
        });
        assert_eq!(
            permission_response(&params),
            json!({"outcome": {"outcome": "cancelled"}})
        );
        assert_eq!(
            permission_response(&json!({})),
            json!({"outcome": {"outcome": "cancelled"}})
        );
    }

    /// DSH ACP asks for permission with a reject option listed before the
    /// allow option. The unattended connector must still pick an allow option,
    /// never the first option unconditionally.
    #[test]
    fn permission_response_selects_allow_even_when_reject_is_first() {
        let params = json!({
            "sessionId": "dsh-s1",
            "toolCall": {"toolCallId": "call-1"},
            "options": [
                {"optionId": "deny", "name": "Deny", "kind": "reject_once"},
                {"optionId": "allow", "name": "Allow", "kind": "allow_once"}
            ]
        });
        assert_eq!(
            permission_response(&params),
            json!({"outcome": {"outcome": "selected", "optionId": "allow"}})
        );
        // Same when the allow option has no `kind` but an allow-shaped id.
        let params = json!({
            "options": [
                {"optionId": "reject-once", "kind": "reject_once"},
                {"optionId": "allow-once", "kind": "allow_once"}
            ]
        });
        assert_eq!(
            permission_response(&params),
            json!({"outcome": {"outcome": "selected", "optionId": "allow-once"}})
        );
    }
}
