//! Native runtime manager for the Rust connector.
//!
//! Replaces the Python runtime worker. The manager owns configured runtime
//! instances and routes the connector RPC surface to native adapters:
//!
//! * `raccoon` and `dsh` speak ACP over stdio directly;
//! * `antigravity-desktop` drives the running Antigravity desktop through its
//!   official sidecar bridge (`antigravity_desktop`);
//! * `codex` exposes discovery/config and lifecycle, with its session
//!   operations delegated to the installed native app-server when present.
//!
//! The wire shapes follow `connector/runtime_protocol` payloads so the Server
//! and existing clients do not need a compatibility branch.

pub mod acp;
pub mod antigravity_desktop;
pub mod codex;
pub mod codex_ipc;
pub mod dsh;
pub mod http;

use crate::ingest::IngestReporter;
use crate::local;
use crate::time::utc_now;
use acp::AcpClient;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, RwLock};

#[derive(Debug, Clone)]
pub struct RuntimeFailure {
    pub code: String,
    pub message: String,
}

impl RuntimeFailure {
    fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone)]
struct SessionRecord {
    session_id: String,
    external_session_id: String,
    status: String,
    selections: HashMap<String, String>,
    metadata: Value,
    order_seq: i64,
}

struct Instance {
    runtime_type: String,
    config: Value,
    running: bool,
    acp: Option<Arc<AcpClient>>,
    dsh: Option<Arc<dsh::DshState>>,
    codex: Option<Arc<codex::CodexRuntime>>,
    desktop: Option<Arc<antigravity_desktop::DesktopBridge>>,
    sync_task: Option<tokio::task::AbortHandle>,
    sessions: HashMap<String, SessionRecord>,
}

pub struct RuntimeManager {
    instances: Mutex<HashMap<String, Arc<Mutex<Instance>>>>,
    reporter: Arc<RwLock<Option<IngestReporter>>>,
    connector_id: RwLock<String>,
    state_dir: RwLock<Option<PathBuf>>,
}

const RACCOON_DEFAULT_HOME: &str = "~/.config/office-raccoon/agent";
/// Idle period after which the lazily spawned DSH ACP child is reclaimed.
const DSH_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Interval between periodic DSH local session scans while the runtime runs.
const DSH_SYNC_INTERVAL: Duration = Duration::from_secs(60);
/// Interval between periodic raccoon archive index checks while it runs.
const RACCOON_SYNC_INTERVAL: Duration = Duration::from_secs(60);
/// Capabilities the native adapter actually implements. Preparation/creation
/// workflows, session recovery and telemetry are not implemented here, so they
/// must not be advertised: clients use this set to choose the workflow path
/// and would otherwise block on `runtime.workspace.prepare`.
const RUNTIME_CAPABILITIES: &[&str] = &[
    "runtime.attachment",
    "catalog.model",
    "session.configuration.read",
    "session.configuration.update",
    "session.send_message",
    "session.interrupt",
    "session.close",
    "session.steer",
];

/// DSH ACP only implements configuration, messaging, interruption and close.
const DSH_RUNTIME_CAPABILITIES: &[&str] = &[
    "catalog.model",
    "session.configuration.read",
    "session.configuration.update",
    "session.send_message",
    "session.interrupt",
    "session.close",
];

pub fn expand_home(raw: &str) -> PathBuf {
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

fn which(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        let path = expand_home(program);
        return path.is_file().then_some(path);
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(program))
            .find(|candidate| candidate.is_file())
    })
}

fn find_executable(config: &Value, key: &str, name: &str, candidates: &[&str]) -> Option<PathBuf> {
    if let Some(configured) = config.get(key).and_then(Value::as_str) {
        if !configured.trim().is_empty() {
            let path = expand_home(configured.trim());
            if path.is_file() {
                return Some(path);
            }
        }
    }
    for candidate in candidates {
        let path = expand_home(candidate);
        if path.is_file() {
            return Some(path);
        }
    }
    which(name)
}

/// Spawn and initialize one ACP stdio child for the requested runtime.
async fn spawn_acp_client(
    name: &str,
    config: &Value,
    cwd: Option<&str>,
) -> Result<Arc<AcpClient>, RuntimeFailure> {
    let (program, args, mut env) = match name {
        "raccoon" => {
            let program = find_executable(
                config,
                "cliPath",
                "box-agent-acp",
                &[
                    "/opt/商汤小浣熊/resources/box-agent-runtime/bin/box-agent-acp",
                    "~/.raccoon/resources/box-agent-runtime/bin/box-agent-acp",
                ],
            )
            .ok_or_else(|| {
                RuntimeFailure::new(
                    "runtime_unavailable",
                    "box-agent-acp was not found on this device",
                )
            })?;
            let mut env = HashMap::new();
            env.insert(
                "BOX_AGENT_HOME".to_string(),
                raccoon_home(config).display().to_string(),
            );
            (program, Vec::new(), env)
        }
        "dsh" => {
            let launch = dsh::resolve_launch(config)
                .map_err(|reason| RuntimeFailure::new("runtime_unavailable", reason))?;
            (launch.program, launch.args, launch.env)
        }
        other => {
            return Err(RuntimeFailure::new(
                "runtime_unsupported",
                format!("{other} does not use the ACP transport"),
            ))
        }
    };
    if name != "dsh" {
        if let Some(extra) = config.get("environment").and_then(Value::as_object) {
            for (key, value) in extra {
                if let Some(value) = value.as_str() {
                    env.insert(key.clone(), value.to_string());
                }
            }
        }
    }
    let home = std::env::var("HOME").ok();
    let spawn_cwd = cwd.or(home.as_deref());
    let client = AcpClient::spawn(&program.display().to_string(), &args, &env, spawn_cwd)
        .await
        .map_err(|error| RuntimeFailure::new(error.code, error.message))?;
    if let Err(error) = client.initialize().await {
        client.shutdown().await;
        return Err(RuntimeFailure::new(error.code, error.message));
    }
    Ok(client)
}

fn raccoon_home(config: &Value) -> PathBuf {
    config
        .get("raccoonHome")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(expand_home)
        .unwrap_or_else(|| expand_home(RACCOON_DEFAULT_HOME))
}

fn raccoon_archives_dir(home: &Path) -> PathBuf {
    let user_data = match home.parent() {
        Some(parent) => parent.join("user-data"),
        None => home.join("user-data"),
    };
    user_data.join("conversation-archives")
}

pub(crate) fn parse_raccoon_archive(value: &Value) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let Some(items) = value.as_array() else {
        return ids;
    };
    for item in items {
        let Some(object) = item.as_object() else {
            continue;
        };
        if object.get("source").and_then(Value::as_str) != Some("local") {
            continue;
        }
        let Some(id) = object
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty())
        else {
            continue;
        };
        ids.insert(id.to_string());
    }
    ids
}

/// Read the most recently modified valid archive index under
/// `<raccoonHome 父目录>/user-data/conversation-archives/*.json`. Missing
/// directories, unreadable files and non-array JSON fall back to the next
/// newest file and finally to an empty set.
pub(crate) fn raccoon_archived_session_ids(home: &Path) -> BTreeSet<String> {
    let directory = raccoon_archives_dir(home);
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return BTreeSet::new();
    };
    let mut files: Vec<(std::time::SystemTime, String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let modified = metadata.modified().unwrap_or(std::time::UNIX_EPOCH);
        let name = entry.file_name().to_string_lossy().into_owned();
        files.push((modified, name, path));
    }
    files.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
    for (_, _, path) in files {
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                tracing::debug!(%error, path = %path.display(), "raccoon archive index unreadable");
                continue;
            }
        };
        let value: Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(error) => {
                tracing::debug!(%error, path = %path.display(), "raccoon archive index is not valid JSON");
                continue;
            }
        };
        if !value.is_array() {
            tracing::debug!(path = %path.display(), "raccoon archive index is not a JSON array");
            continue;
        }
        return parse_raccoon_archive(&value);
    }
    BTreeSet::new()
}

fn raccoon_inventory_changed(
    last_reported: &Option<BTreeSet<String>>,
    current: &BTreeSet<String>,
) -> bool {
    last_reported.as_ref() != Some(current)
}

fn raccoon_inventory_payload(
    runtime_id: &str,
    archived_ids: &BTreeSet<String>,
    observed_at: &str,
) -> Value {
    let sessions: Vec<Value> = archived_ids
        .iter()
        .map(|id| {
            json!({
                "sessionId": id,
                "externalSessionId": id,
                "runtime": "raccoon",
                "runtimeId": runtime_id,
                "sourceState": {
                    "availability": "archived",
                    "reason": "archived_in_raccoon",
                    "observedAt": observed_at,
                    "observationOrigin": "inventory"
                }
            })
        })
        .collect();
    json!({
        "runtime": "raccoon",
        "runtimeId": runtime_id,
        "complete": true,
        "sessions": sessions,
    })
}

async fn raccoon_archive_sync_loop(
    instance: Arc<Mutex<Instance>>,
    runtime_id: String,
    home: PathBuf,
    reporter: Arc<RwLock<Option<IngestReporter>>>,
) {
    let mut last_reported: Option<BTreeSet<String>> = None;
    loop {
        if !instance.lock().await.running {
            break;
        }
        if let Some(reporter) = reporter.read().await.clone() {
            let scan_home = home.clone();
            match tokio::task::spawn_blocking(move || raccoon_archived_session_ids(&scan_home))
                .await
            {
                Ok(archived_ids) => {
                    if raccoon_inventory_changed(&last_reported, &archived_ids) {
                        if archived_ids.is_empty() {
                            // 从非空变空只更新本地记录，不上报空条目。
                            last_reported = Some(archived_ids);
                        } else {
                            let params =
                                raccoon_inventory_payload(&runtime_id, &archived_ids, &utc_now());
                            match reporter.notify("session.inventory.complete", params).await {
                                Ok(()) => last_reported = Some(archived_ids),
                                Err(error) => {
                                    tracing::warn!(%error, "raccoon archive inventory sync failed");
                                }
                            }
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "raccoon archive index scan failed");
                }
            }
        }
        tokio::time::sleep(RACCOON_SYNC_INTERVAL).await;
    }
}

fn config_schema(runtime_type: &str) -> Value {
    let (properties, defaults, revision, order) = match runtime_type {
        "raccoon" => (
            json!({
                "cliPath": {"type": "string", "title": "本机 box-agent-acp 路径（可选）", "maxLength": 4096},
                "raccoonHome": {"type": "string", "title": "小浣熊 Agent 目录（可选）", "maxLength": 4096}
            }),
            json!({"raccoonHome": RACCOON_DEFAULT_HOME}),
            1,
            json!(["cliPath", "raccoonHome"]),
        ),
        "antigravity-desktop" => (json!({}), json!({}), 1, json!([])),
        "codex" => (
            json!({
                "useSystemCodex": {"type": "boolean"},
                "codexExecutablePath": {"type": "string", "maxLength": 4096},
                "codexHome": {"type": "string", "maxLength": 4096},
                "ipcEnabled": {"type": "boolean"},
                "ipcDeeplinkHandoff": {"type": "boolean"},
                "environment": {"type": "object"}
            }),
            json!({
                "useSystemCodex": true,
                "ipcEnabled": true,
                "ipcDeeplinkHandoff": true,
                "environment": {}
            }),
            8,
            json!([
                "useSystemCodex",
                "codexExecutablePath",
                "codexHome",
                "ipcEnabled",
                "ipcDeeplinkHandoff",
                "environment"
            ]),
        ),
        "dsh" => (
            json!({
                "cliPath": {"type": "string", "title": "DSH 可执行文件路径（可选）", "maxLength": 4096},
                "cliJsPath": {"type": "string", "title": "DSH CLI 脚本路径（可选）", "maxLength": 4096},
                "dshHome": {"type": "string", "title": "DSH 数据目录（可选）", "maxLength": 4096},
                "environment": {"type": "object"}
            }),
            json!({"dshHome": dsh::DEFAULT_DSH_HOME, "environment": {}}),
            4,
            json!(["cliPath", "cliJsPath", "dshHome", "environment"]),
        ),
        _ => (
            json!({
                "dshHome": {"type": "string", "maxLength": 4096},
                "environment": {"type": "object"}
            }),
            json!({"environment": {}}),
            4,
            json!(["dshHome", "environment"]),
        ),
    };
    let mut schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": properties,
    });
    if runtime_type == "raccoon" {
        if let Some(object) = schema.as_object_mut() {
            object.insert("additionalProperties".into(), json!(true));
        }
    }
    json!({
        "runtime": runtime_type,
        "revision": revision,
        "schema": schema,
        "uiSchema": {"order": order, "fields": {}},
        "defaults": defaults,
        "metadata": {}
    })
}

fn descriptor(runtime_type: &str) -> Value {
    match runtime_type {
        "codex" => {
            let binary = std::env::var("CODEX_BIN")
                .ok()
                .filter(|value| !value.trim().is_empty())
                .and_then(|value| which(&value))
                .or_else(|| which("codex"));
            json!({
                "runtimeType": "codex",
                "displayName": "Codex",
                "description": "OpenAI Codex runtime",
                "available": true,
                "reason": null,
                "recommended": true,
                "recommendationRank": 10,
                "implementationType": "native-stdio",
                "configSchema": {
                    "revision": 8,
                    "schema": config_schema("codex")["schema"],
                    "uiSchema": config_schema("codex")["uiSchema"],
                    "defaults": config_schema("codex")["defaults"],
                    "metadata": {}
                },
                "capabilities": {
                    "workspacePreparation": false,
                    "asyncCreation": false,
                    "attachments": true
                },
                "metadata": {
                    "configured": true,
                    "platform": std::env::consts::OS,
                    "runtimeBinary": binary.map(|path| json!({"path": path.display().to_string()}))
                },
                "maturity": "stable",
                "instancePolicy": "single",
                "maxInstances": 1
            })
        }
        "dsh" => {
            let probe = dsh::resolve_launch(&json!({}));
            let available = probe.is_ok();
            let reason = probe.as_ref().err().cloned();
            let binary = probe
                .as_ref()
                .ok()
                .map(|launch| launch.program.display().to_string());
            json!({
                "runtimeType": "dsh",
                "displayName": "DeepSeek Harness",
                "description": "Drive the installed DeepSeek Harness over its official ACP stdio profile",
                "available": available,
                "reason": reason,
                "recommended": false,
                "implementationType": "acp-stdio",
                "configSchema": {
                    "revision": 4,
                    "schema": config_schema("dsh")["schema"],
                    "uiSchema": config_schema("dsh")["uiSchema"],
                    "defaults": config_schema("dsh")["defaults"],
                    "metadata": {}
                },
                "capabilities": {
                    "workspacePreparation": false,
                    "asyncCreation": false,
                    "modelCatalog": true,
                    "permissionCatalog": false,
                    "sessionDiscovery": true,
                    "sessionSnapshot": true,
                    "sessionState": true,
                    "sessionNotices": false,
                    "createAndStartSession": true,
                    "startTurn": true,
                    "steerTurn": false,
                    "interruptTurn": true,
                    "commands": false,
                    "interactions": false,
                    "attachments": false,
                    "ipc": false
                },
                "metadata": {
                    "protocolVersion": "1",
                    "localInstallation": true,
                    "nativeHistory": true,
                    "runtimeBinary": binary.map(|path| json!({"path": path})),
                    "configured": true
                },
                "instancePolicy": "single",
                "maxInstances": 1
            })
        }
        "antigravity-desktop" => {
            let available = antigravity_desktop::sidecar_reachable();
            json!({
                "runtimeType": "antigravity-desktop",
                "displayName": "Antigravity Desktop (Bridge)",
                "description": "Drive the running Google Antigravity desktop through its official Agentary bridge plugin. Never launches Antigravity.",
                "available": available,
                "reason": if available { Value::Null } else { json!("Antigravity 桌面未运行，或 Agentary Bridge 插件未启用") },
                "implementationType": "local-http-bridge",
                "configSchema": {
                    "revision": 1,
                    "schema": config_schema("antigravity-desktop")["schema"],
                    "uiSchema": config_schema("antigravity-desktop")["uiSchema"],
                    "defaults": config_schema("antigravity-desktop")["defaults"],
                    "metadata": {}
                },
                "capabilities": {"workspacePreparation": false, "asyncCreation": false, "attachments": false},
                "metadata": {"bridge": "antigravity-bridge", "protocol": "agentapi-http", "launchesDesktop": false},
                "instancePolicy": "multiple",
                "maxInstances": null
            })
        }
        _ => {
            let binary = find_executable(
                &json!({}),
                "cliPath",
                "box-agent-acp",
                &[
                    "/opt/商汤小浣熊/resources/box-agent-runtime/bin/box-agent-acp",
                    "~/.raccoon/resources/box-agent-runtime/bin/box-agent-acp",
                ],
            );
            json!({
                "runtimeType": "raccoon",
                "displayName": "商汤小浣熊",
                "description": "Drive the installed SenseTime Raccoon desktop runtime over its own ACP entry point.",
                "available": binary.is_some(),
                "reason": if binary.is_some() { Value::Null } else { json!("box-agent-acp was not found on this device") },
                "implementationType": "acp-stdio",
                "configSchema": {
                    "revision": 1,
                    "schema": config_schema("raccoon")["schema"],
                    "uiSchema": config_schema("raccoon")["uiSchema"],
                    "defaults": config_schema("raccoon")["defaults"],
                    "metadata": {}
                },
                "capabilities": {"workspacePreparation": false, "asyncCreation": false, "attachments": true},
                "metadata": {
                    "localInstallation": true,
                    "nativeHistory": false,
                    "runtimeBinary": binary.map(|path| json!({"path": path.display().to_string()}))
                },
                "maturity": "experimental",
                "instancePolicy": "multiple",
                "maxInstances": null
            })
        }
    }
}

fn capability(
    runtime_type: &str,
    runtime_id: &str,
    id: &str,
    scope: &str,
    session_id: Option<&str>,
) -> Value {
    let mut object = serde_json::Map::new();
    object.insert("capabilityId".into(), json!(id));
    object.insert("version".into(), json!("1"));
    object.insert("scope".into(), json!(scope));
    object.insert("runtime".into(), json!(runtime_type));
    object.insert("runtimeId".into(), json!(runtime_id));
    if let Some(session_id) = session_id {
        object.insert("sessionId".into(), json!(session_id));
    }
    object.insert("supported".into(), json!(true));
    object.insert("available".into(), json!(true));
    object.insert("allowed".into(), json!(true));
    object.insert("metadata".into(), json!({}));
    Value::Object(object)
}

fn capability_set(runtime_type: &str, runtime_id: &str, session_id: Option<&str>) -> Value {
    let scope = if session_id.is_some() {
        "session"
    } else {
        "runtime"
    };
    let capabilities: Vec<Value> = RUNTIME_CAPABILITIES
        .iter()
        .filter(|id| {
            session_id.is_some()
                || !matches!(
                    **id,
                    "session.configuration.read" | "session.configuration.update"
                )
        })
        .map(|id| capability(runtime_type, runtime_id, id, scope, session_id))
        .collect();
    let mut set = json!({
        "runtime": runtime_type,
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

fn dsh_capability_set(runtime_id: &str, session_id: Option<&str>) -> Value {
    let scope = if session_id.is_some() {
        "session"
    } else {
        "runtime"
    };
    let capabilities: Vec<Value> = DSH_RUNTIME_CAPABILITIES
        .iter()
        .filter(|id| {
            session_id.is_some()
                || !matches!(
                    **id,
                    "session.configuration.read" | "session.configuration.update"
                )
        })
        .map(|id| capability("dsh", runtime_id, id, scope, session_id))
        .collect();
    let mut set = json!({
        "runtime": "dsh",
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

fn runtime_identity(params: &Value) -> (String, String) {
    let runtime_type = params
        .get("runtime")
        .and_then(Value::as_str)
        .or_else(|| params.get("runtimeType").and_then(Value::as_str))
        .unwrap_or("codex")
        .to_string();
    let runtime_id = params
        .get("runtimeId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(&runtime_type)
        .to_string();
    (runtime_type, runtime_id)
}

impl Default for RuntimeManager {
    fn default() -> Self {
        Self::new()
    }
}

impl RuntimeManager {
    pub fn new() -> Self {
        Self {
            instances: Mutex::new(HashMap::new()),
            reporter: Arc::new(RwLock::new(None)),
            connector_id: RwLock::new(String::new()),
            state_dir: RwLock::new(None),
        }
    }

    pub async fn set_reporter(&self, reporter: IngestReporter) {
        *self.reporter.write().await = Some(reporter);
    }

    pub async fn set_connector_id(&self, connector_id: &str) {
        *self.connector_id.write().await = connector_id.to_string();
    }

    /// Directory holding connector-local sidecar files such as the DSH session
    /// id map; derived from `statePath`'s parent by the caller.
    pub async fn set_state_dir(&self, directory: PathBuf) {
        *self.state_dir.write().await = Some(directory);
    }

    async fn dsh_map_path(&self) -> PathBuf {
        match self.state_dir.read().await.clone() {
            Some(directory) => directory.join("dsh-session-map.json"),
            None => expand_home(dsh::DEFAULT_SESSION_MAP_PATH),
        }
    }

    pub async fn stop_all(&self) {
        let instances: Vec<Arc<Mutex<Instance>>> =
            self.instances.lock().await.values().cloned().collect();
        for instance in instances {
            let (dsh_state, codex_runtime, client, bridge, sync_task) = {
                let mut guard = instance.lock().await;
                (
                    guard.dsh.take(),
                    guard.codex.take(),
                    guard.acp.take(),
                    guard.desktop.take(),
                    guard.sync_task.take(),
                )
            };
            if let Some(task) = sync_task {
                task.abort();
            }
            if let Some(dsh_state) = dsh_state {
                dsh_state.stop().await;
            }
            if let Some(codex_runtime) = codex_runtime {
                codex_runtime.stop().await;
            }
            if let Some(client) = client {
                client.shutdown().await;
            }
            if let Some(bridge) = bridge {
                bridge.stop().await;
            }
        }
    }

    pub async fn reporter(&self) -> Option<IngestReporter> {
        self.reporter.read().await.clone()
    }

    pub async fn discover(&self) -> Value {
        json!({
            "runtimeTypes": [
                descriptor("codex"),
                descriptor("dsh"),
                descriptor("antigravity-desktop"),
                descriptor("raccoon"),
            ],
            "features": []
        })
    }

    async fn instance(&self, runtime_type: &str, runtime_id: &str) -> Arc<Mutex<Instance>> {
        let mut instances = self.instances.lock().await;
        instances
            .entry(runtime_id.to_string())
            .or_insert_with(|| {
                Arc::new(Mutex::new(Instance {
                    runtime_type: runtime_type.to_string(),
                    config: json!({}),
                    running: false,
                    acp: None,
                    dsh: None,
                    codex: None,
                    desktop: None,
                    sync_task: None,
                    sessions: HashMap::new(),
                }))
            })
            .clone()
    }

    async fn acp_client(
        &self,
        instance: &Arc<Mutex<Instance>>,
    ) -> Result<Arc<AcpClient>, RuntimeFailure> {
        let (name, config, cwd) = {
            let guard = instance.lock().await;
            let cwd = guard
                .config
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::to_string);
            (guard.runtime_type.clone(), guard.config.clone(), cwd)
        };
        let mut guard = instance.lock().await;
        if let Some(client) = guard.acp.clone() {
            return Ok(client);
        }
        let client = spawn_acp_client(&name, &config, cwd.as_deref()).await?;
        guard.acp = Some(client.clone());
        Ok(client)
    }

    /// Lazily spawn (or reuse) the DSH ACP child. The instance lock serializes
    /// concurrent requests so only one child process is started per instance.
    async fn dsh_ensure_acp(
        &self,
        instance: &Arc<Mutex<Instance>>,
        state: &Arc<dsh::DshState>,
    ) -> Result<(Arc<AcpClient>, dsh::DshOpGuard), RuntimeFailure> {
        let mut guard = instance.lock().await;
        if let Some(client) = guard.acp.clone() {
            let op_guard = state.begin_acp_op();
            return Ok((client, op_guard));
        }
        let config = guard.config.clone();
        let cwd = guard
            .config
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::to_string);
        let client = spawn_acp_client("dsh", &config, cwd.as_deref()).await?;
        state.clear_active_sessions();
        guard.acp = Some(client.clone());
        let op_guard = state.begin_acp_op();
        Ok((client, op_guard))
    }

    pub async fn dispatch(&self, method: &str, params: &Value) -> Result<Value, RuntimeFailure> {
        if let Some(result) = self.dispatch_desktop(method, params).await {
            return result;
        }
        if let Some(result) = self.dispatch_codex(method, params).await {
            return result;
        }
        if let Some(result) = self.dispatch_dsh(method, params).await {
            return result;
        }
        match method {
            "runtime.discover" => Ok(self.discover().await),
            "runtime.configSchema" => self.config_schema(params).await,
            "runtime.config" => self.config(params).await,
            "runtime.validateConfig" => self.validate_config(params).await,
            "runtime.start" => self.start(params).await,
            "runtime.stop" => self.stop(params).await,
            "runtime.capabilities" => self.capabilities(params).await,
            "runtime.modelCatalog" => self.model_catalog(params).await,
            "runtime.permissionCatalog" => self.permission_catalog(params).await,
            "runtime.commands" => Ok(
                json!({"commands": [], "runtime": params.get("runtime").cloned().unwrap_or(json!("codex")), "runtimeId": params.get("runtimeId").cloned().unwrap_or(Value::Null)}),
            ),
            "session.create" => self.session_create(params).await,
            "session.send_message" => self.session_send_message(params).await,
            "session.steer" => self.session_steer(params).await,
            "session.interrupt" => self.session_interrupt(params).await,
            "session.state" => self.session_state(params).await,
            "session.capabilities" => self.session_capabilities(params).await,
            "session.selections.update" => self.session_selections_update(params).await,
            "session.discover" => Ok(json!({"sessions": [], "nextCursor": null})),
            "session.sync" => Ok(json!({
                "accepted": true,
                "background": true,
                "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null),
                "externalSessionId": params.get("externalSessionId").cloned().unwrap_or(Value::Null)
            })),
            "session.notices" => Ok(json!({"notices": []})),
            "session.commands" => Ok(json!({"commands": []})),
            "runtime.configSchema.unknown" => {
                Err(RuntimeFailure::new("invalid_request", "unknown method"))
            }
            "session.configuration.get" => Ok(json!({
                "configuration": {"revision": 1, "options": []},
                "ownerGeneration": 1,
                "actions": [],
                "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null)
            })),
            "session.configuration.update" => Ok(json!({
                "operationId": params.get("operationId").cloned().unwrap_or(Value::Null),
                "phase": "completed",
                "configuration": {"revision": 1, "options": []}
            })),
            "session.close" => self.session_close(params).await,
            "session.planning.get" => Ok(
                json!({"capabilities": {"supported": false, "actions": []}, "freshness": "unknown"}),
            ),
            "session.planning.execute" | "session.planning.operation" => Err(RuntimeFailure::new(
                "planning_unavailable",
                "native planning is unavailable",
            )),
            "session.goal.get"
            | "session.goal.execute"
            | "session.goal.operation"
            | "session.goal.forget" => Err(RuntimeFailure::new(
                "goal_unavailable",
                "native goals are unavailable",
            )),
            other => Err(RuntimeFailure::new(
                "unsupported_method",
                format!("native connector does not implement {other}"),
            )),
        }
    }

    /// Codex operations route to the native app-server adapter. Lifecycle and
    /// config RPCs stay in the generic path.
    async fn dispatch_codex(
        &self,
        method: &str,
        params: &Value,
    ) -> Option<Result<Value, RuntimeFailure>> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        if runtime_type != "codex" {
            return None;
        }
        match method {
            "runtime.start"
            | "runtime.stop"
            | "runtime.configSchema"
            | "runtime.validateConfig"
            | "runtime.config"
            | "runtime.discover" => return None,
            _ => {}
        }
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let codex = instance.lock().await.codex.clone();
        let Some(codex) = codex else {
            return Some(match method {
                "runtime.capabilities" | "session.capabilities" => Ok(json!({
                    "capabilitySet": codex::codex_capability_set(
                        &runtime_id,
                        params.get("sessionId").and_then(Value::as_str),
                        false,
                        false,
                        Some(false),
                        None,
                    ),
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                })),
                "runtime.modelCatalog" | "runtime.permissionCatalog" => Ok(json!({
                    "catalog": {"runtime": runtime_type, "runtimeId": runtime_id, "revision": 1, "models": [], "permissions": []},
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                })),
                "runtime.commands" | "session.commands" => {
                    Ok(json!({"commands": [], "runtime": runtime_type, "runtimeId": runtime_id}))
                }
                "session.discover" => Ok(json!({"sessions": [], "nextCursor": null})),
                "session.notices" => Ok(json!({"notices": []})),
                "session.state" => Ok(json!({"state": null})),
                "session.sync" => Ok(json!({
                    "accepted": true,
                    "background": true,
                    "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null),
                    "externalSessionId": params.get("externalSessionId").cloned().unwrap_or(Value::Null)
                })),
                other => Err(RuntimeFailure::new(
                    "runtime_unavailable",
                    format!("Codex 运行时尚未启动（{other}）。请在设备上启动 Codex 运行时。"),
                )),
            });
        };
        let result = match method {
            "runtime.capabilities" => codex.runtime_capabilities(params).await,
            "runtime.modelCatalog" => codex.model_catalog().await,
            "runtime.permissionCatalog" => codex.permission_catalog().await,
            "session.create" => codex.session_create(params).await,
            "session.send_message" => codex.session_send_message(params).await,
            "session.steer" => codex.session_steer(params).await,
            "session.interrupt" => codex.session_interrupt(params).await,
            "session.state" => codex.session_state(params).await,
            "session.capabilities" => codex.session_capabilities(params).await,
            "session.selections.update" => codex.session_selections_update(params).await,
            "session.notices" => codex.session_notices(params).await,
            "session.close" => codex.session_close(params).await,
            "session.commands" | "runtime.commands" => Ok(json!({
                "commands": [], "runtime": runtime_type, "runtimeId": runtime_id,
            })),
            "session.sync" => Ok(json!({
                "accepted": true,
                "background": false,
                "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null),
                "externalSessionId": params.get("externalSessionId").cloned().unwrap_or(Value::Null),
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            })),
            "session.discover" => Ok(json!({"sessions": [], "nextCursor": null})),
            "interaction.respond" => codex.interaction_respond(params).await,
            other => Err(RuntimeFailure::new(
                "unsupported_method",
                format!("native connector does not implement {other}"),
            )),
        };
        Some(result)
    }

    /// DSH operations route to the ACP-backed DSH runtime. `runtime.start` and
    /// generic configuration RPCs stay in the shared path.
    async fn dispatch_dsh(
        &self,
        method: &str,
        params: &Value,
    ) -> Option<Result<Value, RuntimeFailure>> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        if runtime_type != "dsh" {
            return None;
        }
        match method {
            "runtime.start"
            | "runtime.stop"
            | "runtime.configSchema"
            | "runtime.validateConfig"
            | "runtime.config"
            | "runtime.discover" => return None,
            _ => {}
        }
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let state = instance.lock().await.dsh.clone();
        let Some(state) = state else {
            return Some(match method {
                "runtime.capabilities" | "session.capabilities" => Ok(json!({
                    "capabilitySet": dsh_capability_set(
                        &runtime_id,
                        params.get("sessionId").and_then(Value::as_str),
                    ),
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                })),
                "runtime.modelCatalog" => Ok(json!({
                    "catalog": {"runtime": runtime_type, "runtimeId": runtime_id, "revision": 1, "models": []},
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                })),
                "runtime.permissionCatalog" => Ok(json!({
                    "catalog": {"runtime": runtime_type, "runtimeId": runtime_id, "revision": 1, "permissions": []},
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                })),
                "runtime.commands" | "session.commands" => {
                    Ok(json!({"commands": [], "runtime": runtime_type, "runtimeId": runtime_id}))
                }
                "session.discover" => Ok(json!({
                    "sessions": [],
                    "nextCursor": null,
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                })),
                "session.notices" => Ok(json!({
                    "notices": [],
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                })),
                "session.state" => Ok(json!({"state": null})),
                "session.sync" => Ok(json!({
                    "accepted": true,
                    "background": true,
                    "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null),
                    "externalSessionId": params.get("externalSessionId").cloned().unwrap_or(Value::Null),
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                })),
                "session.steer" => Err(RuntimeFailure::new(
                    "agent_capability_unsupported",
                    "这个 Agent 不支持运行中追加指令",
                )),
                _ => Err(RuntimeFailure::new(
                    "runtime_unavailable",
                    "DSH 运行时尚未启动，请先在设备上启动 DSH 运行时。",
                )),
            });
        };
        let result = match method {
            "runtime.capabilities" => Ok(json!({
                "capabilitySet": dsh_capability_set(&runtime_id, None),
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            })),
            "runtime.modelCatalog" => Ok(json!({
                "catalog": state.model_catalog_payload(),
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            })),
            "runtime.permissionCatalog" => Ok(json!({
                "catalog": {"runtime": runtime_type, "runtimeId": runtime_id, "revision": 1, "permissions": []},
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            })),
            "runtime.commands" | "session.commands" => {
                Ok(json!({"commands": [], "runtime": runtime_type, "runtimeId": runtime_id}))
            }
            "session.discover" => self.dsh_session_discover(&instance, &state).await,
            "session.create" => self.session_create(params).await,
            "session.send_message" => self.dsh_session_send_message(params).await,
            "session.steer" => Err(RuntimeFailure::new(
                "agent_capability_unsupported",
                "这个 Agent 不支持运行中追加指令",
            )),
            "session.interrupt" => self.dsh_session_interrupt(params).await,
            "session.state" => self.session_state(params).await,
            "session.capabilities" => Ok(json!({
                "capabilitySet": dsh_capability_set(
                    &runtime_id,
                    params.get("sessionId").and_then(Value::as_str),
                ),
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            })),
            "session.notices" => Ok(json!({
                "notices": [],
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            })),
            "session.selections.update" => self.dsh_session_selections_update(params).await,
            "session.sync" => self.dsh_session_sync(params, &instance, &state).await,
            "session.close" => self.dsh_session_close(params).await,
            "session.command.execute" => Err(RuntimeFailure::new(
                "commands_unavailable",
                "DSH ACP does not expose native commands.",
            )),
            "interaction.respond" => Err(RuntimeFailure::new(
                "agent_capability_unsupported",
                "DSH 权限请求已自动处理，没有待处理的交互。",
            )),
            _ => return None,
        };
        Some(result)
    }

    async fn dsh_session_discover(
        &self,
        instance: &Arc<Mutex<Instance>>,
        state: &Arc<dsh::DshState>,
    ) -> Result<Value, RuntimeFailure> {
        let reporter = self.reporter().await;
        let sessions = sync_dsh_sessions(instance, state, reporter).await?;
        Ok(json!({
            "sessions": sessions,
            "nextCursor": null,
            "runtime": "dsh",
            "runtimeId": state.runtime_id,
        }))
    }

    async fn dsh_session_create(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RuntimeFailure::new("invalid_request", "sessionId is required"))?
            .to_string();
        let cwd = params
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| std::env::var("HOME").ok())
            .unwrap_or_else(|| ".".to_string());
        let content = params
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let client_message_id = params
            .get("clientMessageId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let state = {
            let mut guard = instance.lock().await;
            let state = guard.dsh.clone().ok_or_else(|| {
                RuntimeFailure::new(
                    "runtime_unavailable",
                    "DSH 运行时尚未启动，请先在设备上启动 DSH 运行时。",
                )
            })?;
            guard.running = true;
            if guard.config.is_null() || !guard.config.is_object() {
                guard.config = json!({});
            }
            if let Some(object) = guard.config.as_object_mut() {
                object.insert("cwd".into(), json!(cwd));
            }
            state
        };
        let (client, op_guard) = self.dsh_ensure_acp(&instance, &state).await?;
        let result = match client.new_session(&cwd, json!({})).await {
            Ok(result) => result,
            Err(error) => {
                drop(op_guard);
                schedule_dsh_idle_shutdown(instance.clone(), state.clone(), DSH_IDLE_TIMEOUT).await;
                return Err(map_acp_error(&error));
            }
        };
        let external = match result
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            Some(external) => external.to_string(),
            None => {
                drop(op_guard);
                schedule_dsh_idle_shutdown(instance.clone(), state.clone(), DSH_IDLE_TIMEOUT).await;
                return Err(RuntimeFailure::new(
                    "agent_session_failed",
                    "ACP session/new returned no sessionId",
                ));
            }
        };
        state.record_platform_id(&external, &session_id);
        state.mark_active(&external);
        let config_options = result.get("configOptions").cloned().unwrap_or(json!([]));
        state.update_config_options(&config_options);
        let mut selections: HashMap<String, String> = HashMap::new();
        if let Some(map) = params.get("selections").and_then(Value::as_object) {
            for (key, value) in map {
                if let Some(value) = value.as_str() {
                    selections.insert(key.clone(), value.to_string());
                }
            }
        }
        let record = SessionRecord {
            session_id: session_id.clone(),
            external_session_id: external.clone(),
            status: if content.is_empty() {
                "idle"
            } else {
                "running"
            }
            .to_string(),
            selections,
            metadata: json!({
                "cwd": cwd,
                "configOptions": config_options,
                "modes": result.get("modes").cloned().unwrap_or(Value::Null)
            }),
            order_seq: 0,
        };
        instance
            .lock()
            .await
            .sessions
            .insert(session_id.clone(), record);
        let has_content = !content.is_empty();
        if has_content {
            let reporter = self.reporter().await;
            let client_for_turn = client.clone();
            let instance_for_turn = instance.clone();
            let state_for_turn = state.clone();
            let external_for_turn = external.clone();
            let session_for_turn = session_id.clone();
            let runtime_id_for_turn = runtime_id.clone();
            let message_id_for_turn = client_message_id.clone();
            if state_for_turn.begin_prompt(&external_for_turn) {
                tokio::spawn(async move {
                    finish_dsh_turn(
                        client_for_turn,
                        instance_for_turn,
                        state_for_turn,
                        reporter,
                        runtime_id_for_turn,
                        session_for_turn,
                        external_for_turn,
                        content,
                        message_id_for_turn,
                    )
                    .await;
                });
            }
        }
        drop(op_guard);
        schedule_dsh_idle_shutdown(instance.clone(), state.clone(), DSH_IDLE_TIMEOUT).await;
        Ok(json!({
            "ok": true,
            "created": true,
            "messageAccepted": true,
            "phase": if has_content { "accepted" } else { "created" },
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": runtime_type,
            "runtimeId": runtime_id
        }))
    }

    async fn dsh_session_send_message(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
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
            .map(str::to_string);
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let state = instance.lock().await.dsh.clone().ok_or_else(|| {
            RuntimeFailure::new(
                "runtime_unavailable",
                "DSH 运行时尚未启动，请先在设备上启动 DSH 运行时。",
            )
        })?;
        if !instance.lock().await.sessions.contains_key(&session_id) {
            let reporter = self.reporter().await;
            let _ = sync_dsh_sessions(&instance, &state, reporter).await;
        }
        let (external, cwd) = {
            let mut guard = instance.lock().await;
            let external = guard
                .sessions
                .get(&session_id)
                .ok_or_else(|| {
                    RuntimeFailure::new(
                        "session_not_found",
                        format!("unknown DSH session {session_id}"),
                    )
                })?
                .external_session_id
                .clone();
            let cwd = guard
                .sessions
                .get(&session_id)
                .and_then(|record| record.metadata.get("cwd"))
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    params
                        .get("cwd")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .or_else(|| std::env::var("HOME").ok())
                .unwrap_or_else(|| ".".to_string());
            guard.sessions.get_mut(&session_id).unwrap().status = "running".to_string();
            (external, cwd)
        };
        let (client, op_guard) = match self.dsh_ensure_acp(&instance, &state).await {
            Ok(value) => value,
            Err(error) => {
                let mut guard = instance.lock().await;
                if let Some(record) = guard.sessions.get_mut(&session_id) {
                    record.status = "idle".to_string();
                }
                return Err(error);
            }
        };
        if !state.is_active(&external) {
            match client.resume_session(&external, &cwd).await {
                Ok(result) => {
                    state.mark_active(&external);
                    if let Some(options) = result.get("configOptions") {
                        state.update_config_options(options);
                        let mut guard = instance.lock().await;
                        if let Some(record) = guard.sessions.get_mut(&session_id) {
                            if let Some(metadata) = record.metadata.as_object_mut() {
                                metadata.insert("configOptions".into(), options.clone());
                            }
                        }
                    }
                }
                Err(error) => {
                    let mut guard = instance.lock().await;
                    if let Some(record) = guard.sessions.get_mut(&session_id) {
                        record.status = "idle".to_string();
                    }
                    drop(guard);
                    drop(op_guard);
                    schedule_dsh_idle_shutdown(instance.clone(), state.clone(), DSH_IDLE_TIMEOUT)
                        .await;
                    return Err(map_dsh_resume_error(&error));
                }
            }
        }
        if !state.begin_prompt(&external) {
            drop(op_guard);
            schedule_dsh_idle_shutdown(instance.clone(), state.clone(), DSH_IDLE_TIMEOUT).await;
            return Err(RuntimeFailure::new(
                "turn_running",
                "该 DSH 会话正在生成回复，请等待完成或先中断。",
            ));
        }
        let reporter = self.reporter().await;
        let client_for_turn = client.clone();
        let instance_for_turn = instance.clone();
        let state_for_turn = state.clone();
        let session_for_turn = session_id.clone();
        let external_for_turn = external.clone();
        let runtime_id_for_turn = runtime_id.clone();
        let message_id_for_turn = client_message_id.clone();
        tokio::spawn(async move {
            finish_dsh_turn(
                client_for_turn,
                instance_for_turn,
                state_for_turn,
                reporter,
                runtime_id_for_turn,
                session_for_turn,
                external_for_turn,
                content,
                message_id_for_turn,
            )
            .await;
        });
        drop(op_guard);
        schedule_dsh_idle_shutdown(instance.clone(), state.clone(), DSH_IDLE_TIMEOUT).await;
        Ok(json!({
            "ok": true,
            "messageAccepted": true,
            "phase": "accepted",
            "clientMessageId": client_message_id,
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": runtime_type,
            "runtimeId": runtime_id
        }))
    }

    async fn dsh_session_interrupt(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let (external, client) = {
            let mut guard = instance.lock().await;
            let Some(record) = guard.sessions.get_mut(session_id) else {
                return Ok(json!({
                    "ok": true,
                    "sessionId": session_id,
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                }));
            };
            let external = record.external_session_id.clone();
            record.status = "idle".to_string();
            (external, guard.acp.clone())
        };
        let active = instance
            .lock()
            .await
            .dsh
            .as_ref()
            .is_some_and(|state| state.is_active(&external));
        if active {
            if let Some(client) = client {
                let _ = client.cancel(&external).await;
            }
        }
        Ok(json!({
            "ok": true,
            "sessionId": session_id,
            "runtime": runtime_type,
            "runtimeId": runtime_id,
        }))
    }

    async fn dsh_session_selections_update(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let selections = params
            .get("selections")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let state = instance.lock().await.dsh.clone().ok_or_else(|| {
            RuntimeFailure::new(
                "runtime_unavailable",
                "DSH 运行时尚未启动，请先在设备上启动 DSH 运行时。",
            )
        })?;
        if !instance.lock().await.sessions.contains_key(&session_id) {
            let reporter = self.reporter().await;
            let _ = sync_dsh_sessions(&instance, &state, reporter).await;
        }
        let (external, cwd) = {
            let guard = instance.lock().await;
            let record = guard
                .sessions
                .get(&session_id)
                .ok_or_else(|| RuntimeFailure::new("session_not_found", "session not found"))?;
            let external = record.external_session_id.clone();
            let cwd = record
                .metadata
                .get("cwd")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .or_else(|| std::env::var("HOME").ok())
                .unwrap_or_else(|| ".".to_string());
            (external, cwd)
        };
        if !selections.is_empty() {
            let (client, op_guard) = self.dsh_ensure_acp(&instance, &state).await?;
            if !state.is_active(&external) {
                match client.resume_session(&external, &cwd).await {
                    Ok(result) => {
                        state.mark_active(&external);
                        if let Some(options) = result.get("configOptions") {
                            state.update_config_options(options);
                        }
                    }
                    Err(error) => {
                        drop(op_guard);
                        schedule_dsh_idle_shutdown(
                            instance.clone(),
                            state.clone(),
                            DSH_IDLE_TIMEOUT,
                        )
                        .await;
                        return Err(map_dsh_resume_error(&error));
                    }
                }
            }
            for (key, value) in &selections {
                let Some(value) = value.as_str() else {
                    continue;
                };
                match client.set_config_option(&external, key, json!(value)).await {
                    Ok(result) => {
                        if let Some(options) = result.get("configOptions") {
                            state.update_config_options(options);
                        }
                    }
                    Err(error) => {
                        drop(op_guard);
                        schedule_dsh_idle_shutdown(
                            instance.clone(),
                            state.clone(),
                            DSH_IDLE_TIMEOUT,
                        )
                        .await;
                        return Err(map_acp_error(&error));
                    }
                }
            }
            drop(op_guard);
            schedule_dsh_idle_shutdown(instance.clone(), state.clone(), DSH_IDLE_TIMEOUT).await;
        }
        let selections_map: serde_json::Map<String, Value> = selections.clone();
        let mut guard = instance.lock().await;
        let Some(record) = guard.sessions.get_mut(&session_id) else {
            return Err(RuntimeFailure::new(
                "session_not_found",
                "session not found",
            ));
        };
        for (key, value) in &selections {
            match value.as_str() {
                Some(value) => {
                    record.selections.insert(key.clone(), value.to_string());
                }
                None => {
                    record.selections.remove(key);
                }
            }
        }
        let state_payload = json!({
            "sessionId": record.session_id,
            "runtime": runtime_type,
            "runtimeId": runtime_id,
            "externalSessionId": record.external_session_id,
            "status": record.status,
            "selections": selections_map,
            "statusReason": null,
            "error": null,
            "metadata": record.metadata,
        });
        Ok(json!({
            "ok": true,
            "state": state_payload,
            "runtime": runtime_type,
            "runtimeId": runtime_id,
        }))
    }

    async fn dsh_session_sync(
        &self,
        params: &Value,
        instance: &Arc<Mutex<Instance>>,
        state: &Arc<dsh::DshState>,
    ) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params.get("sessionId").cloned().unwrap_or(Value::Null);
        let mut external = params
            .get("externalSessionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let mut platform_id = session_id.as_str().map(str::to_string);
        if let Some(id) = platform_id.as_ref() {
            let guard = instance.lock().await;
            if let Some(record) = guard.sessions.get(id) {
                external = Some(record.external_session_id.clone());
            }
        }
        if platform_id.is_none() {
            if let Some(external) = external.as_ref() {
                platform_id = Some(state.lookup_platform_id(external));
            }
        }
        let Some(external) = external else {
            return Ok(json!({
                "accepted": false,
                "background": false,
                "sessionId": session_id,
                "externalSessionId": Value::Null,
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            }));
        };
        let platform_id = platform_id.unwrap_or_else(|| state.lookup_platform_id(&external));
        let reporter = self.reporter().await.ok_or_else(|| {
            RuntimeFailure::new("runtime_unavailable", "connector is not authenticated")
        })?;
        let instance_for_task = instance.clone();
        let state_for_task = state.clone();
        let external_for_task = external.clone();
        let platform_for_task = platform_id.clone();
        let runtime_id_for_task = runtime_id.clone();
        tokio::spawn(async move {
            let _ = resync_dsh_history(
                &instance_for_task,
                &state_for_task,
                &reporter,
                &runtime_id_for_task,
                &external_for_task,
                &platform_for_task,
            )
            .await;
        });
        Ok(json!({
            "accepted": true,
            "background": true,
            "sessionId": platform_id,
            "externalSessionId": external,
            "items": 0,
            "complete": false,
            "pending": true,
            "runtime": runtime_type,
            "runtimeId": runtime_id,
        }))
    }

    async fn dsh_session_close(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let (external, client, state) = {
            let mut guard = instance.lock().await;
            let external = guard
                .sessions
                .get(session_id)
                .map(|record| record.external_session_id.clone());
            let state = guard.dsh.clone();
            guard.sessions.remove(session_id);
            (external, guard.acp.clone(), state)
        };
        if let (Some(external), Some(state)) = (external.as_deref(), state.as_ref()) {
            if let Some(client) = client {
                if state.is_active(external) {
                    let _ = client.close_session(external).await;
                }
                state.clear_active(external);
                schedule_dsh_idle_shutdown(instance.clone(), state.clone(), DSH_IDLE_TIMEOUT).await;
            } else {
                state.clear_active(external);
            }
        }
        Ok(json!({
            "sessionId": session_id,
            "ownerGeneration": params.get("ownerGeneration").cloned().unwrap_or(json!(1)),
            "phase": "closed",
            "runtime": runtime_type,
            "runtimeId": runtime_id,
        }))
    }

    async fn config_schema(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        Ok(json!({
            "configSchema": config_schema(&runtime_type),
            "runtime": runtime_type,
            "runtimeId": runtime_id,
        }))
    }

    async fn config(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let guard = instance.lock().await;
        let values = if guard.config.is_object() {
            guard.config.clone()
        } else {
            json!({})
        };
        let config = if guard.running {
            json!({
                "runtime": runtime_type,
                "runtimeId": runtime_id,
                "revision": 1,
                "values": values,
                "schema": config_schema(&runtime_type)["schema"],
                "uiSchema": config_schema(&runtime_type)["uiSchema"],
                "metadata": {}
            })
        } else {
            Value::Null
        };
        Ok(json!({
            "runtimeId": runtime_id,
            "running": guard.running,
            "config": config,
            "runtime": runtime_type
        }))
    }

    async fn validate_config(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        if let Some(config) = params.get("config") {
            if !config.is_object() && !config.is_null() {
                return Err(RuntimeFailure::new(
                    "invalid_runtime_config",
                    "config must be an object",
                ));
            }
        }
        Ok(json!({
            "runtimeId": runtime_id,
            "runtime": runtime_type,
            "valid": true
        }))
    }

    async fn start(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let config = params.get("config").cloned().unwrap_or(json!({}));
        if runtime_type == "dsh" {
            return self.start_dsh(params, &runtime_id, &config).await;
        }
        if runtime_type == "codex" {
            return self.start_codex(&runtime_id, &config).await;
        }
        if runtime_type == "antigravity-desktop" {
            return self.start_desktop(&runtime_id, &config).await;
        }
        if runtime_type == "raccoon"
            && find_executable(
                &config,
                "cliPath",
                "box-agent-acp",
                &[
                    "/opt/商汤小浣熊/resources/box-agent-runtime/bin/box-agent-acp",
                    "~/.raccoon/resources/box-agent-runtime/bin/box-agent-acp",
                ],
            )
            .is_none()
        {
            return Err(RuntimeFailure::new(
                "runtime_unavailable",
                "box-agent-acp was not found on this device",
            ));
        }
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let is_raccoon = runtime_type == "raccoon";
        let raccoon_config = if is_raccoon {
            config.clone()
        } else {
            json!({})
        };
        let mut guard = instance.lock().await;
        if let Some(previous) = guard.sync_task.take() {
            previous.abort();
        }
        guard.runtime_type = runtime_type.clone();
        guard.config = if config.is_object() {
            config
        } else {
            json!({})
        };
        guard.running = true;
        if is_raccoon {
            let task = tokio::spawn(raccoon_archive_sync_loop(
                instance.clone(),
                runtime_id.clone(),
                raccoon_home(&raccoon_config),
                self.reporter.clone(),
            ));
            guard.sync_task = Some(task.abort_handle());
        }
        Ok(json!({
            "runtimeId": runtime_id,
            "runtime": runtime_type,
            "status": "running",
            "instanceId": format!("native-{runtime_id}")
        }))
    }

    async fn start_dsh(
        &self,
        _params: &Value,
        runtime_id: &str,
        config: &Value,
    ) -> Result<Value, RuntimeFailure> {
        let instance = self.instance("dsh", runtime_id).await;
        if let Some(existing) = instance.lock().await.dsh.clone() {
            if !existing.is_stopping() {
                return Ok(json!({
                    "runtimeId": runtime_id,
                    "runtime": "dsh",
                    "status": "running",
                    "phase": {"code": "ready", "message": "DSH 已就绪（ACP 按需启动）", "retryable": false},
                    "instanceId": format!("native-{runtime_id}"),
                }));
            }
            instance.lock().await.dsh = None;
        }
        let connector_id = self.connector_id.read().await.clone();
        if connector_id.is_empty() {
            return Err(RuntimeFailure::new(
                "runtime_unavailable",
                "connector id is not configured",
            ));
        }
        let config = if config.is_object() {
            config.clone()
        } else {
            json!({})
        };
        dsh::resolve_launch(&config)
            .map_err(|reason| RuntimeFailure::new("runtime_unavailable", reason))?;
        let home = dsh::dsh_home(&config);
        {
            let mut guard = instance.lock().await;
            guard.runtime_type = "dsh".to_string();
            guard.config = config.clone();
            guard.running = true;
        }
        let namespace = dsh::session_namespace(&connector_id, runtime_id, &home);
        let map_path = self.dsh_map_path().await;
        let state = Arc::new(dsh::DshState::new(
            runtime_id.to_string(),
            connector_id,
            namespace,
            home,
            map_path,
        ));
        instance.lock().await.dsh = Some(state.clone());
        let reporter = self.reporter.clone();
        let task = tokio::spawn({
            let instance = instance.clone();
            let state = state.clone();
            async move {
                loop {
                    if state.is_stopping() {
                        break;
                    }
                    let current_reporter = reporter.read().await.clone();
                    dsh_sync_once(&instance, &state, current_reporter).await;
                    tokio::time::sleep(DSH_SYNC_INTERVAL).await;
                }
            }
        });
        state.set_task(task).await;
        Ok(json!({
            "runtimeId": runtime_id,
            "runtime": "dsh",
            "status": "running",
            "phase": {"code": "ready", "message": "DSH 已就绪（ACP 按需启动）", "retryable": false},
            "instanceId": format!("native-{runtime_id}"),
        }))
    }

    async fn start_codex(&self, runtime_id: &str, config: &Value) -> Result<Value, RuntimeFailure> {
        let instance = self.instance("codex", runtime_id).await;
        let existing = instance.lock().await.codex.clone();
        if let Some(existing) = existing {
            if existing.running().await {
                return Ok(json!({
                    "runtimeId": runtime_id,
                    "runtime": "codex",
                    "status": "running",
                    "instanceId": format!("native-{runtime_id}"),
                }));
            }
        }
        let runtime = codex::CodexRuntime::new(self.reporter.clone());
        runtime
            .start(&self.connector_id.read().await.clone(), runtime_id, config)
            .await?;
        {
            let mut guard = instance.lock().await;
            guard.runtime_type = "codex".to_string();
            guard.config = if config.is_object() {
                config.clone()
            } else {
                json!({})
            };
            guard.running = true;
            guard.codex = Some(runtime);
        }
        Ok(json!({
            "runtimeId": runtime_id,
            "runtime": "codex",
            "status": "running",
            "phase": {"code": "ready", "message": "Codex 已连接", "retryable": false},
            "instanceId": format!("native-{runtime_id}"),
        }))
    }

    async fn start_desktop(
        &self,
        runtime_id: &str,
        config: &Value,
    ) -> Result<Value, RuntimeFailure> {
        antigravity_desktop::ping().await?;
        let instance = self.instance("antigravity-desktop", runtime_id).await;
        let existing = instance.lock().await.desktop.clone();
        let bridge = match existing {
            Some(existing) => existing,
            None => {
                let bridge = antigravity_desktop::DesktopBridge::new(self.reporter.clone());
                bridge
                    .start(&self.connector_id.read().await.clone(), runtime_id)
                    .await?;
                instance.lock().await.desktop = Some(bridge.clone());
                bridge
            }
        };
        bridge
            .start(&self.connector_id.read().await.clone(), runtime_id)
            .await?;
        {
            let mut guard = instance.lock().await;
            guard.runtime_type = "antigravity-desktop".to_string();
            guard.config = if config.is_object() {
                config.clone()
            } else {
                json!({})
            };
            guard.running = true;
        }
        Ok(json!({
            "runtimeId": runtime_id,
            "runtime": "antigravity-desktop",
            "status": "running",
            "instanceId": format!("native-{runtime_id}"),
        }))
    }

    /// Route antigravity-desktop RPCs to the sidecar bridge. Lifecycle and
    /// config RPCs stay in the generic path.
    async fn dispatch_desktop(
        &self,
        method: &str,
        params: &Value,
    ) -> Option<Result<Value, RuntimeFailure>> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        if runtime_type != antigravity_desktop::RUNTIME_DESKTOP {
            return None;
        }
        match method {
            "runtime.start"
            | "runtime.stop"
            | "runtime.configSchema"
            | "runtime.validateConfig"
            | "runtime.config"
            | "runtime.discover" => return None,
            _ => {}
        }
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let bridge = instance.lock().await.desktop.clone();
        let Some(bridge) = bridge else {
            return Some(match method {
                "session.state" => Ok(json!({"state": null})),
                "session.notices" => Ok(json!({"notices": []})),
                "session.discover" => Ok(json!({"sessions": [], "nextCursor": null})),
                "session.sync" => Ok(json!({
                    "accepted": true,
                    "background": true,
                    "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null),
                    "externalSessionId": params.get("externalSessionId").cloned().unwrap_or(Value::Null)
                })),
                "runtime.capabilities" | "session.capabilities" => Ok(json!({
                    "capabilitySet": antigravity_desktop::capability_set(
                        &runtime_id,
                        params.get("sessionId").and_then(Value::as_str),
                        Some(true),
                    ),
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                })),
                "runtime.modelCatalog" => Ok(json!({
                    "catalog": {"runtime": runtime_type, "runtimeId": runtime_id, "revision": 1, "models": []},
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                })),
                "runtime.permissionCatalog" => Ok(json!({
                    "catalog": {"runtime": runtime_type, "runtimeId": runtime_id, "revision": 1, "permissions": []},
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                })),
                "runtime.commands" | "session.commands" => {
                    Ok(json!({"commands": [], "runtime": runtime_type, "runtimeId": runtime_id}))
                }
                _ => Err(RuntimeFailure::new(
                    "runtime_unavailable",
                    "请打开 Antigravity 桌面，并启用 Agentary Bridge 插件。",
                )),
            });
        };
        let result = match method {
            "runtime.capabilities" => Ok(bridge.runtime_capabilities(params).await),
            "runtime.modelCatalog" => Ok(bridge.model_catalog(params).await),
            "runtime.permissionCatalog" => Ok(json!({
                "catalog": {"runtime": runtime_type, "runtimeId": runtime_id, "revision": 1, "permissions": []},
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            })),
            "runtime.commands" | "session.commands" => {
                Ok(json!({"commands": [], "runtime": runtime_type, "runtimeId": runtime_id}))
            }
            "session.discover" => bridge.session_discover().await,
            "session.create" => bridge.session_create(params).await,
            "session.send_message" => bridge.session_send_message(params).await,
            "session.state" => {
                let session_id = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                Ok(bridge.session_state(params, session_id).await)
            }
            "session.capabilities" => Ok(bridge.session_capabilities(params).await),
            "session.selections.update" => bridge.session_selections_update(params).await,
            "session.sync" => bridge.session_sync(params).await,
            "session.close" => Ok(bridge.session_close(params).await),
            "session.notices" => Ok(json!({"notices": []})),
            "interaction.respond" => Err(RuntimeFailure::new(
                "agent_capability_unsupported",
                "Antigravity 桌面桥接没有待处理的审批或提问。",
            )),
            "session.steer" => Err(RuntimeFailure::new(
                "agent_capability_unsupported",
                "这个 Agent 不支持运行中追加指令",
            )),
            "session.interrupt" => Err(RuntimeFailure::new(
                "agent_capability_unsupported",
                "Antigravity 桌面侧不提供中断接口；任务仍会在桌面继续运行。",
            )),
            other => Err(RuntimeFailure::new(
                "unsupported_method",
                format!("native connector does not implement {other}"),
            )),
        };
        Some(result)
    }

    async fn stop(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let (dsh_state, codex_runtime, client, bridge, sync_task) = {
            let mut guard = instance.lock().await;
            guard.running = false;
            guard.sessions.clear();
            (
                guard.dsh.take(),
                guard.codex.take(),
                guard.acp.take(),
                guard.desktop.take(),
                guard.sync_task.take(),
            )
        };
        if let Some(task) = sync_task {
            task.abort();
        }
        if let Some(dsh_state) = dsh_state {
            dsh_state.stop().await;
        }
        if let Some(codex_runtime) = codex_runtime {
            codex_runtime.stop().await;
        }
        if let Some(client) = client {
            client.shutdown().await;
        }
        if let Some(bridge) = bridge {
            bridge.stop().await;
        }
        Ok(json!({
            "runtimeId": runtime_id,
            "runtime": runtime_type,
            "status": "stopped"
        }))
    }

    async fn capabilities(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params.get("sessionId").and_then(Value::as_str);
        Ok(json!({
            "capabilitySet": capability_set(&runtime_type, &runtime_id, session_id),
            "runtime": runtime_type,
            "runtimeId": runtime_id
        }))
    }

    async fn model_catalog(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let mut models: Vec<Value> = Vec::new();
        if runtime_type == "raccoon" {
            let instance = self.instance(&runtime_type, &runtime_id).await;
            let config = instance.lock().await.config.clone();
            let home = raccoon_home(&config);
            models = raccoon_models(&home);
        }
        Ok(json!({
            "catalog": {
                "runtime": runtime_type,
                "runtimeId": runtime_id,
                "revision": 1,
                "models": models
            },
            "runtime": runtime_type,
            "runtimeId": runtime_id
        }))
    }

    async fn permission_catalog(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        Ok(json!({
            "catalog": {
                "runtime": runtime_type,
                "runtimeId": runtime_id,
                "revision": 1,
                "permissions": []
            },
            "runtime": runtime_type,
            "runtimeId": runtime_id
        }))
    }

    async fn session_create(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        if runtime_type == "dsh" {
            return self.dsh_session_create(params).await;
        }
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RuntimeFailure::new("invalid_request", "sessionId is required"))?
            .to_string();
        let cwd = params
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| std::env::var("HOME").ok())
            .unwrap_or_else(|| ".".to_string());
        let content = params
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let client_message_id = params
            .get("clientMessageId")
            .and_then(Value::as_str)
            .map(str::to_string);

        if runtime_type != "raccoon" {
            return Err(RuntimeFailure::new(
                "runtime_unavailable",
                format!("{runtime_type} native session adapter is not available in this build"),
            ));
        }

        let instance = self.instance(&runtime_type, &runtime_id).await;
        {
            let mut guard = instance.lock().await;
            guard.running = true;
            if guard.config.is_null() || !guard.config.is_object() {
                guard.config = json!({});
            }
            if let Some(object) = guard.config.as_object_mut() {
                object.insert("cwd".into(), json!(cwd));
            }
        }
        let client = self.acp_client(&instance).await?;
        let mut meta = json!({});
        if runtime_type == "raccoon" {
            let config = instance.lock().await.config.clone();
            let home = raccoon_home(&config);
            let selections = params.get("selections").cloned().unwrap_or(json!({}));
            let selected_model = selections.get("model").and_then(Value::as_str);
            if let Some(binding) = raccoon_binding(&home, selected_model) {
                meta["llm_binding"] = binding;
            }
        }
        let result = client
            .new_session(&cwd, meta)
            .await
            .map_err(|error| RuntimeFailure::new(error.code, error.message))?;
        let external = result
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                RuntimeFailure::new(
                    "agent_session_failed",
                    "ACP session/new returned no sessionId",
                )
            })?
            .to_string();
        let mut selections: HashMap<String, String> = HashMap::new();
        if let Some(map) = params.get("selections").and_then(Value::as_object) {
            for (key, value) in map {
                if let Some(value) = value.as_str() {
                    selections.insert(key.clone(), value.to_string());
                }
            }
        }
        let record = SessionRecord {
            session_id: session_id.clone(),
            external_session_id: external.clone(),
            status: if content.is_empty() {
                "idle"
            } else {
                "running"
            }
            .to_string(),
            selections,
            metadata: json!({
                "configOptions": result.get("configOptions").cloned().unwrap_or(json!([])),
                "modes": result.get("modes").cloned().unwrap_or(Value::Null)
            }),
            order_seq: 0,
        };
        instance
            .lock()
            .await
            .sessions
            .insert(session_id.clone(), record);

        if !content.is_empty() {
            let reporter = self.reporter().await;
            let client_for_turn = client.clone();
            let instance_for_turn = instance.clone();
            let external_for_turn = external.clone();
            let session_for_turn = session_id.clone();
            let content_for_turn = content.clone();
            let client_message_id_for_turn = client_message_id.clone();
            let runtime_type_for_turn = runtime_type.clone();
            let runtime_id_for_turn = runtime_id.clone();
            tokio::spawn(async move {
                finish_turn(
                    client_for_turn,
                    instance_for_turn,
                    reporter,
                    runtime_type_for_turn,
                    runtime_id_for_turn,
                    session_for_turn,
                    external_for_turn,
                    content_for_turn,
                    client_message_id_for_turn,
                )
                .await;
            });
        }

        Ok(json!({
            "ok": true,
            "created": true,
            "messageAccepted": true,
            "phase": if content.is_empty() { "created" } else { "accepted" },
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": runtime_type,
            "runtimeId": runtime_id
        }))
    }

    async fn session_send_message(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| RuntimeFailure::new("invalid_request", "sessionId is required"))?;
        let content = params
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let client_message_id = params
            .get("clientMessageId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let (external, client) = {
            let mut guard = instance.lock().await;
            let record = guard.sessions.get_mut(session_id).ok_or_else(|| {
                RuntimeFailure::new("session_not_found", format!("unknown session {session_id}"))
            })?;
            record.status = "running".to_string();
            let external = record.external_session_id.clone();
            drop(guard);
            let client = self.acp_client(&instance).await?;
            (external, client)
        };
        let reporter = self.reporter().await;
        let client_for_turn = client.clone();
        let instance_for_turn = instance.clone();
        let session_for_turn = session_id.to_string();
        let external_for_turn = external.clone();
        let client_message_id_for_turn = client_message_id.clone();
        let runtime_type_for_turn = runtime_type.clone();
        let runtime_id_for_turn = runtime_id.clone();
        tokio::spawn(async move {
            finish_turn(
                client_for_turn,
                instance_for_turn,
                reporter,
                runtime_type_for_turn,
                runtime_id_for_turn,
                session_for_turn,
                external_for_turn,
                content,
                client_message_id_for_turn,
            )
            .await;
        });
        Ok(json!({
            "ok": true,
            "messageAccepted": true,
            "phase": "accepted",
            "clientMessageId": client_message_id,
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": runtime_type,
            "runtimeId": runtime_id
        }))
    }

    async fn session_steer(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let guard = instance.lock().await;
        let available = guard
            .sessions
            .get(session_id)
            .is_some_and(|record| record.status == "running");
        if !available {
            return Err(RuntimeFailure::new(
                "turn_not_running",
                "no running turn to steer",
            ));
        }
        Err(RuntimeFailure::new(
            "agent_capability_unsupported",
            "这个 Agent 不支持运行中追加指令",
        ))
    }

    async fn session_interrupt(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let mut guard = instance.lock().await;
        let external = guard
            .sessions
            .get(session_id)
            .map(|record| record.external_session_id.clone())
            .ok_or_else(|| RuntimeFailure::new("session_not_found", "session not found"))?;
        if let Some(client) = guard.acp.clone() {
            let _ = client.cancel(&external).await;
        }
        if let Some(record) = guard.sessions.get_mut(session_id) {
            record.status = "idle".to_string();
        }
        Ok(
            json!({"ok": true, "sessionId": session_id, "runtime": runtime_type, "runtimeId": runtime_id}),
        )
    }

    async fn session_state(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let guard = instance.lock().await;
        let Some(record) = guard.sessions.get(session_id) else {
            return Ok(json!({"state": null}));
        };
        let selections: serde_json::Map<String, Value> = record
            .selections
            .iter()
            .map(|(key, value)| (key.clone(), json!(value)))
            .collect();
        Ok(json!({
            "state": {
                "sessionId": record.session_id,
                "runtime": runtime_type,
                "runtimeId": runtime_id,
                "externalSessionId": record.external_session_id,
                "status": record.status,
                "selections": selections,
                "statusReason": null,
                "error": null,
                "metadata": record.metadata,
            }
        }))
    }

    async fn session_capabilities(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params.get("sessionId").and_then(Value::as_str);
        Ok(json!({
            "capabilitySet": capability_set(&runtime_type, &runtime_id, session_id),
            "runtime": runtime_type,
            "runtimeId": runtime_id
        }))
    }

    async fn session_selections_update(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let selections = params
            .get("selections")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let mut guard = instance.lock().await;
        let Some(record) = guard.sessions.get_mut(session_id) else {
            return Err(RuntimeFailure::new(
                "session_not_found",
                "session not found",
            ));
        };
        if runtime_type == "raccoon" {
            for (key, value) in &selections {
                if key == "model" {
                    let current = record.selections.get("model").map(String::as_str);
                    let requested = value.as_str();
                    if requested.is_some() && requested != current {
                        return Err(RuntimeFailure::new(
                            "model_locked",
                            "小浣熊的模型在新建会话时确定；如需更换模型，请新建会话。",
                        ));
                    }
                }
            }
        }
        for (key, value) in selections {
            match value.as_str() {
                Some(value) => {
                    record.selections.insert(key, value.to_string());
                }
                None => {
                    record.selections.remove(&key);
                }
            }
        }
        let external = record.external_session_id.clone();
        let selections_map: serde_json::Map<String, Value> = record
            .selections
            .iter()
            .map(|(key, value)| (key.clone(), json!(value)))
            .collect();
        let state = json!({
            "sessionId": record.session_id,
            "runtime": runtime_type,
            "runtimeId": runtime_id,
            "externalSessionId": external,
            "status": record.status,
            "selections": selections_map,
            "statusReason": null,
            "error": null,
            "metadata": record.metadata,
        });
        drop(guard);
        Ok(json!({"ok": true, "state": state, "runtime": runtime_type, "runtimeId": runtime_id}))
    }

    async fn session_close(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let mut guard = instance.lock().await;
        guard.sessions.remove(session_id);
        Ok(json!({
            "sessionId": session_id,
            "ownerGeneration": params.get("ownerGeneration").cloned().unwrap_or(json!(1)),
            "phase": "closed",
            "runtime": runtime_type,
            "runtimeId": runtime_id,
        }))
    }
}

#[allow(clippy::too_many_arguments)]
async fn finish_turn(
    client: Arc<AcpClient>,
    instance: Arc<Mutex<Instance>>,
    reporter: Option<IngestReporter>,
    runtime_type: String,
    runtime_id: String,
    session_id: String,
    external_session_id: String,
    content: String,
    client_message_id: Option<String>,
) {
    let binding = json!({
        "sessionId": session_id,
        "runtime": runtime_type,
        "runtimeId": runtime_id,
        "externalSessionId": external_session_id,
    });
    if let Some(reporter) = reporter.as_ref() {
        let mut running = binding.clone();
        running["status"] = json!("running");
        let _ = reporter.notify("session.state.updated", running).await;
    }
    let result = client
        .prompt(&external_session_id, &content, client_message_id.as_deref())
        .await;
    let ok = result.is_ok();
    let updates = client.drain_updates(&external_session_id).await;
    let mut text = String::new();
    for update in &updates {
        let kind = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or("");
        if matches!(kind, "agent_message_chunk" | "agent_message") {
            if let Some(chunk) = update
                .get("content")
                .and_then(|value| value.get("text"))
                .and_then(Value::as_str)
            {
                text.push_str(chunk);
            }
        }
    }
    let order_seq = {
        let mut guard = instance.lock().await;
        let Some(record) = guard.sessions.get_mut(&session_id) else {
            return;
        };
        record.status = if ok { "idle" } else { "error" }.to_string();
        if !text.is_empty() {
            record.order_seq += 1;
        }
        record.order_seq
    };
    let Some(reporter) = reporter else {
        return;
    };
    let mut notifications = Vec::new();
    if !text.is_empty() {
        let now = crate::time::utc_now();
        let digest = format!("{:x}", Sha256::digest(text.as_bytes()));
        notifications.push(json!({
            "method": "timeline.itemUpsert",
            "params": {
                "sessionId": session_id,
                "runtime": runtime_type,
                "runtimeId": runtime_id,
                "externalSessionId": external_session_id,
                "item": {
                    "id": format!("acp_{}", uuid::Uuid::new_v4()),
                    "sessionId": session_id,
                    "type": "message",
                    "status": "done",
                    "role": "assistant",
                    "content": {"text": text},
                    "source": {"runtime": runtime_type},
                    "orderSeq": order_seq,
                    "revision": 1,
                    "contentHash": format!("sha256:{digest}"),
                    "createdAt": now,
                    "updatedAt": now
                }
            }
        }));
    }
    let mut state = binding.clone();
    state["status"] = json!(if ok { "idle" } else { "error" });
    notifications.push(json!({"method": "session.state.updated", "params": state}));
    let mut ended = binding;
    ended["outcome"] = json!(if ok { "completed" } else { "failed" });
    if let Some(message_id) = client_message_id {
        ended["sourceEventId"] = json!(format!("{session_id}:{message_id}:turnEnd"));
    }
    notifications.push(json!({"method": "session.turnEnded", "params": ended}));
    if let Err(error) = reporter.notify_many(&notifications).await {
        tracing::warn!(%error, "native runtime notification failed");
    }
}

fn map_acp_error(error: &acp::AcpError) -> RuntimeFailure {
    let mapped = match error.code.as_str() {
        "agent_unavailable" | "agent_exited" | "agent_timeout" => "runtime_unavailable",
        "-32601" | "method_not_found" => "runtime_unsupported",
        "-32602" | "invalid_params" => "runtime_invalid_request",
        _ => "runtime_upstream_error",
    };
    RuntimeFailure::new(mapped, error.message.clone())
}

fn map_dsh_resume_error(error: &acp::AcpError) -> RuntimeFailure {
    let raw = &error.message;
    if raw.contains("already active") {
        RuntimeFailure::new(
            "session_active",
            "该会话正在 DSH 桌面端或本机其他进程中打开，请先关闭后再试。",
        )
    } else if raw.contains("not resumable") || raw.contains("unknown session") {
        RuntimeFailure::new(
            "session_unavailable",
            "该 DSH 会话不存在、已归档或不可恢复。",
        )
    } else if raw.contains("cwd does not match") {
        RuntimeFailure::new(
            "runtime_invalid_request",
            format!("DSH 会话工作目录不匹配：{raw}"),
        )
    } else {
        RuntimeFailure::new("runtime_unavailable", format!("无法恢复 DSH 会话：{raw}"))
    }
}

async fn post_dsh_notifications(reporter: &IngestReporter, notifications: &[Value]) -> bool {
    if notifications.is_empty() {
        return true;
    }
    const CHUNK_LIMIT: usize = 8 * 1024 * 1024;
    let mut chunk: Vec<Value> = Vec::new();
    let mut bytes = 0usize;
    let mut all_ok = true;
    for notification in notifications {
        let size = notification.to_string().len();
        if !chunk.is_empty() && bytes + size > CHUNK_LIMIT {
            if let Err(error) = reporter
                .post_notifications(&chunk, Duration::from_secs(180))
                .await
            {
                tracing::warn!(%error, "DSH ingest batch failed");
                all_ok = false;
            }
            chunk.clear();
            bytes = 0;
        }
        bytes += size;
        chunk.push(notification.clone());
    }
    if !chunk.is_empty() {
        if let Err(error) = reporter
            .post_notifications(&chunk, Duration::from_secs(180))
            .await
        {
            tracing::warn!(%error, "DSH ingest batch failed");
            all_ok = false;
        }
    }
    all_ok
}

fn dsh_meta_payload(
    state: &dsh::DshState,
    platform_id: &str,
    session: &dsh::DshSessionSummary,
) -> Value {
    let created_iso = dsh::millis_iso(session.created_at_ms);
    let last_iso = dsh::millis_iso(session.last_activity_ms.max(session.created_at_ms));
    json!({
        "runtime": "dsh",
        "runtimeId": state.runtime_id,
        "sessionId": platform_id,
        "externalSessionId": session.external_id,
        "title": session.title,
        "cwd": session.cwd,
        "orderingTime": created_iso,
        "lastActivityAt": last_iso,
        "metadata": {
            "live": false,
            "persisted": true,
            "parentSession": Value::Null,
            "origin": session.origin,
            "readOnly": false,
            "sync": {
                "requires_timeline_sync": true,
                "changed": state.history_changed(&session.external_id, &session.fingerprint),
            }
        }
    })
}

/// One round of the periodic DSH sync: local scan plus ingest, logging failures
/// so the background loop keeps going.
async fn dsh_sync_once(
    instance: &Arc<Mutex<Instance>>,
    state: &Arc<dsh::DshState>,
    reporter: Option<IngestReporter>,
) {
    if let Err(error) = sync_dsh_sessions(instance, state, reporter).await {
        tracing::warn!(%error.code, %error.message, "DSH session sync failed");
    }
}

async fn sync_dsh_sessions(
    instance: &Arc<Mutex<Instance>>,
    state: &Arc<dsh::DshState>,
    reporter: Option<IngestReporter>,
) -> Result<Vec<Value>, RuntimeFailure> {
    let scan_state = state.clone();
    let scan = tokio::task::spawn_blocking(move || scan_state.scan())
        .await
        .map_err(|error| {
            RuntimeFailure::new("runtime_unavailable", format!("DSH 会话扫描失败：{error}"))
        })?;
    let mut externals: Vec<String> = scan
        .visible
        .iter()
        .map(|session| session.external_id.clone())
        .chain(
            scan.archived
                .iter()
                .map(|session| session.external_id.clone()),
        )
        .collect();
    externals.sort();
    externals.dedup();
    let platform_ids = state.ensure_platform_ids(&externals);
    let now = utc_now();
    let mut metas = Vec::new();
    let mut visible_entries: Vec<(String, String, String)> = Vec::new();
    {
        let mut guard = instance.lock().await;
        for session in &scan.visible {
            let platform = platform_ids
                .get(&session.external_id)
                .cloned()
                .unwrap_or_else(|| {
                    dsh::platform_session_id(&state.namespace, &session.external_id)
                });
            state.set_log_path(&session.external_id, session.log_path.clone());
            let meta = dsh_meta_payload(state, &platform, session);
            let entry = guard
                .sessions
                .entry(platform.clone())
                .or_insert_with(|| SessionRecord {
                    session_id: platform.clone(),
                    external_session_id: session.external_id.clone(),
                    status: "idle".to_string(),
                    selections: HashMap::new(),
                    metadata: json!({}),
                    order_seq: 0,
                });
            entry.external_session_id = session.external_id.clone();
            if entry.status != "running" {
                entry.status = "idle".to_string();
            }
            if let Some(map) = entry.metadata.as_object_mut() {
                map.insert("cwd".into(), json!(session.cwd));
                map.insert("title".into(), json!(session.title));
                map.insert("createdAt".into(), meta["orderingTime"].clone());
                map.insert("lastActivityAt".into(), meta["lastActivityAt"].clone());
            } else {
                entry.metadata = json!({
                    "cwd": session.cwd,
                    "title": session.title,
                    "createdAt": meta["orderingTime"].clone(),
                    "lastActivityAt": meta["lastActivityAt"].clone(),
                });
            }
            metas.push(meta);
            visible_entries.push((
                platform,
                session.external_id.clone(),
                session.fingerprint.clone(),
            ));
        }
    }
    if let Some(reporter) = reporter.as_ref() {
        // 只对新增或 meta 标记变化的可见会话发送 upsert；完整 metas 仍返回给
        // session.discover，缓存替换后归档会话的标记会被移除以便取消归档时重报。
        let changed_meta = state.take_visible_meta_changes(&scan.visible);
        let mut notifications = Vec::new();
        for (meta, session) in metas.iter().zip(scan.visible.iter()) {
            if !changed_meta.contains(&session.external_id) {
                continue;
            }
            let mut params = meta.clone();
            if let Some(object) = params.as_object_mut() {
                object.insert(
                    "sourceObservedAt".into(),
                    meta.get("lastActivityAt")
                        .cloned()
                        .unwrap_or_else(|| json!(now)),
                );
                object.insert(
                    "sourceState".into(),
                    json!({
                        "availability": "available",
                        "reason": "dsh.local_sessions",
                        "observedAt": now,
                        "observationOrigin": "inventory"
                    }),
                );
                object.insert(
                    "metadata".into(),
                    json!({
                        "source": "dsh.sessions",
                        "hidden": false,
                        "local_state": "active",
                        "subagent": false
                    }),
                );
            }
            notifications.push(json!({"method": "session.meta.upsert", "params": params}));
        }
        notifications.push(json!({
            "method": "session.inventory.begin",
            "params": {"runtime": "dsh", "runtimeId": state.runtime_id},
        }));
        let mut inventory: Vec<Value> = visible_entries
            .iter()
            .map(|(platform, external, _)| {
                json!({
                    "sessionId": platform,
                    "externalSessionId": external,
                    "runtime": "dsh",
                    "runtimeId": state.runtime_id,
                    "sourceState": {
                        "availability": "available",
                        "reason": "dsh.local_sessions",
                        "observedAt": now,
                        "observationOrigin": "inventory"
                    }
                })
            })
            .collect();
        for archived in &scan.archived {
            let platform = platform_ids
                .get(&archived.external_id)
                .cloned()
                .unwrap_or_else(|| {
                    dsh::platform_session_id(&state.namespace, &archived.external_id)
                });
            inventory.push(json!({
                "sessionId": platform,
                "externalSessionId": archived.external_id,
                "runtime": "dsh",
                "runtimeId": state.runtime_id,
                "sourceState": {
                    "availability": "archived",
                    "reason": "archived_in_dsh",
                    "observedAt": now,
                    "observationOrigin": "inventory"
                }
            }));
        }
        notifications.push(json!({
            "method": "session.inventory.complete",
            "params": {
                "runtime": "dsh",
                "runtimeId": state.runtime_id,
                "complete": true,
                "sessions": inventory,
            },
        }));
        if !post_dsh_notifications(reporter, &notifications).await {
            state.clear_meta_markers();
        }
        for (platform, external, fingerprint) in &visible_entries {
            if !state.history_changed(external, fingerprint) {
                continue;
            }
            if let Err(error) = resync_dsh_history(
                instance,
                state,
                reporter,
                &state.runtime_id,
                external,
                platform,
            )
            .await
            {
                tracing::warn!(%error.code, %error.message, external = %external, "DSH history sync failed");
            }
        }
        let _ = reporter
            .notify(
                "runtime.statusChanged",
                json!({"runtime": "dsh", "runtimeId": state.runtime_id, "status": "running"}),
            )
            .await;
    }
    Ok(metas)
}

async fn resync_dsh_history(
    instance: &Arc<Mutex<Instance>>,
    state: &Arc<dsh::DshState>,
    reporter: &IngestReporter,
    runtime_id: &str,
    external_id: &str,
    platform_id: &str,
) -> Result<(), RuntimeFailure> {
    let log_path = state.find_log_path(external_id).ok_or_else(|| {
        RuntimeFailure::new(
            "session_not_found",
            format!("DSH session log was not found for {external_id}"),
        )
    })?;
    let metadata = std::fs::metadata(&log_path).ok();
    let fingerprint = metadata.map(|metadata| {
        let len = metadata.len();
        let mtime = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        format!("{len}:{mtime}")
    });
    let path = log_path.clone();
    let external = external_id.to_string();
    let platform = platform_id.to_string();
    let projected =
        tokio::task::spawn_blocking(move || dsh::project_history(&external, &platform, &path))
            .await
            .map_err(|error| {
                RuntimeFailure::new("runtime_unavailable", format!("DSH 历史读取失败：{error}"))
            })?;
    let items = projected.map_err(|message| {
        RuntimeFailure::new(
            "runtime_unavailable",
            format!("DSH 历史解析失败：{message}"),
        )
    })?;
    let max_order = items
        .iter()
        .filter_map(|item| item.get("orderSeq").and_then(Value::as_i64))
        .max()
        .unwrap_or(0);
    let source_observed = items.iter().rev().find_map(|item| {
        item.get("updatedAt")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    let params = json!({
        "sessionId": platform_id,
        "externalSessionId": external_id,
        "runtime": "dsh",
        "runtimeId": runtime_id,
        "complete": true,
        "items": items,
        "sourceObservedAt": source_observed,
    });
    reporter
        .notify("timeline.sync", params)
        .await
        .map_err(|error| RuntimeFailure::new("runtime_unavailable", error.to_string()))?;
    if let Some(fingerprint) = fingerprint {
        state.set_history_marker(external_id, &fingerprint);
    }
    let mut guard = instance.lock().await;
    if let Some(record) = guard.sessions.get_mut(platform_id) {
        record.order_seq = record.order_seq.max(max_order);
    }
    Ok(())
}

/// Reclaim a lazily spawned DSH ACP child after a quiet period.
async fn schedule_dsh_idle_shutdown(
    instance: Arc<Mutex<Instance>>,
    state: Arc<dsh::DshState>,
    delay: Duration,
) {
    if state.is_stopping() {
        return;
    }
    let expected = state.next_acp_epoch();
    let task_state = state.clone();
    let task = tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        if task_state.is_stopping() {
            return;
        }
        let client = {
            let mut guard = instance.lock().await;
            if !dsh::idle_shutdown_allowed(
                expected,
                task_state.acp_epoch(),
                task_state.acp_ops(),
                task_state.inflight_prompt_count(),
            ) {
                return;
            }
            task_state.clear_active_sessions();
            guard.acp.take()
        };
        if let Some(client) = client {
            client.shutdown().await;
        }
    });
    state.set_idle_task(task).await;
}

#[allow(clippy::too_many_arguments)]
async fn finish_dsh_turn(
    client: Arc<AcpClient>,
    instance: Arc<Mutex<Instance>>,
    state: Arc<dsh::DshState>,
    reporter: Option<IngestReporter>,
    runtime_id: String,
    session_id: String,
    external_session_id: String,
    content: String,
    client_message_id: Option<String>,
) {
    let binding = json!({
        "sessionId": session_id,
        "runtime": "dsh",
        "runtimeId": runtime_id,
        "externalSessionId": external_session_id,
    });
    if let Some(reporter) = reporter.as_ref() {
        let mut running = binding.clone();
        running["status"] = json!("running");
        let _ = reporter.notify("session.state.updated", running).await;
    }
    let result = client
        .prompt(&external_session_id, &content, client_message_id.as_deref())
        .await;
    let _ = client.drain_updates(&external_session_id).await;
    let (ok, outcome) = match &result {
        Ok(value) => {
            let stop_reason = value
                .get("stopReason")
                .and_then(Value::as_str)
                .unwrap_or("end_turn");
            if matches!(stop_reason, "cancelled" | "canceled") {
                (true, "interrupted")
            } else {
                (true, "completed")
            }
        }
        Err(error) => {
            tracing::warn!(
                code = %error.code,
                message = %error.message,
                external = %external_session_id,
                "DSH prompt failed"
            );
            (false, "failed")
        }
    };
    {
        let mut guard = instance.lock().await;
        if let Some(record) = guard.sessions.get_mut(&session_id) {
            record.status = if ok { "idle" } else { "error" }.to_string();
        }
    }
    state.end_prompt(&external_session_id);
    schedule_dsh_idle_shutdown(instance.clone(), state.clone(), DSH_IDLE_TIMEOUT).await;
    if let Some(reporter) = reporter.as_ref() {
        if let Err(error) = resync_dsh_history(
            &instance,
            &state,
            reporter,
            &runtime_id,
            &external_session_id,
            &session_id,
        )
        .await
        {
            tracing::warn!(%error.code, %error.message, "DSH turn history sync failed");
        }
        let mut updated = binding.clone();
        updated["status"] = json!(if ok { "idle" } else { "error" });
        let mut ended = binding;
        ended["outcome"] = json!(outcome);
        if let Some(message_id) = client_message_id {
            ended["sourceEventId"] = json!(format!("{session_id}:{message_id}:turnEnd"));
        }
        let notifications = [
            json!({"method": "session.state.updated", "params": updated}),
            json!({"method": "session.turnEnded", "params": ended}),
        ];
        if let Err(error) = reporter.notify_many(&notifications).await {
            tracing::warn!(%error, "DSH turn notifications failed");
        }
    }
}

fn raccoon_models(home: &Path) -> Vec<Value> {
    let mut models: Vec<Value> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let profile = std::fs::read_to_string(home.join("config/model-profiles.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.get("profiles").and_then(Value::as_object).cloned())
        .and_then(|profiles| {
            let mut rows: Vec<(String, Value)> = profiles.into_iter().collect();
            rows.sort_by_key(|(_, profile)| {
                std::cmp::Reverse(
                    profile
                        .get("createdAt")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                )
            });
            rows.into_iter().next().map(|(_, profile)| profile)
        });
    let configured = std::fs::read_to_string(home.join("config/config.yaml"))
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                line.strip_prefix("model:")
                    .map(|value| {
                        value
                            .split(" #")
                            .next()
                            .unwrap_or("")
                            .trim()
                            .trim_matches('\'')
                            .trim_matches('"')
                            .to_string()
                    })
                    .filter(|value| !value.is_empty())
            })
        });
    if let Some(default) = configured.clone() {
        if seen.insert(default.clone()) {
            models.push(json!({
                "id": default,
                "displayName": default,
                "selectionId": default,
                "default": true,
                "reasoningItems": [],
                "group": null,
                "metadata": {"enabled": true}
            }));
        }
    }
    if let Some(profile) = profile {
        let default_model = profile
            .get("defaultModel")
            .and_then(Value::as_str)
            .map(str::to_string);
        let thinking = profile
            .get("raccoonThinkingModels")
            .and_then(Value::as_object);
        if let Some(capabilities) = thinking {
            let mut names: Vec<&String> = capabilities.keys().collect();
            names.sort();
            for name in names {
                if !seen.insert(name.clone()) {
                    continue;
                }
                let entry = capabilities.get(name).cloned().unwrap_or(json!({}));
                let default = default_model.as_deref() == Some(name.as_str());
                let mut reasoning: Vec<Value> = entry
                    .get("display_levels")
                    .and_then(Value::as_array)
                    .map(|levels| {
                        levels
                            .iter()
                            .filter_map(|level| {
                                let value = level.get("value").and_then(Value::as_str)?;
                                Some(json!({
                                    "id": value,
                                    "displayName": level.get("label").and_then(Value::as_str).unwrap_or(value),
                                    "selectionId": format!("{name}:{value}"),
                                    "default": entry.get("default_level").and_then(Value::as_str) == Some(value),
                                    "metadata": {"enabled": true}
                                }))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if entry.get("can_disable").and_then(Value::as_bool) == Some(true)
                    && !reasoning.iter().any(|item| item["id"] == json!("off"))
                {
                    reasoning.push(json!({
                        "id": "off",
                        "displayName": "关闭",
                        "selectionId": format!("{name}:off"),
                        "default": false,
                        "metadata": {"enabled": true}
                    }));
                }
                models.push(json!({
                    "id": name,
                    "displayName": name,
                    "selectionId": name,
                    "default": default,
                    "reasoningItems": reasoning,
                    "group": null,
                    "metadata": {"enabled": true}
                }));
            }
        }
    }
    models
}

fn raccoon_binding(home: &Path, requested_model: Option<&str>) -> Option<Value> {
    let text = std::fs::read_to_string(home.join("config/model-profiles.json")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let profiles = value.get("profiles")?.as_object()?;
    let (revision, profile) = profiles.iter().max_by_key(|(_, profile)| {
        profile
            .get("createdAt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    })?;
    let profile_id = profile.get("profileId")?.as_str()?;
    let configured = std::fs::read_to_string(home.join("config/config.yaml"))
        .ok()
        .and_then(|text| {
            text.lines().find_map(|line| {
                line.strip_prefix("model:")
                    .map(|value| {
                        value
                            .split(" #")
                            .next()
                            .unwrap_or("")
                            .trim()
                            .trim_matches('\'')
                            .trim_matches('"')
                            .to_string()
                    })
                    .filter(|value| !value.is_empty())
            })
        });
    let model = requested_model
        .map(str::to_string)
        .or_else(|| {
            profile
                .get("defaultModel")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .or(configured)?;
    let mut binding = json!({
        "source": "profile",
        "version": 2,
        "bindingId": uuid::Uuid::new_v4().to_string(),
        "profileId": profile_id,
        "profileRevision": revision,
        "routingMode": "manual",
        "model": model
    });
    if let Some(context_window) = profile.get("contextWindow").and_then(Value::as_i64) {
        binding["contextWindow"] = json!(context_window);
    }
    if let Some(max_tokens) = profile.get("maxTokens").and_then(Value::as_i64) {
        binding["maxTokens"] = json!(max_tokens);
    }
    Some(binding)
}

#[allow(dead_code)]
fn _unused_local_marker() -> &'static [&'static str] {
    local::LOCAL_METHODS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptors_cover_all_four_runtimes() {
        let manager = RuntimeManager::new();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let value = runtime.block_on(manager.discover());
        let names: Vec<&str> = value["runtimeTypes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["runtimeType"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec!["codex", "dsh", "antigravity-desktop", "raccoon"]
        );
        for item in value["runtimeTypes"].as_array().unwrap() {
            assert!(item["available"].is_boolean());
            if item["instancePolicy"] == "single" {
                assert_eq!(item["maxInstances"], json!(1));
            }
        }
    }

    #[test]
    fn state_and_capability_shapes_match_protocol() {
        let set = capability_set("codex", "codex", Some("sess_1"));
        assert_eq!(set["sessionId"], json!("sess_1"));
        assert_eq!(set["runtimeId"], json!("codex"));
        assert!(set["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["capabilityId"] == json!("session.send_message")));
    }

    #[test]
    fn only_implemented_capabilities_are_advertised() {
        // These RPCs have no native implementation; advertising them makes the
        // client choose the workspace-preparation workflow and stall creation.
        for runtime in ["raccoon"] {
            let set = capability_set(runtime, runtime, None);
            let ids: Vec<&str> = set["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|item| item["capabilityId"].as_str())
                .collect();
            for absent in [
                "runtime.workspace.prepare",
                "runtime.session.async_create",
                "session.recover",
                "session.telemetry",
            ] {
                assert!(!ids.contains(&absent), "{runtime} advertises {absent}");
            }
            assert!(ids.contains(&"session.send_message"));
        }
        let manager = RuntimeManager::new();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let discovery = runtime.block_on(manager.discover());
        for item in discovery["runtimeTypes"].as_array().unwrap() {
            if matches!(
                item["runtimeType"].as_str(),
                Some("codex" | "raccoon" | "antigravity-desktop" | "dsh")
            ) {
                assert_eq!(item["capabilities"]["workspacePreparation"], json!(false));
                assert_eq!(item["capabilities"]["asyncCreation"], json!(false));
            }
        }
    }

    #[tokio::test]
    async fn dsh_runtime_start_is_lazy_and_read_only_rpcs_do_not_spawn_acp() {
        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join("spawned");
        let script = directory.path().join("fake-dsh.sh");
        std::fs::write(
            &script,
            format!("#!/bin/sh\ntouch \"{}\"\nexit 0\n", marker.display()),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let home = directory.path().join("dsh-home");
        std::fs::create_dir_all(home.join("sessions")).unwrap();
        let manager = RuntimeManager::new();
        manager.set_connector_id("conn_test").await;
        manager.set_state_dir(directory.path().join("state")).await;
        let started = manager
            .dispatch(
                "runtime.start",
                &json!({
                    "runtime": "dsh",
                    "runtimeId": "dsh",
                    "config": {
                        "cliPath": script.to_string_lossy(),
                        "dshHome": home.to_string_lossy()
                    }
                }),
            )
            .await
            .unwrap();
        assert_eq!(started["runtime"], json!("dsh"));
        assert_eq!(started["status"], json!("running"));
        assert_eq!(started["phase"]["code"], json!("ready"));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(
            !marker.exists(),
            "runtime.start must not spawn the DSH ACP child"
        );

        let probes = [
            (
                "runtime.capabilities",
                json!({"runtime": "dsh", "runtimeId": "dsh"}),
            ),
            (
                "session.capabilities",
                json!({"runtime": "dsh", "runtimeId": "dsh", "sessionId": "s1"}),
            ),
            (
                "session.discover",
                json!({"runtime": "dsh", "runtimeId": "dsh"}),
            ),
            (
                "session.state",
                json!({"runtime": "dsh", "runtimeId": "dsh", "sessionId": "s1"}),
            ),
            (
                "runtime.modelCatalog",
                json!({"runtime": "dsh", "runtimeId": "dsh"}),
            ),
            (
                "runtime.permissionCatalog",
                json!({"runtime": "dsh", "runtimeId": "dsh"}),
            ),
            (
                "session.sync",
                json!({
                    "runtime": "dsh",
                    "runtimeId": "dsh",
                    "sessionId": "s1",
                    "externalSessionId": "missing"
                }),
            ),
        ];
        for (method, params) in probes {
            let _ = manager.dispatch(method, &params).await;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(
            !marker.exists(),
            "read-only DSH RPCs must not spawn the DSH ACP child"
        );
        let instance = manager.instance("dsh", "dsh").await;
        {
            let guard = instance.lock().await;
            assert!(guard.dsh.is_some());
            assert!(guard.acp.is_none());
        }
        manager
            .dispatch(
                "runtime.stop",
                &json!({"runtime": "dsh", "runtimeId": "dsh"}),
            )
            .await
            .unwrap();
    }

    fn dsh_test_state(directory: &Path) -> Arc<dsh::DshState> {
        Arc::new(dsh::DshState::new(
            "dsh".to_string(),
            "conn_test".to_string(),
            "conn_test".to_string(),
            directory.to_path_buf(),
            directory.join("dsh-session-map.json"),
        ))
    }

    fn dsh_test_instance(
        state: Arc<dsh::DshState>,
        client: Arc<AcpClient>,
    ) -> Arc<Mutex<Instance>> {
        Arc::new(Mutex::new(Instance {
            runtime_type: "dsh".to_string(),
            config: json!({}),
            running: true,
            acp: Some(client),
            dsh: Some(state),
            codex: None,
            desktop: None,
            sync_task: None,
            sessions: HashMap::new(),
        }))
    }

    #[tokio::test]
    async fn dsh_idle_shutdown_reclaims_acp_child_and_clears_active_sessions() {
        let directory = tempfile::tempdir().unwrap();
        let state = dsh_test_state(directory.path());
        state.mark_active("ext-1");
        let client = AcpClient::spawn("sleep", &["60".to_string()], &HashMap::new(), None)
            .await
            .unwrap();
        let instance = dsh_test_instance(state.clone(), client);
        schedule_dsh_idle_shutdown(instance.clone(), state.clone(), Duration::from_millis(25))
            .await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(instance.lock().await.acp.is_none());
        assert!(!state.is_active("ext-1"));
    }

    #[tokio::test]
    async fn dsh_idle_shutdown_waits_for_inflight_prompt() {
        let directory = tempfile::tempdir().unwrap();
        let state = dsh_test_state(directory.path());
        state.mark_active("ext-1");
        assert!(state.begin_prompt("ext-1"));
        let client = AcpClient::spawn("sleep", &["60".to_string()], &HashMap::new(), None)
            .await
            .unwrap();
        let instance = dsh_test_instance(state.clone(), client);
        schedule_dsh_idle_shutdown(instance.clone(), state.clone(), Duration::from_millis(25))
            .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(instance.lock().await.acp.is_some());
        assert!(state.is_active("ext-1"));

        state.end_prompt("ext-1");
        schedule_dsh_idle_shutdown(instance.clone(), state.clone(), Duration::from_millis(25))
            .await;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(instance.lock().await.acp.is_none());
        assert!(!state.is_active("ext-1"));
    }

    #[test]
    fn dsh_descriptor_is_acp_stdio_with_expected_config_schema() {
        let descriptor = descriptor("dsh");
        assert_eq!(descriptor["implementationType"], json!("acp-stdio"));
        assert!(descriptor["available"].is_boolean());
        if descriptor["available"] == json!(true) {
            assert_eq!(descriptor["reason"], Value::Null);
            assert!(descriptor["metadata"]["runtimeBinary"]["path"].is_string());
        } else {
            assert!(descriptor["reason"].is_string());
        }
        assert_eq!(descriptor["capabilities"]["ipc"], json!(false));
        assert_eq!(descriptor["capabilities"]["interactions"], json!(false));
        assert_eq!(descriptor["capabilities"]["attachments"], json!(false));
        assert_eq!(descriptor["capabilities"]["startTurn"], json!(true));
        assert_eq!(descriptor["capabilities"]["interruptTurn"], json!(true));
        assert_eq!(descriptor["capabilities"]["sessionDiscovery"], json!(true));
        assert_eq!(
            descriptor["capabilities"]["permissionCatalog"],
            json!(false)
        );
        assert_eq!(descriptor["configSchema"]["revision"], json!(4));
        let schema = config_schema("dsh");
        assert_eq!(schema["revision"], json!(4));
        for key in ["cliPath", "cliJsPath", "dshHome", "environment"] {
            assert!(
                schema["schema"]["properties"].get(key).is_some(),
                "missing dsh config property {key}"
            );
        }

        let manager = RuntimeManager::new();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let schema_response = runtime
            .block_on(manager.dispatch(
                "runtime.configSchema",
                &json!({"runtime": "dsh", "runtimeId": "dsh"}),
            ))
            .unwrap();
        assert_eq!(schema_response["configSchema"]["revision"], json!(4));

        let set = dsh_capability_set("dsh", Some("sess_1"));
        assert_eq!(set["runtime"], json!("dsh"));
        assert_eq!(set["sessionId"], json!("sess_1"));
        let ids: Vec<&str> = set["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item["capabilityId"].as_str())
            .collect();
        assert!(ids.contains(&"session.send_message"));
        assert!(ids.contains(&"session.configuration.update"));
        assert!(!ids.contains(&"session.steer"));
        assert!(!ids.contains(&"runtime.attachment"));
    }

    fn write_raccoon_archive(path: &Path, contents: &Value, modified_secs: u64) {
        std::fs::write(path, serde_json::to_string(contents).unwrap()).unwrap();
        set_file_modified(path, modified_secs);
    }

    fn set_file_modified(path: &Path, modified_secs: u64) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(modified_secs))
            .unwrap();
    }

    #[test]
    fn parse_raccoon_archive_filters_cloud_and_invalid_entries() {
        let value = json!([
            {"id": "local-1", "source": "local", "title": "a"},
            {"id": "cloud-1", "source": "cloud", "title": "b"},
            {"id": "", "source": "local"},
            {"source": "local"},
            {"id": 42, "source": "local"},
            "not-an-object",
            {"id": "local-2", "source": "LOCAL"},
            {"id": "local-3", "source": "local", "project": ""}
        ]);
        let ids = parse_raccoon_archive(&value);
        assert_eq!(
            ids,
            BTreeSet::from(["local-1".to_string(), "local-3".to_string()])
        );
        assert!(parse_raccoon_archive(&json!({"id": "x", "source": "local"})).is_empty());
    }

    #[test]
    fn raccoon_archived_session_ids_reads_latest_valid_archive_file() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("agent");
        let archives = directory.path().join("user-data/conversation-archives");
        // 目录不存在返回空集合
        assert!(raccoon_archived_session_ids(&home).is_empty());
        std::fs::create_dir_all(&archives).unwrap();
        let old = archives.join("account-old.json");
        let new = archives.join("account-new.json");
        write_raccoon_archive(
            &old,
            &json!([{"id": "old-session", "source": "local"}]),
            1_000,
        );
        write_raccoon_archive(
            &new,
            &json!([
                {"id": "new-session", "source": "local"},
                {"id": "cloud-session", "source": "cloud"}
            ]),
            2_000,
        );
        assert_eq!(
            raccoon_archived_session_ids(&home),
            BTreeSet::from(["new-session".to_string()])
        );

        // 最新文件损坏时回退到次新有效文件
        let broken = archives.join("account-broken.json");
        std::fs::write(&broken, "{not json").unwrap();
        set_file_modified(&broken, 3_000);
        assert_eq!(
            raccoon_archived_session_ids(&home),
            BTreeSet::from(["new-session".to_string()])
        );

        // 最新文件不是 JSON 数组时同样回退
        let not_array = archives.join("account-not-array.json");
        write_raccoon_archive(&not_array, &json!({"id": "x", "source": "local"}), 4_000);
        assert_eq!(
            raccoon_archived_session_ids(&home),
            BTreeSet::from(["new-session".to_string()])
        );

        // 去掉有效文件后只剩无效索引，返回空集合
        std::fs::remove_file(&new).unwrap();
        assert_eq!(
            raccoon_archived_session_ids(&home),
            BTreeSet::from(["old-session".to_string()])
        );
        std::fs::remove_file(&old).unwrap();
        assert!(raccoon_archived_session_ids(&home).is_empty());
    }

    #[test]
    fn raccoon_archive_inventory_is_not_republished_when_unchanged() {
        let first = BTreeSet::from(["session-a".to_string()]);
        let mut last_reported: Option<BTreeSet<String>> = None;
        assert!(raccoon_inventory_changed(&last_reported, &first));

        let params = raccoon_inventory_payload("raccoon", &first, "2026-01-01T00:00:00Z");
        assert_eq!(params["runtime"], json!("raccoon"));
        assert_eq!(params["runtimeId"], json!("raccoon"));
        assert_eq!(params["complete"], json!(true));
        let sessions = params["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0]["sessionId"], json!("session-a"));
        assert_eq!(sessions[0]["externalSessionId"], json!("session-a"));
        assert_eq!(sessions[0]["runtime"], json!("raccoon"));
        assert_eq!(sessions[0]["runtimeId"], json!("raccoon"));
        assert_eq!(
            sessions[0]["sourceState"]["availability"],
            json!("archived")
        );
        assert_eq!(
            sessions[0]["sourceState"]["reason"],
            json!("archived_in_raccoon")
        );
        assert_eq!(
            sessions[0]["sourceState"]["observedAt"],
            json!("2026-01-01T00:00:00Z")
        );
        assert_eq!(
            sessions[0]["sourceState"]["observationOrigin"],
            json!("inventory")
        );

        last_reported = Some(first.clone());
        assert!(!raccoon_inventory_changed(&last_reported, &first));

        let empty = BTreeSet::new();
        assert!(raccoon_inventory_changed(&last_reported, &empty));
        last_reported = Some(empty.clone());
        assert!(!raccoon_inventory_changed(&last_reported, &empty));

        let added = BTreeSet::from(["session-a".to_string(), "session-b".to_string()]);
        assert!(raccoon_inventory_changed(&last_reported, &added));
    }
}
