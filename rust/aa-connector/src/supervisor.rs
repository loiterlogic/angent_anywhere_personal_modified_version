//! Runtime adapter process supervisor.
//!
//! Adapters speak newline-delimited JSON on stdio:
//! request  `{"id":"...","method":"...","params":{...}}`
//! response `{"id":"...","result":...}` or `{"id":"...","error":{"message":"..."}}`
//! event    `{"event":"...","data":...}`
//!
//! Each adapter runs in its own task/process. A crash rejects only that
//! adapter's pending calls and restarts it with exponential backoff while
//! other adapters keep serving.

use crate::error::ConnectorError;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{broadcast, mpsc, oneshot, watch, Mutex};

static NEXT_CALL_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct AdapterSpec {
    pub runtime: String,
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

impl AdapterSpec {
    pub fn new(runtime: impl Into<String>, program: impl Into<String>) -> Self {
        Self {
            runtime: runtime.into(),
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
        }
    }

    pub fn with_args(mut self, args: impl IntoIterator<Item = String>) -> Self {
        self.args = args.into_iter().collect();
        self
    }

    pub fn with_env(mut self, key: &str, value: &str) -> Self {
        self.env.push((key.to_string(), value.to_string()));
        self
    }
}

#[derive(Debug, Clone)]
pub struct SupervisorConfig {
    pub base_backoff: Duration,
    pub max_backoff: Duration,
    pub default_call_timeout: Duration,
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        Self {
            base_backoff: Duration::from_millis(200),
            max_backoff: Duration::from_secs(10),
            default_call_timeout: Duration::from_secs(10),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AdapterStatus {
    pub runtime: String,
    pub state: String,
    pub pid: Option<u32>,
    pub restarts: u32,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AdapterEvent {
    pub runtime: String,
    pub event: Value,
}

#[derive(Debug, thiserror::Error)]
pub enum SupervisorError {
    #[error("adapter {0} is not registered")]
    NotFound(String),
    #[error("adapter {0} is not running")]
    Unavailable(String),
    #[error("adapter call timed out")]
    Timeout,
    #[error("adapter failed: {0}")]
    Adapter(String),
    #[error("invalid adapter request: {0}")]
    Invalid(String),
}

type PendingMap = Arc<Mutex<HashMap<String, oneshot::Sender<Result<Value, SupervisorError>>>>>;

struct AdapterHandle {
    spec: AdapterSpec,
    sender: Mutex<Option<mpsc::Sender<String>>>,
    pending: PendingMap,
    status: Mutex<AdapterStatus>,
    shutdown: watch::Sender<bool>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

pub struct Supervisor {
    adapters: Mutex<HashMap<String, Arc<AdapterHandle>>>,
    events: broadcast::Sender<AdapterEvent>,
    config: SupervisorConfig,
}

impl Supervisor {
    pub fn new(config: SupervisorConfig) -> Self {
        let (events, _) = broadcast::channel(256);
        Self {
            adapters: Mutex::new(HashMap::new()),
            events,
            config,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AdapterEvent> {
        self.events.subscribe()
    }

    pub async fn start(&self, spec: AdapterSpec) -> Result<(), SupervisorError> {
        let runtime = spec.runtime.clone();
        let mut adapters = self.adapters.lock().await;
        if adapters.contains_key(&runtime) {
            return Err(SupervisorError::Invalid(format!(
                "adapter {runtime} is already registered"
            )));
        }
        let (shutdown, shutdown_rx) = watch::channel(false);
        let handle = Arc::new(AdapterHandle {
            status: Mutex::new(AdapterStatus {
                runtime: runtime.clone(),
                state: "starting".to_string(),
                pid: None,
                restarts: 0,
                last_error: None,
            }),
            spec: spec.clone(),
            sender: Mutex::new(None),
            pending: Arc::new(Mutex::new(HashMap::new())),
            shutdown,
            task: Mutex::new(None),
        });
        let task_handle = handle.clone();
        let events = self.events.clone();
        let config = self.config.clone();
        let task = tokio::spawn(async move {
            run_adapter(task_handle, shutdown_rx, events, config).await;
        });
        *handle.task.lock().await = Some(task);
        adapters.insert(runtime, handle);
        Ok(())
    }

    pub async fn call(
        &self,
        runtime: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, SupervisorError> {
        self.call_with_timeout(runtime, method, params, self.config.default_call_timeout)
            .await
    }

    pub async fn call_with_timeout(
        &self,
        runtime: &str,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, SupervisorError> {
        let handle = {
            let adapters = self.adapters.lock().await;
            adapters
                .get(runtime)
                .cloned()
                .ok_or_else(|| SupervisorError::NotFound(runtime.to_string()))?
        };
        let sender = handle
            .sender
            .lock()
            .await
            .clone()
            .ok_or_else(|| SupervisorError::Unavailable(runtime.to_string()))?;
        let id = format!("call-{}", NEXT_CALL_ID.fetch_add(1, Ordering::Relaxed));
        let request = json!({"id": id, "method": method, "params": params});
        let line = serde_json::to_string(&request)
            .map_err(|error| SupervisorError::Invalid(error.to_string()))?;
        let (responder, receiver) = oneshot::channel();
        handle.pending.lock().await.insert(id.clone(), responder);
        if sender.send(line).await.is_err() {
            handle.pending.lock().await.remove(&id);
            return Err(SupervisorError::Unavailable(runtime.to_string()));
        }
        match tokio::time::timeout(timeout, receiver).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(SupervisorError::Unavailable(runtime.to_string())),
            Err(_) => {
                handle.pending.lock().await.remove(&id);
                Err(SupervisorError::Timeout)
            }
        }
    }

    pub async fn status(&self, runtime: &str) -> Option<AdapterStatus> {
        let handle = {
            let adapters = self.adapters.lock().await;
            adapters.get(runtime).cloned()?
        };
        let status = handle.status.lock().await.clone();
        Some(status)
    }

    pub async fn list_status(&self) -> Vec<AdapterStatus> {
        let handles: Vec<Arc<AdapterHandle>> = {
            let adapters = self.adapters.lock().await;
            adapters.values().cloned().collect()
        };
        let mut out = Vec::with_capacity(handles.len());
        for handle in handles {
            out.push(handle.status.lock().await.clone());
        }
        out.sort_by(|left, right| left.runtime.cmp(&right.runtime));
        out
    }

    pub async fn stop(&self, runtime: &str) {
        let handle = {
            let adapters = self.adapters.lock().await;
            adapters.get(runtime).cloned()
        };
        if let Some(handle) = handle {
            let _ = handle.shutdown.send(true);
            if let Some(task) = handle.task.lock().await.take() {
                let _ = task.await;
            }
        }
    }

    pub async fn shutdown(&self) {
        let handles: Vec<Arc<AdapterHandle>> = {
            let adapters = self.adapters.lock().await;
            adapters.values().cloned().collect()
        };
        for handle in &handles {
            let _ = handle.shutdown.send(true);
        }
        for handle in &handles {
            if let Some(task) = handle.task.lock().await.take() {
                let _ = task.await;
            }
        }
    }
}

async fn run_adapter(
    handle: Arc<AdapterHandle>,
    mut shutdown_rx: watch::Receiver<bool>,
    events: broadcast::Sender<AdapterEvent>,
    config: SupervisorConfig,
) {
    let mut restarts: u32 = 0;
    loop {
        if *shutdown_rx.borrow() {
            break;
        }
        let mut command = Command::new(&handle.spec.program);
        command
            .args(&handle.spec.args)
            .envs(handle.spec.env.iter().cloned())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let spawn = command.spawn();
        let mut child = match spawn {
            Ok(child) => child,
            Err(error) => {
                fail_pending(&handle.pending, &error.to_string()).await;
                {
                    let mut status = handle.status.lock().await;
                    status.state = "spawn_failed".to_string();
                    status.pid = None;
                    status.restarts = restarts;
                    status.last_error = Some(error.to_string());
                }
                restarts = restarts.saturating_add(1);
                if !wait_backoff(&mut shutdown_rx, &config, restarts).await {
                    break;
                }
                continue;
            }
        };
        let pid = child.id();
        {
            let mut status = handle.status.lock().await;
            status.state = "running".to_string();
            status.pid = pid;
            status.restarts = restarts;
            status.last_error = None;
        }
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let (sender, receiver) = mpsc::channel::<String>(256);
        *handle.sender.lock().await = Some(sender);
        let writer = stdin.map(|mut stdin| {
            tokio::spawn(async move {
                let mut receiver = receiver;
                while let Some(line) = receiver.recv().await {
                    if stdin.write_all(line.as_bytes()).await.is_err()
                        || stdin.write_all(b"\n").await.is_err()
                        || stdin.flush().await.is_err()
                    {
                        break;
                    }
                }
            })
        });

        let reader = stdout.map(|stdout| {
            let pending = handle.pending.clone();
            let runtime = handle.spec.runtime.clone();
            let events = events.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let Ok(value) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    if let Some(id) = value.get("id").and_then(Value::as_str) {
                        let responder = pending.lock().await.remove(id);
                        if let Some(responder) = responder {
                            let result = if let Some(error) = value.get("error") {
                                Err(SupervisorError::Adapter(
                                    error
                                        .get("message")
                                        .and_then(Value::as_str)
                                        .unwrap_or("adapter returned an error")
                                        .to_string(),
                                ))
                            } else {
                                Ok(value.get("result").cloned().unwrap_or(Value::Null))
                            };
                            let _ = responder.send(result);
                        }
                    } else if value.get("event").is_some() {
                        let _ = events.send(AdapterEvent {
                            runtime: runtime.clone(),
                            event: value,
                        });
                    }
                }
            })
        });

        let exit = tokio::select! {
            exit = child.wait() => Some(exit),
            _ = shutdown_rx.changed() => None,
        };
        if exit.is_none() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        if let Some(task) = reader {
            let _ = task.await;
        }
        if let Some(task) = writer {
            task.abort();
        }
        *handle.sender.lock().await = None;
        let error_message = match exit {
            Some(Ok(status)) => format!("adapter exited with {status}"),
            Some(Err(error)) => format!("adapter wait failed: {error}"),
            None => "adapter stopped".to_string(),
        };
        fail_pending(&handle.pending, &error_message).await;
        if *shutdown_rx.borrow() {
            break;
        }
        restarts = restarts.saturating_add(1);
        {
            let mut status = handle.status.lock().await;
            status.state = "restarting".to_string();
            status.pid = None;
            status.restarts = restarts;
            status.last_error = Some(error_message);
        }
        if !wait_backoff(&mut shutdown_rx, &config, restarts).await {
            break;
        }
    }
    let mut status = handle.status.lock().await;
    status.state = "stopped".to_string();
    status.pid = None;
}

async fn fail_pending(pending: &PendingMap, message: &str) {
    let mut map = pending.lock().await;
    for (_, responder) in map.drain() {
        let _ = responder.send(Err(SupervisorError::Adapter(message.to_string())));
    }
}

async fn wait_backoff(
    shutdown_rx: &mut watch::Receiver<bool>,
    config: &SupervisorConfig,
    attempt: u32,
) -> bool {
    let exponent = attempt.saturating_sub(1).min(16);
    let multiplier = 1u64 << exponent;
    let delay = config
        .base_backoff
        .saturating_mul(multiplier.min(u32::MAX as u64) as u32)
        .min(config.max_backoff);
    tokio::select! {
        _ = tokio::time::sleep(delay) => true,
        _ = shutdown_rx.changed() => false,
    }
}

/// Convenience wrapper used by the CLI when a single adapter process is enough.
pub async fn supervise_until_signal(spec: AdapterSpec) -> Result<(), ConnectorError> {
    let supervisor = Supervisor::new(SupervisorConfig::default());
    supervisor
        .start(spec)
        .await
        .map_err(|error| ConnectorError::Adapter(error.to_string()))?;
    if let Err(error) = tokio::signal::ctrl_c().await {
        return Err(ConnectorError::Adapter(error.to_string()));
    }
    supervisor.shutdown().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use tempfile::tempdir;

    fn write_script(path: &std::path::Path, body: &str) {
        std::fs::write(path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn test_config() -> SupervisorConfig {
        SupervisorConfig {
            base_backoff: Duration::from_millis(20),
            max_backoff: Duration::from_millis(80),
            default_call_timeout: Duration::from_secs(2),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn request_response_round_trip() {
        let dir = tempdir().unwrap();
        let script = dir.path().join("echo.sh");
        write_script(
            &script,
            "#!/bin/sh\nwhile IFS= read -r line; do\n  id=$(printf '%s' \"$line\" | sed -n 's/.*\"id\":\"\\([^\"]*\\)\".*/\\1/p')\n  printf '{\"id\":\"%s\",\"result\":{\"pong\":true}}\\n' \"$id\"\ndone\n",
        );
        let supervisor = Supervisor::new(test_config());
        supervisor
            .start(AdapterSpec::new("echo", script.to_string_lossy()))
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while supervisor.status("echo").await.unwrap().state != "running" {
            assert!(
                tokio::time::Instant::now() < deadline,
                "adapter did not start"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let result = supervisor
            .call("echo", "ping", json!({}))
            .await
            .expect("call");
        assert_eq!(result["pong"], json!(true));
        supervisor.shutdown().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn crashing_adapter_restarts_without_affecting_others() {
        let dir = tempdir().unwrap();
        let echo = dir.path().join("echo.sh");
        write_script(
            &echo,
            "#!/bin/sh\nwhile IFS= read -r line; do\n  id=$(printf '%s' \"$line\" | sed -n 's/.*\"id\":\"\\([^\"]*\\)\".*/\\1/p')\n  printf '{\"id\":\"%s\",\"result\":{\"pong\":true}}\\n' \"$id\"\ndone\n",
        );
        let crash = dir.path().join("crash.sh");
        write_script(&crash, "#!/bin/sh\nexit 1\n");
        let supervisor = Supervisor::new(test_config());
        supervisor
            .start(AdapterSpec::new("echo", echo.to_string_lossy()))
            .await
            .unwrap();
        supervisor
            .start(AdapterSpec::new("crash", crash.to_string_lossy()))
            .await
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            let status = supervisor.status("crash").await.unwrap();
            if status.restarts >= 1 {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "crash adapter did not retry"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let status = supervisor.status("crash").await.unwrap();
        assert!(status.state == "restarting" || status.state == "spawn_failed");
        let result = supervisor.call("echo", "ping", json!({})).await.unwrap();
        assert_eq!(result["pong"], json!(true));
        supervisor.shutdown().await;
        assert_eq!(supervisor.status("echo").await.unwrap().state, "stopped");
        let _ = AtomicBool::new(false);
    }
}
