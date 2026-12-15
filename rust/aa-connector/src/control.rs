//! Local control plane and shared runtime state for `aa-connector rpc`.

use crate::config::ConnectorConfig;
use crate::error::ConnectorError;
use crate::time::utc_now;
use crate::transport::{self, BackendExit};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;

pub const READY_PROTOCOL: &str = "stdio-json-v1";
const MAX_LOG_ENTRIES: usize = 5000;
const MAX_EVENT_HISTORY: usize = 1000;
const LOG_FILE_NAME: &str = "runtime-logs.jsonl";
const STORE_FILE_NAME: &str = "runtime-logs.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub seq: u64,
    pub time: String,
    pub source: String,
    pub level: String,
    pub name: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exception: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

struct LogStore {
    directory: PathBuf,
    entries: Vec<LogEntry>,
    next_seq: u64,
}

impl LogStore {
    fn open(directory: PathBuf) -> Self {
        let _ = fs::create_dir_all(&directory);
        let mut entries = Vec::new();
        if let Ok(text) = fs::read_to_string(directory.join(LOG_FILE_NAME)) {
            for line in text.lines().filter(|line| !line.trim().is_empty()) {
                if let Ok(entry) = serde_json::from_str::<LogEntry>(line) {
                    entries.push(entry);
                }
            }
        }
        if entries.is_empty() {
            if let Ok(text) = fs::read_to_string(directory.join(STORE_FILE_NAME)) {
                if let Ok(saved) = serde_json::from_str::<Vec<LogEntry>>(&text) {
                    entries = saved;
                }
            }
        }
        if entries.len() > MAX_LOG_ENTRIES {
            entries.drain(0..entries.len() - MAX_LOG_ENTRIES);
        }
        let next_seq = entries.iter().map(|entry| entry.seq).max().unwrap_or(0) + 1;
        Self {
            directory,
            entries,
            next_seq,
        }
    }

    fn append(&mut self, level: &str, name: &str, message: &str, details: Option<String>) {
        let entry = LogEntry {
            seq: self.next_seq,
            time: utc_now(),
            source: "connector".to_string(),
            level: level.to_string(),
            name: name.to_string(),
            message: message.chars().take(16000).collect(),
            exception: None,
            details: details.map(|value| value.chars().take(16000).collect()),
        };
        self.next_seq += 1;
        self.entries.push(entry.clone());
        if self.entries.len() > MAX_LOG_ENTRIES {
            self.entries.drain(0..self.entries.len() - MAX_LOG_ENTRIES);
        }
        let serialized = serde_json::to_string(&entry).unwrap_or_default();
        if let Ok(mut file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.directory.join(LOG_FILE_NAME))
        {
            use std::io::Write;
            let _ = writeln!(file, "{serialized}");
        }
    }

    fn page(&self, params: &Value) -> Value {
        let source = params.get("source").and_then(Value::as_str);
        let before = params.get("beforeSeq").and_then(Value::as_u64);
        let after = params.get("afterSeq").and_then(Value::as_u64);
        let limit = params
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(200)
            .clamp(1, 1000) as usize;
        let rows: Vec<&LogEntry> = self
            .entries
            .iter()
            .filter(|entry| source.is_none_or(|value| entry.source == value))
            .collect();
        let mut selected: Vec<LogEntry> = rows
            .iter()
            .filter(|entry| {
                before.is_none_or(|value| entry.seq < value)
                    && after.is_none_or(|value| entry.seq > value)
            })
            .map(|entry| (*entry).clone())
            .collect();
        if after.is_none() && selected.len() > limit {
            selected = selected.split_off(selected.len() - limit);
        } else if selected.len() > limit {
            selected.truncate(limit);
        }
        let first_seq = rows.first().map(|entry| entry.seq);
        let last_seq = rows.last().map(|entry| entry.seq);
        let has_more_before = selected
            .first()
            .zip(first_seq)
            .is_some_and(|(first, oldest)| oldest < first.seq);
        let has_more_after = selected
            .last()
            .zip(last_seq)
            .is_some_and(|(last, newest)| newest > last.seq);
        json!({
            "items": selected,
            "firstSeq": first_seq,
            "lastSeq": last_seq,
            "total": rows.len(),
            "hasMoreBefore": has_more_before,
            "hasMoreAfter": has_more_after,
        })
    }
}

#[derive(Default)]
struct SharedInner {
    running: bool,
    auth_failed: bool,
    last_error: Option<String>,
    device_settings: Option<Value>,
    event_seq: u64,
    events: VecDeque<Value>,
}

pub struct ConnectorShared {
    config_path: PathBuf,
    runtime_path: PathBuf,
    logs_path: PathBuf,
    inner: Mutex<SharedInner>,
    log_store: Mutex<LogStore>,
    event_tx: broadcast::Sender<Value>,
}

impl ConnectorShared {
    pub fn new(config_path: PathBuf, logs_path: PathBuf) -> Self {
        let runtime_path = config_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("connector-runtime.json");
        let (event_tx, _) = broadcast::channel(256);
        Self {
            config_path,
            runtime_path,
            logs_path: logs_path.clone(),
            inner: Mutex::new(SharedInner::default()),
            log_store: Mutex::new(LogStore::open(logs_path)),
            event_tx,
        }
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub fn runtime_path(&self) -> &Path {
        &self.runtime_path
    }

    pub fn logs_path(&self) -> &Path {
        &self.logs_path
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.event_tx.subscribe()
    }

    pub fn log(&self, level: &str, message: &str, details: Option<String>) {
        if let Ok(mut store) = self.log_store.lock() {
            store.append(level, "aa-connector", message, details);
        }
        if level == "error" || level == "warn" {
            eprintln!("[{level}] {message}");
        }
    }

    pub fn state_json(&self) -> Value {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let status = if inner.running {
            "running"
        } else if inner.auth_failed {
            "expired credential"
        } else if inner.last_error.is_some() {
            "error"
        } else {
            "stopped"
        };
        json!({
            "status": status,
            "running": inner.running,
            "pairing": false,
            "authFailed": inner.auth_failed,
            "lastError": inner.last_error,
            "configPath": self.config_path.display().to_string(),
            "runtimePath": self.runtime_path.display().to_string(),
            "hasConfig": self.config_path.is_file(),
            "deviceSettings": inner.device_settings,
        })
    }

    fn emit_state(&self) {
        let state = self.state_json();
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner.event_seq += 1;
        let event = json!({
            "type": "event",
            "seq": inner.event_seq,
            "kind": "state",
            "state": state,
        });
        inner.events.push_back(event.clone());
        if inner.events.len() > MAX_EVENT_HISTORY {
            inner.events.pop_front();
        }
        let _ = self.event_tx.send(event);
    }

    pub fn set_running(&self, running: bool) {
        let changed = {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if inner.running == running {
                false
            } else {
                inner.running = running;
                true
            }
        };
        if changed {
            self.emit_state();
        }
    }

    pub fn clear_failure(&self) {
        let changed = {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let changed = inner.auth_failed || inner.last_error.is_some();
            inner.auth_failed = false;
            inner.last_error = None;
            changed
        };
        if changed {
            self.emit_state();
        }
    }

    pub fn finish_runtime(&self, exit: BackendExit) {
        {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            inner.running = false;
            match exit {
                BackendExit::AuthFailed(message) => {
                    inner.auth_failed = true;
                    inner.last_error = Some(message);
                }
                BackendExit::Fatal(message) => {
                    inner.last_error = Some(message);
                }
                BackendExit::Cancelled => {}
            }
        }
        self.emit_state();
    }

    pub fn update_device_settings(&self, settings: Value) -> Result<(), ConnectorError> {
        let confirm = settings
            .get("confirmQuitOnShutdown")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let normalized = json!({ "confirmQuitOnShutdown": confirm });
        let changed = {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if inner.device_settings.as_ref() == Some(&normalized) {
                false
            } else {
                inner.device_settings = Some(normalized);
                true
            }
        };
        if changed {
            self.emit_state();
        }
        Ok(())
    }

    pub fn read_logs(&self, params: &Value) -> Value {
        let store = self
            .log_store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        store.page(params)
    }

    pub fn paths_json(&self) -> Value {
        json!({
            "configPath": self.config_path.display().to_string(),
            "configDir": self.config_path.parent().unwrap_or_else(|| Path::new(".")).display().to_string(),
            "runtimePath": self.runtime_path.display().to_string(),
            "logsPath": self.logs_path.display().to_string(),
        })
    }

    pub fn recent_events(&self, since: Option<u64>) -> Vec<Value> {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        inner
            .events
            .iter()
            .filter(|event| {
                since.is_none_or(|seq| event.get("seq").and_then(Value::as_u64).unwrap_or(0) > seq)
            })
            .cloned()
            .collect()
    }
}

struct RuntimeLease {
    path: PathBuf,
    pid: u32,
}

impl RuntimeLease {
    fn claim(path: &Path) -> Result<Self, ConnectorError> {
        let pid = std::process::id();
        if let Ok(text) = fs::read_to_string(path) {
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                if let Some(other_pid) = value.get("pid").and_then(Value::as_u64) {
                    if other_pid != pid as u64 && process_alive(other_pid as u32) {
                        return Err(ConnectorError::Invalid(format!(
                            "connector already running (pid {other_pid})"
                        )));
                    }
                }
            }
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let payload = json!({
            "pid": pid,
            "kind": std::env::var("AA_CONNECTOR_OWNER_KIND").unwrap_or_else(|_| "cli".to_string()),
            "startedAt": utc_now(),
        });
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, serde_json::to_string_pretty(&payload)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o600));
        }
        fs::rename(&temporary, path)?;
        Ok(Self {
            path: path.to_path_buf(),
            pid,
        })
    }
}

impl Drop for RuntimeLease {
    fn drop(&mut self) {
        if let Ok(text) = fs::read_to_string(&self.path) {
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                if value.get("pid").and_then(Value::as_u64) == Some(self.pid as u64) {
                    let _ = fs::remove_file(&self.path);
                }
            }
        }
    }
}

fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        false
    }
}

pub struct ConnectorController {
    shared: Arc<ConnectorShared>,
    config_path: PathBuf,
    runtime_handle: Mutex<Option<JoinHandle<()>>>,
    lease: Mutex<Option<RuntimeLease>>,
}

impl ConnectorController {
    pub fn new(shared: Arc<ConnectorShared>, config_path: PathBuf) -> Self {
        Self {
            shared,
            config_path,
            runtime_handle: Mutex::new(None),
            lease: Mutex::new(None),
        }
    }

    pub fn shared(&self) -> Arc<ConnectorShared> {
        self.shared.clone()
    }

    fn claim_lease(&self) -> Result<(), ConnectorError> {
        let mut guard = self
            .lease
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_some() {
            return Ok(());
        }
        let lease = RuntimeLease::claim(self.shared.runtime_path())?;
        *guard = Some(lease);
        Ok(())
    }

    fn load_config(&self, params: &Value) -> Result<ConnectorConfig, ConnectorError> {
        if let Some(config) = params.get("config").filter(|value| !value.is_null()) {
            return ConnectorConfig::from_value(&config.clone());
        }
        if !self.config_path.is_file() {
            return Err(ConnectorError::Invalid(format!(
                "connector config missing: {}",
                self.config_path.display()
            )));
        }
        ConnectorConfig::from_file(&self.config_path)
    }

    async fn stop_runtime(&self) {
        let handle = self
            .runtime_handle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(handle) = handle {
            handle.abort();
            let _ = handle.await;
        }
        self.shared.set_running(false);
    }

    async fn start_runtime(&self, params: &Value) -> Result<Value, ConnectorError> {
        if self
            .runtime_handle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|handle| !handle.is_finished())
        {
            return Ok(self.shared.state_json());
        }
        let config = self.load_config(params)?;
        self.claim_lease()?;
        self.shared.clear_failure();
        self.shared.set_running(true);
        let shared = self.shared.clone();
        let handle = tokio::spawn(async move {
            let exit = transport::run_backend(config, shared.clone()).await;
            shared.finish_runtime(exit);
        });
        *self
            .runtime_handle
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(handle);
        Ok(self.shared.state_json())
    }

    pub async fn shutdown(&self) {
        self.stop_runtime().await;
        self.lease
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
    }

    pub async fn handle_request(
        &self,
        method: &str,
        params: &Value,
    ) -> Result<Value, (String, String)> {
        match method {
            "getState" => Ok(self.shared.state_json()),
            "getPaths" => Ok(self.shared.paths_json()),
            "getConfig" => {
                if !self.config_path.is_file() {
                    return Ok(default_config_json());
                }
                let config = ConnectorConfig::from_file(&self.config_path)
                    .map_err(|error| ("connector_error".to_string(), error.to_string()))?;
                Ok(serde_json::to_value(config).unwrap_or(Value::Null))
            }
            "saveConfig" => {
                let raw = params
                    .get("config")
                    .cloned()
                    .unwrap_or_else(|| params.clone());
                let config = ConnectorConfig::from_value(&raw)
                    .map_err(|error| ("invalid_argument".to_string(), error.to_string()))?;
                self.claim_lease().map_err(lease_error)?;
                config
                    .save_to(&self.config_path)
                    .map_err(|error| ("connector_error".to_string(), error.to_string()))?;
                self.shared.clear_failure();
                Ok(serde_json::to_value(config).unwrap_or(Value::Null))
            }
            "acquireOwnership" => {
                self.claim_lease().map_err(lease_error)?;
                Ok(self.shared.state_json())
            }
            "start" => self
                .start_runtime(params)
                .await
                .map_err(|error| ("connector_error".to_string(), error.to_string())),
            "stop" => {
                self.stop_runtime().await;
                Ok(self.shared.state_json())
            }
            "restart" => {
                self.stop_runtime().await;
                self.start_runtime(params).await.map_err(lease_error)
            }
            "readLogs" => {
                let query = params.get("query").unwrap_or(params);
                Ok(self.shared.read_logs(query))
            }
            "events" => {
                let since = params.get("since").and_then(Value::as_u64);
                Ok(Value::Array(self.shared.recent_events(since)))
            }
            "startPairing" | "cancelPairing" => Err((
                "unsupported_operation".to_string(),
                "Rust Connector pairing is not implemented yet".to_string(),
            )),
            other => Err((
                "method_not_found".to_string(),
                format!("unsupported control method: {other}"),
            )),
        }
    }
}

fn lease_error(error: ConnectorError) -> (String, String) {
    let message = error.to_string();
    if message.contains("already running") {
        ("connector_already_running".to_string(), message)
    } else {
        ("connector_error".to_string(), message)
    }
}

fn default_config_json() -> Value {
    json!({
        "serverUrl": "",
        "connectorId": "",
        "connectorToken": "",
        "heartbeatSeconds": 20,
        "reconnectSeconds": 3,
        "syncExistingOnConnect": true,
        "syncIntervalSeconds": 30,
        "statePath": null,
    })
}

pub fn default_config_path() -> PathBuf {
    if let Some(value) = std::env::var_os("AGENT_CONNECTOR_CONFIG") {
        return PathBuf::from(value);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".agents-anywhere").join("connector.json")
}

/// Serve the local control protocol over stdin/stdout until stdin closes.
pub async fn serve_stdio(config_path: Option<PathBuf>) -> Result<(), ConnectorError> {
    let config_path = config_path.unwrap_or_else(default_config_path);
    let logs_path = std::env::var_os("AA_CONNECTOR_LOG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            config_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join("logs")
        });
    let shared = Arc::new(ConnectorShared::new(config_path.clone(), logs_path));
    let controller = Arc::new(ConnectorController::new(shared.clone(), config_path));

    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(line) = out_rx.recv().await {
            if stdout.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            if stdout.write_all(b"\n").await.is_err() {
                break;
            }
            let _ = stdout.flush().await;
        }
    });

    let instance_id = format!("rust-{}", std::process::id());
    let ready = json!({
        "kind": "connector.ready",
        "version": 2,
        "protocol": READY_PROTOCOL,
        "instanceId": instance_id,
        "pid": std::process::id(),
        "configPath": shared.config_path().display().to_string(),
        "runtimePath": shared.runtime_path().display().to_string(),
        "logsPath": shared.logs_path().display().to_string(),
    });
    let _ = out_tx.send(ready.to_string());

    let mut events = shared.subscribe();
    let event_out = out_tx.clone();
    let event_task = tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(event) => {
                    if event_out.send(event.to_string()).is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut shutdown = false;
    while let Ok(Some(line)) = lines.next_line().await {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(trimmed) {
            Ok(value) => value,
            Err(error) => {
                let _ = out_tx.send(
                    json!({
                        "type": "response",
                        "id": Value::Null,
                        "ok": false,
                        "error": { "code": "invalid_json", "message": error.to_string() }
                    })
                    .to_string(),
                );
                continue;
            }
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let method = request.get("method").and_then(Value::as_str).unwrap_or("");
        let params = request.get("params").cloned().unwrap_or(Value::Null);
        if method == "shutdown" {
            controller.shutdown().await;
            let _ = out_tx.send(
                json!({ "type": "response", "id": id, "ok": true, "result": Value::Null })
                    .to_string(),
            );
            shutdown = true;
            break;
        }
        let response = match controller.handle_request(method, &params).await {
            Ok(result) => json!({ "type": "response", "id": id, "ok": true, "result": result }),
            Err((code, message)) => json!({
                "type": "response",
                "id": id,
                "ok": false,
                "error": { "code": code, "message": message }
            }),
        };
        if out_tx.send(response.to_string()).is_err() {
            break;
        }
    }
    if !shutdown {
        controller.shutdown().await;
    }
    event_task.abort();
    let _ = event_task.await;
    drop(out_tx);
    let _ = writer.await;
    Ok(())
}

/// Run one backend connection loop directly for `aa-connector start`.
pub async fn run_start(config_path: Option<PathBuf>) -> Result<(), ConnectorError> {
    let config_path = config_path.unwrap_or_else(default_config_path);
    let config = ConnectorConfig::from_file(&config_path)?;
    let logs_path = std::env::var_os("AA_CONNECTOR_LOG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            config_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join("logs")
        });
    let shared = Arc::new(ConnectorShared::new(config_path.clone(), logs_path));
    let controller = ConnectorController::new(shared.clone(), config_path);
    controller.claim_lease()?;
    controller.shared.clear_failure();
    controller.shared.set_running(true);
    let exit = tokio::select! {
        exit = transport::run_backend(config, shared.clone()) => exit,
        _ = tokio::signal::ctrl_c() => BackendExit::Cancelled,
    };
    controller.stop_runtime().await;
    controller.shared.finish_runtime(exit);
    Ok(())
}

/// Keeps tests deterministic and lets callers inspect timestamps if needed.
#[allow(dead_code)]
fn _unix_now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}
