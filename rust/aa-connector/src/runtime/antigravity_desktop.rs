//! Native adapter for the running Antigravity desktop through its official
//! plugin bridge (`antigravity-bridge` sidecar).
//!
//! Compliance boundary: this adapter never launches Antigravity, never reads
//! OAuth material and never calls model endpoints. Every turn is executed by
//! the unmodified desktop runtime through the official sidecar `agentapi`
//! (`startConversation` / `sendMessage`); history is read from the official
//! per-conversation transcript. The sidecar is reached over its loopback
//! server, located by `~/.agentary/antigravity-bridge.json`.
//!
//! Sessions, timeline items and running state are pushed to the Server
//! through `IngestReporter`; session RPCs are answered from in-memory state
//! plus live transcript reads.

use super::http;
use crate::ingest::IngestReporter;
use crate::runtime::RuntimeFailure;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, RwLock};

pub const RUNTIME_DESKTOP: &str = "antigravity-desktop";
const DISCOVERY_ENV: &str = "AA_ANTIGRAVITY_DISCOVERY";
const DEFAULT_MODEL: &str = "gemini-4-neon-high";
const FALLBACK_MODELS: &[(&str, &str, &str)] = &[
    (
        "gemini-4-neon-high",
        "Gemini 4 Neon · 高",
        "Gemini 4 Neon, high thinking",
    ),
    (
        "gemini-4-neon-xhigh",
        "Gemini 4 Neon · 超高",
        "Gemini 4 Neon, extra-high thinking",
    ),
    (
        "gemini-4-carbon-medium",
        "Gemini 4 Carbon · 中",
        "Gemini 4 Carbon, medium thinking",
    ),
    (
        "gemini-4-carbon-high",
        "Gemini 4 Carbon · 高",
        "Gemini 4 Carbon, high thinking",
    ),
    (
        "gemini-4-hydrogen-medium",
        "Gemini 4 Hydrogen · 中",
        "Gemini 4 Hydrogen, medium thinking",
    ),
    (
        "gemini-4-hydrogen-high",
        "Gemini 4 Hydrogen · 高",
        "Gemini 4 Hydrogen, high thinking",
    ),
    (
        "claude-opus-5-5-medium",
        "Claude Opus 5.5 · 中",
        "Claude Opus 5.5, medium thinking",
    ),
    (
        "claude-opus-5-5-high",
        "Claude Opus 5.5 · 高",
        "Claude Opus 5.5, high thinking",
    ),
    (
        "claude-sonnet-5-5-medium",
        "Claude Sonnet 5.5 · 中",
        "Claude Sonnet 5.5, medium thinking",
    ),
    (
        "claude-sonnet-5-5-high",
        "Claude Sonnet 5.5 · 高",
        "Claude Sonnet 5.5, high thinking",
    ),
];
const POLL_INTERVAL: Duration = Duration::from_millis(500);
const TURN_TIMEOUT: Duration = Duration::from_secs(1800);
const INVENTORY_INTERVAL: Duration = Duration::from_secs(60);
/// Cheap live-status poll between full inventory scans. Only the last steps of
/// each known conversation are fetched so a turn started or finished in the
/// Antigravity desktop shows up on the phone within seconds, not a minute.
const LIVE_STATUS_INTERVAL: Duration = Duration::from_secs(5);
/// Upper bound of conversations whose live status is polled per cycle.
const LIVE_STATUS_CONVERSATION_LIMIT: usize = 20;
/// Consecutive transient bridge errors tolerated before failing a live turn.
const POLL_ERROR_LIMIT: u32 = 20;

fn sha256_hex(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// Serialize JSON with sorted keys and compact separators, matching Python's
/// `json.dumps(..., sort_keys=True, separators=(",", ":"))`.
fn canonical_json(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let body = keys
                .into_iter()
                .map(|key| format!("{}:{}", json_string(key), canonical_json(&map[key])))
                .collect::<Vec<_>>()
                .join(",");
            format!("{{{body}}}")
        }
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(canonical_json)
                .collect::<Vec<_>>()
                .join(",")
        ),
        other => other.to_string(),
    }
}

fn json_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn fingerprint(value: &Value) -> String {
    sha256_hex(&canonical_json(value))
}

/// Canonical platform session id for a desktop conversation. Matches the old
/// bridge (`acp_native_<fingerprint([runtimeId, conversationId])[:40]>`) so
/// previously imported sessions are reused instead of duplicated.
pub fn native_session_id(runtime_id: &str, conversation_id: &str) -> String {
    let digest = fingerprint(&json!([runtime_id, conversation_id]));
    format!("acp_native_{}", &digest[..40])
}

fn meta_source_state(is_subagent: bool, archived: bool, now: &str) -> Map<String, Value> {
    let mut source_state = Map::new();
    if is_subagent {
        source_state.insert("availability".into(), json!("archived"));
        source_state.insert("reason".into(), json!("subagent"));
    } else if archived {
        source_state.insert("availability".into(), json!("archived"));
        source_state.insert("reason".into(), json!("archived_in_antigravity"));
    } else {
        source_state.insert("availability".into(), json!("available"));
    }
    source_state.insert("observedAt".into(), json!(now));
    source_state.insert("observationOrigin".into(), json!("inventory"));
    source_state
}

fn inventory_entry(
    runtime_id: &str,
    conversation_id: &str,
    is_subagent: bool,
    archived: bool,
    now: &str,
) -> Value {
    let (availability, reason) = if is_subagent {
        ("archived", "subagent")
    } else if archived {
        ("archived", "archived_in_antigravity")
    } else {
        ("available", "antigravity.local_conversations")
    };
    json!({
        "sessionId": native_session_id(runtime_id, conversation_id),
        "externalSessionId": conversation_id,
        "runtime": RUNTIME_DESKTOP,
        "runtimeId": runtime_id,
        "sourceState": {
            "availability": availability,
            "reason": reason,
            "observedAt": now,
            "observationOrigin": "inventory",
        },
    })
}

struct Discovery {
    url: String,
    token: String,
    app_data: Option<PathBuf>,
}

fn discovery_path() -> PathBuf {
    std::env::var(DISCOVERY_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".agentary")
                .join("antigravity-bridge.json")
        })
}

fn read_discovery() -> Option<Discovery> {
    let text = std::fs::read_to_string(discovery_path()).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let url = value.get("url").and_then(Value::as_str)?;
    if !url.starts_with("http://127.0.0.1:") {
        return None;
    }
    Some(Discovery {
        url: url.trim_end_matches('/').to_string(),
        token: value
            .get("token")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        app_data: value
            .get("appData")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from),
    })
}

/// Antigravity desktop data directory: discovery `appData` when present,
/// otherwise the default `~/.gemini/antigravity`.
pub(crate) fn app_data_dir() -> PathBuf {
    if let Some(app_data) = read_discovery().and_then(|discovery| discovery.app_data) {
        return app_data;
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".gemini")
        .join("antigravity")
}

/// Whether a conversation annotation (`annotations/<id>.pbtxt`) marks the
/// conversation as archived. Only the top-level `archived` field counts;
/// identifiers such as `archival_status_timestamp` and text inside quoted
/// strings are ignored. Whitespace around the colon and value is tolerated.
fn annotation_archived(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0usize;
    let mut archived = None;
    while index < bytes.len() {
        match bytes[index] {
            b'"' | b'\'' => {
                let quote = bytes[index];
                index += 1;
                while index < bytes.len() {
                    if bytes[index] == b'\\' {
                        index += 2;
                        continue;
                    }
                    if bytes[index] == quote {
                        index += 1;
                        break;
                    }
                    index += 1;
                }
            }
            b'#' => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
            }
            byte if byte.is_ascii_alphabetic() || byte == b'_' => {
                let start = index;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                if &text[start..index] != "archived" {
                    continue;
                }
                let mut cursor = index;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if cursor >= bytes.len() || bytes[cursor] != b':' {
                    continue;
                }
                cursor += 1;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                let value_start = cursor;
                while cursor < bytes.len() && bytes[cursor].is_ascii_alphabetic() {
                    cursor += 1;
                }
                match &text[value_start..cursor] {
                    "true" => archived = Some(true),
                    "false" => archived = Some(false),
                    _ => {}
                }
            }
            _ => index += 1,
        }
    }
    archived.unwrap_or(false)
}

/// Scan `appData/annotations/*.pbtxt` and return archived conversation ids.
/// Missing directories, unreadable or malformed files are skipped.
pub(crate) fn read_archived_conversation_ids(app_data: &Path) -> HashSet<String> {
    let mut ids = HashSet::new();
    let Ok(entries) = std::fs::read_dir(app_data.join("annotations")) else {
        return ids;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|value| value.to_str()) != Some("pbtxt") {
            continue;
        }
        let Some(stem) = path
            .file_stem()
            .and_then(|value| value.to_str())
            .filter(|value| !value.is_empty())
        else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if annotation_archived(&text) {
            ids.insert(stem.to_string());
        }
    }
    ids
}

fn host_port(url: &str) -> Option<(String, u16)> {
    let rest = url.strip_prefix("http://")?;
    let (host, port) = rest.rsplit_once(':')?;
    Some((host.to_string(), port.parse::<u16>().ok()?))
}

/// Synchronous read-only reachability probe used by `runtime.discover`, where
/// the RPC surface is synchronous. Never starts the desktop or the sidecar.
pub fn sidecar_reachable() -> bool {
    let Some(discovery) = read_discovery() else {
        return false;
    };
    let Some((host, port)) = host_port(&discovery.url) else {
        return false;
    };
    let Ok(address) = format!("{host}:{port}").parse::<std::net::SocketAddr>() else {
        return false;
    };
    std::net::TcpStream::connect_timeout(&address, Duration::from_millis(300)).is_ok()
}

async fn bridge_call(path: &str, body: Value, timeout: Duration) -> Result<Value, RuntimeFailure> {
    let discovery = read_discovery().ok_or_else(|| {
        RuntimeFailure::new(
            "runtime_unavailable",
            "Antigravity desktop bridge is not running; open Antigravity and enable the Agentary Bridge plugin.",
        )
    })?;
    let (host, port) = host_port(&discovery.url)
        .ok_or_else(|| RuntimeFailure::new("runtime_unavailable", "invalid bridge url"))?;
    http::post_json(&host, port, path, &discovery.token, &body, timeout)
        .await
        .map_err(|error| RuntimeFailure::new("runtime_unavailable", error.message))
}

/// Whether the sidecar discovery file points at a live bridge.
pub async fn ping() -> Result<Value, RuntimeFailure> {
    let result = bridge_call("/aa/ping", json!({}), Duration::from_secs(5)).await?;
    if result.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(RuntimeFailure::new(
            "runtime_unavailable",
            "Antigravity desktop bridge did not confirm readiness.",
        ));
    }
    Ok(result)
}

#[derive(Debug, Clone, Default)]
struct SessionState {
    external_session_id: Option<String>,
    model: String,
    status: String,
    /// Native read-only conversation imported from desktop history.
    read_only: bool,
    /// Whether this session has an in-flight turn poller.
    active: bool,
}

/// Incremental projection over transcript steps, mirroring the old bridge's
/// ACP projection identities so existing imported timeline items are updated in
/// place rather than duplicated.
struct StepProjector<'a> {
    session_id: &'a str,
    epoch: String,
    message_index: i64,
    current_kind: Option<&'static str>,
    current_message_id: Option<String>,
}

impl<'a> StepProjector<'a> {
    fn new(session_id: &'a str, external_id: &'a str) -> Self {
        Self {
            session_id,
            epoch: format!("native:{external_id}"),
            message_index: 0,
            current_kind: None,
            current_message_id: None,
        }
    }

    fn reset_segment(&mut self) {
        self.current_kind = None;
        self.current_message_id = None;
    }

    fn message_key(&mut self, kind: &'static str, message_id: &str) -> String {
        let changed = self.current_kind != Some(kind)
            || self.current_message_id.as_deref() != Some(message_id);
        if changed {
            self.message_index += 1;
            self.current_kind = Some(kind);
            self.current_message_id = Some(message_id.to_string());
        }
        fingerprint(&json!([
            self.session_id,
            self.epoch,
            kind,
            self.message_index
        ]))
    }

    fn tool_key(&mut self, tool_id: &str) -> String {
        self.reset_segment();
        fingerprint(&json!([self.session_id, self.epoch, "tool", tool_id]))
    }
}

pub struct DesktopBridge {
    reporter: Arc<RwLock<Option<IngestReporter>>>,
    connector_id: RwLock<String>,
    runtime_id: RwLock<String>,
    sessions: Mutex<HashMap<String, SessionState>>,
    /// meta already reported per conversation, to keep inventory scans quiet.
    reported_meta: Mutex<HashMap<String, String>>,
    /// native digest cache for imported history timelines
    native_digest: Mutex<HashMap<String, String>>,
    /// published live item hashes per session
    published: Mutex<HashMap<String, HashMap<String, String>>>,
    /// live pollers: session id -> abort handle
    pollers: Mutex<HashMap<String, tokio::task::AbortHandle>>,
    inventory_task: Mutex<Option<tokio::task::AbortHandle>>,
    stopping: AtomicBool,
    /// Sessions whose local poller was stopped by `session.interrupt` while
    /// the desktop keeps working on the turn. The next send clears the flag.
    interrupt_requested: Mutex<HashSet<String>>,
}

impl DesktopBridge {
    pub fn new(reporter: Arc<RwLock<Option<IngestReporter>>>) -> Arc<Self> {
        Arc::new(Self {
            reporter,
            connector_id: RwLock::new(String::new()),
            runtime_id: RwLock::new(RUNTIME_DESKTOP.to_string()),
            sessions: Mutex::new(HashMap::new()),
            reported_meta: Mutex::new(HashMap::new()),
            native_digest: Mutex::new(HashMap::new()),
            published: Mutex::new(HashMap::new()),
            pollers: Mutex::new(HashMap::new()),
            inventory_task: Mutex::new(None),
            stopping: AtomicBool::new(false),
            interrupt_requested: Mutex::new(HashSet::new()),
        })
    }

    pub async fn start(
        self: &Arc<Self>,
        connector_id: &str,
        runtime_id: &str,
    ) -> Result<(), RuntimeFailure> {
        *self.connector_id.write().await = connector_id.to_string();
        *self.runtime_id.write().await = runtime_id.to_string();
        self.stopping.store(false, Ordering::SeqCst);
        ping().await?;
        let mut guard = self.inventory_task.lock().await;
        if guard.as_ref().is_some_and(|task| !task.is_finished()) {
            return Ok(());
        }
        let bridge = self.clone();
        *guard = Some(
            tokio::spawn(async move {
                bridge.inventory_loop().await;
            })
            .abort_handle(),
        );
        Ok(())
    }

    pub async fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(task) = self.inventory_task.lock().await.take() {
            task.abort();
        }
        for (_, task) in self.pollers.lock().await.drain() {
            task.abort();
        }
    }

    async fn reporter(&self) -> Option<IngestReporter> {
        self.reporter.read().await.clone()
    }

    async fn runtime_id(&self) -> String {
        self.runtime_id.read().await.clone()
    }

    async fn notify_many(&self, notifications: &[Value]) {
        if notifications.is_empty() {
            return;
        }
        if let Some(reporter) = self.reporter().await {
            if let Err(error) = reporter
                .post_notifications(notifications, Duration::from_secs(120))
                .await
            {
                tracing::warn!(%error, "antigravity-desktop ingest failed");
            }
        }
    }

    async fn notify(&self, method: &str, params: Value) {
        self.notify_many(&[json!({"method": method, "params": params})])
            .await;
    }

    // -- inventory ---------------------------------------------------------

    async fn inventory_loop(self: Arc<Self>) {
        let mut last_inventory: Option<tokio::time::Instant> = None;
        loop {
            if self.stopping.load(Ordering::SeqCst) {
                break;
            }
            let inventory_due = last_inventory.is_none_or(|at| at.elapsed() >= INVENTORY_INTERVAL);
            if inventory_due {
                last_inventory = Some(tokio::time::Instant::now());
                if let Err(error) = self.publish_inventory().await {
                    tracing::debug!(%error.message, "antigravity-desktop inventory scan failed");
                }
            } else {
                self.poll_live_status().await;
            }
            let sleep = if inventory_due {
                LIVE_STATUS_INTERVAL
            } else {
                LIVE_STATUS_INTERVAL.min(
                    INVENTORY_INTERVAL
                        .saturating_sub(last_inventory.map(|at| at.elapsed()).unwrap_or_default()),
                )
            };
            tokio::time::sleep(sleep).await;
        }
    }

    /// Poll the newest transcript steps of known conversations and publish a
    /// `session.state.updated` whenever a conversation's live status flips.
    /// Conversations with an in-flight Connector turn (`active`) are owned by
    /// their poller and skipped.
    async fn poll_live_status(&self) {
        let (runtime_id, targets) = {
            let sessions = self.sessions.lock().await;
            let mut targets: Vec<(String, String)> = sessions
                .iter()
                .filter(|(_, state)| !state.active)
                .filter_map(|(session_id, state)| {
                    state
                        .external_session_id
                        .as_ref()
                        .map(|external| (session_id.clone(), external.clone()))
                })
                .collect();
            targets.sort();
            targets.truncate(LIVE_STATUS_CONVERSATION_LIMIT);
            (self.runtime_id().await, targets)
        };
        for (session_id, external) in targets {
            if self.stopping.load(Ordering::SeqCst) {
                return;
            }
            let Ok(result) = bridge_call(
                "/aa/steps",
                json!({"conversationId": external, "after": -1, "limit": 6}),
                Duration::from_secs(10),
            )
            .await
            else {
                continue;
            };
            let steps = result
                .get("steps")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let live = steps_live_running(&steps);
            let flip = {
                let mut sessions = self.sessions.lock().await;
                match sessions.get_mut(&session_id) {
                    Some(state) if !state.active && state.status != "error" => {
                        let previous_running = state.status == "running";
                        state.status = if live { "running" } else { "idle" }.to_string();
                        previous_running != live
                    }
                    _ => false,
                }
            };
            if flip {
                self.notify(
                    "session.state.updated",
                    json!({
                        "sessionId": session_id,
                        "externalSessionId": external,
                        "runtime": RUNTIME_DESKTOP,
                        "runtimeId": runtime_id,
                        "status": if live { "running" } else { "idle" },
                    }),
                )
                .await;
            }
        }
    }

    /// Report every desktop conversation to the Server. New or changed
    /// conversations also get their read-only timeline uploaded.
    async fn publish_inventory(&self) -> Result<(), RuntimeFailure> {
        let result = bridge_call("/aa/conversations", json!({}), Duration::from_secs(20)).await?;
        let conversations = result
            .get("conversations")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let runtime_id = self.runtime_id().await;
        let now = crate::time::utc_now();
        let archived_ids = read_archived_conversation_ids(&app_data_dir());
        let mut meta_notifications: Vec<Value> = Vec::new();
        let mut state_updates: Vec<Value> = Vec::new();
        let mut timeline_syncs: Vec<Value> = Vec::new();
        let mut inventory_entries: HashMap<String, Value> = HashMap::new();
        let mut seen: HashSet<String> = HashSet::new();
        {
            let mut reported = self.reported_meta.lock().await;
            for conversation in conversations {
                let Some(conversation_id) = conversation
                    .get("conversationId")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                else {
                    continue;
                };
                let session_id = native_session_id(&runtime_id, conversation_id);
                seen.insert(conversation_id.to_string());
                let parent = conversation
                    .get("parentConversationId")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty());
                let is_subagent = parent.is_some()
                    || conversation
                        .get("nestingDepth")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                        > 0;
                let title = conversation
                    .get("title")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        if is_subagent {
                            conversation
                                .get("agentName")
                                .and_then(Value::as_str)
                                .map(|name| format!("子代理 · {name}"))
                                .or_else(|| Some("子代理".to_string()))
                        } else {
                            None
                        }
                    });
                let workspace = conversation
                    .get("workspace")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string);
                let archived = archived_ids.contains(conversation_id);
                let meta_key =
                    fingerprint(&json!([title, workspace, parent, is_subagent, archived]));
                inventory_entries.insert(
                    conversation_id.to_string(),
                    inventory_entry(&runtime_id, conversation_id, is_subagent, archived, &now),
                );
                let previously = reported.get(&session_id).cloned();
                {
                    let mut sessions = self.sessions.lock().await;
                    let entry = sessions.entry(session_id.clone()).or_default();
                    entry.read_only = true;
                    entry.external_session_id = Some(conversation_id.to_string());
                }
                if previously.as_deref() != Some(meta_key.as_str()) {
                    let mut metadata = Map::new();
                    metadata.insert("readOnly".into(), json!(true));
                    metadata.insert("origin".into(), json!("acp_native_history"));
                    if is_subagent {
                        metadata.insert("subagent".into(), json!(true));
                        if let Some(parent) = parent {
                            metadata.insert("parentSession".into(), json!(parent));
                        }
                    }
                    let source_state = meta_source_state(is_subagent, archived, &now);
                    meta_notifications.push(json!({
                        "method": "session.meta.upsert",
                        "params": {
                            "sessionId": session_id,
                            "runtime": RUNTIME_DESKTOP,
                            "runtimeId": runtime_id,
                            "externalSessionId": conversation_id,
                            "title": title,
                            "cwd": workspace,
                            "sourceObservedAt": now,
                            "metadata": metadata,
                            "sourceState": source_state,
                        }
                    }));
                    reported.insert(session_id.clone(), meta_key);
                }

                if let Ok(steps) = bridge_call(
                    "/aa/steps",
                    json!({"conversationId": conversation_id, "after": -1, "limit": 5000}),
                    Duration::from_secs(30),
                )
                .await
                {
                    let raw_steps = steps
                        .get("steps")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    // Turns driven from the desktop app (not through the Connector) never
                    // send `session.state.updated`; derive the live status from the
                    // transcript on every inventory pass so the phone sees them running.
                    let live = steps_live_running(&raw_steps);
                    let changed_status = {
                        let mut sessions = self.sessions.lock().await;
                        match sessions.get_mut(&session_id) {
                            Some(state) if !state.active => {
                                let previous = state.status.clone();
                                state.status = if live { "running" } else { "idle" }.to_string();
                                live || previous == "running"
                            }
                            _ => false,
                        }
                    };
                    if changed_status {
                        state_updates.push(json!({
                            "method": "session.state.updated",
                            "params": {
                                "sessionId": session_id,
                                "externalSessionId": conversation_id,
                                "runtime": RUNTIME_DESKTOP,
                                "runtimeId": runtime_id,
                                "status": if live { "running" } else { "idle" },
                            }
                        }));
                    }
                    let items = steps_to_items(&session_id, conversation_id, &raw_steps, true);
                    let digest = fingerprint(&json!([
                        title,
                        workspace,
                        items
                            .iter()
                            .map(|item| json!([
                                item.get("id").cloned().unwrap_or(Value::Null),
                                item.get("contentHash").cloned().unwrap_or(Value::Null),
                            ]))
                            .collect::<Vec<_>>()
                    ]));
                    let changed = {
                        let mut cache = self.native_digest.lock().await;
                        if cache.get(&session_id).map(String::as_str) == Some(digest.as_str()) {
                            false
                        } else {
                            cache.insert(session_id.clone(), digest);
                            true
                        }
                    };
                    if changed && !items.is_empty() {
                        timeline_syncs.push(json!({
                            "method": "timeline.sync",
                            "params": {
                                "sessionId": session_id,
                                "runtime": RUNTIME_DESKTOP,
                                "runtimeId": runtime_id,
                                "externalSessionId": conversation_id,
                                "complete": false,
                                "items": items,
                            }
                        }));
                    }
                }
            }
        }
        // Desktop conversations a user deleted should become unavailable.
        let mut gone: Vec<String> = Vec::new();
        {
            let mut reported = self.reported_meta.lock().await;
            let sessions = self.sessions.lock().await;
            for (session_id, state) in sessions.iter() {
                if state.read_only
                    && state
                        .external_session_id
                        .as_deref()
                        .is_some_and(|external| !seen.contains(external))
                    && reported.remove(session_id).is_some()
                {
                    gone.push(session_id.clone());
                }
            }
        }
        for session_id in gone {
            self.notify(
                "session.source.updated",
                json!({
                    "sessionId": session_id,
                    "runtime": RUNTIME_DESKTOP,
                    "runtimeId": runtime_id,
                    "sourceState": {"availability": "deleted", "reason": "desktop conversation removed", "observedAt": now, "observationOrigin": "inventory"},
                }),
            )
            .await;
        }
        // Archived conversations that the bridge no longer lists are still
        // reported through inventory so the Server can archive existing rows.
        for conversation_id in &archived_ids {
            if !seen.contains(conversation_id) {
                inventory_entries.insert(
                    conversation_id.clone(),
                    inventory_entry(&runtime_id, conversation_id, false, true, &now),
                );
            }
        }
        let mut inventory_sessions: Vec<(String, Value)> = inventory_entries.into_iter().collect();
        inventory_sessions.sort_by(|a, b| a.0.cmp(&b.0));
        let inventory_sessions: Vec<Value> = inventory_sessions
            .into_iter()
            .map(|(_, value)| value)
            .collect();
        let mut batch = meta_notifications;
        batch.extend(state_updates);
        batch.push(json!({
            "method": "session.inventory.begin",
            "params": {"runtime": RUNTIME_DESKTOP, "runtimeId": runtime_id},
        }));
        batch.push(json!({
            "method": "session.inventory.complete",
            "params": {
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": runtime_id,
                "complete": true,
                "sessions": inventory_sessions,
            },
        }));
        batch.extend(timeline_syncs);
        self.notify_many(&batch).await;
        Ok(())
    }

    // -- live polling ------------------------------------------------------

    /// Publish changed timeline items for the session's live transcript.
    async fn publish_live_steps(&self, session_id: &str, conversation_id: &str, steps: &[Value]) {
        let items = steps_to_items(session_id, conversation_id, steps, false);
        let mut changed: Vec<Value> = Vec::new();
        let hash_key = |item: &Value| -> String {
            item.get("contentHash")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let mut published = self.published.lock().await;
        let entry = published.entry(session_id.to_string()).or_default();
        for item in items {
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            let hash = hash_key(&item);
            if entry.get(id).is_some_and(|current| current == &hash) {
                continue;
            }
            entry.insert(id.to_string(), hash);
            changed.push(item);
        }
        drop(published);
        if changed.is_empty() {
            return;
        }
        let runtime_id = self.runtime_id().await;
        self.notify(
            "timeline.sync",
            json!({
                "sessionId": session_id,
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": runtime_id,
                "externalSessionId": conversation_id,
                "complete": false,
                "items": changed,
            }),
        )
        .await;
    }

    /// Whether the transcript shows a finished planner answer newer than
    /// `baseline` (the highest step index at the time the prompt was sent).
    fn turn_finished(steps: &[Value], baseline: i64) -> bool {
        steps.iter().any(|step| {
            let index = step_index(step);
            step.get("type").and_then(Value::as_str) == Some("PLANNER_RESPONSE")
                && step.get("status").and_then(Value::as_str) == Some("DONE")
                && step
                    .get("tool_calls")
                    .and_then(Value::as_array)
                    .is_none_or(|calls| calls.is_empty())
                && step
                    .get("content")
                    .and_then(Value::as_str)
                    .is_some_and(|content| !content.trim().is_empty())
                && index > baseline
        })
    }

    /// Poll one live turn until the desktop's planner finishes.
    async fn poll_turn(
        &self,
        session_id: &str,
        conversation_id: &str,
        baseline: i64,
        client_message_id: Option<String>,
    ) {
        let deadline = tokio::time::Instant::now() + TURN_TIMEOUT;
        let mut finished = false;
        let mut errors = 0u32;
        let mut last_error: Option<String> = None;
        let mut interrupted = false;
        loop {
            if self.stopping.load(Ordering::SeqCst) {
                return;
            }
            if self.interrupt_requested.lock().await.contains(session_id) {
                interrupted = true;
                break;
            }
            match bridge_call(
                "/aa/steps",
                json!({"conversationId": conversation_id, "after": -1, "limit": 5000}),
                Duration::from_secs(20),
            )
            .await
            {
                Ok(value) => {
                    errors = 0;
                    let steps = value
                        .get("steps")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    self.publish_live_steps(session_id, conversation_id, &steps)
                        .await;
                    // After a local interrupt the desktop keeps working; resume reporting
                    // "running" once it shows a RUNNING step newer than the baseline.
                    if self.interrupt_requested.lock().await.contains(session_id)
                        && steps_live_running(&steps)
                    {
                        self.interrupt_requested.lock().await.remove(session_id);
                        {
                            let mut sessions = self.sessions.lock().await;
                            if let Some(state) = sessions.get_mut(session_id) {
                                state.status = "running".to_string();
                            }
                        }
                        self.publish_state(session_id, conversation_id, "running")
                            .await;
                    }
                    if Self::turn_finished(&steps, baseline) {
                        finished = true;
                        break;
                    }
                }
                Err(error) => {
                    errors += 1;
                    last_error = Some(error.message.clone());
                    if errors >= POLL_ERROR_LIMIT {
                        break;
                    }
                }
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
        if interrupted {
            // The desktop has no cancel API: stop following the turn locally
            // and let the user keep chatting; the desktop keeps working and
            // its remaining steps land in the transcript for the next sync.
            let status = "idle";
            {
                let mut sessions = self.sessions.lock().await;
                if let Some(state) = sessions.get_mut(session_id) {
                    state.status = status.to_string();
                    state.active = false;
                }
            }
            self.publish_state(session_id, conversation_id, status)
                .await;
            self.publish_turn_ended(
                session_id,
                conversation_id,
                "interrupted",
                client_message_id,
            )
            .await;
            return;
        }
        let status = if finished { "idle" } else { "error" };
        {
            let mut sessions = self.sessions.lock().await;
            if let Some(state) = sessions.get_mut(session_id) {
                state.status = status.to_string();
                state.active = false;
            }
        }
        self.publish_state(session_id, conversation_id, status)
            .await;
        if finished {
            self.publish_turn_ended(session_id, conversation_id, "completed", client_message_id)
                .await;
        } else {
            let message = last_error.unwrap_or_else(|| {
                "等待 Antigravity 完成超时；任务可能仍在桌面继续运行。".to_string()
            });
            self.publish_notice(
                session_id,
                conversation_id,
                &format!("ag_bridge_error_{}", &sha256_hex(&message)[..16]),
                &message,
            )
            .await;
            self.publish_turn_ended(session_id, conversation_id, "failed", client_message_id)
                .await;
        }
    }

    async fn publish_notice(
        &self,
        session_id: &str,
        external: &str,
        business_id: &str,
        text: &str,
    ) {
        let item = make_item(
            session_id,
            external,
            business_id,
            "system",
            "failed",
            Some("system"),
            json!({"kind": "error", "text": text}),
            -1,
            None,
        );
        let runtime_id = self.runtime_id().await;
        self.notify(
            "timeline.sync",
            json!({
                "sessionId": session_id,
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": runtime_id,
                "externalSessionId": external,
                "complete": false,
                "items": [item],
            }),
        )
        .await;
    }

    async fn publish_state(&self, session_id: &str, external: &str, status: &str) {
        self.notify(
            "session.state.updated",
            json!({
                "sessionId": session_id,
                "externalSessionId": external,
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": self.runtime_id().await,
                "status": status,
            }),
        )
        .await;
    }

    async fn publish_turn_ended(
        &self,
        session_id: &str,
        external: &str,
        outcome: &str,
        client_message_id: Option<String>,
    ) {
        let mut params = json!({
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": RUNTIME_DESKTOP,
            "runtimeId": self.runtime_id().await,
            "outcome": outcome,
            "sourceEventId": format!("{session_id}:{}:turnEnd", &sha256_hex(external)[..16]),
        });
        if let Some(client_message_id) = &client_message_id {
            params["sourceEventId"] = json!(format!("{session_id}:{client_message_id}:turnEnd"));
        }
        self.notify("session.turnEnded", params).await;
    }

    async fn publish_session_meta(
        &self,
        session_id: &str,
        external: &str,
        cwd: Option<&str>,
        title: Option<&str>,
    ) {
        self.notify(
            "session.meta.upsert",
            json!({
                "sessionId": session_id,
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": self.runtime_id().await,
                "externalSessionId": external,
                "cwd": cwd,
                "title": title,
                "sourceObservedAt": crate::time::utc_now(),
                "metadata": {},
                "sourceState": {"availability": "available", "observedAt": crate::time::utc_now(), "observationOrigin": "operation"},
            }),
        )
        .await;
    }

    async fn publish_user_message(
        &self,
        session_id: &str,
        external: Option<&str>,
        text: &str,
        client_message_id: Option<&str>,
    ) {
        let business = client_message_id
            .map(|id| format!("client-{id}"))
            .unwrap_or_else(crate::time::utc_now);
        let mut item = make_item(
            session_id,
            external.unwrap_or(""),
            &business,
            "message",
            "done",
            Some("user"),
            json!({"kind": "markdown", "format": "markdown", "text": text}),
            0,
            None,
        );
        if let Some(client_message_id) = client_message_id {
            item["source"]["clientMessageId"] = json!(client_message_id);
        }
        let runtime_id = self.runtime_id().await;
        self.notify(
            "timeline.itemUpsert",
            json!({
                "sessionId": session_id,
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": runtime_id,
                "externalSessionId": external,
                "item": item,
            }),
        )
        .await;
    }

    // -- RPC ---------------------------------------------------------------

    pub async fn models(&self) -> (Vec<Value>, String) {
        match bridge_call("/aa/models", json!({}), Duration::from_secs(8)).await {
            Ok(result) => {
                let rows: Vec<Value> = result
                    .get("models")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|item| item.get("id").and_then(Value::as_str).is_some())
                    .collect();
                let default = result
                    .get("default")
                    .and_then(Value::as_str)
                    .unwrap_or(DEFAULT_MODEL)
                    .to_string();
                if rows.is_empty() {
                    (fallback_models(), default)
                } else {
                    (rows, default)
                }
            }
            Err(_) => (fallback_models(), DEFAULT_MODEL.to_string()),
        }
    }

    pub async fn runtime_capabilities(&self, params: &Value) -> Value {
        let runtime_id = self.runtime_id().await;
        let session_id = params.get("sessionId").and_then(Value::as_str);
        let session_read_only = match session_id {
            Some(session_id) => self
                .sessions
                .lock()
                .await
                .get(session_id)
                .map(|state| state.read_only),
            None => None,
        };
        let set = capability_set(&runtime_id, session_id, session_read_only);
        json!({
            "capabilitySet": set,
            "runtime": RUNTIME_DESKTOP,
            "runtimeId": runtime_id
        })
    }

    pub async fn model_catalog(&self, params: &Value) -> Value {
        let runtime_id = self.runtime_id().await;
        let (rows, default) = self.models().await;
        let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(200) as usize;
        let models: Vec<Value> = rows
            .into_iter()
            .take(limit)
            .map(|row| {
                let id = row.get("id").and_then(Value::as_str).unwrap_or("");
                let name = row
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(id)
                    .to_string();
                json!({
                    "id": id,
                    "displayName": name,
                    "selectionId": selection_id("model", &json!({"model_id": id})),
                    "description": row.get("description").cloned().unwrap_or(Value::Null),
                    "default": id == default,
                    "reasoningItems": [],
                    "metadata": {"source": "antigravity.sidecar-models"}
                })
            })
            .collect();
        json!({
            "catalog": {
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": runtime_id,
                "revision": 1,
                "models": models
            },
            "runtime": RUNTIME_DESKTOP,
            "runtimeId": runtime_id
        })
    }

    pub async fn session_discover(&self) -> Result<Value, RuntimeFailure> {
        let result = bridge_call("/aa/conversations", json!({}), Duration::from_secs(20)).await?;
        let runtime_id = self.runtime_id().await;
        let sessions: Vec<Value> = result
            .get("conversations")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|conversation| {
                let conversation_id = conversation.get("conversationId")?.as_str()?;
                let mut item = json!({
                    "sessionId": native_session_id(&runtime_id, conversation_id),
                    "externalSessionId": conversation_id,
                    "runtime": RUNTIME_DESKTOP,
                    "runtimeId": runtime_id,
                    "cwd": conversation.get("workspace").cloned().unwrap_or(Value::Null),
                    "title": conversation.get("title").cloned().unwrap_or(Value::Null),
                    "metadata": {"readOnly": true},
                });
                if let Some(parent) = conversation
                    .get("parentConversationId")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                {
                    item["metadata"]["subagent"] = json!(true);
                    item["metadata"]["parentSession"] = json!(parent);
                }
                Some(item)
            })
            .collect();
        Ok(json!({"sessions": sessions, "nextCursor": null}))
    }

    pub async fn session_state(&self, params: &Value, session_id: &str) -> Value {
        let runtime_id = self.runtime_id().await;
        let state = self.sessions.lock().await.get(session_id).cloned();
        let external = state
            .as_ref()
            .and_then(|state| state.external_session_id.clone())
            .or_else(|| {
                params
                    .get("externalSessionId")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        let Some(external) = external else {
            return json!({"state": null});
        };
        let read_only = state
            .as_ref()
            .map(|state| state.read_only)
            .unwrap_or_else(|| native_session_id(&runtime_id, &external) == session_id);
        let mut status = state
            .as_ref()
            .map(|state| state.status.clone())
            .filter(|status| !status.is_empty())
            .unwrap_or_else(|| "idle".to_string());
        if state.as_ref().is_none_or(|state| !state.active) {
            if let Ok(result) = bridge_call(
                "/aa/steps",
                json!({"conversationId": external, "after": -1, "limit": 3}),
                Duration::from_secs(10),
            )
            .await
            {
                let steps = result
                    .get("steps")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if steps
                    .iter()
                    .rev()
                    .take(3)
                    .any(|step| step.get("status").and_then(Value::as_str) == Some("RUNNING"))
                {
                    status = "running".to_string();
                }
            }
        }
        let mut selections = Map::new();
        if !read_only {
            if let Some(model) = state.as_ref().map(|state| state.model.clone()) {
                if !model.is_empty() {
                    selections.insert("model".into(), json!(model));
                }
            }
        }
        json!({
            "state": {
                "sessionId": session_id,
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": runtime_id,
                "externalSessionId": external,
                "status": status,
                "statusReason": Value::Null,
                "error": null,
                "selections": Value::Object(selections),
                "metadata": {"readOnly": read_only},
            }
        })
    }

    pub async fn session_capabilities(&self, params: &Value) -> Value {
        let runtime_id = self.runtime_id().await;
        let session_id = params.get("sessionId").and_then(Value::as_str);
        let session_read_only = match session_id {
            Some(session_id) => self
                .sessions
                .lock()
                .await
                .get(session_id)
                .map(|state| state.read_only),
            None => None,
        };
        json!({
            "capabilitySet": capability_set(&runtime_id, session_id, session_read_only),
            "runtime": RUNTIME_DESKTOP,
            "runtimeId": runtime_id
        })
    }

    pub async fn session_create(self: &Arc<Self>, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime_id = self.runtime_id().await;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RuntimeFailure::new("invalid_request", "sessionId is required"))?
            .to_string();
        let content = params
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let cwd = params
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let title = params
            .get("title")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string);
        let (rows, default) = self.models().await;
        let requested = params
            .get("selections")
            .and_then(|value| value.get("model"))
            .and_then(Value::as_str);
        let model = requested
            .filter(|value| {
                rows.iter()
                    .any(|row| row.get("id").and_then(Value::as_str) == Some(*value))
            })
            .unwrap_or(&default)
            .to_string();
        {
            let mut sessions = self.sessions.lock().await;
            sessions.insert(
                session_id.clone(),
                SessionState {
                    model: model.clone(),
                    status: "idle".to_string(),
                    ..SessionState::default()
                },
            );
        }
        self.notify(
            "session.meta.upsert",
            json!({
                "sessionId": session_id,
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": runtime_id,
                "cwd": cwd,
                "title": title,
                "sourceObservedAt": crate::time::utc_now(),
                "metadata": {},
            }),
        )
        .await;
        let mut payload = json!({
            "ok": true,
            "created": true,
            "phase": if content.trim().is_empty() { "created" } else { "accepted" },
            "sessionId": session_id,
            "runtime": RUNTIME_DESKTOP,
            "runtimeId": runtime_id,
        });
        if !content.trim().is_empty() {
            payload["messageAccepted"] = json!(true);
            let client_message_id = params
                .get("clientMessageId")
                .and_then(Value::as_str)
                .map(str::to_string);
            self.publish_user_message(&session_id, None, &content, client_message_id.as_deref())
                .await;
            self.start_conversation_turn(
                session_id.clone(),
                model,
                content,
                cwd,
                title,
                client_message_id,
            )
            .await;
        } else {
            payload["messageAccepted"] = json!(false);
        }
        Ok(payload)
    }

    /// Start the first desktop conversation for a session. The conversation
    /// id is attached asynchronously; `session.meta.upsert` carries it to the
    /// Server once the desktop answers.
    async fn start_conversation_turn(
        self: &Arc<Self>,
        session_id: String,
        model: String,
        content: String,
        cwd: Option<String>,
        title: Option<String>,
        client_message_id: Option<String>,
    ) {
        {
            let mut sessions = self.sessions.lock().await;
            if let Some(state) = sessions.get_mut(&session_id) {
                state.status = "running".to_string();
                state.active = true;
            }
        }
        self.publish_state_raw(&session_id, "running").await;
        let bridge = self.clone();
        let sid_for_task = session_id.clone();
        let task = tokio::spawn(async move {
            let sid = sid_for_task;
            let mut body = json!({"message": content, "model": model});
            if let Some(cwd) = &cwd {
                body["workspace"] = json!(cwd);
            }
            let result =
                match bridge_call("/aa/new-conversation", body, Duration::from_secs(180)).await {
                    Ok(result) => result,
                    Err(error) => {
                        bridge
                            .fail_turn(&sid, None, &error.message, client_message_id.as_deref())
                            .await;
                        return;
                    }
                };
            let Some(conversation_id) = conversation_id(&result) else {
                bridge
                    .fail_turn(
                        &sid,
                        None,
                        "sidecar did not return a conversation id",
                        client_message_id.as_deref(),
                    )
                    .await;
                return;
            };
            {
                let mut sessions = bridge.sessions.lock().await;
                if let Some(state) = sessions.get_mut(&sid) {
                    state.external_session_id = Some(conversation_id.clone());
                } else {
                    sessions.insert(
                        sid.clone(),
                        SessionState {
                            external_session_id: Some(conversation_id.clone()),
                            model: model.clone(),
                            status: "running".to_string(),
                            ..SessionState::default()
                        },
                    );
                }
            }
            bridge
                .publish_session_meta(&sid, &conversation_id, cwd.as_deref(), title.as_deref())
                .await;
            bridge
                .poll_turn(&sid, &conversation_id, -1, client_message_id)
                .await;
        });
        let handle = task.abort_handle();
        let previous = self.pollers.lock().await.insert(session_id.clone(), handle);
        if let Some(previous) = previous {
            previous.abort();
        }
    }

    async fn publish_state_raw(&self, session_id: &str, status: &str) {
        self.notify(
            "session.state.updated",
            json!({
                "sessionId": session_id,
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": self.runtime_id().await,
                "status": status,
            }),
        )
        .await;
    }

    async fn fail_turn(
        &self,
        session_id: &str,
        external: Option<&str>,
        message: &str,
        client_message_id: Option<&str>,
    ) {
        let runtime_id = self.runtime_id().await;
        let external = external.map(str::to_string);
        {
            let mut sessions = self.sessions.lock().await;
            if let Some(state) = sessions.get_mut(session_id) {
                state.status = "error".to_string();
                state.active = false;
            }
        }
        let business = format!("ag_bridge_error_{}", &sha256_hex(message)[..16]);
        let item = make_item(
            session_id,
            external.as_deref().unwrap_or(""),
            &business,
            "system",
            "failed",
            Some("system"),
            json!({"kind": "error", "text": message}),
            -1,
            None,
        );
        self.notify(
            "timeline.sync",
            json!({
                "sessionId": session_id,
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": runtime_id,
                "externalSessionId": external,
                "complete": false,
                "items": [item],
            }),
        )
        .await;
        self.notify(
            "session.state.updated",
            json!({
                "sessionId": session_id,
                "externalSessionId": external,
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": runtime_id,
                "status": "error",
            }),
        )
        .await;
        let mut ended = json!({
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": RUNTIME_DESKTOP,
            "runtimeId": runtime_id,
            "outcome": "failed",
        });
        if let Some(client_message_id) = client_message_id {
            ended["sourceEventId"] = json!(format!("{session_id}:{client_message_id}:turnEnd"));
        }
        self.notify("session.turnEnded", ended).await;
    }

    pub async fn session_send_message(
        self: &Arc<Self>,
        params: &Value,
    ) -> Result<Value, RuntimeFailure> {
        let runtime_id = self.runtime_id().await;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RuntimeFailure::new("invalid_request", "sessionId is required"))?
            .to_string();
        let content = params
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if content.trim().is_empty() {
            return Err(RuntimeFailure::new(
                "invalid_request",
                "content is required",
            ));
        }
        let cwd = params
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let client_message_id = params
            .get("clientMessageId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let (external, model, active) = {
            let mut sessions = self.sessions.lock().await;
            match sessions.get_mut(&session_id) {
                Some(state) => (
                    state.external_session_id.clone(),
                    state.model.clone(),
                    state.active,
                ),
                None => (
                    params
                        .get("externalSessionId")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    DEFAULT_MODEL.to_string(),
                    false,
                ),
            }
        };
        if active {
            return Err(RuntimeFailure::new(
                "session_conflict",
                "Antigravity 正在处理上一条消息；请稍候再发送。",
            ));
        }
        let model = if model.is_empty() {
            DEFAULT_MODEL.to_string()
        } else {
            model
        };
        // A new message supersedes any local interrupt of the previous turn.
        self.interrupt_requested.lock().await.remove(&session_id);
        self.publish_user_message(
            &session_id,
            external.as_deref(),
            &content,
            client_message_id.as_deref(),
        )
        .await;
        let Some(external) = external else {
            // The session has no desktop conversation yet.
            {
                let mut sessions = self.sessions.lock().await;
                let state = sessions.entry(session_id.clone()).or_default();
                state.model = model.clone();
                state.read_only = false;
            }
            self.start_conversation_turn(
                session_id.clone(),
                model,
                content,
                cwd,
                None,
                client_message_id.clone(),
            )
            .await;
            return Ok(json!({
                "ok": true,
                "accepted": true,
                "messageAccepted": true,
                "phase": "accepted",
                "clientMessageId": client_message_id,
                "sessionId": session_id,
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": runtime_id,
            }));
        };
        // Baseline: the highest step index before this message, so an older
        // finished answer is not mistaken for the new turn.
        let existing_steps = bridge_call(
            "/aa/steps",
            json!({"conversationId": external, "after": -1, "limit": 5000}),
            Duration::from_secs(20),
        )
        .await
        .ok()
        .and_then(|value| value.get("steps").and_then(Value::as_array).cloned())
        .unwrap_or_default();
        // The desktop has no lock API; a turn in flight shows up as a
        // RUNNING planner step, which means it is busy with this conversation.
        if existing_steps.iter().any(|step| {
            step.get("status").and_then(Value::as_str) == Some("RUNNING")
                && step.get("type").and_then(Value::as_str) == Some("PLANNER_RESPONSE")
        }) {
            return Err(RuntimeFailure::new(
                "session_conflict",
                "Antigravity 正在处理这个会话的上一条消息；请稍候再发送。",
            ));
        }
        let baseline = existing_steps.iter().map(step_index).max().unwrap_or(-1);
        {
            let mut sessions = self.sessions.lock().await;
            let state = sessions.entry(session_id.clone()).or_default();
            state.external_session_id = Some(external.clone());
            state.status = "running".to_string();
            state.active = true;
            state.read_only = false;
        }
        self.publish_state(&session_id, &external, "running").await;
        let bridge = self.clone();
        let sid = session_id.clone();
        let ext = external.clone();
        let client_message_id_for_task = client_message_id.clone();
        let task = tokio::spawn(async move {
            match bridge_call(
                "/aa/send-message",
                json!({"conversationId": ext, "message": content, "asUser": true}),
                Duration::from_secs(180),
            )
            .await
            {
                Ok(_) => {
                    bridge
                        .poll_turn(&sid, &ext, baseline, client_message_id_for_task)
                        .await;
                }
                Err(error) => {
                    bridge
                        .fail_turn(
                            &sid,
                            Some(&ext),
                            &error.message,
                            client_message_id_for_task.as_deref(),
                        )
                        .await;
                }
            }
        });
        let previous = self
            .pollers
            .lock()
            .await
            .insert(session_id.clone(), task.abort_handle());
        if let Some(previous) = previous {
            previous.abort();
        }
        Ok(json!({
            "ok": true,
            "accepted": true,
            "messageAccepted": true,
            "phase": "accepted",
            "clientMessageId": client_message_id,
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": RUNTIME_DESKTOP,
            "runtimeId": runtime_id,
        }))
    }

    /// Local interrupt: the desktop exposes no cancel API. Stop following the
    /// in-flight turn (pollers notice the flag within one poll interval) and
    /// report the session as interrupted; the desktop keeps running the task.
    pub async fn session_interrupt(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime_id = self.runtime_id().await;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RuntimeFailure::new("invalid_request", "sessionId is required"))?
            .to_string();
        let (external, was_active) = {
            let mut sessions = self.sessions.lock().await;
            match sessions.get_mut(&session_id) {
                Some(state) => {
                    let active = state.active;
                    state.active = false;
                    state.status = "idle".to_string();
                    (state.external_session_id.clone(), active)
                }
                None => {
                    return Err(RuntimeFailure::new(
                        "session_not_found",
                        format!("unknown session {session_id}"),
                    ))
                }
            }
        };
        self.interrupt_requested
            .lock()
            .await
            .insert(session_id.clone());
        if let Some(handle) = self.pollers.lock().await.remove(&session_id) {
            handle.abort();
        }
        if was_active {
            let external = external.clone().unwrap_or_default();
            self.publish_state(&session_id, &external, "idle").await;
            self.publish_turn_ended(
                &session_id,
                &external,
                "interrupted",
                params
                    .get("clientMessageId")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            )
            .await;
        }
        Ok(json!({
            "ok": true,
            "interrupted": was_active,
            "local": true,
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": RUNTIME_DESKTOP,
            "runtimeId": runtime_id,
        }))
    }

    pub async fn session_selections_update(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime_id = self.runtime_id().await;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let selections = params
            .get("selections")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut sessions = self.sessions.lock().await;
        let Some(state) = sessions.get_mut(session_id) else {
            return Err(RuntimeFailure::new(
                "session_not_found",
                "session not found",
            ));
        };
        if state.read_only {
            return Err(RuntimeFailure::new(
                "agent_capability_unsupported",
                "桌面端历史会话不能修改配置；可以继续发送消息。",
            ));
        }
        if let Some(model) = selections.get("model") {
            let Some(model) = model.as_str() else {
                return Err(RuntimeFailure::new(
                    "invalid_request",
                    "model must be a string",
                ));
            };
            if state.external_session_id.is_some() && state.model != model {
                return Err(RuntimeFailure::new(
                    "model_locked",
                    "模型只能在新建会话时选择；当前桌面会话已经创建。",
                ));
            }
            state.model = model.to_string();
        }
        let external = state.external_session_id.clone().unwrap_or_default();
        let mut selections_map = Map::new();
        if !state.model.is_empty() {
            selections_map.insert("model".into(), json!(state.model));
        }
        let state_view = json!({
            "sessionId": session_id,
            "runtime": RUNTIME_DESKTOP,
            "runtimeId": runtime_id,
            "externalSessionId": external,
            "status": state.status,
            "selections": Value::Object(selections_map),
            "statusReason": null,
            "error": null,
            "metadata": {"readOnly": false},
        });
        Ok(json!({
            "ok": true,
            "state": state_view,
            "runtime": RUNTIME_DESKTOP,
            "runtimeId": runtime_id
        }))
    }

    pub async fn session_sync(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime_id = self.runtime_id().await;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let state = self.sessions.lock().await.get(session_id).cloned();
        let external = state
            .as_ref()
            .and_then(|state| state.external_session_id.clone())
            .or_else(|| {
                params
                    .get("externalSessionId")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .ok_or_else(|| {
                RuntimeFailure::new("session_not_found", "session has no desktop conversation")
            })?;
        let read_only = state.as_ref().map(|state| state.read_only).unwrap_or(true);
        let steps = bridge_call(
            "/aa/steps",
            json!({"conversationId": external, "after": -1, "limit": 5000}),
            Duration::from_secs(30),
        )
        .await?;
        let raw_steps = steps
            .get("steps")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        // Live sessions already published their user messages from the send
        // path; only read-only history imports include transcript user steps.
        let items = steps_to_items(session_id, &external, &raw_steps, read_only);
        if !read_only {
            let mut published = self.published.lock().await;
            let entry = published.entry(session_id.to_string()).or_default();
            for item in &items {
                if let (Some(id), Some(hash)) = (
                    item.get("id").and_then(Value::as_str),
                    item.get("contentHash").and_then(Value::as_str),
                ) {
                    entry.insert(id.to_string(), hash.to_string());
                }
            }
        }
        self.notify(
            "timeline.sync",
            json!({
                "sessionId": session_id,
                "runtime": RUNTIME_DESKTOP,
                "runtimeId": runtime_id,
                "externalSessionId": external,
                "complete": false,
                "items": items,
            }),
        )
        .await;
        Ok(json!({
            "accepted": true,
            "background": true,
            "sessionId": session_id,
            "externalSessionId": external,
            "items": 0,
            "complete": false,
            "pending": true,
            "runtime": RUNTIME_DESKTOP,
            "runtimeId": runtime_id,
        }))
    }

    pub async fn session_close(&self, params: &Value) -> Value {
        let runtime_id = self.runtime_id().await;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        if let Some(task) = self.pollers.lock().await.remove(session_id) {
            task.abort();
        }
        self.sessions.lock().await.remove(session_id);
        self.native_digest.lock().await.remove(session_id);
        self.published.lock().await.remove(session_id);
        json!({
            "sessionId": session_id,
            "ownerGeneration": params.get("ownerGeneration").cloned().unwrap_or(json!(1)),
            "phase": "closed",
            "runtime": RUNTIME_DESKTOP,
            "runtimeId": runtime_id,
        })
    }
}

fn conversation_id(result: &Value) -> Option<String> {
    let candidates = [
        result.get("conversationId"),
        result.get("conversation_id"),
        result
            .get("response")
            .and_then(|response| response.get("conversationId")),
        result
            .get("response")
            .and_then(|response| response.get("newConversation"))
            .and_then(|value| value.get("conversationId")),
    ];
    candidates
        .into_iter()
        .flatten()
        .find_map(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn fallback_models() -> Vec<Value> {
    FALLBACK_MODELS
        .iter()
        .map(|(id, name, description)| json!({"id": id, "name": name, "description": description}))
        .collect()
}

fn step_index(step: &Value) -> i64 {
    match step.get("step_index") {
        Some(Value::Number(number)) => number.as_i64().unwrap_or(-1),
        Some(Value::String(text)) => text.trim().parse::<i64>().unwrap_or(-1),
        _ => -1,
    }
}

/// Whether the transcript's newest non-system step is still in flight.
///
/// Desktop background tasks leave `GENERIC RUNNING` step records that are never
/// flipped back to DONE, so an older RUNNING step must not count. Only the last
/// user/agent step decides: RUNNING/STREAMING/PENDING there means the desktop
/// is working (planner thinking or a tool call executing).
fn steps_live_running(steps: &[Value]) -> bool {
    let latest = steps
        .iter()
        .filter(|step| {
            step.get("status").and_then(Value::as_str) != Some("SYSTEM_MESSAGE")
                && matches!(
                    step.get("type").and_then(Value::as_str),
                    Some("USER_INPUT" | "PLANNER_RESPONSE" | "GENERIC")
                )
        })
        .max_by_key(|step| step_index(step));
    latest.is_some_and(|step| {
        matches!(
            step.get("status").and_then(Value::as_str),
            Some("RUNNING" | "STREAMING" | "PENDING")
        )
    })
}

fn step_status(status: Option<&str>) -> &'static str {
    match status {
        Some("RUNNING" | "PENDING" | "STREAMING") => "running",
        Some("ERROR") => "failed",
        Some("CANCELLED") => "cancelled",
        _ => "done",
    }
}

/// Extract the user's own words from the official `<USER_REQUEST>` wrapper.
fn user_request_text(content: &str) -> Option<String> {
    let body = match content.find("<USER_REQUEST>") {
        Some(start) => {
            let rest = &content[start + "<USER_REQUEST>".len()..];
            match rest.find("</USER_REQUEST>") {
                Some(end) => &rest[..end],
                None => rest,
            }
        }
        None => content,
    };
    let value = body.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn first_arg(args: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        let Some(value) = args.get(*key).and_then(Value::as_str) else {
            continue;
        };
        let trimmed = value.trim().trim_matches('"');
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    None
}

fn content_hash(item: &Value) -> String {
    let mut parts = Map::new();
    for key in ["type", "status", "role", "content"] {
        parts.insert(key.into(), item.get(key).cloned().unwrap_or(Value::Null));
    }
    format!("sha256:{}", fingerprint(&Value::Object(parts)))
}

/// Build one timeline item with an explicit id. `business_id` feeds the
/// fallback identity when the caller has no legacy id.
#[allow(clippy::too_many_arguments)]
fn make_item(
    session_id: &str,
    external_id: &str,
    business_id: &str,
    item_type: &str,
    status: &str,
    role: Option<&str>,
    content: Value,
    order_seq: i64,
    created_at: Option<&str>,
) -> Value {
    let id = fingerprint(&json!([external_id, item_type, business_id]));
    make_item_with_id(
        &id,
        session_id,
        external_id,
        business_id,
        item_type,
        status,
        role,
        content,
        order_seq,
        created_at,
    )
}

#[allow(clippy::too_many_arguments)]
fn make_item_with_id(
    id: &str,
    session_id: &str,
    external_id: &str,
    business_id: &str,
    item_type: &str,
    status: &str,
    role: Option<&str>,
    content: Value,
    order_seq: i64,
    created_at: Option<&str>,
) -> Value {
    let now = crate::time::utc_now();
    let stamp = created_at.unwrap_or(&now);
    let mut item = json!({
        "id": id,
        "sessionId": session_id,
        "type": item_type,
        "status": status,
        "role": role,
        "content": content,
        "source": {
            "runtime": RUNTIME_DESKTOP,
            "epoch": format!("native:{external_id}"),
            "sessionId": external_id,
            "itemId": business_id,
        },
        "orderSeq": order_seq,
        "revision": 1,
        "contentHash": "",
        "createdAt": stamp,
        "updatedAt": stamp,
    });
    if status != "running" {
        item["completedAt"] = json!(stamp);
    }
    item["contentHash"] = json!(content_hash(&item));
    item
}

/// Translate transcript steps into timeline items. Identities replicate the
/// old bridge's ACP projection so existing imported rows are updated in place.
fn steps_to_items(
    session_id: &str,
    conversation_id: &str,
    steps: &[Value],
    include_user: bool,
) -> Vec<Value> {
    let mut projector = StepProjector::new(session_id, conversation_id);
    let mut items: Vec<Value> = Vec::new();
    let mut pending_tools: Vec<(String, usize)> = Vec::new();
    for step in steps {
        let index = step_index(step);
        if index < 0 {
            continue;
        }
        let kind = step.get("type").and_then(Value::as_str).unwrap_or("");
        let status = step_status(step.get("status").and_then(Value::as_str));
        let created = step
            .get("created_at")
            .and_then(Value::as_str)
            .map(str::to_string);
        let mut order = index * 100;
        match kind {
            "USER_INPUT" if include_user => {
                let content = step.get("content").and_then(Value::as_str).unwrap_or("");
                if let Some(text) = user_request_text(content) {
                    let id = projector.message_key("user_message_chunk", &format!("user-{index}"));
                    items.push(make_item_with_id(
                        &id,
                        session_id,
                        conversation_id,
                        &format!("user-{index}"),
                        "message",
                        "done",
                        Some("user"),
                        json!({"kind": "markdown", "format": "markdown", "text": text}),
                        order,
                        created.as_deref(),
                    ));
                }
            }
            "PLANNER_RESPONSE" => {
                order += 1;
                if let Some(thinking) = step
                    .get("thinking")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                {
                    let id =
                        projector.message_key("agent_thought_chunk", &format!("thought-{index}"));
                    items.push(make_item_with_id(
                        &id,
                        session_id,
                        conversation_id,
                        &format!("thought-{index}"),
                        "system",
                        status,
                        Some("system"),
                        json!({"kind": "reasoning", "format": "markdown", "text": thinking}),
                        order,
                        created.as_deref(),
                    ));
                    order += 1;
                }
                for (call_index, call) in step
                    .get("tool_calls")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .enumerate()
                {
                    let Some(name) = call.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    let call_id = call
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("{index}-{call_index}-{name}"));
                    let raw = call.get("args").cloned().unwrap_or_else(|| json!({}));
                    let mut content = Map::new();
                    content.insert("kind".into(), json!("tool_call"));
                    content.insert("title".into(), json!(name));
                    content.insert("toolName".into(), json!(name));
                    content.insert("toolCallId".into(), json!(call_id));
                    content.insert("toolKind".into(), json!("other"));
                    content.insert("input".into(), raw.clone());
                    content.insert("rawInput".into(), raw.clone());
                    content.insert("status".into(), json!(status));
                    let command = first_arg(&raw, &["CommandLine", "command", "Command"]);
                    if name == "invoke_subagent" {
                        let role = first_arg(&raw, &["Role", "role"])
                            .unwrap_or_else(|| "Sub-agent".to_string());
                        content.insert("kind".into(), json!("agent_call"));
                        content.insert("action".into(), json!("invoke"));
                        content.insert("description".into(), json!(role));
                        content.insert("title".into(), json!(role));
                        if let Some(agent_type) = first_arg(&raw, &["TypeName", "typeName", "Type"])
                        {
                            content.insert("agentType".into(), json!(agent_type));
                        }
                        if let Some(prompt) = first_arg(&raw, &["Prompt", "prompt"]) {
                            content.insert("prompt".into(), json!(prompt));
                        }
                        content.insert("parentItemId".into(), json!(format!("step-{index}")));
                    } else if let Some(command) = command {
                        content.insert("kind".into(), json!("command"));
                        content.insert("command".into(), json!(command));
                        content.insert("title".into(), json!(command));
                        content.insert("toolKind".into(), json!("execute"));
                        if let Some(object) =
                            content.get_mut("rawInput").and_then(Value::as_object_mut)
                        {
                            object.insert("command".into(), json!(command));
                        }
                    } else if let Some(path) = first_arg(
                        &raw,
                        &["Path", "path", "AbsolutePath", "TargetFile", "file_path"],
                    ) {
                        content.insert("path".into(), json!(path));
                        content.insert("title".into(), json!(path));
                        if let Some(object) =
                            content.get_mut("rawInput").and_then(Value::as_object_mut)
                        {
                            object.insert("path".into(), json!(path));
                        }
                    }
                    let id = projector.tool_key(&call_id);
                    pending_tools.push((call_id.clone(), items.len()));
                    items.push(make_item_with_id(
                        &id,
                        session_id,
                        conversation_id,
                        &call_id,
                        "tool",
                        status,
                        Some("tool"),
                        Value::Object(content),
                        order,
                        created.as_deref(),
                    ));
                    order += 1;
                }
                if let Some(content) = step
                    .get("content")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                {
                    let id = projector.message_key("agent_message_chunk", &format!("step-{index}"));
                    items.push(make_item_with_id(
                        &id,
                        session_id,
                        conversation_id,
                        &format!("step-{index}"),
                        "message",
                        status,
                        Some("assistant"),
                        json!({"kind": "markdown", "format": "markdown", "text": content}),
                        order,
                        created.as_deref(),
                    ));
                }
            }
            "GENERIC" => {
                let content = step
                    .get("content")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty());
                if let (Some(content), Some((_call_id, position))) =
                    (content, pending_tools.first().cloned())
                {
                    pending_tools.remove(0);
                    if let Some(item) = items.get_mut(position) {
                        if let Some(item_content) =
                            item.get_mut("content").and_then(Value::as_object_mut)
                        {
                            item_content.insert("output".into(), json!(content));
                            if matches!(status, "failed" | "cancelled") {
                                item_content.insert("isError".into(), json!(true));
                                item_content.insert("error".into(), json!(content));
                            }
                        }
                        item["status"] = json!(status);
                        let now = crate::time::utc_now();
                        let stamp = created.as_deref().unwrap_or(now.as_str());
                        item["updatedAt"] = json!(stamp);
                        if status != "running" {
                            item["completedAt"] = json!(stamp);
                        }
                        item["contentHash"] = json!(content_hash(item));
                    }
                }
            }
            "ERROR_MESSAGE" => {
                if let Some(error) = step.get("error").and_then(Value::as_str) {
                    let business = format!("step-{index}-error");
                    items.push(make_item(
                        session_id,
                        conversation_id,
                        &business,
                        "system",
                        "failed",
                        Some("system"),
                        json!({"kind": "error", "text": error}),
                        order + 1,
                        created.as_deref(),
                    ));
                }
            }
            "SYSTEM_MESSAGE" => {
                if let Some(content) = step
                    .get("content")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                {
                    let business = format!("step-{index}-system");
                    items.push(make_item(
                        session_id,
                        conversation_id,
                        &business,
                        "system",
                        "done",
                        Some("system"),
                        json!({"kind": "notice", "text": content}),
                        order + 1,
                        created.as_deref(),
                    ));
                }
            }
            _ => {}
        }
    }
    items
}

/// Capability set for the desktop runtime. Read-only imported conversations
/// only support viewing; writable sessions can also choose a model for a new
/// desktop conversation. Interrupt and approvals are not offered because the
/// official `agentapi` does not expose them.
pub fn capability_set(
    runtime_id: &str,
    session_id: Option<&str>,
    session_read_only: Option<bool>,
) -> Value {
    let scope = if session_id.is_some() {
        "session"
    } else {
        "runtime"
    };
    let mut ids: Vec<&str> = vec!["session.send_message", "session.close", "session.interrupt"];
    if session_read_only != Some(true) {
        ids.push("catalog.model");
    }
    let capabilities: Vec<Value> = ids
        .iter()
        .map(|id| {
            let mut object = Map::new();
            object.insert("capabilityId".into(), json!(id));
            object.insert("version".into(), json!("1"));
            object.insert("scope".into(), json!(scope));
            object.insert("runtime".into(), json!(RUNTIME_DESKTOP));
            object.insert("runtimeId".into(), json!(runtime_id));
            if let Some(session_id) = session_id {
                object.insert("sessionId".into(), json!(session_id));
            }
            object.insert("supported".into(), json!(true));
            object.insert("available".into(), json!(true));
            object.insert("allowed".into(), json!(true));
            object.insert("metadata".into(), json!({}));
            Value::Object(object)
        })
        .collect();
    let mut set = json!({
        "runtime": RUNTIME_DESKTOP,
        "runtimeId": runtime_id,
        "revision": 1,
        "capabilities": capabilities,
        "metadata": {}
    });
    if let Some(session_id) = session_id {
        set["sessionId"] = json!(session_id);
    }
    set
}

/// Protocol selection id: `sel_model_<urlsafe base64(sha256("1:runtime:catalog:identity"))[:24]>`.
fn selection_id(catalog_type: &str, identity: &Value) -> String {
    use base64::Engine;
    let raw = format!(
        "1:{RUNTIME_DESKTOP}:{catalog_type}:{}",
        canonical_json(identity)
    );
    let digest = Sha256::digest(raw.as_bytes());
    let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest);
    format!("sel_{catalog_type}_{}", &encoded[..24])
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use axum::routing::post;
    use axum::{Json, Router};
    use std::sync::{Arc as StdArc, Mutex as StdMutex};

    /// Async mutex: the guard is held across awaits in the test body.
    static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[derive(Clone, Default)]
    struct MockBridge {
        /// Number of `/aa/steps` polls answered as running before the turn finishes.
        running_polls: StdArc<StdMutex<i64>>,
        /// `(user step index of the latest turn, user step index the current
        /// running_polls budget belongs to)` — both bumped per send.
        user_step: StdArc<StdMutex<(i64, i64)>>,
        /// When set, every conversation reports a RUNNING planner step (a
        /// desktop turn in flight elsewhere).
        busy: StdArc<StdMutex<bool>>,
    }

    async fn mock_handler(
        State(mock): State<MockBridge>,
        uri: axum::http::Uri,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        let path = uri.path().to_string();
        match path.as_str() {
            "/aa/ping" => {
                Json(json!({"ok": true, "pid": 1, "appData": "/tmp", "lsVersion": "test"}))
            }
            "/aa/models" => Json(json!({
                "models": [{"id": "model-a", "name": "Model A", "description": "a"}],
                "default": "model-a"
            })),
            "/aa/new-conversation" => {
                // Enqueue-and-return: the plugin answers before the turn runs.
                Json(json!({"conversationId": "conv-live-1"}))
            }
            "/aa/send-message" => {
                let conversation = body
                    .get("conversationId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if conversation == "conv-live-1" {
                    // The desktop appends the user's turn to the transcript.
                    let mut user = mock.user_step.lock().unwrap();
                    user.0 += 3;
                    user.1 = user.0;
                    *mock.running_polls.lock().unwrap() = -1;
                } else {
                    let mut user = mock.user_step.lock().unwrap();
                    let base = 10;
                    user.0 = base;
                    user.1 = base;
                    *mock.running_polls.lock().unwrap() = -1;
                }
                Json(json!({}))
            }
            "/aa/steps" => {
                let conversation = body
                    .get("conversationId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if conversation != "conv-live-1" {
                    // A conversation the adapter did not create: a desktop
                    // history session. It is "busy" when the desktop is
                    // working on it; once the test marks it idle it reports
                    // a finished reply newer than the baseline (step 10).
                    let mut remaining = mock.running_polls.lock().unwrap();
                    let (user_step, turn_started) = {
                        let user = mock.user_step.lock().unwrap();
                        (user.0, user.1)
                    };
                    let mut steps = vec![json!({
                        "step_index": "1", "type": "PLANNER_RESPONSE", "status": "DONE",
                        "content": "old answer", "created_at": "2026-12-23T12:00:01Z"
                    })];
                    if user_step > 0 {
                        // After a send the desktop appends the user's turn.
                        let base = user_step;
                        steps.push(json!({
                            "step_index": base.to_string(), "type": "USER_INPUT", "status": "DONE",
                            "content": "<USER_REQUEST>\ncontinue\n</USER_REQUEST>", "created_at": "2026-12-23T12:05:00Z"
                        }));
                        let running =
                            (base == turn_started && *remaining != 0) || *mock.busy.lock().unwrap();
                        if running && *remaining > 0 {
                            *remaining -= 1;
                        }
                        steps.push(json!({
                            "step_index": (base + 1).to_string(), "type": "PLANNER_RESPONSE",
                            "status": if running { "RUNNING" } else { "DONE" },
                            "content": if running { "partial" } else { "continued answer" },
                            "created_at": "2026-12-23T12:05:01Z"
                        }));
                    } else if *mock.busy.lock().unwrap() {
                        steps.push(json!({
                            "step_index": "1", "type": "PLANNER_RESPONSE", "status": "RUNNING",
                            "content": "partial", "created_at": "2026-12-23T12:00:01Z"
                        }));
                    }
                    return Json(json!({"steps": steps, "last": 10}));
                }
                // Simulated cumulative transcript: turn t (0-based) is steps
                // 3t (user), 3t+1 (planner), 3t+2 (tool result). `user_step`
                // holds the current turn's index (t * 3), bumped per send.
                // `turn_started` is the user step of the turn `running_polls`
                // applies to, so one run's remaining budget does not leak into
                // the next send.
                let (user_step, turn_started) = {
                    let user = mock.user_step.lock().unwrap();
                    (user.0, user.1)
                };
                let mut remaining = mock.running_polls.lock().unwrap();
                let mut steps = Vec::new();
                for turn in 0..=user_step / 3 {
                    let base = turn * 3;
                    steps.push(json!({
                        "step_index": base.to_string(), "type": "USER_INPUT", "status": "DONE",
                        "content": "<USER_REQUEST>\nhello\n</USER_REQUEST>",
                        "created_at": "2026-12-23T12:00:00Z"
                    }));
                    // `running_polls == -1` keeps the current turn running
                    // until the test switches it to 0; positive values count
                    // down so a turn can also finish on its own after N polls.
                    let running = base == turn_started && base == user_step && *remaining != 0;
                    if running && *remaining > 0 {
                        *remaining -= 1;
                    }
                    if running {
                        steps.push(json!({
                            "step_index": (base + 1).to_string(), "type": "PLANNER_RESPONSE", "status": "RUNNING",
                            "thinking": "working", "content": "partial", "created_at": "2026-12-23T12:00:01Z"
                        }));
                    } else {
                        steps.push(json!({
                            "step_index": (base + 1).to_string(), "type": "PLANNER_RESPONSE", "status": "DONE",
                            "thinking": "working", "content": "final answer", "created_at": "2026-12-23T12:00:01Z"
                        }));
                        steps.push(json!({
                            "step_index": (base + 2).to_string(), "type": "GENERIC", "status": "DONE",
                            "content": "output", "created_at": "2026-12-23T12:00:02Z"
                        }));
                    }
                }
                let last = user_step + 2;
                Json(json!({"steps": steps, "last": last}))
            }
            "/aa/conversations" => Json(json!({"conversations": []})),
            _ => Json(json!({})),
        }
    }

    async fn spawn_mock_bridge(mock: MockBridge) -> String {
        let app = Router::new()
            .route("/{*path}", post(mock_handler))
            .with_state(mock);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://127.0.0.1:{}", addr.port())
    }

    async fn write_discovery(url: &str, directory: &std::path::Path) -> PathBuf {
        let path = directory.join("antigravity-bridge.json");
        std::fs::write(
            &path,
            serde_json::to_string(&json!({
                "url": url,
                "token": "test-token",
                "appData": directory.join("appdata").to_string_lossy(),
            }))
            .unwrap(),
        )
        .unwrap();
        path
    }

    async fn wait_for_session_idle(bridge: &Arc<DesktopBridge>, session_id: &str) {
        for _ in 0..200 {
            let active = bridge
                .sessions
                .lock()
                .await
                .get(session_id)
                .map(|state| state.active)
                .unwrap_or(false);
            if !active {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let (state, interrupted) = (
            bridge.sessions.lock().await.get(session_id).cloned(),
            bridge.interrupt_requested.lock().await.clone(),
        );
        panic!(
            "session {session_id} never became idle: state={state:?} interrupted={interrupted:?}"
        );
    }

    #[test]
    fn legacy_session_ids_match_old_bridge() {
        assert_eq!(
            native_session_id(
                "rti_RTIY8gi8lkw2h-TQ",
                "0b412dd7-f085-4656-8c7b-9a32dac6130f"
            ),
            "acp_native_f5e4ff31be884c365da3af74b13b4bb4d46776cd"
        );
    }

    #[test]
    fn steps_become_messages_tools_and_results() {
        let steps = vec![
            json!({"step_index": "0", "type": "USER_INPUT", "status": "DONE", "content": "<USER_REQUEST>\nhello\n</USER_REQUEST>", "created_at": "2026-12-13T12:00:00Z"}),
            json!({"step_index": "1", "type": "PLANNER_RESPONSE", "status": "DONE", "thinking": "plan", "content": "answer", "tool_calls": [{"name": "run_command", "args": {"CommandLine": "\"ls\""}}], "created_at": "2026-12-13T12:00:01Z"}),
            json!({"step_index": "2", "type": "GENERIC", "status": "DONE", "content": "output", "created_at": "2026-12-13T12:00:02Z"}),
        ];
        let items = steps_to_items("sess", "conv", &steps, true);
        assert_eq!(items.len(), 4);
        assert_eq!(items[0]["role"], json!("user"));
        assert_eq!(items[0]["content"]["text"], json!("hello"));
        assert_eq!(items[1]["content"]["kind"], json!("reasoning"));
        assert_eq!(items[2]["content"]["kind"], json!("command"));
        assert_eq!(items[2]["content"]["command"], json!("ls"));
        assert_eq!(items[2]["content"]["output"], json!("output"));
        assert_eq!(items[2]["status"], json!("done"));
        let live = steps_to_items("sess", "conv", &steps, false);
        assert_eq!(live.len(), 3);
    }

    #[test]
    fn live_status_follows_the_newest_non_system_step() {
        // A turn started in the desktop app: newest planner step is RUNNING.
        let running = vec![
            json!({"step_index": "1", "type": "USER_INPUT", "status": "DONE"}),
            json!({"step_index": "2", "type": "PLANNER_RESPONSE", "status": "RUNNING"}),
        ];
        assert!(steps_live_running(&running));
        // A finished turn: trailing tool result DONE, even with an old stuck RUNNING.
        let finished = vec![
            json!({"step_index": "3", "type": "GENERIC", "status": "RUNNING"}),
            json!({"step_index": "4", "type": "PLANNER_RESPONSE", "status": "DONE"}),
            json!({"step_index": "5", "type": "GENERIC", "status": "DONE"}),
        ];
        assert!(!steps_live_running(&finished));
        // A SYSTEM_MESSAGE step after the last planner step is not the end of a turn.
        let tool_running = vec![
            json!({"step_index": "6", "type": "PLANNER_RESPONSE", "status": "DONE"}),
            json!({"step_index": "7", "type": "GENERIC", "status": "RUNNING"}),
            json!({"step_index": "8", "type": "SYSTEM_MESSAGE", "status": "DONE"}),
        ];
        assert!(steps_live_running(&tool_running));
        assert!(!steps_live_running(&[]));
    }

    #[tokio::test]
    async fn desktop_started_turn_reports_running_via_live_status_poll() {
        let _guard = ENV_LOCK.lock().await;
        let mock = MockBridge::default();
        *mock.busy.lock().unwrap() = true;
        let url = spawn_mock_bridge(mock.clone()).await;
        let directory = tempfile::tempdir().unwrap();
        let discovery = write_discovery(&url, directory.path()).await;
        std::env::set_var(DISCOVERY_ENV, &discovery);

        let bridge = DesktopBridge::new(Arc::new(RwLock::new(None)));
        bridge.start("conn_test", "rti_ag_test").await.unwrap();
        let sid = native_session_id("rti_ag_test", "conv-desktop-1");
        {
            let mut sessions = bridge.sessions.lock().await;
            let entry = sessions.entry(sid.clone()).or_default();
            entry.external_session_id = Some("conv-desktop-1".to_string());
            entry.read_only = true;
            entry.status = "idle".to_string();
        }
        bridge.poll_live_status().await;
        assert_eq!(
            bridge
                .sessions
                .lock()
                .await
                .get(&sid)
                .map(|s| s.status.clone()),
            Some("running".to_string())
        );
        // The desktop turn finishes; the next poll flips the status back.
        *mock.busy.lock().unwrap() = false;
        bridge.poll_live_status().await;
        assert_eq!(
            bridge
                .sessions
                .lock()
                .await
                .get(&sid)
                .map(|s| s.status.clone()),
            Some("idle".to_string())
        );
        bridge.stop().await;
        std::env::remove_var(DISCOVERY_ENV);
    }

    #[test]
    fn model_selection_id_is_stable_and_urlsafe() {
        let id = selection_id("model", &json!({"model_id": "gemini-4-neon-high"}));
        assert!(id.starts_with("sel_model_"));
        assert_eq!(id.len(), "sel_model_".len() + 24);
        assert!(!id.contains('='));
    }

    #[test]
    fn annotation_archived_parses_field_and_ignores_noise() {
        assert!(annotation_archived(
            r#"title:"Paper Safety" archived:true archival_status_timestamp:{seconds:1797148825}"#
        ));
        assert!(annotation_archived("archived: true\n"));
        assert!(!annotation_archived("archived:false"));
        assert!(!annotation_archived(r#"title:"Paper Safety""#));
        assert!(!annotation_archived(
            "archival_status_timestamp:{seconds:1797148825}"
        ));
        assert!(!annotation_archived(r#"title:"archived:true""#));
        assert!(!annotation_archived(
            r#"title:"archived:true" archived:false"#
        ));
    }

    #[test]
    fn read_archived_conversation_ids_scans_annotations() {
        let dir = tempfile::tempdir().unwrap();
        let annotations = dir.path().join("annotations");
        std::fs::create_dir_all(&annotations).unwrap();
        std::fs::write(annotations.join("a.pbtxt"), r#"title:"A" archived:true"#).unwrap();
        std::fs::write(annotations.join("b.pbtxt"), "archived: false").unwrap();
        std::fs::write(annotations.join("c.pbtxt"), r#"title:"C""#).unwrap();
        std::fs::write(annotations.join("d.txt"), "archived:true").unwrap();
        let ids = read_archived_conversation_ids(dir.path());
        assert_eq!(ids.len(), 1);
        assert!(ids.contains("a"));
        assert!(read_archived_conversation_ids(&dir.path().join("missing")).is_empty());
    }

    #[test]
    fn archived_conversation_state_and_inventory() {
        let now = "2026-12-20T00:00:00Z";
        let archived = meta_source_state(false, true, now);
        assert_eq!(archived.get("availability"), Some(&json!("archived")));
        assert_eq!(
            archived.get("reason"),
            Some(&json!("archived_in_antigravity"))
        );
        assert_eq!(archived.get("observationOrigin"), Some(&json!("inventory")));
        let subagent = meta_source_state(true, true, now);
        assert_eq!(subagent.get("availability"), Some(&json!("archived")));
        assert_eq!(subagent.get("reason"), Some(&json!("subagent")));
        let available = meta_source_state(false, false, now);
        assert_eq!(available.get("availability"), Some(&json!("available")));
        assert!(available.get("reason").is_none());

        let entry = inventory_entry("rti_test", "conv-1", false, true, now);
        assert_eq!(
            entry["sessionId"],
            json!(native_session_id("rti_test", "conv-1"))
        );
        assert_eq!(entry["externalSessionId"], json!("conv-1"));
        assert_eq!(entry["sourceState"]["availability"], json!("archived"));
        assert_eq!(
            entry["sourceState"]["reason"],
            json!("archived_in_antigravity")
        );
        let active = inventory_entry("rti_test", "conv-2", false, false, now);
        assert_eq!(active["sourceState"]["availability"], json!("available"));
        let child = inventory_entry("rti_test", "conv-3", true, false, now);
        assert_eq!(child["sourceState"]["availability"], json!("archived"));
        assert_eq!(child["sourceState"]["reason"], json!("subagent"));
    }

    #[tokio::test]
    async fn local_interrupt_stops_the_poller_and_clears_on_next_send() {
        // Serialize env + discovery-file access across tests in this module.
        let _guard = ENV_LOCK.lock().await;
        let mock = MockBridge::default();
        *mock.running_polls.lock().unwrap() = -1;
        let url = spawn_mock_bridge(mock.clone()).await;
        let directory = tempfile::tempdir().unwrap();
        let discovery = write_discovery(&url, directory.path()).await;
        std::env::set_var(DISCOVERY_ENV, &discovery);

        let bridge = DesktopBridge::new(Arc::new(RwLock::new(None)));
        bridge.start("conn_test", "rti_ag_test").await.unwrap();
        let created = bridge
            .session_create(&json!({
                "sessionId": "sess_int",
                "content": "hello",
                "clientMessageId": "cm-1"
            }))
            .await
            .unwrap();
        assert_eq!(created["messageAccepted"], json!(true));
        // Let the first poll observe the running turn.
        tokio::time::sleep(Duration::from_millis(150)).await;
        let result = bridge
            .session_interrupt(&json!({"sessionId": "sess_int"}))
            .await
            .unwrap();
        assert_eq!(result["ok"], json!(true));
        assert_eq!(result["local"], json!(true));
        let state = bridge
            .sessions
            .lock()
            .await
            .get("sess_int")
            .cloned()
            .unwrap();
        assert_eq!(state.status, "idle");
        assert!(!state.active);
        assert!(bridge.interrupt_requested.lock().await.contains("sess_int"));
        wait_for_session_idle(&bridge, "sess_int").await;

        // The desktop kept working after the local interrupt; once it has
        // finished the previous turn (no RUNNING planner step), sending
        // again is allowed and clears the interrupt flag.
        *mock.running_polls.lock().unwrap() = 0;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let sent = bridge
            .session_send_message(&json!({
                "sessionId": "sess_int",
                "content": "again",
                "clientMessageId": "cm-2"
            }))
            .await
            .unwrap();
        assert_eq!(sent["messageAccepted"], json!(true));
        assert!(!bridge.interrupt_requested.lock().await.contains("sess_int"));
        // Turn the mock's current turn to finished, then observe the poller.
        // The mock's `/aa/send-message` handler resets the budget on every
        // call, and the send task calls it asynchronously, so keep forcing 0
        // until the turn the send task started is finished as well.
        for _ in 0..10 {
            *mock.running_polls.lock().unwrap() = 0;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        wait_for_session_idle(&bridge, "sess_int").await;
        let state = bridge
            .sessions
            .lock()
            .await
            .get("sess_int")
            .cloned()
            .unwrap();
        assert_eq!(state.status, "idle");
        assert!(!state.active);
        bridge.stop().await;
        std::env::remove_var(DISCOVERY_ENV);
    }

    #[test]
    fn capabilities_advertise_local_interrupt() {
        let set = capability_set("rti_x", Some("sess_1"), Some(false));
        let ids: Vec<&str> = set["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item["capabilityId"].as_str())
            .collect();
        assert!(ids.contains(&"session.interrupt"));
        // Read-only history sessions keep interrupt; they just can't send.
        let ro = capability_set("rti_x", Some("sess_1"), Some(true));
        let ro_ids: Vec<&str> = ro["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item["capabilityId"].as_str())
            .collect();
        assert!(ro_ids.contains(&"session.interrupt"));
    }

    #[tokio::test]
    async fn history_session_is_continuable_when_idle_and_refuses_when_busy() {
        let _guard = ENV_LOCK.lock().await;
        let mock = MockBridge::default();
        let url = spawn_mock_bridge(mock.clone()).await;
        let directory = tempfile::tempdir().unwrap();
        let discovery = write_discovery(&url, directory.path()).await;
        std::env::set_var(DISCOVERY_ENV, &discovery);

        let bridge = DesktopBridge::new(Arc::new(RwLock::new(None)));
        bridge.start("conn_test", "rti_ag_test").await.unwrap();
        let sid = native_session_id("rti_ag_test", "conv-history-1");
        {
            let mut sessions = bridge.sessions.lock().await;
            let entry = sessions.entry(sid.clone()).or_default();
            entry.external_session_id = Some("conv-history-1".to_string());
            entry.read_only = true;
            entry.status = "idle".to_string();
        }
        // Model selection stays locked on imported history sessions.
        let locked = bridge
            .session_selections_update(&json!({
                "sessionId": sid,
                "selections": {"model": "model-a"}
            }))
            .await
            .unwrap_err();
        assert_eq!(locked.code, "agent_capability_unsupported");

        // Busy desktop turn: refuse with session_conflict.
        {
            let mut sessions = bridge.sessions.lock().await;
            sessions.get_mut(&sid).unwrap().read_only = true;
        }
        *mock.busy.lock().unwrap() = true;
        let busy = bridge
            .session_send_message(&json!({"sessionId": sid, "content": "hi"}))
            .await
            .unwrap_err();
        assert_eq!(busy.code, "session_conflict");

        // Idle: the send is accepted and polling picks up the finished reply.
        *mock.busy.lock().unwrap() = false;
        *mock.running_polls.lock().unwrap() = 0;
        let sent = bridge
            .session_send_message(&json!({
                "sessionId": sid,
                "content": "continue",
                "clientMessageId": "cm-h1"
            }))
            .await
            .unwrap();
        assert_eq!(sent["messageAccepted"], json!(true));
        assert_eq!(sent["externalSessionId"], json!("conv-history-1"));
        tokio::time::sleep(Duration::from_millis(100)).await;
        // The desktop finishes the continued turn.
        *mock.running_polls.lock().unwrap() = 0;
        wait_for_session_idle(&bridge, &sid).await;
        bridge.stop().await;
        std::env::remove_var(DISCOVERY_ENV);
    }
}
