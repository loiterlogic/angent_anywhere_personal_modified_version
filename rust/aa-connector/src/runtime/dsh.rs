//! Native DSH runtime bridge for the Rust connector.
//!
//! Runs the local MeshCall Router, serves `aa.local.v2.Logs` and
//! `aa.dsh.v2.Sync` to the DSH plugin, publishes the rendezvous file, calls
//! the plugin's `aa.dsh.v2.Bridge` service and relays its event feed to the
//! Server ingest endpoint.

use super::RuntimeFailure;
use crate::ingest::{IngestError, IngestReporter};
use crate::mesh::{
    self, BoxFuture, Hub, MeshClient, RpcError, ServiceDef, ServiceHost, DSH_SYNC_SERVICE,
    LOGS_SERVICE,
};
use crate::time::utc_now;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::{broadcast, Mutex, Notify, RwLock};
use tokio::task::JoinHandle;

pub const DSH_RUNTIME: &str = "dsh";
pub const DEFAULT_STARTUP_TIMEOUT_MS: u64 = 30_000;
pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 60_000;
pub const COMMAND_BRIDGE_UPGRADE_REASON: &str =
    "Upgrade the DSH Bridge to enable native session commands.";
const SYNCING_PHASE_CODE: &str = "syncing";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sha256_hex(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
}

fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        if file.read_exact(&mut buffer).is_ok() {
            return hex(&buffer);
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!("{:016x}{:016x}", nanos as u64, (nanos >> 64) as u64)
        .chars()
        .take(bytes * 2)
        .collect()
}

fn expand_home(raw: &str) -> PathBuf {
    if raw == "~" {
        return std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(raw));
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(raw)
}

/// Canonical absolute path with symlinks collapsed, mirroring Python
/// `Path.resolve(strict=False)` for paths that may not exist yet.
pub fn canonical_path(path: &Path) -> String {
    let expanded = expand_home(&path.to_string_lossy());
    let absolute = if expanded.is_absolute() {
        expanded
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&expanded))
            .unwrap_or(expanded)
    };
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    let mut current = absolute.as_path();
    loop {
        if let Ok(canonical) = std::fs::canonicalize(current) {
            let mut result = canonical;
            for part in suffix.iter().rev() {
                result.push(part);
            }
            return result.to_string_lossy().into_owned();
        }
        let Some(parent) = current.parent() else {
            break;
        };
        if let Some(name) = current.file_name() {
            suffix.push(name.to_os_string());
        }
        current = parent;
    }
    absolute
        .components()
        .collect::<PathBuf>()
        .to_string_lossy()
        .into_owned()
}

pub fn dsh_home(config: &Value) -> PathBuf {
    let configured = config
        .get("dshHome")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(expand_home);
    let path = configured.unwrap_or_else(|| {
        std::env::var_os("DSH_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| expand_home("~/.dsh"))
    });
    PathBuf::from(canonical_path(&path))
}

pub fn legacy_endpoint_path(home: &Path) -> PathBuf {
    home.join("agents-anywhere")
        .join("bridge")
        .join("endpoint.json")
}

/// Session namespace identifying this runtime instance to the plugin.
pub fn session_namespace(connector_id: &str, runtime_id: &str, home: &Path) -> String {
    if runtime_id == DSH_RUNTIME {
        return connector_id.to_string();
    }
    let endpoint = canonical_path(&legacy_endpoint_path(home));
    let digest = sha256_hex(&format!("dsh_bridge_endpoint\0{endpoint}"));
    format!(
        "{connector_id}:{DSH_RUNTIME}:{runtime_id}:{}",
        &digest[..24]
    )
}

/// Platform session identity for one DSH native session.
pub fn platform_session_id(namespace: &str, external_id: &str) -> String {
    let prefix = format!("aa_{}_", &sha256_hex(namespace)[..16]);
    if let Some(rest) = external_id.strip_prefix(&prefix) {
        if !rest.is_empty()
            && rest.len() <= 128
            && rest.chars().all(|character| {
                character.is_alphanumeric() || character == '_' || character == '-'
            })
        {
            return rest.to_string();
        }
    }
    let digest = sha256_hex(&format!("{namespace}:dsh:{external_id}"));
    format!("sess_dsh_{}", &digest[..24])
}

/// Recursively drop runtime-owned turn identity fields before Server ingestion.
pub fn strip_turn_data(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut output = Map::new();
            for (key, item) in map {
                if key == "turnId" || key == "turn_id" {
                    continue;
                }
                output.insert(key, strip_turn_data(item));
            }
            Value::Object(output)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(strip_turn_data).collect()),
        other => other,
    }
}

fn event_time_iso(milliseconds: i64) -> Option<String> {
    if milliseconds <= 0 {
        return None;
    }
    chrono::DateTime::from_timestamp_millis(milliseconds)
        .map(|moment| moment.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
}

fn with_event_time(mut item: Value, fallback: Option<&str>) -> Value {
    let source_time = item
        .get("source")
        .and_then(|source| source.get("time"))
        .and_then(Value::as_i64)
        .and_then(event_time_iso)
        .or_else(|| fallback.map(str::to_string));
    if let Some(time) = source_time {
        if let Some(map) = item.as_object_mut() {
            map.entry("createdAt".to_string())
                .or_insert_with(|| json!(time));
            map.entry("updatedAt".to_string())
                .or_insert_with(|| json!(time));
        }
    }
    item
}

pub fn ordered_env_var(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

// ---------------------------------------------------------------------------
// Local logs service (aa.local.v2.Logs)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct LogEntry {
    seq: u64,
    source: String,
    time: String,
    level: String,
    name: String,
    message: String,
    exception: Option<String>,
    details: Option<String>,
}

#[derive(Default)]
struct LogStore {
    entries: Vec<LogEntry>,
    next_seq: u64,
    seen: HashMap<String, u64>,
    tx: Option<broadcast::Sender<LogEntry>>,
}

impl LogStore {
    fn sender(&mut self) -> broadcast::Sender<LogEntry> {
        self.tx
            .get_or_insert_with(|| broadcast::channel(256).0)
            .clone()
    }

    fn write(&mut self, payload: &Value) -> usize {
        let entries = payload
            .get("entries")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for raw in &entries {
            let level = raw.get("level").and_then(Value::as_str).unwrap_or("info");
            let name = raw.get("name").and_then(Value::as_str).unwrap_or("");
            let message = raw.get("message").and_then(Value::as_str).unwrap_or("");
            let details = raw.get("details").and_then(Value::as_str).unwrap_or("");
            match level {
                "error" => {
                    tracing::error!(target: "aa_connector::plugin_log", "{level} {name}: {message} {details}")
                }
                "warn" => {
                    tracing::warn!(target: "aa_connector::plugin_log", "{level} {name}: {message} {details}")
                }
                "debug" | "trace" => {
                    tracing::debug!(target: "aa_connector::plugin_log", "{level} {name}: {message} {details}")
                }
                _ => {
                    tracing::info!(target: "aa_connector::plugin_log", "{level} {name}: {message} {details}")
                }
            }
        }
        let mut accepted = 0usize;
        for raw in entries {
            let producer = raw
                .get("producer")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let event_id = raw
                .get("eventId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let key = format!("{producer}\0{event_id}");
            if !producer.is_empty() && !event_id.is_empty() {
                if let Some(existing) = self.seen.get(&key) {
                    let record = LogEntry {
                        seq: *existing,
                        source: "bridge".to_string(),
                        time: raw
                            .get("time")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        level: raw
                            .get("level")
                            .and_then(Value::as_str)
                            .unwrap_or("info")
                            .to_string(),
                        name: raw
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        message: raw
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        exception: raw
                            .get("exception")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        details: raw
                            .get("details")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    };
                    // Deduplicated retry: still count it as accepted.
                    let _ = record;
                    accepted += 1;
                    continue;
                }
            }
            self.next_seq += 1;
            let seq = self.next_seq;
            let entry = LogEntry {
                seq,
                source: "bridge".to_string(),
                time: raw
                    .get("time")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                level: raw
                    .get("level")
                    .and_then(Value::as_str)
                    .unwrap_or("info")
                    .to_string(),
                name: raw
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                message: raw
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                exception: raw
                    .get("exception")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                details: raw
                    .get("details")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            };
            if self.entries.len() >= 5000 {
                self.entries.drain(0..self.entries.len() - 5000);
            }
            self.entries.push(entry.clone());
            if !producer.is_empty() && !event_id.is_empty() {
                self.seen.insert(key, seq);
            }
            if let Some(tx) = &self.tx {
                let _ = tx.send(entry);
            }
            accepted += 1;
        }
        accepted
    }

    fn entry_json(entry: &LogEntry) -> Value {
        let mut map = Map::new();
        map.insert("seq".into(), json!(entry.seq));
        map.insert("source".into(), json!(entry.source));
        map.insert("time".into(), json!(entry.time));
        map.insert("level".into(), json!(entry.level));
        map.insert("name".into(), json!(entry.name));
        map.insert("message".into(), json!(entry.message));
        if let Some(value) = &entry.exception {
            map.insert("exception".into(), json!(value));
        }
        if let Some(value) = &entry.details {
            map.insert("details".into(), json!(value));
        }
        Value::Object(map)
    }

    fn page(&self, payload: &Value) -> Value {
        let source = payload.get("source").and_then(Value::as_str);
        let before = payload.get("beforeSeq").and_then(Value::as_u64);
        let after = payload.get("afterSeq").and_then(Value::as_u64);
        let limit = payload
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(200)
            .clamp(1, 1000) as usize;
        let rows: Vec<&LogEntry> = self
            .entries
            .iter()
            .filter(|entry| source.is_none_or(|value| entry.source == value))
            .collect();
        let mut selected: Vec<&LogEntry> = rows
            .iter()
            .copied()
            .filter(|entry| {
                before.is_none_or(|value| entry.seq < value)
                    && after.is_none_or(|value| entry.seq > value)
            })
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
            "items": selected.iter().map(|entry| Self::entry_json(entry)).collect::<Vec<_>>(),
            "firstSeq": first_seq,
            "lastSeq": last_seq,
            "total": rows.len(),
            "hasMoreBefore": has_more_before,
            "hasMoreAfter": has_more_after,
        })
    }
}

// ---------------------------------------------------------------------------
// DSH host state: subscriptions, checkpoints, logs, per-session quarantine
// ---------------------------------------------------------------------------

pub struct Subscription {
    pub runtime_id: String,
    pub expected_batch: u64,
    pub projection_version: Option<u64>,
    pub durable_checkpoints: bool,
    pub active: bool,
}

pub struct DshHarness {
    pub hub: Arc<Hub>,
    reporter: Arc<RwLock<Option<IngestReporter>>>,
    connector_id: RwLock<String>,
    pub subscriptions: Mutex<HashMap<String, Subscription>>,
    pub checkpoints: Mutex<HashMap<String, Value>>,
    logs: Mutex<LogStore>,
    pub quarantined: Mutex<HashMap<String, Value>>,
    shutdown: Arc<Notify>,
    services_task: Mutex<Option<JoinHandle<()>>>,
    pub runtime_connected: Mutex<HashMap<String, bool>>,
}

impl DshHarness {
    pub fn new(reporter: Arc<RwLock<Option<IngestReporter>>>) -> Self {
        Self {
            hub: Arc::new(Hub::new()),
            reporter,
            connector_id: RwLock::new(String::new()),
            subscriptions: Mutex::new(HashMap::new()),
            checkpoints: Mutex::new(HashMap::new()),
            logs: Mutex::new(LogStore::default()),
            quarantined: Mutex::new(HashMap::new()),
            shutdown: Arc::new(Notify::new()),
            services_task: Mutex::new(None),
            runtime_connected: Mutex::new(HashMap::new()),
        }
    }

    pub async fn set_connector_id(&self, connector_id: &str) {
        *self.connector_id.write().await = connector_id.to_string();
    }

    pub async fn connector_id(&self) -> String {
        self.connector_id.read().await.clone()
    }

    pub async fn reporter(&self) -> Option<IngestReporter> {
        self.reporter.read().await.clone()
    }

    pub fn settings(&self, runtime_id: &str) -> Value {
        json!({
            "runtime": DSH_RUNTIME,
            "runtimeId": runtime_id,
        })
    }

    /// Start the router and the local mesh services, once.
    pub async fn start_services(self: &Arc<Self>) {
        let mut guard = self.services_task.lock().await;
        if guard.as_ref().is_some_and(|handle| !handle.is_finished()) {
            return;
        }
        let harness = self.clone();
        let handle = tokio::spawn(async move {
            harness.services_loop().await;
        });
        *guard = Some(handle);
    }

    async fn services_loop(self: Arc<Self>) {
        loop {
            if let Err(error) = self.hub.ensure_started().await {
                tracing::warn!(%error, "failed to start local meshcall router");
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
            let services = self.service_defs();
            let instance_id = format!("connector-{}", self.hub.instance_id);
            let result = ServiceHost::serve(
                self.hub.clone(),
                mesh::CONNECTOR_ROLE,
                &instance_id,
                services,
                self.shutdown.clone(),
            )
            .await;
            if let Err(error) = result {
                tracing::warn!(%error, "meshcall service connection ended");
            }
            tokio::select! {
                _ = self.shutdown.notified() => break,
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
        }
    }

    fn service_defs(self: &Arc<Self>) -> Vec<ServiceDef> {
        vec![logs_service(self.clone()), sync_service(self.clone())]
    }

    pub async fn stop(&self) {
        self.shutdown.notify_waiters();
        if let Some(task) = self.services_task.lock().await.take() {
            task.abort();
        }
        self.hub.stop().await;
    }

    pub async fn publish_rendezvous(&self) -> Result<PathBuf, String> {
        let path = mesh::rendezvous_path();
        let payload = json!({
            "version": 2,
            "protocol": "meshcall",
            "instanceId": self.hub.instance_id,
            "pid": std::process::id(),
            "endpoint": self.hub.endpoint_json(),
            "key": self.hub.key(mesh::DSH_BRIDGE_ROLE),
        });
        mesh::write_private_json(&path, &payload).map_err(|error| error.to_string())?;
        Ok(path)
    }

    pub async fn remove_rendezvous(&self) {
        let path = mesh::rendezvous_path();
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                if value.get("instanceId").and_then(Value::as_str)
                    == Some(self.hub.instance_id.as_str())
                {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
    }

    async fn publish(&self, method: &str, params: Value) -> Result<(), RpcError> {
        let reporter = self.reporter().await.ok_or_else(|| {
            RpcError::retryable("backend_unavailable", "connector is not authenticated")
        })?;
        reporter
            .notify(method, strip_turn_data(params))
            .await
            .map_err(|error| RpcError::retryable("backend_unavailable", error.to_string()))
    }

    async fn post_notifications(&self, notifications: &[Value]) -> Result<(), RpcError> {
        let reporter = self.reporter().await.ok_or_else(|| {
            RpcError::retryable("backend_unavailable", "connector is not authenticated")
        })?;
        let body: Vec<Value> = notifications
            .iter()
            .map(|notification| strip_turn_data(notification.clone()))
            .collect();
        // The Server applies a whole inventory scan in one statement, but a
        // large snapshot page can still take minutes on a busy database. A
        // 60 s budget turned those into permanent `backend_unavailable`
        // retries, so keep the wait generous; the plugin retries on its own.
        match reporter
            .post_notifications(&body, Duration::from_secs(180))
            .await
        {
            Ok(()) => Ok(()),
            Err(IngestError::Unavailable(message)) => {
                Err(RpcError::retryable("backend_unavailable", message))
            }
            Err(IngestError::NotificationRejected {
                retryable,
                first,
                count,
            }) => {
                let message = format!(
                    "backend ingest rejected {count} notification(s); method={} code={}: {}",
                    first.method, first.code, first.message
                );
                tracing::warn!(%message, "DSH ingest batch rejected");
                let mut error = RpcError::new("ingest_rejected", message);
                error.retryable = retryable;
                Err(error)
            }
            Err(error) => Err(RpcError::new("ingest_rejected", error.to_string())),
        }
    }
}

// ---------------------------------------------------------------------------
// Mesh service definitions
// ---------------------------------------------------------------------------

fn logs_service(harness: Arc<DshHarness>) -> ServiceDef {
    ServiceDef::new(LOGS_SERVICE)
        .unary("write", {
            let harness = harness.clone();
            move |payload, _meta| -> BoxFuture<Result<Value, RpcError>> {
                let harness = harness.clone();
                Box::pin(async move {
                    let accepted = harness.logs.lock().await.write(&payload);
                    Ok(json!({"accepted": accepted}))
                })
            }
        })
        .unary("read", {
            let harness = harness.clone();
            move |payload, _meta| -> BoxFuture<Result<Value, RpcError>> {
                let harness = harness.clone();
                Box::pin(async move {
                    let page = harness.logs.lock().await.page(&payload);
                    Ok(page)
                })
            }
        })
        .unary("clear", {
            let harness = harness.clone();
            move |_payload, _meta| -> BoxFuture<Result<Value, RpcError>> {
                let harness = harness.clone();
                Box::pin(async move {
                    let mut logs = harness.logs.lock().await;
                    logs.entries.clear();
                    logs.seen.clear();
                    let page = logs.page(&json!({}));
                    Ok(page)
                })
            }
        })
        .server_stream("tail", {
            let harness = harness.clone();
            move |payload, _meta, tx| -> BoxFuture<Result<(), RpcError>> {
                let harness = harness.clone();
                Box::pin(async move {
                    let since = payload.get("since").and_then(Value::as_u64);
                    let source = payload
                        .get("source")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let (backlog, mut rx) = {
                        let mut logs = harness.logs.lock().await;
                        let sender = logs.sender();
                        let mut selected: Vec<Value> = Vec::new();
                        for entry in &logs.entries {
                            if source.as_deref().is_some_and(|value| entry.source != value) {
                                continue;
                            }
                            if since.is_none_or(|value| entry.seq > value) {
                                selected.push(LogStore::entry_json(entry));
                            }
                        }
                        (selected, sender.subscribe())
                    };
                    for item in backlog {
                        if tx.send(item).await.is_err() {
                            return Ok(());
                        }
                    }
                    loop {
                        match rx.recv().await {
                            Ok(entry) => {
                                if source.as_deref().is_some_and(|value| entry.source != value) {
                                    continue;
                                }
                                if since.is_some_and(|value| entry.seq <= value) {
                                    continue;
                                }
                                if tx.send(LogStore::entry_json(&entry)).await.is_err() {
                                    return Ok(());
                                }
                            }
                            Err(broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(broadcast::error::RecvError::Closed) => return Ok(()),
                        }
                    }
                })
            }
        })
}

fn sync_service(harness: Arc<DshHarness>) -> ServiceDef {
    ServiceDef::new(DSH_SYNC_SERVICE)
        .unary("ingestBatch", {
            let harness = harness.clone();
            move |payload, _meta| -> BoxFuture<Result<Value, RpcError>> {
                let harness = harness.clone();
                Box::pin(async move { ingest_batch(&harness, payload).await })
            }
        })
        .unary("loadCheckpoint", {
            let harness = harness.clone();
            move |payload, _meta| -> BoxFuture<Result<Value, RpcError>> {
                let harness = harness.clone();
                Box::pin(async move {
                    let subscription = payload
                        .get("subscriptionId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !harness
                        .subscriptions
                        .lock()
                        .await
                        .contains_key(subscription)
                    {
                        return Err(RpcError::new(
                            "subscription_unknown",
                            "The Connector no longer runs this sync subscription",
                        ));
                    }
                    let external = payload
                        .get("externalSessionId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let checkpoint = harness.checkpoints.lock().await.get(&external).cloned();
                    Ok(json!({"checkpoint": checkpoint}))
                })
            }
        })
        .unary("saveCheckpoint", {
            let harness = harness.clone();
            move |payload, _meta| -> BoxFuture<Result<Value, RpcError>> {
                let harness = harness.clone();
                Box::pin(async move {
                    let subscription = payload
                        .get("subscriptionId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let active = harness
                        .subscriptions
                        .lock()
                        .await
                        .contains_key(subscription);
                    if !active {
                        return Err(RpcError::new(
                            "subscription_unknown",
                            "The Connector no longer runs this sync subscription",
                        ));
                    }
                    let external = payload
                        .get("externalSessionId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if let Some(checkpoint) = valid_checkpoint(payload.get("checkpoint")) {
                        if !harness.quarantined.lock().await.values().any(|record| {
                            record.get("externalSessionId").and_then(Value::as_str)
                                == Some(external.as_str())
                        }) {
                            harness
                                .checkpoints
                                .lock()
                                .await
                                .insert(external, checkpoint);
                        }
                    }
                    Ok(json!({"ok": true}))
                })
            }
        })
        .unary("deleteCheckpoint", {
            let harness = harness.clone();
            move |payload, _meta| -> BoxFuture<Result<Value, RpcError>> {
                let harness = harness.clone();
                Box::pin(async move {
                    let subscription = payload
                        .get("subscriptionId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !harness
                        .subscriptions
                        .lock()
                        .await
                        .contains_key(subscription)
                    {
                        return Err(RpcError::new(
                            "subscription_unknown",
                            "The Connector no longer runs this sync subscription",
                        ));
                    }
                    if let Some(external) = payload.get("externalSessionId").and_then(Value::as_str)
                    {
                        harness.checkpoints.lock().await.remove(external);
                    }
                    Ok(json!({"ok": true}))
                })
            }
        })
        .client_stream("ingestSnapshot", {
            let harness = harness.clone();
            move |payload, _meta, mut rx| -> BoxFuture<Result<Value, RpcError>> {
                let harness = harness.clone();
                Box::pin(async move {
                    let request = payload.get("request").cloned().unwrap_or(Value::Null);
                    let capture_id = request
                        .get("captureId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let subscription = request
                        .get("subscriptionId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if !harness
                        .subscriptions
                        .lock()
                        .await
                        .contains_key(&subscription)
                    {
                        return Err(RpcError::new(
                            "subscription_unknown",
                            "The Connector no longer runs this sync subscription",
                        ));
                    }
                    let session_id = request
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let mut items: Vec<Value> = Vec::new();
                    while let Some(page) = rx.recv().await {
                        let page_capture =
                            page.get("captureId").and_then(Value::as_str).unwrap_or("");
                        if page_capture != capture_id {
                            return Err(RpcError::new(
                                "invalid_argument",
                                "Snapshot page belongs to a different capture",
                            ));
                        }
                        if let Some(page_items) = page.get("items").and_then(Value::as_array) {
                            for item in page_items {
                                if let Some(item_session) =
                                    item.get("sessionId").and_then(Value::as_str)
                                {
                                    if item_session != session_id {
                                        return Err(RpcError::new(
                                            "invalid_argument",
                                            "Invalid snapshot item identity",
                                        ));
                                    }
                                }
                                items.push(item.clone());
                            }
                        }
                    }
                    ingest_snapshot(&harness, &request, items).await
                })
            }
        })
}

fn valid_checkpoint(value: Option<&Value>) -> Option<Value> {
    let map = value?.as_object()?;
    let version = map.get("version")?.as_i64()?;
    let projection = map.get("projectionVersion")?.as_i64()?;
    let through = map.get("throughSeq")?.as_i64()?;
    let settled = map.get("settled")?.as_bool()?;
    let hash = map.get("historyHash")?.as_str()?;
    if version != 1
        || !(2..=3).contains(&projection)
        || !(-1..=9_007_199_254_740_991).contains(&through)
        || !settled
        || hash.len() != 64
        || !hash.chars().all(|character| character.is_ascii_hexdigit())
    {
        return None;
    }
    Some(json!({
        "version": version,
        "projectionVersion": projection,
        "throughSeq": through,
        "historyHash": hash,
        "settled": settled,
    }))
}

fn is_streaming_draft(notice: &Value) -> bool {
    notice.get("method").and_then(Value::as_str) == Some("timeline.itemUpsert")
        && notice
            .get("params")
            .and_then(|params| params.get("item"))
            .and_then(|item| item.get("status"))
            .and_then(Value::as_str)
            == Some("running")
}

async fn ingest_batch(harness: &Arc<DshHarness>, payload: Value) -> Result<Value, RpcError> {
    let batch = payload.get("batch").cloned().unwrap_or(Value::Null);
    let subscription_id = batch
        .get("subscriptionId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let batch_seq = batch.get("batchSeq").and_then(Value::as_u64).unwrap_or(0);
    let projection = batch
        .get("projectionVersion")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let operations = batch
        .get("operations")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    tracing::debug!(%subscription_id, batch_seq, operations = operations.len(), "DSH sync batch");
    let mut subscriptions = harness.subscriptions.lock().await;
    let Some(subscription) = subscriptions.get_mut(&subscription_id) else {
        tracing::warn!(%subscription_id, batch_seq, "DSH sync batch for unknown subscription");
        return Err(RpcError::new(
            "subscription_unknown",
            "The Connector no longer runs this sync subscription",
        ));
    };
    if !subscription.active || subscription.projection_version.is_none() {
        return Err(RpcError::new(
            "subscription_unknown",
            "The DSH sync subscription already ended",
        ));
    }
    if batch_seq + 1 == subscription.expected_batch {
        // Duplicate delivery whose acknowledgement was lost: idempotent ack.
        return Ok(json!({"ok": true}));
    }
    if batch_seq != subscription.expected_batch {
        return Err(RpcError::new(
            "invalid_argument",
            "Out-of-order event batch; resubscribe to recalibrate",
        ));
    }
    if subscription.projection_version != Some(projection) {
        return Err(RpcError::new("invalid_argument", "Invalid DSH event batch"));
    }
    let runtime_id = subscription.runtime_id.clone();
    drop(subscriptions);

    let mut all_notifications: Vec<Value> = Vec::new();
    for operation in &operations {
        let kind = operation.get("kind").and_then(Value::as_str).unwrap_or("");
        match kind {
            "notifications" => {
                let notifications = operation
                    .get("notifications")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for notice in notifications {
                    let mut notice = notice;
                    let params = notice.get("params").cloned().unwrap_or(Value::Null);
                    if !params.is_object() {
                        return Err(RpcError::new(
                            "invalid_argument",
                            "Invalid runtime notification",
                        ));
                    }
                    let method = notice
                        .get("method")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let mut params = params;
                    if let Some(map) = params.as_object_mut() {
                        map.insert("runtime".into(), json!(DSH_RUNTIME));
                        map.insert("runtimeId".into(), json!(runtime_id));
                    }
                    notice["params"] = params;
                    // Validate timeline items belong to the named session.
                    if method == "timeline.itemUpsert" {
                        let item_session = notice["params"]
                            .get("item")
                            .and_then(|item| item.get("sessionId"))
                            .and_then(Value::as_str);
                        let session_id = notice["params"].get("sessionId").and_then(Value::as_str);
                        if item_session.is_some() && item_session != session_id {
                            return Err(RpcError::new(
                                "invalid_argument",
                                "Incremental item belongs to a different session",
                            ));
                        }
                    }
                    all_notifications.push(json!({"method": method, "params": notice["params"] }));
                }
            }
            "workspace.inventory" => {}
            other => {
                return Err(RpcError::new(
                    "invalid_argument",
                    format!("Unsupported bridge operation: {other}"),
                ))
            }
        }
    }
    if !all_notifications.is_empty() {
        // Post in chunks bounded by the Server's body limit (32 MiB).
        let mut chunk: Vec<Value> = Vec::new();
        let mut bytes = 0usize;
        let mut drafts_only = true;
        for notice in &all_notifications {
            let size = notice.to_string().len();
            if !chunk.is_empty() && bytes + size > 8 * 1024 * 1024 {
                harness.post_notifications(&chunk).await?;
                chunk.clear();
                bytes = 0;
            }
            if !is_streaming_draft(notice) {
                drafts_only = false;
            }
            bytes += size;
            chunk.push(notice.clone());
        }
        if !chunk.is_empty() {
            harness.post_notifications(&chunk).await?;
        }
        let _ = drafts_only;
        // Baseline completion health report.
        for notice in &all_notifications {
            if notice.get("method").and_then(Value::as_str) == Some("session.inventory.complete") {
                let complete = notice["params"]
                    .get("complete")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if complete {
                    let _ = harness
                        .publish(
                            "runtime.statusChanged",
                            json!({
                                "runtime": DSH_RUNTIME,
                                "runtimeId": runtime_id,
                                "status": "running",
                            }),
                        )
                        .await;
                }
            }
        }
    }
    let mut subscriptions = harness.subscriptions.lock().await;
    if let Some(subscription) = subscriptions.get_mut(&subscription_id) {
        subscription.expected_batch += 1;
    }
    Ok(json!({"ok": true}))
}

async fn ingest_snapshot(
    harness: &Arc<DshHarness>,
    request: &Value,
    items: Vec<Value>,
) -> Result<Value, RpcError> {
    let capture_id = request
        .get("captureId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let subscription_id = request
        .get("subscriptionId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let session_id = request
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let meta = request.get("meta").cloned().unwrap_or_else(|| json!({}));
    let runtime_id = {
        let subscriptions = harness.subscriptions.lock().await;
        match subscriptions.get(subscription_id) {
            Some(subscription) => subscription.runtime_id.clone(),
            None => {
                return Err(RpcError::new(
                    "subscription_unknown",
                    "The Connector no longer runs this sync subscription",
                ))
            }
        }
    };
    let external = meta
        .get("externalSessionId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let last_activity = meta.get("lastActivityAt").and_then(Value::as_str);
    let items: Vec<Value> = items
        .into_iter()
        .map(|item| with_event_time(item, last_activity))
        .collect();
    let _ = capture_id;

    let reporter = harness.reporter().await.ok_or_else(|| {
        RpcError::retryable("backend_unavailable", "connector is not authenticated")
    })?;

    // Build notifications the same way the Python snapshot encoder does.
    let binding = json!({
        "runtime": DSH_RUNTIME,
        "runtimeId": runtime_id,
        "sessionId": session_id,
    });
    let mut meta_params = meta.clone();
    if let Some(map) = meta_params.as_object_mut() {
        map.insert("runtime".into(), json!(DSH_RUNTIME));
        map.insert("runtimeId".into(), json!(runtime_id));
        map.insert("sessionId".into(), json!(session_id));
    }
    let meta_notice = json!({"method": "session.meta.upsert", "params": meta_params});

    // Determine whether orderSeq ranges are usable and split into pages.
    let page_limit = 8 * 1024 * 1024usize;
    let all_ordered = items
        .iter()
        .all(|item| item.get("orderSeq").and_then(Value::as_i64).is_some());
    let total = items.len();
    let mut pages: Vec<(usize, usize, Option<i64>, Option<i64>)> = Vec::new();
    if total == 0 {
        pages.push((0, 0, None, None));
    } else {
        let mut start = 0usize;
        let mut bytes = 0usize;
        let mut iter_index = 0usize;
        while iter_index < total {
            let size = items[iter_index].to_string().len();
            if iter_index > start && bytes + size > page_limit {
                pages.push((start, iter_index, None, None));
                start = iter_index;
                bytes = 0;
            }
            bytes += size;
            iter_index += 1;
        }
        pages.push((start, total, None, None));
    }
    let paged = pages.len() > 1;
    let mut through_max: Vec<i64> = Vec::new();
    if all_ordered {
        let mut current = i64::MIN;
        for item in &items {
            let seq = item.get("orderSeq").and_then(Value::as_i64).unwrap_or(0);
            current = current.max(seq);
            through_max.push(current);
        }
    }
    for (page_index, (start, end, _, _)) in pages.iter().copied().enumerate() {
        let page_items = if start < end {
            items[start..end].to_vec()
        } else {
            Vec::new()
        };
        let first = page_index == 0;
        let mut params_map = binding.as_object().cloned().unwrap_or_default();
        params_map.insert("externalSessionId".into(), json!(external));
        params_map.insert("complete".into(), json!(first));
        params_map.insert("items".into(), Value::Array(page_items));
        let mut params = Value::Object(params_map);
        if let Some(map) = params.as_object_mut() {
            if paged && all_ordered {
                let mut range = Map::new();
                if !first {
                    range.insert("afterOrderSeq".into(), json!(through_max[start - 1]));
                }
                if end < total {
                    range.insert("throughOrderSeq".into(), json!(through_max[end - 1]));
                }
                if !range.is_empty() {
                    map.insert("snapshotRange".into(), Value::Object(range));
                }
            }
        }
        let mut notifications = Vec::new();
        if first {
            notifications.push(meta_notice.clone());
        }
        notifications.push(json!({"method": "timeline.sync", "params": params}));
        let body: Vec<Value> = notifications
            .iter()
            .map(|notice| strip_turn_data(notice.clone()))
            .collect();
        match reporter
            .post_notifications(&body, Duration::from_secs(300))
            .await
        {
            Ok(()) => {}
            Err(IngestError::NotificationRejected { .. }) | Err(IngestError::Rejected(_)) => {
                let mut quarantined = harness.quarantined.lock().await;
                quarantined.insert(
                    session_id.clone(),
                    json!({"externalSessionId": external, "reason": "history_rejected"}),
                );
                let _ = harness
                    .publish(
                        "session.source.updated",
                        json!({
                            "sessionId": session_id,
                            "externalSessionId": external,
                            "availability": "unavailable",
                            "reason": "history_rejected",
                            "observedAt": utc_now(),
                            "observationOrigin": "event",
                        }),
                    )
                    .await;
                return Ok(json!({
                    "accepted": false,
                    "quarantined": true,
                    "reason": "history_rejected",
                }));
            }
            Err(IngestError::Unavailable(message)) => {
                return Err(RpcError::retryable("backend_unavailable", message))
            }
            Err(error) => return Err(RpcError::new("ingest_rejected", error.to_string())),
        }
    }
    Ok(json!({"accepted": true, "quarantined": false}))
}

// ---------------------------------------------------------------------------
// DSH runtime instance
// ---------------------------------------------------------------------------

pub struct DshRuntime {
    pub harness: Arc<DshHarness>,
    pub runtime_id: String,
    pub connector_id: String,
    pub namespace: String,
    pub dsh_home: PathBuf,
    startup_timeout: Duration,
    request_timeout: Duration,
    #[allow(dead_code)]
    max_restart_attempts: u32,
    restart_backoff: Duration,
    default_agent_preset: Option<String>,
    client: Mutex<Option<Arc<MeshClient>>>,
    task: Mutex<Option<JoinHandle<()>>>,
    stopping: AtomicBool,
    subscription_id: Mutex<Option<String>>,
    status_phase: Mutex<Value>,
    last_error: Mutex<Option<Value>>,
}

impl DshRuntime {
    pub async fn start(
        harness: Arc<DshHarness>,
        runtime_id: String,
        config: &Value,
    ) -> Result<Arc<Self>, RuntimeFailure> {
        let home = dsh_home(config);
        let startup_ms = config
            .get("startupTimeoutMs")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_STARTUP_TIMEOUT_MS)
            .clamp(100, 600_000);
        let request_ms = config
            .get("requestTimeoutMs")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_REQUEST_TIMEOUT_MS)
            .clamp(100, 600_000);
        let restart_ms = config
            .get("restartBackoffMs")
            .and_then(Value::as_u64)
            .unwrap_or(1000)
            .clamp(100, 600_000);
        let attempts = config
            .get("maxRestartAttempts")
            .and_then(Value::as_u64)
            .unwrap_or(3)
            .min(10) as u32;
        let preset = config
            .get("defaultAgentPreset")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let connector_id = harness.connector_id().await;
        if connector_id.is_empty() {
            return Err(RuntimeFailure::new(
                "runtime_unavailable",
                "connector id is not configured",
            ));
        }
        let namespace = session_namespace(&connector_id, &runtime_id, &home);
        let runtime = Arc::new(Self {
            harness: harness.clone(),
            runtime_id: runtime_id.clone(),
            connector_id,
            namespace,
            dsh_home: home,
            startup_timeout: Duration::from_millis(startup_ms),
            request_timeout: Duration::from_millis(request_ms),
            max_restart_attempts: attempts,
            restart_backoff: Duration::from_millis(restart_ms),
            default_agent_preset: preset,
            client: Mutex::new(None),
            task: Mutex::new(None),
            stopping: AtomicBool::new(false),
            subscription_id: Mutex::new(None),
            status_phase: Mutex::new(
                json!({"code": "connecting", "message": "正在连接 DSH 并同步会话…", "retryable": true}),
            ),
            last_error: Mutex::new(None),
        });
        harness.start_services().await;
        runtime.publish_status("starting", Some(json!({"code": "connecting", "message": "正在连接 DSH 并同步会话…", "retryable": true})), None).await;
        let task = tokio::spawn({
            let runtime = runtime.clone();
            async move { runtime.run().await }
        });
        *runtime.task.lock().await = Some(task);
        Ok(runtime)
    }

    async fn publish_status(&self, status: &str, phase: Option<Value>, error: Option<Value>) {
        let mut params = json!({
            "runtime": DSH_RUNTIME,
            "runtimeId": self.runtime_id,
            "status": status,
        });
        if let Some(phase) = &phase {
            params["phase"] = phase.clone();
        }
        if let Some(error) = &error {
            params["error"] = error.clone();
        }
        if let Some(reporter) = self.harness.reporter().await {
            let _ = reporter.notify("runtime.statusChanged", params).await;
        }
    }

    async fn set_phase(&self, phase: Value) {
        *self.status_phase.lock().await = phase;
    }

    pub async fn metadata(&self) -> Value {
        json!({
            "aa-session-namespace": self.namespace,
            "aa-connector-id": self.connector_id,
        })
    }

    async fn require_client(&self) -> Result<Arc<MeshClient>, RuntimeFailure> {
        let guard = self.client.lock().await;
        guard.clone().ok_or_else(|| {
            RuntimeFailure::new("runtime_unavailable", "DSH bridge is not connected")
        })
    }

    async fn call_raw(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let client = self
            .require_client()
            .await
            .map_err(|error| RpcError::new(error.code, error.message))?;
        let metadata = self.metadata().await;
        client
            .call_unary(
                mesh::DSH_BRIDGE_SERVICE,
                method,
                params,
                Some(metadata),
                self.request_timeout,
            )
            .await
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value, RuntimeFailure> {
        match self.call_raw(method, params).await {
            Ok(value) => Ok(value),
            Err(error) => Err(map_bridge_error(method, error)),
        }
    }

    /// Persistent event-feed loop plus reconnect supervision.
    async fn run(self: Arc<Self>) {
        let mut backoff = self.restart_backoff;
        loop {
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }
            match self.connect_once().await {
                Ok(()) => {
                    backoff = self.restart_backoff;
                    let reason = self.run_sync_loop().await;
                    if self.stopping.load(Ordering::SeqCst) {
                        break;
                    }
                    let message = reason.unwrap_or_else(|| "DSH bridge disconnected".to_string());
                    tracing::warn!(runtime_id = %self.runtime_id, %message, "DSH bridge connection lost; reconnecting");
                    *self.last_error.lock().await = Some(json!({
                        "code": "runtime_unavailable",
                        "message": "DSH 已断开，正在等待本地 Bridge 恢复；请确认 DSH 和手机连接插件已启动。",
                        "retryable": true,
                    }));
                    self.publish_status(
                        "error",
                        Some(json!({
                            "code": "runtime_unavailable",
                            "message": "DSH 已断开，正在等待本地 Bridge 恢复；请确认 DSH 和手机连接插件已启动。",
                            "retryable": true,
                        })),
                        None,
                    )
                    .await;
                    *self.client.lock().await = None;
                }
                Err(error) => {
                    tracing::debug!(runtime_id = %self.runtime_id, message = %error.message, "DSH bridge not ready");
                    self.set_phase(json!({
                        "code": "waiting_bridge",
                        "message": "正在等待本地 DSH Bridge；请启动 DSH 并启用手机连接插件。",
                        "retryable": true,
                    }))
                    .await;
                    self.publish_status(
                        "starting",
                        Some(json!({
                            "code": "waiting_bridge",
                            "message": "正在等待本地 DSH Bridge；请启动 DSH 并启用手机连接插件。",
                            "retryable": true,
                        })),
                        None,
                    )
                    .await;
                }
            }
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(5));
        }
        // Cleanup on stop.
        self.close_bridge().await;
    }

    async fn close_bridge(&self) {
        if let Some(subscription) = self.subscription_id.lock().await.take() {
            self.harness
                .subscriptions
                .lock()
                .await
                .remove(&subscription);
        }
        if let Some(client) = self.client.lock().await.take() {
            client.close().await;
        }
    }

    async fn connect_once(&self) -> Result<(), RuntimeFailure> {
        if self.harness.hub.ensure_started().await.is_err() {
            return Err(RuntimeFailure::new(
                "runtime_unavailable",
                "无法启动本机 MeshCall Router",
            ));
        }
        if let Err(error) = self.harness.publish_rendezvous().await {
            return Err(RuntimeFailure::new(
                "runtime_unavailable",
                format!("无法发布 DSH 桥接端点：{error}"),
            ));
        }
        let mut client = self.client.lock().await.clone();
        if client.is_none() {
            let socket = self.harness.hub.socket().to_path_buf();
            let key = self.harness.hub.key(mesh::CONNECTOR_ROLE);
            let peer = format!("connector-{}", self.harness.hub.instance_id);
            let connected = MeshClient::connect(&socket, &key, &peer)
                .await
                .map_err(|error| RuntimeFailure::new("runtime_unavailable", error))?;
            let connected = Arc::new(connected);
            *self.client.lock().await = Some(connected.clone());
            client = Some(connected);
        }
        let client = client.expect("client was set");
        self.set_phase(
            json!({"code": "connecting", "message": "正在连接 DSH 并同步会话…", "retryable": true}),
        )
        .await;
        let deadline =
            tokio::time::Instant::now() + self.startup_timeout.min(Duration::from_secs(2));
        let initialize = json!({
            "protocolVersion": "2.0",
            "runtime": DSH_RUNTIME,
            "clientInfo": {"name": "agents-anywhere-connector", "version": "2.0"},
        });
        loop {
            let metadata = self.metadata().await;
            match client
                .call_unary(
                    mesh::DSH_BRIDGE_SERVICE,
                    "initialize",
                    initialize.clone(),
                    Some(metadata),
                    Duration::from_millis(800),
                )
                .await
            {
                Ok(result) => {
                    let identity = result.get("identity").cloned().unwrap_or(Value::Null);
                    if identity.get("runtime").and_then(Value::as_str) != Some(DSH_RUNTIME) {
                        return Err(RuntimeFailure::new(
                            "runtime_unavailable",
                            "DSH bridge returned an invalid identity",
                        ));
                    }
                    let protocol = identity
                        .get("protocolVersion")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !protocol.starts_with("2.") {
                        return Err(RuntimeFailure::new(
                            "runtime_unavailable",
                            "DSH bridge protocol is incompatible",
                        ));
                    }
                    break;
                }
                Err(error) if error.code == "unavailable" => {
                    if tokio::time::Instant::now() >= deadline {
                        return Err(RuntimeFailure::new(
                            "runtime_unavailable",
                            "DSH bridge is not registered on the local Router",
                        ));
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(error) => {
                    return Err(map_bridge_error("initialize", error));
                }
            }
        }
        // Runtime capabilities + catalogs.
        let capabilities = match self.request("getRuntimeCapabilities", json!({})).await {
            Ok(value) => Some(capability_payload(
                &value,
                &self.runtime_id,
                &self.connector_id,
                None,
            )),
            Err(error) => {
                tracing::warn!(runtime_id = %self.runtime_id, code = %error.code, message = %error.message, "DSH runtime capabilities unavailable");
                None
            }
        };
        if let Some(capabilities) = capabilities.clone() {
            if let Some(reporter) = self.harness.reporter().await {
                let _ = reporter
                    .notify("runtime.capability.updated", capabilities)
                    .await;
            }
        }
        let supported: Vec<String> = capabilities
            .as_ref()
            .and_then(|set| set.get("capabilities"))
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter(|item| {
                        item.get("supported").and_then(Value::as_bool) == Some(true)
                            && item.get("available").and_then(Value::as_bool) == Some(true)
                            && item.get("allowed").and_then(Value::as_bool) == Some(true)
                    })
                    .filter_map(|item| item.get("capabilityId").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if supported.iter().any(|id| id == "catalog.model") {
            if let Ok(models) = self.request("listModels", json!({"limit": 10000})).await {
                if let Some(reporter) = self.harness.reporter().await {
                    let catalog =
                        model_catalog_payload(&models, &self.runtime_id, &self.connector_id);
                    let _ = reporter.notify("catalog.model.update", catalog).await;
                }
            }
        }
        if supported.iter().any(|id| id == "catalog.permission") {
            if let Ok(permissions) = self
                .request("listPermissions", json!({"limit": 10000}))
                .await
            {
                if let Some(reporter) = self.harness.reporter().await {
                    let catalog = permission_catalog_payload(
                        &permissions,
                        &self.runtime_id,
                        &self.connector_id,
                    );
                    let _ = reporter.notify("catalog.permission.update", catalog).await;
                }
            }
        }
        *self.last_error.lock().await = None;
        Ok(())
    }

    async fn run_sync_loop(&self) -> Option<String> {
        self.publish_status(
            "running",
            Some(json!({
                "code": SYNCING_PHASE_CODE,
                "message": "正在同步 DSH 会话…",
                "retryable": true,
            })),
            None,
        )
        .await;
        let mut failures = 0u32;
        loop {
            if self.stopping.load(Ordering::SeqCst) {
                return None;
            }
            match self.subscribe_once().await {
                Ok(()) => return Some("The DSH plugin ended the sync stream".to_string()),
                Err(error) if error.code == "unavailable" || error.retryable => {
                    failures += 1;
                    let delay = (self.restart_backoff
                        * 2u32.saturating_pow(failures.min(5).saturating_sub(1)))
                    .min(Duration::from_secs(30));
                    tracing::warn!(runtime_id = %self.runtime_id, code = %error.code, message = %error.message, "DSH event sync interrupted; resubscribing");
                    self.publish_status(
                        "running",
                        Some(json!({
                            "code": "sync_interrupted",
                            "message": "DSH 会话同步中断，正在重试…",
                            "retryable": true,
                        })),
                        None,
                    )
                    .await;
                    if error.code == "unavailable" {
                        return Some(error.message);
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(delay) => {}
                        _ = self.wait_stopping() => return None,
                    }
                }
                Err(error) => {
                    failures += 1;
                    tracing::warn!(runtime_id = %self.runtime_id, code = %error.code, message = %error.message, "DSH sync stream failed");
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                        _ = self.wait_stopping() => return None,
                    }
                }
            }
        }
    }

    async fn wait_stopping(&self) {
        loop {
            if self.stopping.load(Ordering::SeqCst) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn subscribe_once(&self) -> Result<(), RpcError> {
        let client = self
            .require_client()
            .await
            .map_err(|error| RpcError::new(error.code, error.message))?;
        let subscription_id = random_hex(16);
        {
            let mut subscriptions = self.harness.subscriptions.lock().await;
            subscriptions.insert(
                subscription_id.clone(),
                Subscription {
                    runtime_id: self.runtime_id.clone(),
                    expected_batch: 1,
                    projection_version: None,
                    durable_checkpoints: false,
                    active: false,
                },
            );
        }
        *self.subscription_id.lock().await = Some(subscription_id.clone());
        let metadata = self.metadata().await;
        let (mut items, mut done) = match client
            .call_server_stream(
                mesh::DSH_BRIDGE_SERVICE,
                "sync",
                json!({"subscriptionId": subscription_id, "checkpointVersion": 1}),
                Some(metadata),
            )
            .await
        {
            Ok(value) => value,
            Err(error) => {
                self.harness
                    .subscriptions
                    .lock()
                    .await
                    .remove(&subscription_id);
                return Err(error);
            }
        };
        let mut confirmed = false;
        tracing::info!(runtime_id = %self.runtime_id, %subscription_id, "DSH sync stream opened");
        loop {
            let finished_error: Option<RpcError> = tokio::select! {
                maybe_item = items.recv() => {
                    match maybe_item {
                        Some(item) => {
                            if item.get("kind").and_then(Value::as_str) == Some("subscribed") {
                                let projection = item.get("projectionVersion").and_then(Value::as_u64);
                                if !matches!(projection, Some(2) | Some(3)) {
                                    let error = RpcError::new("invalid_argument", "Unsupported DSH projection version");
                                    self.harness.subscriptions.lock().await.remove(&subscription_id);
                                    return Err(error);
                                }
                                let durable = item.get("checkpointVersion").and_then(Value::as_u64) == Some(1);
                                if let Some(entry) = self.harness.subscriptions.lock().await.get_mut(&subscription_id) {
                                    entry.projection_version = projection;
                                    entry.durable_checkpoints = durable;
                                    entry.active = true;
                                }
                                tracing::info!(runtime_id = %self.runtime_id, %subscription_id, "DSH sync subscribed");
                                confirmed = true;
                            }
                            continue;
                        }
                        None => {
                            if confirmed {
                                None
                            } else {
                                Some(RpcError::new("unavailable", "sync stream ended before subscribed"))
                            }
                        }
                    }
                }
                result = done.recv() => {
                    match result {
                        Some(Err(error)) => Some(error),
                        _ => {
                            if confirmed {
                                None
                            } else {
                                Some(RpcError::new("unavailable", "sync stream ended before subscribed"))
                            }
                        }
                    }
                }
                _ = self.wait_stopping() => None,
            };
            if self.stopping.load(Ordering::SeqCst) {
                self.harness
                    .subscriptions
                    .lock()
                    .await
                    .remove(&subscription_id);
                *self.subscription_id.lock().await = None;
                return Ok(());
            }
            self.harness
                .subscriptions
                .lock()
                .await
                .remove(&subscription_id);
            *self.subscription_id.lock().await = None;
            return Err(finished_error
                .unwrap_or_else(|| RpcError::retryable("unavailable", "sync stream ended")));
        }
    }

    pub async fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(task) = self.task.lock().await.take() {
            task.abort();
        }
        self.harness.subscriptions.lock().await.clear();
        *self.subscription_id.lock().await = None;
        self.harness.remove_rendezvous().await;
        self.close_bridge().await;
    }

    pub async fn status(&self) -> Value {
        json!({
            "runtimeId": self.runtime_id,
            "runtime": DSH_RUNTIME,
            "status": "running",
            "phase": self.status_phase.lock().await.clone(),
            "error": self.last_error.lock().await.clone(),
        })
    }

    // -- RPC surface ---------------------------------------------------------

    pub async fn capabilities(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let payload = self.request("getRuntimeCapabilities", json!({})).await?;
        let session_id = params.get("sessionId").and_then(Value::as_str);
        let capability_set =
            capability_payload(&payload, &self.runtime_id, &self.connector_id, session_id);
        Ok(json!({
            "capabilitySet": capability_set,
            "runtime": DSH_RUNTIME,
            "runtimeId": self.runtime_id,
        }))
    }

    pub async fn model_catalog(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let result = self
            .request(
                "listModels",
                json!({
                    "query": params.get("query").cloned().unwrap_or(Value::Null),
                    "limit": params.get("limit").and_then(Value::as_u64).unwrap_or(200),
                }),
            )
            .await?;
        Ok(json!({
            "catalog": model_catalog_payload(&result, &self.runtime_id, &self.connector_id),
            "runtime": DSH_RUNTIME,
            "runtimeId": self.runtime_id,
        }))
    }

    pub async fn permission_catalog(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let result = self
            .request(
                "listPermissions",
                json!({
                    "query": params.get("query").cloned().unwrap_or(Value::Null),
                    "limit": params.get("limit").and_then(Value::as_u64).unwrap_or(200),
                }),
            )
            .await?;
        Ok(json!({
            "catalog": permission_catalog_payload(&result, &self.runtime_id, &self.connector_id),
            "runtime": DSH_RUNTIME,
            "runtimeId": self.runtime_id,
        }))
    }

    pub async fn commands(&self) -> Result<Value, RuntimeFailure> {
        Ok(json!({"commands": [], "runtime": DSH_RUNTIME, "runtimeId": self.runtime_id}))
    }

    async fn locate_session(&self, params: &Value) -> (Value, Option<String>) {
        let session_id = params.get("sessionId").cloned().unwrap_or(Value::Null);
        let external = params
            .get("externalSessionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        (session_id, external)
    }

    pub async fn session_discover(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let limit = params
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(100)
            .clamp(1, 1000);
        let force = params.get("force").and_then(Value::as_bool).unwrap_or(true);
        let mut cursor = params
            .get("cursor")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let mut sessions: Vec<Value> = Vec::new();
        let mut seen_cursors = std::collections::HashSet::new();
        loop {
            let result = self
                .request(
                    "listSessions",
                    json!({"limit": limit, "cursor": cursor, "force": force}),
                )
                .await?;
            if let Some(items) = result.get("sessions").and_then(Value::as_array) {
                for item in items {
                    let mut meta = session_meta_payload(item);
                    if let Some(map) = meta.as_object_mut() {
                        map.insert("runtimeId".into(), json!(self.runtime_id));
                    }
                    sessions.push(meta);
                }
            }
            let next = result
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            match next {
                Some(next) if seen_cursors.insert(next.clone()) => {
                    cursor = Some(next);
                }
                _ => break,
            }
        }
        Ok(
            json!({"sessions": sessions, "nextCursor": null, "runtime": DSH_RUNTIME, "runtimeId": self.runtime_id}),
        )
    }

    pub async fn session_create(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| RuntimeFailure::new("invalid_request", "sessionId is required"))?
            .to_string();
        let content = params
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let client_message_id = params
            .get("clientMessageId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let mut bridge_params = Map::new();
        bridge_params.insert("sessionId".into(), json!(session_id));
        bridge_params.insert("content".into(), json!(content));
        bridge_params.insert("clientMessageId".into(), json!(client_message_id));
        if let Some(cwd) = params.get("cwd").and_then(Value::as_str) {
            bridge_params.insert("cwd".into(), json!(cwd));
        }
        bridge_params.insert(
            "selections".into(),
            params
                .get("selections")
                .filter(|value| value.is_object())
                .cloned()
                .unwrap_or_else(|| json!({})),
        );
        if params
            .get("planningIntent")
            .is_some_and(|value| !value.is_null())
        {
            bridge_params.insert("planningIntent".into(), json!(true));
        }
        let preset = match &self.default_agent_preset {
            Some(preset) => Some(preset.clone()),
            None => match self.request("listAgentPresets", json!({})).await {
                Ok(catalog) => catalog
                    .get("configField")
                    .and_then(|field| field.get("default"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
                Err(_) => None,
            },
        };
        if let Some(preset) = preset {
            bridge_params.insert("agentPreset".into(), json!(preset));
        }
        let result = self
            .request("createAndStartSession", Value::Object(bridge_params))
            .await?;
        Ok(operation_payload(&result, &self.runtime_id, &session_id))
    }

    pub async fn session_send_message(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (session_id, external) = self.locate_session(params).await;
        let content = params
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let client_message_id = params
            .get("clientMessageId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let mut bridge_params = Map::new();
        bridge_params.insert("sessionId".into(), session_id.clone());
        if let Some(external) = &external {
            bridge_params.insert("externalSessionId".into(), json!(external));
        }
        bridge_params.insert("content".into(), json!(content));
        bridge_params.insert("clientMessageId".into(), json!(client_message_id));
        if let Some(cwd) = params.get("cwd").and_then(Value::as_str) {
            bridge_params.insert("cwd".into(), json!(cwd));
        }
        if let Some(selections) = params.get("selections").filter(|value| value.is_object()) {
            bridge_params.insert("selections".into(), selections.clone());
        }
        let result = self
            .request("startTurn", Value::Object(bridge_params))
            .await?;
        let session = session_id.as_str().unwrap_or("");
        Ok(operation_payload(&result, &self.runtime_id, session))
    }

    pub async fn session_interrupt(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (session_id, external) = self.locate_session(params).await;
        let mut bridge_params = Map::new();
        bridge_params.insert("sessionId".into(), session_id);
        if let Some(external) = &external {
            bridge_params.insert("externalSessionId".into(), json!(external));
        }
        let result = self
            .request("interruptSession", Value::Object(bridge_params))
            .await?;
        Ok(operation_payload(&result, &self.runtime_id, ""))
    }

    pub async fn session_state(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (session_id, external) = self.locate_session(params).await;
        let mut bridge_params = Map::new();
        bridge_params.insert("sessionId".into(), session_id.clone());
        if let Some(external) = &external {
            bridge_params.insert("externalSessionId".into(), json!(external));
        }
        let state = self
            .request("getSessionState", Value::Object(bridge_params))
            .await?;
        if let Some(source) = state.get("sourceState").filter(|value| value.is_object()) {
            let mut params = source.clone();
            if let Some(map) = params.as_object_mut() {
                map.insert("sessionId".into(), session_id.clone());
                if let Some(external) = &external {
                    map.insert("externalSessionId".into(), json!(external));
                }
                map.insert("runtime".into(), json!(DSH_RUNTIME));
                map.insert("runtimeId".into(), json!(self.runtime_id));
                map.insert("observationOrigin".into(), json!("operation"));
            }
            if let Some(reporter) = self.harness.reporter().await {
                let _ = reporter
                    .notify("session.source.updated", strip_turn_data(params))
                    .await;
            }
        }
        let mut state = state;
        if let Some(map) = state.as_object_mut() {
            map.insert("runtime".into(), json!(DSH_RUNTIME));
            map.insert("runtimeId".into(), json!(self.runtime_id));
            if !map.contains_key("sessionId") {
                map.insert("sessionId".into(), session_id);
            }
        }
        Ok(json!({"state": state, "runtime": DSH_RUNTIME, "runtimeId": self.runtime_id}))
    }

    pub async fn session_capabilities(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (session_id, external) = self.locate_session(params).await;
        let mut bridge_params = Map::new();
        bridge_params.insert("sessionId".into(), session_id.clone());
        if let Some(external) = &external {
            bridge_params.insert("externalSessionId".into(), json!(external));
        }
        let payload = self
            .request("getSessionCapabilities", Value::Object(bridge_params))
            .await?;
        let session = session_id.as_str();
        let capability_set =
            capability_payload(&payload, &self.runtime_id, &self.connector_id, session);
        Ok(json!({
            "capabilitySet": capability_set,
            "runtime": DSH_RUNTIME,
            "runtimeId": self.runtime_id,
        }))
    }

    pub async fn session_notices(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (session_id, external) = self.locate_session(params).await;
        let mut bridge_params = Map::new();
        bridge_params.insert("sessionId".into(), session_id.clone());
        if let Some(external) = &external {
            bridge_params.insert("externalSessionId".into(), json!(external));
        }
        let result = self
            .request("getSessionNotices", Value::Object(bridge_params))
            .await?;
        let notices: Vec<Value> = result
            .get("notices")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|notice| notice_payload(&notice, session_id.as_str().unwrap_or("")))
            .collect();
        Ok(json!({"notices": notices, "runtime": DSH_RUNTIME, "runtimeId": self.runtime_id}))
    }

    pub async fn session_commands(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (session_id, external) = self.locate_session(params).await;
        let capabilities = self.session_capabilities(params).await?;
        let command_capability = capabilities
            .get("capabilitySet")
            .and_then(|set| set.get("capabilities"))
            .and_then(Value::as_array)
            .and_then(|items| {
                items.iter().find(|item| {
                    item.get("capabilityId").and_then(Value::as_str) == Some("session.commands")
                })
            });
        let available = command_capability.is_some_and(|capability| {
            capability.get("supported").and_then(Value::as_bool) == Some(true)
                && capability.get("available").and_then(Value::as_bool) == Some(true)
                && capability.get("allowed").and_then(Value::as_bool) == Some(true)
        });
        if !available {
            let reason = command_capability
                .and_then(|capability| capability.get("unavailableReason").and_then(Value::as_str))
                .unwrap_or("Native DSH commands are unavailable for this session.");
            let upgrade = command_capability
                .and_then(|capability| capability.get("metadata"))
                .and_then(|metadata| metadata.get("catalogRevision"))
                .is_none();
            return Err(RuntimeFailure::new(
                if upgrade {
                    "bridge_upgrade_required"
                } else {
                    "commands_unavailable"
                },
                reason,
            ));
        }
        let mut bridge_params = Map::new();
        bridge_params.insert("sessionId".into(), session_id);
        if let Some(external) = &external {
            bridge_params.insert("externalSessionId".into(), json!(external));
        }
        if let Some(query) = params.get("query").filter(|value| value.is_string()) {
            bridge_params.insert("query".into(), query.clone());
        }
        bridge_params.insert(
            "limit".into(),
            json!(params
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(50)
                .clamp(1, 1000)),
        );
        let result = self
            .request("listCommands", Value::Object(bridge_params))
            .await?;
        let commands = result.get("commands").cloned().unwrap_or_else(|| json!([]));
        Ok(json!({"commands": commands, "runtime": DSH_RUNTIME, "runtimeId": self.runtime_id}))
    }

    pub async fn session_command_execute(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (session_id, external) = self.locate_session(params).await;
        let command = params
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut bridge_params = Map::new();
        bridge_params.insert("sessionId".into(), session_id);
        if let Some(external) = &external {
            bridge_params.insert("externalSessionId".into(), json!(external));
        }
        bridge_params.insert("command".into(), json!(command));
        bridge_params.insert(
            "args".into(),
            params.get("args").cloned().unwrap_or_else(|| json!([])),
        );
        if let Some(raw) = params.get("raw").filter(|value| value.is_string()) {
            bridge_params.insert("raw".into(), raw.clone());
        }
        let result = self
            .request("executeCommand", Value::Object(bridge_params))
            .await?;
        Ok(result)
    }

    pub async fn session_selections_update(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (session_id, external) = self.locate_session(params).await;
        let mut bridge_params = Map::new();
        bridge_params.insert("sessionId".into(), session_id.clone());
        if let Some(external) = &external {
            bridge_params.insert("externalSessionId".into(), json!(external));
        }
        bridge_params.insert(
            "selections".into(),
            params
                .get("selections")
                .cloned()
                .unwrap_or_else(|| json!({})),
        );
        let result = self
            .request("updateSelections", Value::Object(bridge_params))
            .await?;
        let ok = result.get("ok").and_then(Value::as_bool).unwrap_or(true);
        let state = result
            .get("result")
            .and_then(|value| value.get("state"))
            .cloned()
            .or_else(|| result.get("state").cloned());
        if ok {
            let mut payload = Map::new();
            if let Some(state) = state {
                payload.insert("state".into(), state);
            }
            Ok(Value::Object(payload))
        } else {
            let mut payload = Map::new();
            payload.insert("ok".into(), json!(false));
            if let Some(code) = result.get("code").cloned() {
                payload.insert("code".into(), code);
            }
            if let Some(message) = result.get("message").cloned() {
                payload.insert("message".into(), message);
            }
            if let Some(state) = state {
                payload.insert("state".into(), state);
            }
            Ok(Value::Object(payload))
        }
    }

    pub async fn interaction_respond(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (session_id, external) = self.locate_session(params).await;
        let mut bridge_params = Map::new();
        bridge_params.insert("sessionId".into(), session_id);
        if let Some(external) = &external {
            bridge_params.insert("externalSessionId".into(), json!(external));
        }
        for key in ["noticeId", "actionId"] {
            if let Some(value) = params.get(key) {
                bridge_params.insert(key.into(), value.clone());
            }
        }
        bridge_params.insert(
            "inputData".into(),
            params
                .get("inputData")
                .filter(|value| value.is_object())
                .cloned()
                .unwrap_or_else(|| json!({})),
        );
        let result = self
            .request("respondInteraction", Value::Object(bridge_params))
            .await?;
        let ok = result.get("ok").and_then(Value::as_bool).unwrap_or(false);
        let mut payload = Map::new();
        payload.insert("ok".into(), json!(ok));
        if !ok {
            if let Some(code) = result.get("code").cloned() {
                payload.insert("code".into(), code);
            }
            if let Some(message) = result.get("message").cloned() {
                payload.insert("message".into(), message);
            }
        }
        let details = result.get("result").cloned().unwrap_or_else(|| json!({}));
        payload.insert("result".into(), details);
        Ok(Value::Object(payload))
    }

    pub async fn session_sync(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (session_id, external) = self.locate_session(params).await;
        let mut bridge_params = Map::new();
        bridge_params.insert("sessionId".into(), session_id.clone());
        if let Some(external) = &external {
            bridge_params.insert("externalSessionId".into(), json!(external));
        }
        let _ = self
            .request("refreshSync", Value::Object(bridge_params))
            .await?;
        Ok(json!({
            "accepted": true,
            "background": true,
            "sessionId": session_id,
            "externalSessionId": external,
            "items": 0,
            "complete": false,
            "pending": true,
            "runtime": DSH_RUNTIME,
            "runtimeId": self.runtime_id,
        }))
    }

    pub async fn session_steer(&self, _params: &Value) -> Result<Value, RuntimeFailure> {
        Err(RuntimeFailure::new(
            "agent_capability_unsupported",
            "这个 Agent 不支持运行中追加指令",
        ))
    }

    pub fn runtime_id(&self) -> &str {
        &self.runtime_id
    }
}

fn map_bridge_error(method: &str, error: RpcError) -> RuntimeFailure {
    match error.code.as_str() {
        "unavailable" => {
            RuntimeFailure::new("runtime_unavailable", "请启动 DSH，并启用手机连接插件。")
        }
        "deadline_exceeded" | "REQUEST_TIMEOUT" => RuntimeFailure::new(
            "runtime_unavailable",
            format!("DSH bridge {method} timed out"),
        ),
        "UNSUPPORTED_OPERATION" | "METHOD_NOT_FOUND" | "method_not_found" => {
            RuntimeFailure::new("runtime_unsupported", method)
        }
        "INVALID_REQUEST" | "INVALID_PARAMS" | "SESSION_NOT_FOUND" | "invalid_argument" => {
            RuntimeFailure::new("runtime_invalid_request", error.message)
        }
        _code => {
            if error.retryable {
                RuntimeFailure::new("runtime_unavailable", error.message)
            } else {
                RuntimeFailure::new("runtime_upstream_error", error.message)
            }
        }
    }
}

fn operation_payload(result: &Value, runtime_id: &str, session_id: &str) -> Value {
    let mut payload = result.clone();
    if let Some(map) = payload.as_object_mut() {
        map.insert("runtime".into(), json!(DSH_RUNTIME));
        map.insert("runtimeId".into(), json!(runtime_id));
        if !session_id.is_empty() && !map.contains_key("sessionId") {
            map.insert("sessionId".into(), json!(session_id));
        }
    }
    payload
}

fn session_meta_payload(raw: &Value) -> Value {
    json!({
        "runtime": raw.get("runtime").and_then(Value::as_str).unwrap_or(DSH_RUNTIME),
        "sessionId": raw.get("sessionId").cloned().unwrap_or(Value::Null),
        "externalSessionId": raw.get("externalSessionId").cloned().unwrap_or(Value::Null),
        "title": raw.get("title").cloned().unwrap_or(Value::Null),
        "cwd": raw.get("cwd").cloned().unwrap_or(Value::Null),
        "orderingTime": raw.get("orderingTime").cloned().or_else(|| raw.get("lastActivityAt").cloned()).unwrap_or(Value::Null),
        "metadata": raw.get("metadata").cloned().unwrap_or_else(|| json!({})),
    })
}

fn normalized_bool(value: Option<&Value>, default: bool) -> bool {
    value.and_then(Value::as_bool).unwrap_or(default)
}

fn capability_payload(
    raw: &Value,
    runtime_id: &str,
    connector_id: &str,
    session_id: Option<&str>,
) -> Value {
    let runtime = raw
        .get("runtime")
        .and_then(Value::as_str)
        .unwrap_or(DSH_RUNTIME)
        .to_string();
    let session = raw
        .get("sessionId")
        .and_then(Value::as_str)
        .or(session_id)
        .map(str::to_string);
    let mut capabilities: Vec<Value> = Vec::new();
    let mut has_commands = false;
    if let Some(items) = raw.get("capabilities").and_then(Value::as_array) {
        for item in items {
            let Some(map) = item.as_object() else {
                continue;
            };
            let capability_id = map
                .get("capabilityId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let scope = map
                .get("scope")
                .and_then(Value::as_str)
                .unwrap_or(if session.is_some() {
                    "session"
                } else {
                    "runtime"
                });
            let mut supported = normalized_bool(map.get("supported"), true);
            let mut available = normalized_bool(map.get("available"), true);
            let mut allowed = normalized_bool(map.get("allowed"), true);
            let mut metadata = map
                .get("metadata")
                .cloned()
                .filter(|value| value.is_object())
                .unwrap_or_else(|| json!({}));
            let mut unavailable_reason = map
                .get("unavailableReason")
                .and_then(Value::as_str)
                .map(str::to_string);
            if capability_id == "session.commands" {
                has_commands = true;
                if map.get("supported").is_none() {
                    supported = false;
                }
                if map.get("available").is_none() {
                    available = false;
                }
                if map.get("allowed").is_none() {
                    allowed = false;
                }
                let has_revision = metadata
                    .get("catalogRevision")
                    .and_then(Value::as_str)
                    .is_some();
                if !supported && !has_revision {
                    unavailable_reason = Some(COMMAND_BRIDGE_UPGRADE_REASON.to_string());
                }
                if !metadata.is_object() {
                    metadata = json!({});
                }
            }
            let mut capability = Map::new();
            capability.insert("capabilityId".into(), json!(capability_id));
            capability.insert(
                "version".into(),
                json!(map
                    .get("version")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .unwrap_or("1")),
            );
            capability.insert("scope".into(), json!(scope));
            capability.insert("runtime".into(), json!(runtime));
            capability.insert("runtimeId".into(), json!(runtime_id));
            if let Some(session) = &session {
                capability.insert("sessionId".into(), json!(session));
            }
            capability.insert("connectorId".into(), json!(connector_id));
            capability.insert("supported".into(), json!(supported));
            capability.insert("available".into(), json!(available));
            capability.insert("allowed".into(), json!(allowed));
            if let Some(reason) = unavailable_reason {
                capability.insert("unavailableReason".into(), json!(reason));
            }
            capability.insert("metadata".into(), metadata);
            capabilities.push(Value::Object(capability));
        }
    }
    if !has_commands {
        let scope = if session.is_some() {
            "session"
        } else {
            "runtime"
        };
        let mut capability = Map::new();
        capability.insert("capabilityId".into(), json!("session.commands"));
        capability.insert("version".into(), json!("1"));
        capability.insert("scope".into(), json!(scope));
        capability.insert("runtime".into(), json!(runtime));
        capability.insert("runtimeId".into(), json!(runtime_id));
        if let Some(session) = &session {
            capability.insert("sessionId".into(), json!(session));
        }
        capability.insert("connectorId".into(), json!(connector_id));
        capability.insert("supported".into(), json!(false));
        capability.insert("available".into(), json!(false));
        capability.insert("allowed".into(), json!(false));
        capability.insert(
            "unavailableReason".into(),
            json!(COMMAND_BRIDGE_UPGRADE_REASON),
        );
        capability.insert("metadata".into(), json!({}));
        capabilities.push(Value::Object(capability));
    }
    let mut set = Map::new();
    set.insert("runtime".into(), json!(runtime));
    set.insert("runtimeId".into(), json!(runtime_id));
    set.insert(
        "revision".into(),
        json!(raw.get("revision").and_then(Value::as_u64).unwrap_or(0)),
    );
    if let Some(session) = &session {
        set.insert("sessionId".into(), json!(session));
    }
    set.insert("connectorId".into(), json!(connector_id));
    set.insert("capabilities".into(), json!(capabilities));
    set.insert(
        "metadata".into(),
        raw.get("metadata")
            .cloned()
            .filter(|value| value.is_object())
            .unwrap_or_else(|| json!({})),
    );
    Value::Object(set)
}

fn model_catalog_payload(raw: &Value, runtime_id: &str, connector_id: &str) -> Value {
    let _ = connector_id;
    let models: Vec<Value> = raw
        .get("models")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    // Provider group labels and duplicate-name handling, mirroring Python grouping.
    let mut provider_names: HashMap<String, String> = HashMap::new();
    for model in &models {
        let metadata = model.get("metadata").cloned().unwrap_or_else(|| json!({}));
        if let Some(provider) = metadata.get("provider").and_then(Value::as_str) {
            let name = metadata
                .get("providerName")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .unwrap_or(provider);
            provider_names
                .entry(provider.to_string())
                .or_insert_with(|| name.to_string());
        }
    }
    let mut name_counts: HashMap<String, usize> = HashMap::new();
    for name in provider_names.values() {
        *name_counts.entry(name.clone()).or_default() += 1;
    }
    let grouped: Vec<Value> = models
        .iter()
        .map(|model| {
            let metadata = model.get("metadata").cloned().unwrap_or_else(|| json!({}));
            let provider = metadata.get("provider").and_then(Value::as_str);
            let provider_name = provider
                .and_then(|provider| provider_names.get(provider).cloned())
                .or_else(|| provider.map(str::to_string));
            let item_title = provider.and_then(|provider| {
                let name = metadata.get("modelName").and_then(Value::as_str)?;
                let model_id = metadata.get("model").cloned().unwrap_or(Value::Null);
                let twins = models.iter().any(|other| {
                    let other_meta = other.get("metadata").cloned().unwrap_or_else(|| json!({}));
                    other_meta.get("provider").and_then(Value::as_str) == Some(provider)
                        && other_meta.get("modelName").and_then(Value::as_str) == Some(name)
                        && other_meta.get("model").cloned().unwrap_or(Value::Null) != model_id
                });
                if twins {
                    Some(format!(
                        "{name} [{}]",
                        model_id.as_str().unwrap_or_default()
                    ))
                } else {
                    Some(name.to_string())
                }
            });
            let reasoning: Vec<Value> = model
                .get("reasoningItems")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|effort| {
                    let meta = effort.get("metadata").cloned().unwrap_or_else(|| json!({}));
                    let enabled = normalized_bool(effort.get("enabled"), true);
                    let mut out = Map::new();
                    out.insert(
                        "id".into(),
                        effort.get("id").cloned().unwrap_or(Value::Null),
                    );
                    out.insert(
                        "displayName".into(),
                        effort
                            .get("title")
                            .cloned()
                            .or_else(|| effort.get("name").cloned())
                            .unwrap_or(Value::Null),
                    );
                    out.insert(
                        "selectionId".into(),
                        effort.get("selectionId").cloned().unwrap_or(Value::Null),
                    );
                    out.insert(
                        "description".into(),
                        effort.get("description").cloned().unwrap_or(Value::Null),
                    );
                    out.insert(
                        "default".into(),
                        effort.get("default").cloned().unwrap_or(json!(false)),
                    );
                    let mut merged = meta;
                    if let Some(map) = merged.as_object_mut() {
                        map.insert("enabled".into(), json!(enabled));
                        if let Some(reason) = effort.get("disabledReason").cloned() {
                            map.insert("disabledReason".into(), reason);
                        }
                    }
                    out.insert("metadata".into(), merged);
                    Value::Object(out)
                })
                .collect();
            let mut out = Map::new();
            out.insert("id".into(), model.get("id").cloned().unwrap_or(Value::Null));
            out.insert(
                "displayName".into(),
                model
                    .get("title")
                    .cloned()
                    .or_else(|| model.get("displayName").cloned())
                    .unwrap_or(Value::Null),
            );
            out.insert(
                "selectionId".into(),
                model.get("selectionId").cloned().unwrap_or(Value::Null),
            );
            out.insert(
                "description".into(),
                model.get("description").cloned().unwrap_or(Value::Null),
            );
            out.insert(
                "default".into(),
                model.get("default").cloned().unwrap_or(json!(false)),
            );
            out.insert("reasoningItems".into(), Value::Array(reasoning));
            let group = provider_name.as_ref().map(|name| {
                let shared = name_counts.get(name).copied().unwrap_or(0) > 1;
                let title = if shared {
                    format!("{name} / {}", provider.unwrap_or(""))
                } else {
                    name.clone()
                };
                json!({"id": provider, "displayName": title, "itemDisplayName": item_title})
            });
            out.insert("group".into(), group.unwrap_or(Value::Null));
            let mut meta = metadata;
            if let Some(map) = meta.as_object_mut() {
                map.insert(
                    "enabled".into(),
                    json!(normalized_bool(model.get("enabled"), true)),
                );
                if let Some(reason) = model.get("disabledReason").cloned() {
                    map.insert("disabledReason".into(), reason);
                }
            }
            out.insert("metadata".into(), meta);
            Value::Object(out)
        })
        .collect();
    let mut catalog = Map::new();
    catalog.insert("runtime".into(), json!(DSH_RUNTIME));
    catalog.insert("runtimeId".into(), json!(runtime_id));
    catalog.insert(
        "revision".into(),
        json!(raw.get("revision").and_then(Value::as_u64).unwrap_or(0)),
    );
    catalog.insert("models".into(), Value::Array(grouped));
    Value::Object(catalog)
}

fn permission_catalog_payload(raw: &Value, runtime_id: &str, _connector_id: &str) -> Value {
    let permissions: Vec<Value> = raw
        .get("permissions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|item| {
            let meta = item.get("metadata").cloned().unwrap_or_else(|| json!({}));
            let enabled = normalized_bool(item.get("enabled"), true);
            let mut metadata = meta;
            if let Some(map) = metadata.as_object_mut() {
                map.insert("enabled".into(), json!(enabled));
                if let Some(reason) = item.get("disabledReason").cloned() {
                    map.insert("disabledReason".into(), reason);
                }
            }
            json!({
                "id": item.get("id").cloned().unwrap_or(Value::Null),
                "displayName": item.get("title").cloned().or_else(|| item.get("displayName").cloned()).unwrap_or(Value::Null),
                "selectionId": item.get("selectionId").cloned().unwrap_or(Value::Null),
                "description": item.get("description").cloned().unwrap_or(Value::Null),
                "default": false,
                "metadata": metadata,
            })
        })
        .collect();
    json!({
        "runtime": DSH_RUNTIME,
        "runtimeId": runtime_id,
        "revision": raw.get("revision").and_then(Value::as_u64).unwrap_or(0),
        "permissions": permissions,
    })
}

fn notice_payload(raw: &Value, fallback_session: &str) -> Value {
    let notice_type = raw
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("notification");
    let severity = raw
        .get("severity")
        .and_then(Value::as_str)
        .unwrap_or("info");
    let mut source = raw
        .get("source")
        .cloned()
        .filter(|value| value.is_object())
        .unwrap_or_else(|| json!({}));
    if let Some(map) = source.as_object_mut() {
        map.insert("runtime".into(), json!(DSH_RUNTIME));
    }
    let mut out = Map::new();
    out.insert(
        "noticeId".into(),
        raw.get("noticeId").cloned().unwrap_or(Value::Null),
    );
    out.insert(
        "sessionId".into(),
        raw.get("sessionId")
            .cloned()
            .unwrap_or_else(|| json!(fallback_session)),
    );
    out.insert("source".into(), source);
    out.insert("type".into(), json!(notice_type));
    out.insert(
        "title".into(),
        raw.get("title").cloned().unwrap_or(Value::Null),
    );
    out.insert("severity".into(), json!(severity));
    out.insert(
        "status".into(),
        raw.get("status").cloned().unwrap_or_else(|| json!("open")),
    );
    out.insert(
        "responseRequired".into(),
        json!(normalized_bool(raw.get("responseRequired"), false)),
    );
    out.insert(
        "actions".into(),
        raw.get("actions").cloned().unwrap_or_else(|| json!([])),
    );
    out.insert(
        "context".into(),
        raw.get("context")
            .cloned()
            .filter(|value| value.is_object())
            .unwrap_or_else(|| json!({})),
    );
    out.insert(
        "metadata".into(),
        raw.get("metadata")
            .cloned()
            .filter(|value| value.is_object())
            .unwrap_or_else(|| json!({})),
    );
    for key in ["message", "interactionType", "blocking"] {
        if let Some(value) = raw.get(key) {
            if !value.is_null() {
                out.insert(key.into(), value.clone());
            }
        }
    }
    Value::Object(out)
}

/// Start the local mesh services for the connector (call once per backend process).
pub fn start_harness_services(harness: &Arc<DshHarness>) {
    static STARTED: OnceLock<()> = OnceLock::new();
    let _ = STARTED.get_or_init(|| ());
    let harness = harness.clone();
    tokio::spawn(async move {
        harness.start_services().await;
    });
}
