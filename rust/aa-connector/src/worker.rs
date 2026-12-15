//! Managed Python runtime worker.
//!
//! The Rust connector owns the authenticated server WebSocket. Python runtime
//! adapters and local operations run in an isolated child process that speaks
//! newline-delimited JSON on stdio:
//!
//! request      `{"type":"request","id":"...","method":"...","params":{...}}`
//! response     `{"type":"response","id":"...","ok":true,"result":...}`
//! ready        `{"type":"ready","protocol":"aa-worker-v1","version":1}`
//!
//! The Python worker uses its own HTTP ingest path for notifications,
//! snapshots, attachment downloads and usage uploads; the Rust side forwards
//! every server RPC request to it and returns the response.

use crate::error::ConnectorError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, Mutex};

pub const WORKER_PROTOCOL: &str = "aa-worker-v1";
pub const WORKER_VERSION: u32 = 1;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerConfig {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub cwd: Option<String>,
}

impl WorkerConfig {
    /// Resolve the worker launch configuration from the environment or the
    /// connector configuration file.
    ///
    /// `AA_CONNECTOR_WORKER_PROGRAM` wins over the file. `AA_CONNECTOR_WORKER_ARGS`
    /// accepts a JSON array or whitespace-separated arguments.
    pub fn resolve(from_config: Option<&WorkerConfig>) -> Option<Self> {
        if let Ok(program) = std::env::var("AA_CONNECTOR_WORKER_PROGRAM") {
            let program = program.trim().to_string();
            if !program.is_empty() {
                let args = std::env::var("AA_CONNECTOR_WORKER_ARGS")
                    .ok()
                    .map(|value| parse_args(&value))
                    .unwrap_or_default();
                return Some(Self {
                    program,
                    args,
                    env: HashMap::new(),
                    cwd: std::env::var("AA_CONNECTOR_WORKER_CWD").ok(),
                });
            }
        }
        from_config
            .cloned()
            .filter(|config| !config.program.trim().is_empty())
    }
}

fn parse_args(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.starts_with('[') {
        if let Ok(args) = serde_json::from_str::<Vec<String>>(trimmed) {
            return args;
        }
    }
    trimmed.split_whitespace().map(str::to_string).collect()
}

#[derive(Debug, thiserror::Error)]
pub enum WorkerError {
    #[error("worker is not running")]
    NotRunning,
    #[error("worker request timed out")]
    Timeout,
    #[error("{code}: {message}")]
    Remote { code: String, message: String },
}

type ResponseSender = oneshot::Sender<Result<Value, WorkerError>>;
type PendingMap = Arc<Mutex<HashMap<String, ResponseSender>>>;

pub struct Worker {
    stdin: Mutex<ChildStdin>,
    child: Mutex<Child>,
    pending: PendingMap,
    next_id: AtomicU64,
    alive: Arc<AtomicBool>,
}

impl Worker {
    pub async fn spawn(config: &WorkerConfig) -> Result<Arc<Self>, ConnectorError> {
        let mut command = Command::new(&config.program);
        command
            .args(&config.args)
            .envs(config.env.iter().map(|(k, v)| (k.clone(), v.clone())))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(cwd) = &config.cwd {
            command.current_dir(cwd);
        }
        let mut child = command.spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| ConnectorError::Invalid("worker stdin is unavailable".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ConnectorError::Invalid("worker stdout is unavailable".to_string()))?;
        let stderr = child.stderr.take();

        let (ready_tx, ready_rx) = oneshot::channel::<Result<Value, String>>();
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));

        let reader_pending = pending.clone();
        let reader_alive = alive.clone();
        tokio::spawn(async move {
            let mut ready_tx = Some(ready_tx);
            let mut lines = BufReader::new(stdout).lines();
            loop {
                let line = match lines.next_line().await {
                    Ok(Some(line)) => line,
                    Ok(None) => break,
                    Err(_) => break,
                };
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                match value.get("type").and_then(Value::as_str) {
                    Some("ready") => {
                        if let Some(ready) = ready_tx.take() {
                            let _ = ready.send(Ok(value));
                        }
                    }
                    Some("response") => {
                        let id = value.get("id").and_then(Value::as_str).unwrap_or("");
                        let responder = reader_pending.lock().await.remove(id);
                        if let Some(responder) = responder {
                            let result = if value.get("ok").and_then(Value::as_bool) == Some(true) {
                                Ok(value.get("result").cloned().unwrap_or(Value::Null))
                            } else {
                                let error = value.get("error");
                                let code = error
                                    .and_then(|e| e.get("code"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("worker_error")
                                    .to_string();
                                let message = error
                                    .and_then(|e| e.get("message"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("worker request failed")
                                    .to_string();
                                Err(WorkerError::Remote { code, message })
                            };
                            let _ = responder.send(result);
                        }
                    }
                    _ => {}
                }
            }
            reader_alive.store(false, Ordering::SeqCst);
            if let Some(ready) = ready_tx.take() {
                let _ = ready.send(Err("worker exited before ready".to_string()));
            }
            let mut map = reader_pending.lock().await;
            for (_, responder) in map.drain() {
                let _ = responder.send(Err(WorkerError::NotRunning));
            }
        });

        let alive_for_stderr = alive.clone();
        if let Some(stderr) = stderr {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    eprintln!("[worker] {line}");
                }
                alive_for_stderr.store(false, Ordering::SeqCst);
            });
        }

        let worker = Arc::new(Self {
            stdin: Mutex::new(stdin),
            child: Mutex::new(child),
            pending,
            next_id: AtomicU64::new(1),
            alive,
        });

        match tokio::time::timeout(Duration::from_secs(60), ready_rx).await {
            Ok(Ok(Ok(ready))) => {
                let protocol = ready.get("protocol").and_then(Value::as_str).unwrap_or("");
                if protocol != WORKER_PROTOCOL {
                    let _ = worker.shutdown().await;
                    return Err(ConnectorError::Invalid(format!(
                        "worker protocol mismatch: expected {WORKER_PROTOCOL}, got {protocol:?}"
                    )));
                }
                Ok(worker)
            }
            Ok(Ok(Err(error))) => {
                let _ = worker.shutdown().await;
                Err(ConnectorError::Adapter(error))
            }
            Ok(Err(_)) => {
                let _ = worker.shutdown().await;
                Err(ConnectorError::Adapter(
                    "worker ready channel closed".to_string(),
                ))
            }
            Err(_) => {
                let _ = worker.shutdown().await;
                Err(ConnectorError::Adapter(
                    "worker did not become ready".to_string(),
                ))
            }
        }
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value, WorkerError> {
        self.request_with_timeout(method, params, REQUEST_TIMEOUT)
            .await
    }

    pub async fn request_with_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, WorkerError> {
        if !self.is_alive() {
            return Err(WorkerError::NotRunning);
        }
        let id = format!("w-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let (responder, receiver) = oneshot::channel();
        self.pending.lock().await.insert(id.clone(), responder);
        let line = json!({
            "type": "request",
            "id": id,
            "method": method,
            "params": params,
        })
        .to_string();
        if let Err(error) = self.write_line(&line).await {
            self.pending.lock().await.remove(&id);
            return Err(error);
        }
        match tokio::time::timeout(timeout, receiver).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(WorkerError::NotRunning),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                Err(WorkerError::Timeout)
            }
        }
    }

    async fn write_line(&self, line: &str) -> Result<(), WorkerError> {
        let mut stdin = self.stdin.lock().await;
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|_| WorkerError::NotRunning)?;
        stdin
            .write_all(b"\n")
            .await
            .map_err(|_| WorkerError::NotRunning)?;
        stdin.flush().await.map_err(|_| WorkerError::NotRunning)
    }

    pub async fn shutdown(&self) -> Result<(), ConnectorError> {
        let _ = self
            .request_with_timeout("shutdown", Value::Null, Duration::from_secs(3))
            .await;
        let mut child = self.child.lock().await;
        let _ = child.start_kill();
        let _ = child.wait().await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json_and_whitespace_args() {
        assert_eq!(
            parse_args(r#"["-m","connector.worker"]"#),
            vec!["-m", "connector.worker"]
        );
        assert_eq!(
            parse_args(" -m  connector.worker "),
            vec!["-m", "connector.worker"]
        );
        assert!(parse_args("").is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn spawns_worker_and_round_trips_requests() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("worker.py");
        std::fs::write(
            &script,
            r#"import json, sys
print(json.dumps({"type":"ready","protocol":"aa-worker-v1","version":1}), flush=True)
for line in sys.stdin:
    request = json.loads(line)
    if request.get("type") != "request":
        continue
    if request["method"] == "ping":
        print(json.dumps({"type":"response","id":request["id"],"ok":True,"result":{"pong":True}}), flush=True)
    elif request["method"] == "shutdown":
        print(json.dumps({"type":"response","id":request["id"],"ok":True,"result":None}), flush=True)
        break
"#,
        )
        .unwrap();
        let config = WorkerConfig {
            program: "python3".to_string(),
            args: vec![script.to_string_lossy().to_string()],
            env: HashMap::new(),
            cwd: None,
        };
        let worker = Worker::spawn(&config).await.unwrap();
        let response = worker.request("ping", json!({})).await.unwrap();
        assert_eq!(response["pong"], json!(true));
        worker.shutdown().await.unwrap();
    }
}
