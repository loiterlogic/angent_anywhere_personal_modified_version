//! Native runtime manager for the Rust connector.
//!
//! Replaces the Python runtime worker. The manager owns configured runtime
//! instances and routes the connector RPC surface to native adapters:
//!
//! * `dsh` speaks ACP over stdio directly;
//! * `claude` drives the installed Claude Code CLI in headless stream-json mode;
//! * `antigravity-acp` drives the installed `agy acp` server (`antigravity_acp`);
//! * `codex` exposes discovery/config and lifecycle, with its session
//!   operations delegated to the installed native app-server when present.
//!
//! The wire shapes follow `connector/runtime_protocol` payloads so the Server
//! and existing clients do not need a compatibility branch.

pub mod acp;
pub mod antigravity_acp;
pub mod attachments;
pub mod claude;
pub mod claude_protocol;
pub mod claude_translate;
pub mod codex;
pub mod codex_approval;
pub mod codex_config;
pub mod codex_delta;
pub mod codex_driver;
pub mod codex_frame;
pub mod codex_ipc;
pub mod codex_trust;
pub mod driver;
pub mod driver_host;
pub mod dsh;

use crate::ingest::IngestReporter;
use crate::local;
use crate::state::{OperationClaim, StateStore};
use crate::time::utc_now;
use acp::AcpClient;
use driver::AgentDriver;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{Mutex, Notify, RwLock};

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
    /// Connector-assigned identity of the run currently executing this session.
    run_id: Option<String>,
}

impl SessionRecord {
    /// Marks a new run and returns its identity. Every status notification for
    /// this run carries it; a stop request targets this exact value.
    fn start_run(&mut self) -> String {
        self.status = "running".to_string();
        let run_id = uuid::Uuid::new_v4().to_string();
        self.run_id = Some(run_id.clone());
        run_id
    }

    /// A stop request without a target preserves the legacy behaviour; with
    /// one it may only match the run currently owning this session.
    fn matches_run(&self, expected: Option<&str>) -> bool {
        expected.is_none() || self.run_id.as_deref() == expected
    }
}

struct Instance {
    runtime_type: String,
    config: Value,
    running: bool,
    acp: Option<Arc<AcpClient>>,
    dsh: Option<Arc<dsh::DshState>>,
    codex: Option<Arc<codex::CodexRuntime>>,
    /// `antigravity-acp` sync state (transcript scan loop).
    antigravity: Option<Arc<antigravity_acp::AgySyncState>>,
    claude: Option<Arc<claude::ClaudeSyncState>>,
    sessions: HashMap<String, SessionRecord>,
}

/// Launch parameters for one Claude session connection.
struct ClaudeLaunch<'a> {
    cwd: &'a str,
    model: Option<&'a str>,
    effort: Option<&'a str>,
    permission_mode: Option<&'a str>,
    extra_args: Vec<String>,
    environment: HashMap<String, String>,
}

/// One live Claude session connection, shared between the RPC handlers and
/// the background event pump.
struct ClaudeSession {
    driver: Arc<claude::ClaudeDriver>,
    host: Arc<Mutex<driver_host::DriverHost>>,
}

impl Instance {
    fn new(runtime_type: &str) -> Self {
        Self {
            runtime_type: runtime_type.to_string(),
            config: json!({}),
            running: false,
            acp: None,
            dsh: None,
            codex: None,
            antigravity: None,
            claude: None,
            sessions: HashMap::new(),
        }
    }
}

/// Connector budget for acknowledging an interactive session write (send or
/// steer). It is intentionally below the Server's 60s RPC budget and the
/// Android client's 75s read timeout so an acknowledgement always has a
/// transport in which to travel back.
pub(crate) const RUNTIME_WRITE_ACK_TIMEOUT: Duration = Duration::from_secs(45);
/// Idle period after which the lazily spawned DSH ACP child is reclaimed.
const DSH_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Interval between periodic DSH local session scans while the runtime runs.
const DSH_SYNC_INTERVAL: Duration = Duration::from_secs(60);
/// How long an accepted send/steer receipt is replayed before expiry.
const OPERATION_ACCEPTED_TTL_SECONDS: i64 = 24 * 60 * 60;
/// How long a pending receipt blocks a duplicate before it may be re-executed.
const OPERATION_PENDING_TTL_SECONDS: i64 = 60;
/// Interval between lightweight native archive scans while the connector is
/// online, independent of `runtime.start`.
const ARCHIVE_SYNC_INTERVAL: Duration = Duration::from_secs(30);
/// Sidecar file remembering configured runtime identities for archive sync.
const ARCHIVE_SYNC_TARGETS_FILE: &str = "runtime-archive-targets.json";
const ARCHIVE_SYNC_RUNTIMES: &[&str] = &["codex", "dsh"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveSyncTarget {
    runtime: String,
    runtime_id: String,
    #[serde(default)]
    config: Value,
}

pub struct RuntimeManager {
    instances: Mutex<HashMap<String, Arc<Mutex<Instance>>>>,
    reporter: Arc<RwLock<Option<IngestReporter>>>,
    connector_id: RwLock<String>,
    state_dir: RwLock<Option<PathBuf>>,
    operations: RwLock<Option<Arc<StateStore>>>,
    attachment_source: RwLock<Option<attachments::AttachmentSource>>,
    archive_sync_targets: RwLock<HashMap<String, ArchiveSyncTarget>>,
    archive_sync_wake: Arc<Notify>,
    /// Claude driver sessions keyed by `(runtime_id, session_id)`.
    claude_sessions: Mutex<HashMap<(String, String), Arc<ClaudeSession>>>,
    /// Antigravity ACP driver sessions keyed by `(runtime_id, session_id)`.
    antigravity_sessions: Mutex<HashMap<(String, String), Arc<AntigravitySession>>>,
}

/// One live `antigravity-acp` session connection, shared between the RPC
/// handlers and the background event pump.
struct AntigravitySession {
    driver: Arc<antigravity_acp::AgyAcpDriver>,
    host: Arc<Mutex<driver_host::DriverHost>>,
}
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

/// Claude's native adapter also publishes a static permission catalog, so the
/// App can switch modes (incl. `bypassPermissions`) for new and running
/// sessions. The ACP-style runtimes answer `runtime.permissionCatalog` with an
/// empty list and must keep it out of their capability set.
const CLAUDE_RUNTIME_CAPABILITIES: &[&str] = &[
    "runtime.attachment",
    "catalog.model",
    "catalog.permission",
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

/// Spawn and initialize one ACP stdio child for the requested runtime.
async fn spawn_acp_client(
    name: &str,
    config: &Value,
    cwd: Option<&str>,
) -> Result<Arc<AcpClient>, RuntimeFailure> {
    let (program, args, mut env) = match name {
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

fn persist_archive_targets(path: &Path, targets: &HashMap<String, ArchiveSyncTarget>) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut list: Vec<ArchiveSyncTarget> = targets.values().cloned().collect();
    list.sort_by(|left, right| {
        left.runtime
            .cmp(&right.runtime)
            .then_with(|| left.runtime_id.cmp(&right.runtime_id))
    });
    let Ok(text) = serde_json::to_string_pretty(&list) else {
        return;
    };
    let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
    if std::fs::write(&temporary, format!("{text}\n")).is_err() {
        return;
    }
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        tracing::warn!(%error, path = %path.display(), "failed to persist archive sync targets");
    }
}

fn archive_sync_config(runtime: &str, config: &Value) -> Value {
    let keys: &[&str] = match runtime {
        "dsh" => &["dshHome"],
        "codex" => &["codexHome"],
        _ => &[],
    };
    let mut sanitized = serde_json::Map::new();
    for key in keys {
        if let Some(value) = config
            .get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            sanitized.insert((*key).to_string(), json!(value));
        }
    }
    Value::Object(sanitized)
}

fn effective_archive_targets(
    stored: &HashMap<String, ArchiveSyncTarget>,
) -> Vec<ArchiveSyncTarget> {
    let mut targets: Vec<ArchiveSyncTarget> = stored.values().cloned().collect();
    for runtime in ARCHIVE_SYNC_RUNTIMES {
        if !targets.iter().any(|target| target.runtime == *runtime) {
            targets.push(ArchiveSyncTarget {
                runtime: (*runtime).to_string(),
                runtime_id: (*runtime).to_string(),
                config: json!({}),
            });
        }
    }
    targets.sort_by(|left, right| {
        left.runtime
            .cmp(&right.runtime)
            .then_with(|| left.runtime_id.cmp(&right.runtime_id))
    });
    targets
}

fn archive_sync_reason(runtime: &str) -> &'static str {
    match runtime {
        "codex" => "codex.thread/list archived",
        "dsh" => "archived_in_dsh",
        _ => "archived_in_native",
    }
}

fn archive_inventory_payload(
    target: &ArchiveSyncTarget,
    archived_ids: &BTreeSet<String>,
    observed_at: &str,
) -> Value {
    let reason = archive_sync_reason(&target.runtime);
    let sessions: Vec<Value> = archived_ids
        .iter()
        .map(|id| {
            json!({
                "sessionId": id,
                "externalSessionId": id,
                "runtime": target.runtime,
                "runtimeId": target.runtime_id,
                "sourceState": {
                    "availability": "archived",
                    "reason": reason,
                    "observedAt": observed_at,
                    "observationOrigin": "inventory"
                }
            })
        })
        .collect();
    json!({
        "runtime": target.runtime,
        "runtimeId": target.runtime_id,
        "complete": true,
        "sessions": sessions,
    })
}

fn scan_archive_target(target: &ArchiveSyncTarget) -> Result<BTreeSet<String>, String> {
    match target.runtime.as_str() {
        "dsh" => Ok(dsh::load_archived_ids(&dsh::dsh_home(&target.config))
            .into_iter()
            .collect()),
        "codex" => {
            let home = codex::codex_home_dir(&target.config);
            codex::local_archived_thread_ids(&home)
                .ok_or_else(|| format!("no readable Codex state database under {}", home.display()))
        }
        other => Err(format!("unsupported archive sync runtime: {other}")),
    }
}

fn config_schema(runtime_type: &str) -> Value {
    let (properties, defaults, revision, order) = match runtime_type {
        "claude" => (
            claude::config_fields(),
            json!({"permissionMode": "acceptEdits"}),
            1,
            json!(["cliPath", "model", "permissionMode"]),
        ),
        "antigravity-acp" => (
            antigravity_acp::config_fields(),
            antigravity_acp::config_defaults(),
            1,
            json!([
                "agyPath",
                "geminiDir",
                "authMode",
                "permissionMode",
                "extraArgs",
                "environment"
            ]),
        ),
        "codex" => (
            json!({
                "useSystemCodex": {"type": "boolean"},
                "codexExecutablePath": {"type": "string", "maxLength": 4096},
                "codexHome": {"type": "string", "maxLength": 4096},
                "maxFrameBytes": {"type": "integer", "minimum": 1024},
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
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": properties,
    });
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
        "antigravity-acp" => {
            let probe = antigravity_acp::cached_probe(&json!({}));
            let available = probe.ready();
            let binary = antigravity_acp::resolve_cli(&json!({}));
            json!({
                "runtimeType": "antigravity-acp",
                "displayName": antigravity_acp::DISPLAY_NAME,
                "description": "Drive the installed Google Antigravity CLI over its official `agy acp` stdio server.",
                "available": available,
                "reason": probe.reason,
                "recommended": false,
                "implementationType": "acp-stdio",
                "configSchema": {
                    "revision": 1,
                    "schema": config_schema("antigravity-acp")["schema"],
                    "uiSchema": config_schema("antigravity-acp")["uiSchema"],
                    "defaults": config_schema("antigravity-acp")["defaults"],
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
                    "sessionNotices": true,
                    "createAndStartSession": true,
                    "startTurn": true,
                    "steerTurn": false,
                    "interruptTurn": true,
                    "commands": false,
                    "interactions": true,
                    "attachments": true,
                    "ipc": false
                },
                "metadata": {
                    "protocolVersion": "1",
                    "localInstallation": true,
                    "nativeHistory": true,
                    "agyVersion": probe.version,
                    "runtimeBinary": binary.map(|path| json!({"path": path.display().to_string()})),
                    "configured": true
                },
                "maturity": "experimental",
                "instancePolicy": "multiple",
                "maxInstances": null
            })
        }
        "claude" => {
            let binary = claude::resolve_cli(&json!({}));
            json!({
                "runtimeType": "claude",
                "displayName": claude::DISPLAY_NAME,
                "description": "Drive the installed Claude Code CLI in headless stream-json mode.",
                "available": binary.is_some(),
                "reason": if binary.is_some() { Value::Null } else { json!("claude CLI was not found on this device") },
                "implementationType": "native-stdio",
                "configSchema": {
                    "revision": 1,
                    "schema": config_schema("claude")["schema"],
                    "uiSchema": config_schema("claude")["uiSchema"],
                    "defaults": config_schema("claude")["defaults"],
                    "metadata": {}
                },
                "capabilities": {"workspacePreparation": false, "asyncCreation": false, "attachments": false, "permissionCatalog": true},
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
        _ => json!({
            "runtimeType": runtime_type,
            "displayName": runtime_type,
            "description": "Unknown runtime",
            "available": false,
            "reason": "unsupported runtime type",
            "implementationType": "unsupported",
            "configSchema": config_schema(runtime_type),
            "capabilities": {},
            "metadata": {},
            "instancePolicy": "single",
            "maxInstances": 1
        }),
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
    let runtime_capabilities: &[&str] = if runtime_type == claude::RUNTIME_TYPE {
        CLAUDE_RUNTIME_CAPABILITIES
    } else {
        RUNTIME_CAPABILITIES
    };
    let capabilities: Vec<Value> = runtime_capabilities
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
            operations: RwLock::new(None),
            attachment_source: RwLock::new(None),
            archive_sync_targets: RwLock::new(HashMap::new()),
            archive_sync_wake: Arc::new(Notify::new()),
            claude_sessions: Mutex::new(HashMap::new()),
            antigravity_sessions: Mutex::new(HashMap::new()),
        }
    }

    /// Configure the Server connection used to download session attachments.
    pub async fn set_attachment_source(
        &self,
        server_url: String,
        tokens: Arc<crate::ingest::TokenSource>,
        root: PathBuf,
    ) {
        *self.attachment_source.write().await =
            Some(attachments::AttachmentSource::new(server_url, tokens, root));
    }

    pub(crate) async fn attachment_source(&self) -> Option<attachments::AttachmentSource> {
        self.attachment_source.read().await.clone()
    }

    /// Record an App message delivered into the desktop CLI peer inbox as
    /// pending against `external_id` (test seam for the peer-row splice).
    pub async fn remember_pending_peer_message(
        &self,
        runtime_id: &str,
        external_id: &str,
        text: &str,
        sent_at_ms: i64,
    ) {
        let instance = self.instance("claude", runtime_id).await;
        let state = instance.lock().await.claude.clone();
        if let Some(state) = state {
            state
                .pending_peer
                .lock()
                .unwrap()
                .entry(external_id.to_string())
                .or_default()
                .push(claude::PendingPeerUser {
                    text: text.to_string(),
                    sent_at_ms,
                    saw_reply: false,
                    injected_iters: 0,
                });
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

    /// Durable ledger used to deduplicate `session.send_message` / `steer`
    /// retries by `clientMessageId`. Absent in unit tests that do not need it.
    pub async fn set_operations_store(&self, store: Arc<StateStore>) {
        *self.operations.write().await = Some(store);
    }

    fn epoch_seconds() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_secs() as i64)
            .unwrap_or(0)
    }

    /// Fingerprint of the fields that make two requests the same operation.
    fn operation_fingerprint(method: &str, params: &Value) -> String {
        let mut hasher = Sha256::new();
        hasher.update(method.as_bytes());
        hasher.update([0]);
        for key in [
            "attachments",
            "content",
            "expectedRunId",
            "externalSessionId",
            "runtime",
            "runtimeId",
            "selections",
            "sessionId",
        ] {
            hasher.update(key.as_bytes());
            hasher.update([0]);
            if let Some(value) = params.get(key) {
                let encoded = serde_json::to_vec(value).unwrap_or_default();
                hasher.update(encoded);
            }
            hasher.update([0]);
        }
        let digest = hasher.finalize();
        let mut out = String::with_capacity(64);
        for byte in digest {
            out.push_str(&format!("{byte:02x}"));
        }
        out
    }

    async fn dsh_map_path(&self) -> PathBuf {
        match self.state_dir.read().await.clone() {
            Some(directory) => directory.join("dsh-session-map.json"),
            None => expand_home(dsh::DEFAULT_SESSION_MAP_PATH),
        }
    }

    async fn claude_seen_path(&self) -> PathBuf {
        match self.state_dir.read().await.clone() {
            Some(directory) => directory.join("claude-seen-sessions.json"),
            None => expand_home("~/.agentary/desktop/connector/claude-seen-sessions.json"),
        }
    }

    async fn archive_targets_path(&self) -> PathBuf {
        match self.state_dir.read().await.clone() {
            Some(directory) => directory.join(ARCHIVE_SYNC_TARGETS_FILE),
            None => expand_home("~/.agentary/desktop/connector").join(ARCHIVE_SYNC_TARGETS_FILE),
        }
    }

    /// Remember a configured runtime's identity/home for lightweight archive
    /// sync. Only path fields are persisted, never environment or credentials.
    pub(crate) async fn remember_runtime_for_archive_sync(
        &self,
        runtime_type: &str,
        runtime_id: &str,
        config: &Value,
    ) {
        if !ARCHIVE_SYNC_RUNTIMES.contains(&runtime_type) || runtime_id.trim().is_empty() {
            return;
        }
        let target = ArchiveSyncTarget {
            runtime: runtime_type.to_string(),
            runtime_id: runtime_id.to_string(),
            config: archive_sync_config(runtime_type, config),
        };
        let path = self.archive_targets_path().await;
        let snapshot = {
            let mut targets = self.archive_sync_targets.write().await;
            targets.insert(target.runtime_id.clone(), target);
            targets.clone()
        };
        persist_archive_targets(&path, &snapshot);
        self.archive_sync_wake.notify_one();
    }

    async fn load_archive_targets(&self) {
        let path = self.archive_targets_path().await;
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        let Ok(saved) = serde_json::from_str::<Vec<ArchiveSyncTarget>>(&text) else {
            tracing::debug!(path = %path.display(), "ignoring invalid archive sync target file");
            return;
        };
        let mut targets = self.archive_sync_targets.write().await;
        for target in saved {
            if ARCHIVE_SYNC_RUNTIMES.contains(&target.runtime.as_str())
                && !target.runtime_id.trim().is_empty()
            {
                targets.insert(target.runtime_id.clone(), target);
            }
        }
    }

    /// Start lightweight native archive synchronization for the connector's
    /// online lifetime. It only reads local marker files/databases and never
    /// starts an ACP or app-server child.
    pub async fn start_archive_sync(self: Arc<Self>) -> tokio::task::AbortHandle {
        self.load_archive_targets().await;
        let manager = self.clone();
        tokio::spawn(async move {
            manager.archive_sync_loop().await;
        })
        .abort_handle()
    }

    async fn archive_sync_loop(self: Arc<Self>) {
        let mut last_reported: HashMap<String, BTreeSet<String>> = HashMap::new();
        loop {
            let Some(reporter) = self.reporter().await else {
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            };
            self.archive_sync_cycle(&reporter, &mut last_reported).await;
            tokio::select! {
                _ = tokio::time::sleep(ARCHIVE_SYNC_INTERVAL) => {}
                _ = self.archive_sync_wake.notified() => {}
            }
        }
    }

    async fn archive_sync_cycle(
        &self,
        reporter: &IngestReporter,
        last_reported: &mut HashMap<String, BTreeSet<String>>,
    ) {
        let stored = self.archive_sync_targets.read().await.clone();
        for target in effective_archive_targets(&stored) {
            let scan_target = target.clone();
            let result =
                tokio::task::spawn_blocking(move || scan_archive_target(&scan_target)).await;
            let archived_ids = match result {
                Ok(Ok(ids)) => ids,
                Ok(Err(error)) => {
                    tracing::debug!(%error, runtime = %target.runtime, runtimeId = %target.runtime_id, "native archive scan skipped");
                    continue;
                }
                Err(error) => {
                    tracing::warn!(%error, runtime = %target.runtime, "native archive scan failed");
                    continue;
                }
            };
            let key = format!("{}:{}", target.runtime, target.runtime_id);
            if last_reported.get(&key) == Some(&archived_ids) {
                continue;
            }
            if archived_ids.is_empty() {
                // 从非空变空只更新本地记录，不上报空条目。
                last_reported.insert(key, archived_ids);
                continue;
            }
            let count = archived_ids.len();
            let params = archive_inventory_payload(&target, &archived_ids, &utc_now());
            match reporter.notify("session.inventory.complete", params).await {
                Ok(()) => {
                    last_reported.insert(key, archived_ids);
                    tracing::debug!(runtime = %target.runtime, runtimeId = %target.runtime_id, count, "native archive inventory synced");
                }
                Err(error) => {
                    tracing::warn!(%error, runtime = %target.runtime, runtimeId = %target.runtime_id, "native archive inventory sync failed");
                }
            }
        }
    }

    pub async fn stop_all(&self) {
        let claude_sessions: Vec<Arc<ClaudeSession>> = self
            .claude_sessions
            .lock()
            .await
            .values()
            .cloned()
            .collect();
        for session in claude_sessions {
            session.driver.close().await;
        }
        self.claude_sessions.lock().await.clear();
        let agy_sessions: Vec<Arc<AntigravitySession>> = self
            .antigravity_sessions
            .lock()
            .await
            .values()
            .cloned()
            .collect();
        for session in agy_sessions {
            session.driver.close().await;
        }
        self.antigravity_sessions.lock().await.clear();
        let instances: Vec<Arc<Mutex<Instance>>> =
            self.instances.lock().await.values().cloned().collect();
        for instance in instances {
            let (dsh_state, codex_runtime, client) = {
                let mut guard = instance.lock().await;
                (guard.dsh.take(), guard.codex.take(), guard.acp.take())
            };
            if let Some(dsh_state) = dsh_state {
                dsh_state.stop().await;
            }
            if let Some(codex_runtime) = codex_runtime {
                codex_runtime.stop().await;
            }
            if let Some(client) = client {
                client.shutdown().await;
            }
        }
    }

    pub async fn reporter(&self) -> Option<IngestReporter> {
        self.reporter.read().await.clone()
    }

    pub async fn discover(&self) -> Value {
        // Refresh the antigravity-acp readiness probe with the default config
        // so `runtime.discover` reports `available` + `reason` truthfully. The
        // probe only spawns a process when the binary is actually present.
        let agy_config = json!({});
        if !antigravity_acp::cached_probe(&agy_config).ready()
            && antigravity_acp::resolve_cli(&agy_config).is_some()
        {
            let _ = antigravity_acp::probe(&agy_config).await;
        }
        json!({
            "runtimeTypes": [
                descriptor("codex"),
                descriptor("dsh"),
                descriptor("antigravity-acp"),
                descriptor("claude"),
            ],
            "features": []
        })
    }

    async fn instance(&self, runtime_type: &str, runtime_id: &str) -> Arc<Mutex<Instance>> {
        let mut instances = self.instances.lock().await;
        instances
            .entry(runtime_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(Instance::new(runtime_type))))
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
        let dedupe = matches!(method, "session.send_message" | "session.steer")
            && params
                .get("clientMessageId")
                .and_then(Value::as_str)
                .is_some_and(|value| !value.is_empty());
        if !dedupe {
            return self.dispatch_unrecorded(method, params).await;
        }
        let store = self.operations.read().await.clone();
        let Some(store) = store else {
            return self.dispatch_unrecorded(method, params).await;
        };
        let client_message_id = params
            .get("clientMessageId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let (runtime_type, runtime_id) = runtime_identity(params);
        let key = format!("{method}:{runtime_type}:{runtime_id}:{session_id}:{client_message_id}");
        let fingerprint = Self::operation_fingerprint(method, params);
        let now = Self::epoch_seconds();
        let claim = store
            .operation_claim(&key, &fingerprint, now, now + OPERATION_PENDING_TTL_SECONDS)
            .map_err(|error| {
                RuntimeFailure::new("operation_ledger_unavailable", error.to_string())
            })?;
        match claim {
            OperationClaim::Conflict => {
                return Err(RuntimeFailure::new(
                    "idempotency_key_conflict",
                    "clientMessageId was already used with a different request",
                ))
            }
            OperationClaim::Pending => {
                return Err(RuntimeFailure::new(
                    "outcome_unknown",
                    "the previous attempt is still unresolved",
                ))
            }
            OperationClaim::Accepted(result) => return Ok(result),
            OperationClaim::Claimed => {}
        }
        let result = self.dispatch_unrecorded(method, params).await;
        let finished = Self::epoch_seconds();
        match result {
            Ok(value) => {
                if value.get("ok").and_then(Value::as_bool) == Some(false) {
                    let _ = store.operation_delete(&key);
                } else {
                    if let Err(error) = store.operation_put(
                        &key,
                        &fingerprint,
                        "accepted",
                        Some(&value),
                        finished,
                        finished + OPERATION_ACCEPTED_TTL_SECONDS,
                    ) {
                        tracing::warn!(%error, %key, "failed to store accepted runtime operation");
                    }
                    let _ = store.operation_prune(finished);
                }
                Ok(value)
            }
            Err(error) => {
                if error.code == "outcome_unknown" {
                    let _ = store.operation_put(
                        &key,
                        &fingerprint,
                        "pending",
                        None,
                        finished,
                        finished + OPERATION_PENDING_TTL_SECONDS,
                    );
                } else {
                    let _ = store.operation_delete(&key);
                }
                Err(error)
            }
        }
    }

    async fn dispatch_unrecorded(
        &self,
        method: &str,
        params: &Value,
    ) -> Result<Value, RuntimeFailure> {
        if method == "runtime.archiveSync.configure" {
            let (runtime_type, runtime_id) = runtime_identity(params);
            let config = params.get("config").cloned().unwrap_or(json!({}));
            self.remember_runtime_for_archive_sync(&runtime_type, &runtime_id, &config)
                .await;
            return Ok(json!({"ok": true, "runtime": runtime_type, "runtimeId": runtime_id}));
        }
        if let Some(result) = self.dispatch_antigravity(method, params).await {
            return result;
        }
        if let Some(result) = self.dispatch_codex(method, params).await {
            return result;
        }
        if let Some(result) = self.dispatch_dsh(method, params).await {
            return result;
        }
        if let Some(result) = self.dispatch_claude(method, params).await {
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
        let codex_params = if matches!(
            method,
            "session.create" | "session.send_message" | "session.steer"
        ) {
            let session_id = params
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or("");
            let content = params.get("content").and_then(Value::as_str).unwrap_or("");
            match self.codex_prompt_input(params, session_id, content).await {
                Ok(materialized) => {
                    let mut enriched = params.clone();
                    if let Some(map) = enriched.as_object_mut() {
                        map.insert("content".into(), json!(materialized.text));
                        map.insert(
                            "_codexInputExtra".into(),
                            Value::Array(materialized.input_extra),
                        );
                        map.insert(
                            "_codexTimelineAttachments".into(),
                            Value::Array(materialized.timeline),
                        );
                    }
                    enriched
                }
                Err(error) => return Some(Err(error)),
            }
        } else {
            params.clone()
        };
        let params = &codex_params;
        // Session-level operations go through the Codex driver adapter so the
        // driver trait stays the single entry point for every runtime.
        let result = match method {
            "runtime.capabilities" => codex.runtime_capabilities(params).await,
            "runtime.modelCatalog" => codex.model_catalog().await,
            "runtime.permissionCatalog" => codex.permission_catalog().await,
            "session.create" => codex.session_create(params).await,
            "session.send_message" => {
                let driver = self.codex_driver(&codex, &runtime_id, params).await;
                match driver {
                    Some(driver) => driver
                        .send_turn(driver::TurnInput {
                            content: vec![json!({"type": "text", "text": codex_params.get("content").and_then(Value::as_str).unwrap_or("")})],
                            client_message_id: params.get("clientMessageId").and_then(Value::as_str).map(str::to_string),
                        })
                        .await
                        .map(|()| {
                            json!({
                                "ok": true,
                                "messageAccepted": true,
                                "phase": "accepted",
                                "clientMessageId": params.get("clientMessageId").cloned().unwrap_or(Value::Null),
                                "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null),
                                "externalSessionId": params.get("externalSessionId").cloned().unwrap_or(Value::Null),
                                "runtime": runtime_type,
                                "runtimeId": runtime_id,
                            })
                        }),
                    None => codex.session_send_message(params).await,
                }
            }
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

    /// Build a Codex driver handle bound to the session named in `params`.
    async fn codex_driver(
        &self,
        runtime: &Arc<codex::CodexRuntime>,
        runtime_id: &str,
        params: &Value,
    ) -> Option<Arc<codex_driver::CodexDriver>> {
        let session_id = params.get("sessionId").and_then(Value::as_str)?;
        let external = params
            .get("externalSessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        Some(
            codex_driver::CodexDriver::new(runtime.clone(), runtime_id)
                .with_session(session_id, external),
        )
    }

    /// Claude operations route to the stream-json driver. Lifecycle and config
    /// RPCs stay in the generic path; everything session-scoped below is
    /// handled via `claude_driver` selection, never a per-method runtime check.
    async fn dispatch_claude(
        &self,
        method: &str,
        params: &Value,
    ) -> Option<Result<Value, RuntimeFailure>> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        match driver::DriverKind::parse(&runtime_type) {
            Some(driver::DriverKind::Claude) => {}
            _ => return None,
        }
        match method {
            "runtime.start"
            | "runtime.stop"
            | "runtime.configSchema"
            | "runtime.validateConfig"
            | "runtime.config"
            | "runtime.discover"
            | "runtime.capabilities"
            | "runtime.modelCatalog"
            | "runtime.permissionCatalog"
            | "runtime.commands"
            | "session.commands"
            | "session.capabilities"
            | "session.state"
            | "session.selections.update"
            | "session.steer"
            | "session.planning.get"
            | "session.planning.execute"
            | "session.planning.operation"
            | "session.goal.get"
            | "session.goal.execute"
            | "session.goal.operation"
            | "session.goal.forget" => return None,
            _ => {}
        }
        let instance = self.instance("claude", &runtime_id).await;
        let state = instance.lock().await.claude.clone();
        let result = match method {
            "session.discover" => {
                if let Some(state) = &state {
                    let reporter = self.reporter().await;
                    claude_sync_once(state, reporter).await;
                }
                Ok(json!({
                    "sessions": [],
                    "nextCursor": null,
                    "runtime": "claude",
                    "runtimeId": runtime_id,
                }))
            }
            "session.create" => self.claude_session_create(params).await,
            "session.send_message" => self.claude_session_send(params).await,
            "session.interrupt" => self.claude_session_interrupt(params).await,
            "session.close" => self.claude_session_close(params).await,
            "session.notices" => self.claude_session_notices(params).await,
            "interaction.respond" => self.claude_interaction_respond(params).await,
            "session.sync" => match self.claude_session_sync(params).await {
                Ok(mut result) => {
                    if let Some(map) = result.as_object_mut() {
                        let transcripts = self.claude_transcript_ids(&runtime_id).await;
                        map.insert("transcripts".into(), json!(transcripts));
                    }
                    Ok(result)
                }
                Err(error) => Err(error),
            },
            other => Err(RuntimeFailure::new(
                "unsupported_method",
                format!("native connector does not implement {other}"),
            )),
        };
        Some(result)
    }

    /// Start (or keep) the Claude runtime: validates the CLI, stores config,
    /// registers the Claude sync state and starts the transcript sync loop.
    async fn start_claude(
        &self,
        runtime_id: &str,
        config: &Value,
    ) -> Result<Value, RuntimeFailure> {
        if claude::resolve_cli(config).is_none() {
            return Err(RuntimeFailure::new(
                "runtime_unavailable",
                "claude CLI was not found on this device",
            ));
        }
        let connector_id = self.connector_id.read().await.clone();
        let config = if config.is_object() {
            config.clone()
        } else {
            json!({})
        };
        let home = claude::claude_home(&config);
        let instance = self.instance("claude", runtime_id).await;
        let already_syncing = {
            let mut guard = instance.lock().await;
            guard.runtime_type = "claude".to_string();
            guard.config = config;
            guard.running = true;
            guard.claude.is_some()
        };
        if !already_syncing {
            let namespace = format!("{connector_id}:claude:{runtime_id}:{}", home.display());
            let mut state = claude::ClaudeSyncState::new(namespace, runtime_id.to_string(), home);
            state.seen_path = Some(self.claude_seen_path().await);
            let state = Arc::new(state);
            instance.lock().await.claude = Some(state.clone());
            let reporter = self.reporter.clone();
            tokio::spawn(async move {
                loop {
                    let current_reporter = reporter.read().await.clone();
                    claude_sync_once(&state, current_reporter).await;
                    tokio::time::sleep(DSH_SYNC_INTERVAL).await;
                }
            });
        }
        Ok(json!({
            "runtimeId": runtime_id,
            "runtime": "claude",
            "status": "running",
            "instanceId": format!("native-{runtime_id}")
        }))
    }

    /// Build (or reuse) the `ClaudeDriver` for one platform session, spawn its
    /// resident CLI process and start the event pump.
    async fn open_claude_session(
        &self,
        runtime_id: &str,
        session_id: &str,
        external_id: &str,
        launch: ClaudeLaunch<'_>,
    ) -> Result<Arc<ClaudeSession>, RuntimeFailure> {
        let ClaudeLaunch {
            cwd,
            model,
            effort,
            permission_mode,
            extra_args,
            environment,
        } = launch;
        let key = (runtime_id.to_string(), session_id.to_string());
        if let Some(existing) = self.claude_sessions.lock().await.get(&key).cloned() {
            return Ok(existing);
        }
        let instance = self.instance("claude", runtime_id).await;
        let program = {
            let guard = instance.lock().await;
            claude::resolve_cli(&guard.config)
        }
        .or_else(|| claude::resolve_cli(&json!({})))
        .ok_or_else(|| {
            RuntimeFailure::new(
                "runtime_unavailable",
                "claude CLI was not found on this device",
            )
        })?;
        let driver =
            claude::ClaudeDriver::new(external_id.to_string(), program, PathBuf::from(cwd));
        // An existing transcript (imported/hydrated session) must be resumed,
        // not re-created with the same `--session-id`.
        let existing_home = {
            let guard = instance.lock().await;
            guard.claude.as_ref().map(|state| state.home.clone())
        };
        if let Some(home) = existing_home {
            if claude::find_transcript(&home, external_id).is_some() {
                driver.mark_existing_session();
            }
        }
        let reporter = self.reporter().await;
        let host = Arc::new(Mutex::new(driver_host::DriverHost::new(
            reporter,
            Some(self.reporter.clone()),
            "claude",
            runtime_id,
            session_id,
            external_id,
        )));
        let auto_approve = {
            let guard = instance.lock().await;
            guard.config.get("permissionMode").and_then(Value::as_str) == Some("auto")
        };
        let session = Arc::new(ClaudeSession {
            driver: driver.clone(),
            host: host.clone(),
        });
        self.claude_sessions
            .lock()
            .await
            .insert(key.clone(), session.clone());
        // Open the connection (spawns the CLI and performs `initialize`).
        let outcome = driver
            .open(
                Path::new(cwd),
                driver::OpenOptions {
                    native_id: None,
                    cwd: PathBuf::from(cwd),
                    model: model.map(str::to_string),
                    effort: effort.map(str::to_string),
                    permission_mode: permission_mode.map(str::to_string),
                    environment,
                    extra_args,
                },
            )
            .await;
        if let Err(error) = outcome {
            self.claude_sessions.lock().await.remove(&key);
            return Err(error);
        }
        // Arm idle reclaim; the pump re-arms it after every turn end.
        driver.arm_idle_reclaim(claude::IDLE_TIMEOUT).await;
        // Event pump: driver broadcast → DriverHost → Server notifications.
        let pump_driver = driver.clone();
        let pump_host = host.clone();
        let pump_session_id = session_id.to_string();
        let pump_instance = instance.clone();
        let pump_auto_approve = auto_approve;
        tokio::spawn(async move {
            let mut rx = pump_driver.subscribe();
            loop {
                match rx.recv().await {
                    Ok(event) => {
                        let turn_end = match &event {
                            driver::DriverEvent::TurnEnd { outcome, .. } => Some(outcome.clone()),
                            _ => None,
                        };
                        let state_error = matches!(
                            &event,
                            driver::DriverEvent::State { status, .. } if status == "error"
                        );
                        let host_run_id = {
                            let host = pump_host.lock().await;
                            host.run_id().map(str::to_string)
                        };
                        // `permissionMode = "auto"` is the only configuration
                        // that lets the Connector answer `can_use_tool` by
                        // itself. Every other mode goes to the phone as an
                        // approval notice.
                        let event = if pump_auto_approve {
                            if let driver::DriverEvent::Notice {
                                kind: driver::NoticeKind::Approval,
                                payload,
                            } = &event
                            {
                                if let Some(request_id) = payload["context"]["approvalSource"]
                                    ["requestId"]
                                    .as_str()
                                    .map(str::to_string)
                                {
                                    let requested = payload
                                        .get("title")
                                        .and_then(Value::as_str)
                                        .unwrap_or("Claude approval");
                                    let answer = driver::Answer::Approval {
                                        action_id: claude_protocol::ACTION_APPROVE.to_string(),
                                        input: None,
                                    };
                                    if let Err(error) =
                                        pump_driver.respond(&request_id, answer).await
                                    {
                                        tracing::warn!(
                                            code = %error.code,
                                            "claude auto approval failed: {}",
                                            error.message
                                        );
                                    }
                                    tracing::info!(%requested, "claude approval auto-allowed (permissionMode=auto)");
                                    driver::DriverEvent::State {
                                        status: "running".to_string(),
                                        run_id: None,
                                    }
                                } else {
                                    event
                                }
                            } else {
                                event
                            }
                        } else {
                            event
                        };
                        let notifications = {
                            let mut host = pump_host.lock().await;
                            host.on_event(event).await
                        };
                        if !notifications.is_empty() {
                            // Hold the notice-order lock while delivering.
                            let host = pump_host.lock().await;
                            let _order = host.notice_chain.lock().await;
                            let reporter = host.reporter().await;
                            if let Some(reporter) = reporter {
                                if let Err(error) = reporter.notify_many(&notifications).await {
                                    tracing::warn!(%error, "claude notification failed");
                                }
                            }
                        }
                        if let Some(outcome) = turn_end {
                            // The authoritative session record flips back to
                            // idle/error only when the run that ended is the
                            // one the record still names.
                            {
                                let mut guard = pump_instance.lock().await;
                                if let Some(record) = guard.sessions.get_mut(&pump_session_id) {
                                    let matches = match (&record.run_id, &host_run_id) {
                                        (Some(record_run), Some(host_run)) => {
                                            record_run == host_run
                                        }
                                        (None, _) => true,
                                        _ => false,
                                    };
                                    if matches {
                                        record.status = match outcome.as_str() {
                                            "completed" | "interrupted" => "idle".to_string(),
                                            _ => "error".to_string(),
                                        };
                                        record.run_id = None;
                                    }
                                }
                            }
                            pump_driver.mark_idle();
                            pump_driver.arm_idle_reclaim(claude::IDLE_TIMEOUT).await;
                        } else if state_error {
                            // The reader hit EOF: mark a still-running record
                            // as error so the next send is not rejected as busy.
                            let mut guard = pump_instance.lock().await;
                            if let Some(record) = guard.sessions.get_mut(&pump_session_id) {
                                if record.status == "running" {
                                    record.status = "error".to_string();
                                }
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        Ok(session)
    }

    async fn claude_session_create(&self, params: &Value) -> Result<Value, RuntimeFailure> {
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
        let mut selections: HashMap<String, String> = HashMap::new();
        if let Some(map) = params.get("selections").and_then(Value::as_object) {
            for (key, value) in map {
                if let Some(value) = value.as_str() {
                    selections.insert(key.clone(), value.to_string());
                }
            }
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
        // Claude's --session-id must be a UUID; the external id doubles as it.
        let external = uuid::Uuid::new_v4().to_string();
        let has_content = !content.trim().is_empty();
        let mut record = SessionRecord {
            session_id: session_id.clone(),
            external_session_id: external.clone(),
            status: "idle".to_string(),
            selections,
            metadata: json!({"cwd": cwd}),
            order_seq: 0,
            run_id: None,
        };
        let created_run_id = if has_content {
            Some(record.start_run())
        } else {
            None
        };
        instance
            .lock()
            .await
            .sessions
            .insert(session_id.clone(), record);
        if has_content {
            self.claude_dispatch_turn(
                &runtime_id,
                &session_id,
                &external,
                &cwd,
                content,
                client_message_id,
                created_run_id,
            )
            .await?;
        }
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

    /// Build a `SessionRecord` for a Claude conversation the Connector only
    /// knows from its on-disk transcript (inventory rows, transcripts created
    /// by the desktop CLI). Without it, `session.state`, `session.send_message`
    /// and `session.selections.update` answer `session_not_found` for every
    /// imported session after a Connector restart.
    async fn hydrate_claude_record(
        &self,
        runtime_id: &str,
        session_id: &str,
        external_id: &str,
        params: &Value,
    ) -> Result<(), RuntimeFailure> {
        let instance = self.instance("claude", runtime_id).await;
        {
            let guard = instance.lock().await;
            if guard.sessions.contains_key(session_id) {
                return Ok(());
            }
        }
        let state_home = {
            let guard = instance.lock().await;
            guard.claude.clone().map(|state| state.home.clone())
        };
        let Some(home) = state_home else {
            return Err(RuntimeFailure::new(
                "runtime_unavailable",
                "Claude 运行时尚未启动，无法恢复会话。",
            ));
        };
        let ext = external_id.to_string();
        let transcript = tokio::task::spawn_blocking(move || claude::find_transcript(&home, &ext))
            .await
            .ok()
            .flatten();
        let Some(path) = transcript else {
            return Err(RuntimeFailure::new(
                "session_not_found",
                format!("unknown session {session_id}"),
            ));
        };
        let meta_path = path.clone();
        let meta = tokio::task::spawn_blocking(move || claude::read_transcript_meta(&meta_path))
            .await
            .ok()
            .flatten();
        let cwd = meta
            .as_ref()
            .and_then(|m| m.cwd.clone())
            .or_else(|| {
                params
                    .get("cwd")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .or_else(|| {
                // Claude encodes the cwd into the project directory name
                // (`-home-chen-foo`), which is still better than $HOME for a
                // worktree conversation: the CLI resumes with the right cwd.
                path.parent()
                    .and_then(|dir| dir.file_name())
                    .and_then(|name| name.to_str())
                    .filter(|name| name.starts_with('-') && name.len() > 1)
                    .map(|name| name.replace('-', "/"))
            });
        let mut metadata = json!({});
        if let Some(map) = metadata.as_object_mut() {
            if let Some(cwd) = &cwd {
                map.insert("cwd".into(), json!(cwd));
            }
            if let Some(title) = meta.as_ref().and_then(|m| m.title.clone()) {
                map.insert("title".into(), json!(title));
            }
            if let Some(m) = meta.as_ref() {
                map.insert("createdAt".into(), json!(dsh::millis_iso(m.created_at_ms)));
                map.insert(
                    "lastActivityAt".into(),
                    json!(dsh::millis_iso(m.last_activity_ms.max(m.created_at_ms))),
                );
            }
        }
        let mut guard = instance.lock().await;
        guard.running = true;
        if guard.config.is_null() || !guard.config.is_object() {
            guard.config = json!({});
        }
        guard
            .sessions
            .entry(session_id.to_string())
            .or_insert_with(|| SessionRecord {
                session_id: session_id.to_string(),
                external_session_id: external_id.to_string(),
                status: "idle".to_string(),
                selections: HashMap::new(),
                metadata,
                order_seq: 0,
                run_id: None,
            });
        Ok(())
    }

    async fn claude_session_send(&self, params: &Value) -> Result<Value, RuntimeFailure> {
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
        // Attachments go through the same materialization path as ACP: images
        // inline as base64, other files as `resource_link` blocks. The
        // Claude CLI stream-json user message only takes text and base64
        // image blocks; `resource_link` blocks are rendered as a text note.
        let raw_blocks = self
            .acp_prompt_input("claude", params, &session_id, &content)
            .await?;
        let prompt_blocks = claude_user_blocks(&raw_blocks);
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let has_record = {
            let guard = instance.lock().await;
            guard.sessions.contains_key(&session_id)
        };
        if !has_record {
            if let Some(external) = params
                .get("externalSessionId")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
            {
                // Imported Claude conversation (Connector restarted since the
                // transcript was last synced): rebuild the record from disk
                // so the send resumes the existing transcript instead of
                // failing with `session_not_found`.
                self.hydrate_claude_record(&runtime_id, &session_id, external, params)
                    .await?;
            }
        }
        // A Claude Desktop CLI process that already has this conversation
        // loaded owns its live transcript branch. A second `--resume` CLI
        // would fork a sibling branch: the desktop UI renders the chain from
        // its own leaf, so the App turn would never show up on the computer.
        // Deliver into the desktop CLI's peer inbox instead; the same process
        // writes the user row and the reply on the branch both views share.
        //
        // Only plain text is delivered this way (the peer inbox takes a text
        // frame); rich/attachment sends keep the Connector-owned CLI path.
        let plain_text = prompt_blocks.len() == 1
            && prompt_blocks[0].get("type").and_then(Value::as_str) == Some("text");
        let desktop_text = prompt_blocks
            .first()
            .and_then(|block| block.get("text"))
            .and_then(Value::as_str)
            .map(str::to_string);
        if plain_text {
            if let Some(text) = desktop_text.clone() {
                let home = {
                    let guard = instance.lock().await;
                    guard.claude.as_ref().map(|state| state.home.clone())
                };
                if let Some(home) = home {
                    let external_hint = {
                        let guard = instance.lock().await;
                        guard
                            .sessions
                            .get(&session_id)
                            .map(|record| record.external_session_id.clone())
                            .or_else(|| {
                                params
                                    .get("externalSessionId")
                                    .and_then(Value::as_str)
                                    .map(str::to_string)
                            })
                    };
                    if let Some(external_hint) = external_hint {
                        let home_scan = home.clone();
                        let ext_scan = external_hint.clone();
                        let desktop = tokio::task::spawn_blocking(move || {
                            claude::find_desktop_cli(&home_scan, &ext_scan)
                        })
                        .await
                        .ok()
                        .flatten();
                        if let Some(desktop) = desktop {
                            let result = self
                                .claude_peer_deliver(
                                    &runtime_type,
                                    &runtime_id,
                                    &session_id,
                                    &external_hint,
                                    &home,
                                    &desktop,
                                    &text,
                                    params,
                                )
                                .await;
                            if result.is_ok() {
                                return result;
                            }
                            tracing::warn!(
                                error = %result.unwrap_err().message,
                                external = %external_hint,
                                "claude desktop peer delivery failed; falling back to connector CLI"
                            );
                        }
                    }
                }
            }
        }
        let (external, cwd, run_id) = {
            let mut guard = instance.lock().await;
            let record = guard.sessions.get_mut(&session_id).ok_or_else(|| {
                RuntimeFailure::new("session_not_found", format!("unknown session {session_id}"))
            })?;
            if record.status == "running" {
                return Err(RuntimeFailure::new(
                    "session_busy",
                    "该 Claude 会话正在生成回复，请等待完成或先中断。",
                ));
            }
            let run_id = record.start_run();
            let external = record.external_session_id.clone();
            let cwd = record
                .metadata
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    params
                        .get("cwd")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .or_else(|| std::env::var("HOME").ok())
                .unwrap_or_else(|| ".".to_string());
            (external, cwd, run_id)
        };
        if let Err(error) = self
            .claude_dispatch_turn_with_blocks(
                &runtime_id,
                &session_id,
                &external,
                &cwd,
                prompt_blocks,
                client_message_id.clone(),
                Some(run_id.clone()),
            )
            .await
        {
            let mut guard = instance.lock().await;
            if let Some(record) = guard.sessions.get_mut(&session_id) {
                if record.run_id.as_deref() == Some(run_id.as_str()) {
                    record.status = "idle".to_string();
                    record.run_id = None;
                }
            }
            return Err(error);
        }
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

    /// Shared turn entry: resolve runtime defaults, open the driver (lazy
    /// spawn), set the run identity and send the user line.
    #[allow(clippy::too_many_arguments)]
    async fn claude_dispatch_turn(
        &self,
        runtime_id: &str,
        session_id: &str,
        external_id: &str,
        cwd: &str,
        content: String,
        client_message_id: Option<String>,
        run_id: Option<String>,
    ) -> Result<(), RuntimeFailure> {
        let blocks = if content.is_empty() {
            Vec::new()
        } else {
            vec![json!({"type": "text", "text": content})]
        };
        self.claude_dispatch_turn_with_blocks(
            runtime_id,
            session_id,
            external_id,
            cwd,
            blocks,
            client_message_id,
            run_id,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn claude_dispatch_turn_with_blocks(
        &self,
        runtime_id: &str,
        session_id: &str,
        external_id: &str,
        cwd: &str,
        blocks: Vec<Value>,
        client_message_id: Option<String>,
        run_id: Option<String>,
    ) -> Result<(), RuntimeFailure> {
        let instance = self.instance("claude", runtime_id).await;
        let (config, selections) = {
            let guard = instance.lock().await;
            let selections = guard
                .sessions
                .get(session_id)
                .map(|record| record.selections.clone())
                .unwrap_or_default();
            (guard.config.clone(), selections)
        };
        let config_model = config
            .get("model")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string);
        let config_effort = config
            .get("effort")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_string);
        let raw_permission_mode = selections.get("permission").cloned().or_else(|| {
            config
                .get("permissionMode")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
        // `auto` is the Connector-local "allow everything" policy, not a CLI
        // permission mode. The CLI keeps its default mode and the planner
        // auto-answers approvals (see `approval_policy`).
        let permission_mode = raw_permission_mode
            .as_deref()
            .and_then(claude_protocol::resolve_permission_selection)
            .map(str::to_string);
        let extra_args = config
            .get("extraArgs")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut environment = HashMap::new();
        if let Some(extra) = config.get("environment").and_then(Value::as_object) {
            for (key, value) in extra {
                if let Some(value) = value.as_str() {
                    environment.insert(key.clone(), value.to_string());
                }
            }
        }
        // `claudeHome` is the directory the CLI writes transcripts to and the
        // sync loop scans; it must be the CLI's config dir too, otherwise the
        // two sides look at different places.
        if config
            .get("claudeHome")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
        {
            environment
                .entry("CLAUDE_CONFIG_DIR".to_string())
                .or_insert_with(|| claude::claude_home(&config).display().to_string());
        }
        let (selection_model, selection_effort) = match selections.get("model").map(String::as_str)
        {
            Some(raw) => {
                let (model, effort) = split_claude_selection(raw);
                (Some(model), effort)
            }
            None => (None, None),
        };
        let model = selection_model.or(config_model);
        let effort = selection_effort.or(config_effort);
        let session = self
            .open_claude_session(
                runtime_id,
                session_id,
                external_id,
                ClaudeLaunch {
                    cwd,
                    model: model.as_deref(),
                    effort: effort.as_deref(),
                    permission_mode: permission_mode.as_deref(),
                    extra_args,
                    environment,
                },
            )
            .await?;
        // Run identity for notices/turnEnded, and tell the Server the run
        // started before the first item arrives.
        let running = {
            let mut host = session.host.lock().await;
            host.begin_run(run_id.clone())
        };
        if let Some(notification) = running {
            if let Some(reporter) = self.reporter().await {
                if let (Some(method), Some(params)) = (
                    notification.get("method").and_then(Value::as_str),
                    notification.get("params"),
                ) {
                    let _ = reporter.notify(method, params.clone()).await;
                }
            }
        }
        session
            .driver
            .send_user_content(blocks, client_message_id)
            .await?;
        Ok(())
    }

    /// Deliver one plain-text App message through a live Claude Desktop
    /// CLI's peer inbox, then watch the transcript and publish the turn
    /// (user row, reply, status, turnEnded) until it finishes.
    ///
    /// The desktop CLI asks no permission for peer turns unless its own
    /// settings say so, and it writes the turn on its own branch, so both
    /// the desktop window and the App see the same rows.
    #[allow(clippy::too_many_arguments)]
    async fn claude_peer_deliver(
        &self,
        runtime_type: &str,
        runtime_id: &str,
        session_id: &str,
        external_id: &str,
        home: &std::path::Path,
        desktop: &claude::DesktopCli,
        text: &str,
        params: &Value,
    ) -> Result<Value, RuntimeFailure> {
        let _ = runtime_type;
        let reporter = self.reporter().await.ok_or_else(|| {
            RuntimeFailure::new("runtime_unavailable", "connector is not connected")
        })?;
        let client_message_id = params
            .get("clientMessageId")
            .and_then(Value::as_str)
            .map(str::to_string);
        claude::peer_send_message(desktop, text)
            .await
            .map_err(|error| RuntimeFailure::new("runtime_unavailable", error))?;
        let sent_at_ms = chrono::Utc::now().timestamp_millis();
        // Remember the App message against the transcript until the CLI's own
        // user row is visible there: the desktop CLI does not reliably put
        // peer rows into the projected chain, and without this the phone view
        // never shows what the user just sent.
        self.remember_pending_peer_message(runtime_id, external_id, text, sent_at_ms)
            .await;
        let run_id = uuid::Uuid::new_v4().to_string();
        let instance = self.instance("claude", runtime_id).await;
        let external = external_id.to_string();
        let platform = session_id.to_string();
        let runtime_id_task = runtime_id.to_string();
        let client_message_id_task = client_message_id.clone();
        let text_owned = text.to_string();
        let home = home.to_path_buf();
        let reporter_task = reporter.clone();
        let instance_task = instance.clone();
        // One watcher per delivery: waits for the peer user row to appear in
        // the transcript (only then announce "running", so a delivery the
        // desktop CLI never took does not leave the session stuck busy),
        // polls until the reply's final row is there, then publishes one
        // complete timeline calibration plus turnEnded (which flips the
        // Server's status to idle). 300s bound.
        tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(300);
            let mut announced = false;
            let mut finished = false;
            loop {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                if tokio::time::Instant::now() > deadline {
                    break;
                }
                let home_scan = home.clone();
                let ext_scan = external.clone();
                let text_scan = text_owned.clone();
                let status = tokio::task::spawn_blocking(move || {
                    let path = claude::find_transcript(&home_scan, &ext_scan)?;
                    Some(claude::peer_turn_status(&path, &text_scan, sent_at_ms))
                })
                .await
                .ok()
                .flatten();
                match status {
                    Some(claude::PeerTurnStatus::Finished) => {
                        finished = true;
                        break;
                    }
                    Some(claude::PeerTurnStatus::Running) => {
                        if !announced {
                            announced = true;
                            let started = json!({
                                "sessionId": platform,
                                "runtime": "claude",
                                "runtimeId": runtime_id_task,
                                "externalSessionId": external,
                                "status": "running",
                                "runId": run_id,
                            });
                            let _ = reporter_task.notify("session.state.updated", started).await;
                            let mut guard = instance_task.lock().await;
                            if let Some(record) = guard.sessions.get_mut(&platform) {
                                record.status = "running".into();
                                record.run_id = Some(run_id.clone());
                            }
                        }
                        continue;
                    }
                    Some(claude::PeerTurnStatus::Pending) | None => {
                        // Delivery still queued behind a running turn, or
                        // the peer row has not been written yet.
                        continue;
                    }
                }
            }
            // Publish the transcript as the authoritative timeline.
            let home_proj = home.clone();
            let ext_proj = external.clone();
            let plat_proj = platform.clone();
            let items = tokio::task::spawn_blocking(move || {
                let path = claude::find_transcript(&home_proj, &ext_proj)?;
                claude::project_history(&ext_proj, &plat_proj, &path).ok()
            })
            .await
            .ok()
            .flatten();
            if let Some(items) = items.filter(|items| !items.is_empty()) {
                let source_observed = items.iter().rev().find_map(|item| item.updated_at.clone());
                let wire: Vec<Value> = items
                    .into_iter()
                    .map(|item| item.to_json(&platform, "claude", &external, &item.id))
                    .collect();
                let _ = reporter_task
                    .notify(
                        "timeline.sync",
                        json!({
                            "sessionId": platform,
                            "externalSessionId": external,
                            "runtime": "claude",
                            "runtimeId": runtime_id_task,
                            "complete": true,
                            "items": wire,
                            "sourceObservedAt": source_observed,
                        }),
                    )
                    .await;
            }
            {
                let mut guard = instance_task.lock().await;
                if let Some(record) = guard.sessions.get_mut(&platform) {
                    if record.run_id.as_deref() == Some(run_id.as_str()) {
                        record.status = "idle".into();
                        record.run_id = None;
                    }
                }
            }
            let mut ended = json!({
                "sessionId": platform,
                "runtime": "claude",
                "runtimeId": runtime_id_task,
                "externalSessionId": external,
                "outcome": if finished { "completed" } else { "failed" },
                "runId": run_id,
            });
            if let Some(message_id) = client_message_id_task {
                ended["sourceEventId"] = json!(format!("{platform}:{message_id}:turnEnd"));
            }
            let _ = reporter_task.notify("session.turnEnded", ended).await;
        });
        Ok(json!({
            "ok": true,
            "messageAccepted": true,
            "phase": "accepted",
            "delivery": "desktop-peer",
            "clientMessageId": client_message_id,
            "sessionId": session_id,
            "externalSessionId": external_id,
            "runtime": "claude",
            "runtimeId": runtime_id
        }))
    }

    async fn claude_session_interrupt(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let expected = params.get("expectedRunId").and_then(Value::as_str);
        let instance = self.instance(&runtime_type, &runtime_id).await;
        // The instance lock covers the target check and the cancel send so a
        // new run cannot start between them and receive the old stop.
        let mut guard = instance.lock().await;
        let Some(record) = guard.sessions.get(session_id).cloned() else {
            return Ok(
                json!({"ok": true, "sessionId": session_id, "runtime": runtime_type, "runtimeId": runtime_id}),
            );
        };
        if !record.matches_run(expected) {
            return Ok(json!({
                "ok": false,
                "code": "run_mismatch",
                "message": "the targeted run is no longer active",
                "sessionId": session_id,
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            }));
        }
        let session = self
            .claude_sessions
            .lock()
            .await
            .get(&(runtime_id.clone(), session_id.to_string()))
            .cloned();
        if let Some(session) = session {
            let _ = session.driver.interrupt(expected).await;
        }
        if let Some(record) = guard.sessions.get_mut(session_id) {
            record.status = "idle".to_string();
            record.run_id = None;
        }
        Ok(
            json!({"ok": true, "sessionId": session_id, "runtime": runtime_type, "runtimeId": runtime_id}),
        )
    }

    async fn claude_session_close(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let mut guard = instance.lock().await;
        let external = guard
            .sessions
            .remove(session_id)
            .map(|record| record.external_session_id);
        drop(guard);
        if let Some(external) = external {
            self.close_claude_session(&runtime_id, session_id, &external)
                .await;
        }
        Ok(json!({
            "sessionId": session_id,
            "ownerGeneration": params.get("ownerGeneration").cloned().unwrap_or(json!(1)),
            "phase": "closed",
            "runtime": runtime_type,
            "runtimeId": runtime_id,
        }))
    }

    async fn close_claude_session(&self, runtime_id: &str, session_id: &str, _external: &str) {
        if let Some(session) = self
            .claude_sessions
            .lock()
            .await
            .remove(&(runtime_id.to_string(), session_id.to_string()))
        {
            session.driver.close().await;
        }
    }

    async fn apply_claude_selection(
        &self,
        runtime_id: &str,
        session_id: &str,
        model_selection: Option<&str>,
        permission_mode: Option<&str>,
    ) -> Result<(), RuntimeFailure> {
        let session = self
            .claude_sessions
            .lock()
            .await
            .get(&(runtime_id.to_string(), session_id.to_string()))
            .cloned();
        let Some(session) = session else {
            // Not yet connected: the selection is stored and applied on open.
            return Ok(());
        };
        if !session.driver.is_connected().await {
            // Idle-reclaimed connection: the selection is stored and applied
            // on the next open. A selection change must never resurrect the
            // CLI process.
            return Ok(());
        }
        let (model, effort) = match model_selection {
            Some(raw) => {
                let (model, effort) = split_claude_selection(raw);
                (Some(model), effort)
            }
            None => (None, None),
        };
        let mut patch = driver::SelectionPatch::default();
        if model
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        {
            patch.model = model;
        }
        if let Some(effort) = effort {
            patch.effort = Some(effort);
        }
        if let Some(mode) = permission_mode.filter(|value| !value.trim().is_empty()) {
            patch.permission_mode = Some(mode.to_string());
        }
        if patch.model.is_none() && patch.effort.is_none() && patch.permission_mode.is_none() {
            return Ok(());
        }
        session.driver.set_options(patch).await
    }

    async fn claude_session_notices(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let session = self
            .claude_sessions
            .lock()
            .await
            .get(&(runtime_id.clone(), session_id.to_string()))
            .cloned();
        let mut notices = Vec::new();
        if let Some(session) = session {
            let translator = session.driver.pending_notices().await;
            notices = translator;
        }
        Ok(json!({
            "notices": notices,
            "runtime": runtime_type,
            "runtimeId": runtime_id,
        }))
    }

    async fn claude_interaction_respond(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let notice_id = params.get("noticeId").and_then(Value::as_str).unwrap_or("");
        let action_id = params
            .get("actionId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let input_data = params.get("inputData").cloned();
        let session = self
            .claude_sessions
            .lock()
            .await
            .get(&(runtime_id.clone(), session_id.to_string()))
            .cloned();
        let Some(session) = session else {
            return Ok(json!({
                "ok": false,
                "code": "notice_not_found",
                "message": "这个待处理请求已失效，请刷新会话。",
                "sessionId": session_id,
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            }));
        };
        let request_id = {
            let host = session.host.lock().await;
            host.request_id_for_notice(notice_id).map(str::to_string)
        };
        let Some(request_id) = request_id else {
            return Ok(json!({
                "ok": false,
                "code": "notice_not_found",
                "message": "这个待处理请求已失效，请刷新会话。",
                "sessionId": session_id,
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            }));
        };
        let answer = driver::Answer::Approval {
            action_id: action_id.clone(),
            input: input_data,
        };
        if let Err(error) = session.driver.respond(&request_id, answer).await {
            return Ok(json!({
                "ok": false,
                "code": error.code,
                "message": error.message,
                "sessionId": session_id,
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            }));
        }
        // Emit the resolved notice to the Server so the card closes.
        let mut resolved_notice = session
            .driver
            .pending_notice(&request_id)
            .await
            .unwrap_or_else(|| json!({"noticeId": notice_id, "context": {"approvalSource": {"requestId": request_id}}}));
        resolved_notice["noticeId"] = json!(notice_id);
        resolved_notice["status"] = json!(if action_id.starts_with("reject")
            || action_id.starts_with("cancel")
        {
            "cancelled"
        } else {
            "resolved"
        });
        resolved_notice["metadata"] = json!({"outcome": action_id});
        let notifications = {
            let mut host = session.host.lock().await;
            host.forget_request(&request_id);
            host.on_event(driver::DriverEvent::NoticeUpdate {
                payload: resolved_notice,
            })
            .await
        };
        {
            let host = session.host.lock().await;
            let _guard = host.notice_chain.lock().await;
            if let Some(reporter) = self.reporter().await {
                let _ = reporter.notify_many(&notifications).await;
            }
        }
        Ok(json!({
            "ok": true,
            "noticeId": notice_id,
            "actionId": action_id,
            "sessionId": session_id,
            "runtime": runtime_type,
            "runtimeId": runtime_id,
        }))
    }

    /// External ids that have a transcript under the Claude home. Lets the
    /// Server drop imported rows whose local transcript is gone.
    async fn claude_transcript_ids(&self, runtime_id: &str) -> Vec<String> {
        let instance = self.instance("claude", runtime_id).await;
        let home = {
            let guard = instance.lock().await;
            guard.claude.as_ref().map(|state| state.home.clone())
        };
        let Some(home) = home else {
            return Vec::new();
        };
        tokio::task::spawn_blocking(move || {
            claude::scan_sessions(&home)
                .into_iter()
                .map(|session| session.external_id)
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default()
    }

    async fn claude_session_sync(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params.get("sessionId").cloned().unwrap_or(Value::Null);
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let state = instance.lock().await.claude.clone();
        let external = params
            .get("externalSessionId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                let guard = instance.try_lock().ok()?;
                let sid = session_id.as_str()?;
                guard
                    .sessions
                    .get(sid)
                    .map(|record| record.external_session_id.clone())
            });
        let Some(state) = state else {
            return Err(RuntimeFailure::new(
                "runtime_unavailable",
                "Claude 运行时尚未启动，无法刷新历史。",
            ));
        };
        let Some(external) = external.filter(|value| !value.is_empty()) else {
            return Err(RuntimeFailure::new(
                "invalid_request",
                "externalSessionId is required",
            ));
        };
        let Some(path) = claude::find_transcript(&state.home, &external) else {
            return Ok(json!({
                "accepted": true,
                "background": false,
                "exists": false,
                "sessionId": session_id,
                "externalSessionId": external,
                "items": 0,
                "complete": true,
                "pending": false,
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            }));
        };
        let platform = params
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| claude::platform_session_id(&state.namespace, &external));
        apply_pending_peer_rows(&state).await;
        let pending_here: Vec<claude::PendingPeerUser> = state
            .pending_peer
            .lock()
            .unwrap()
            .get(&external)
            .cloned()
            .unwrap_or_default();
        let ext = external.clone();
        let plat = platform.clone();
        let path_for_meta = path.clone();
        let pending_for_proj = pending_here.clone();
        let items = match tokio::task::spawn_blocking(move || {
            claude::project_history(&ext, &plat, &path).map(|mut items| {
                // A spliced row exists only in the transcript; project it
                // in memory as well so this explicit sync stays complete.
                claude::append_pending_items(&mut items, &ext, &plat, &pending_for_proj);
                items
            })
        })
        .await
        {
            Ok(Ok(items)) => items,
            Ok(Err(error)) => {
                return Err(RuntimeFailure::new(
                    "runtime_upstream_error",
                    format!("读取历史失败：{error}"),
                ))
            }
            Err(error) => {
                return Err(RuntimeFailure::new(
                    "runtime_upstream_error",
                    format!("读取历史失败：{error}"),
                ))
            }
        };
        let count = items.len();
        // Refresh the in-memory record from the transcript metadata: a session
        // imported from history has no record after a Connector restart, and
        // `session.state` / `selections.update` / `send_message` read it.
        if let Some(meta) =
            tokio::task::spawn_blocking(move || claude::read_transcript_meta(&path_for_meta))
                .await
                .ok()
                .flatten()
        {
            let instance = self.instance(&runtime_type, &runtime_id).await;
            let mut guard = instance.lock().await;
            let entry = guard
                .sessions
                .entry(platform.clone())
                .or_insert_with(|| SessionRecord {
                    session_id: platform.clone(),
                    external_session_id: external.clone(),
                    status: "idle".to_string(),
                    selections: HashMap::new(),
                    metadata: json!({}),
                    order_seq: 0,
                    run_id: None,
                });
            entry.external_session_id = external.clone();
            if let Some(map) = entry.metadata.as_object_mut() {
                if let Some(cwd) = &meta.cwd {
                    map.insert("cwd".into(), json!(cwd));
                }
                if let Some(title) = &meta.title {
                    map.insert("title".into(), json!(title));
                }
                map.insert(
                    "createdAt".into(),
                    json!(dsh::millis_iso(meta.created_at_ms)),
                );
                map.insert(
                    "lastActivityAt".into(),
                    json!(dsh::millis_iso(
                        meta.last_activity_ms.max(meta.created_at_ms)
                    )),
                );
            } else {
                entry.metadata = json!({
                    "cwd": meta.cwd,
                    "title": meta.title,
                    "createdAt": dsh::millis_iso(meta.created_at_ms),
                    "lastActivityAt": dsh::millis_iso(meta.last_activity_ms.max(meta.created_at_ms)),
                });
            }
        }
        if count > 0 {
            let source_observed = items.iter().rev().find_map(|item| item.updated_at.clone());
            let wire: Vec<Value> = items
                .into_iter()
                .map(|item| item.to_json(&platform, "claude", &external, &item.id))
                .collect();
            let payload = json!({
                "sessionId": platform,
                "externalSessionId": external,
                "runtime": "claude",
                "runtimeId": state.runtime_id,
                "complete": true,
                "items": wire,
                "sourceObservedAt": source_observed,
            });
            if let Some(reporter) = self.reporter().await {
                let _ = reporter.notify("timeline.sync", payload).await;
            }
        }
        Ok(json!({
            "accepted": true,
            "background": false,
            "exists": true,
            "sessionId": session_id,
            "externalSessionId": external,
            "items": count,
            "complete": true,
            "pending": false,
            "runtime": runtime_type,
            "runtimeId": runtime_id,
        }))
    }

    // -- antigravity-acp (resident `agy acp` driver over the AgentDriver trait) --

    /// Build (or reuse) the Antigravity ACP driver for one platform session.
    async fn open_antigravity_session(
        &self,
        runtime_id: &str,
        session_id: &str,
        external_id: &str,
        cwd: &str,
    ) -> Result<Arc<AntigravitySession>, RuntimeFailure> {
        let key = (runtime_id.to_string(), session_id.to_string());
        if let Some(existing) = self.antigravity_sessions.lock().await.get(&key).cloned() {
            return Ok(existing);
        }
        let instance = self
            .instance(antigravity_acp::RUNTIME_TYPE, runtime_id)
            .await;
        let (config, program) = {
            let guard = instance.lock().await;
            (
                guard.config.clone(),
                antigravity_acp::resolve_cli(&guard.config),
            )
        };
        let program = program
            .or_else(|| antigravity_acp::resolve_cli(&json!({})))
            .ok_or_else(|| {
                RuntimeFailure::new("runtime_unavailable", "本机未找到 agy 可执行文件")
            })?;
        let gemini = antigravity_acp::gemini_dir(&config);
        let driver = antigravity_acp::AgyAcpDriver::new(
            external_id.to_string(),
            program,
            PathBuf::from(cwd),
            gemini,
            config.clone(),
        );
        let reporter = self.reporter().await;
        let host = Arc::new(Mutex::new(driver_host::DriverHost::new(
            reporter,
            Some(self.reporter.clone()),
            antigravity_acp::RUNTIME_TYPE,
            runtime_id,
            session_id,
            external_id,
        )));
        let session = Arc::new(AntigravitySession {
            driver: driver.clone(),
            host: host.clone(),
        });
        self.antigravity_sessions
            .lock()
            .await
            .insert(key.clone(), session.clone());
        let auto = antigravity_acp::auto_approve(&config);
        driver.arm_idle_reclaim(antigravity_acp::IDLE_TIMEOUT).await;
        let pump_driver = driver.clone();
        let pump_host = host.clone();
        let pump_session_id = session_id.to_string();
        let pump_instance = instance.clone();
        tokio::spawn(async move {
            let mut rx = pump_driver.subscribe();
            loop {
                match rx.recv().await {
                    Ok(event) => {
                        let turn_end = match &event {
                            driver::DriverEvent::TurnEnd { outcome, .. } => Some(outcome.clone()),
                            _ => None,
                        };
                        let state_error = matches!(
                            &event,
                            driver::DriverEvent::State { status, .. } if status == "error"
                        );
                        let host_run_id = {
                            let host = pump_host.lock().await;
                            host.run_id().map(str::to_string)
                        };
                        // `permissionMode = "auto"` is the only configuration that
                        // lets the Connector answer an approval by itself.
                        let event = if auto {
                            if let driver::DriverEvent::Notice {
                                kind: driver::NoticeKind::Approval,
                                payload,
                            } = &event
                            {
                                if let Some(request_id) = payload["context"]["approvalSource"]
                                    ["requestId"]
                                    .as_str()
                                    .map(str::to_string)
                                {
                                    let answer = driver::Answer::Approval {
                                        action_id: "approve".to_string(),
                                        input: None,
                                    };
                                    if let Err(error) =
                                        pump_driver.respond(&request_id, answer).await
                                    {
                                        tracing::warn!(
                                            code = %error.code,
                                            "antigravity auto approval failed: {}",
                                            error.message
                                        );
                                    }
                                    driver::DriverEvent::State {
                                        status: "running".to_string(),
                                        run_id: None,
                                    }
                                } else {
                                    event
                                }
                            } else {
                                event
                            }
                        } else {
                            event
                        };
                        let notifications = {
                            let mut host = pump_host.lock().await;
                            host.on_event(event).await
                        };
                        if !notifications.is_empty() {
                            let host = pump_host.lock().await;
                            let _order = host.notice_chain.lock().await;
                            let reporter = host.reporter().await;
                            if let Some(reporter) = reporter {
                                if let Err(error) = reporter.notify_many(&notifications).await {
                                    tracing::warn!(%error, "antigravity notification failed");
                                }
                            }
                        }
                        if let Some(outcome) = turn_end {
                            {
                                let mut guard = pump_instance.lock().await;
                                if let Some(record) = guard.sessions.get_mut(&pump_session_id) {
                                    let matches = match (&record.run_id, &host_run_id) {
                                        (Some(record_run), Some(host_run)) => {
                                            record_run == host_run
                                        }
                                        (None, _) => true,
                                        _ => false,
                                    };
                                    if matches {
                                        record.status = match outcome.as_str() {
                                            "completed" | "interrupted" => "idle".to_string(),
                                            _ => "error".to_string(),
                                        };
                                        record.run_id = None;
                                    }
                                }
                            }
                            pump_driver.mark_idle();
                            pump_driver
                                .arm_idle_reclaim(antigravity_acp::IDLE_TIMEOUT)
                                .await;
                        } else if state_error {
                            let mut guard = pump_instance.lock().await;
                            if let Some(record) = guard.sessions.get_mut(&pump_session_id) {
                                if record.status == "running" {
                                    record.status = "error".to_string();
                                }
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        Ok(session)
    }

    async fn close_all_antigravity_sessions(&self, runtime_id: &str) {
        let keys: Vec<(String, String)> = self
            .antigravity_sessions
            .lock()
            .await
            .keys()
            .filter(|(rt, _)| rt == runtime_id)
            .cloned()
            .collect();
        let mut map = self.antigravity_sessions.lock().await;
        for key in keys {
            if let Some(session) = map.remove(&key) {
                session.driver.close().await;
            }
        }
    }

    async fn antigravity_session_discover(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (_runtime_type, runtime_id) = runtime_identity(params);
        let instance = self
            .instance(antigravity_acp::RUNTIME_TYPE, &runtime_id)
            .await;
        let state = instance.lock().await.antigravity.clone();
        let mut sessions: Vec<Value> = Vec::new();
        if let Some(state) = &state {
            let scan_state = state.clone();
            let scan = tokio::task::spawn_blocking(move || {
                antigravity_acp::scan_sessions(&scan_state.gemini_dir)
            })
            .await
            .unwrap_or_default();
            for session in scan {
                let platform =
                    antigravity_acp::platform_session_id(&state.namespace, &session.external_id);
                sessions.push(json!({
                    "sessionId": platform,
                    "externalSessionId": session.external_id,
                    "runtime": antigravity_acp::RUNTIME_TYPE,
                    "runtimeId": runtime_id,
                    "cwd": Value::Null,
                    "title": session.title,
                    "metadata": {"readOnly": false},
                }));
            }
        }
        Ok(json!({
            "sessions": sessions,
            "nextCursor": null,
            "runtime": antigravity_acp::RUNTIME_TYPE,
            "runtimeId": runtime_id,
        }))
    }

    async fn antigravity_session_create(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (_runtime_type, runtime_id) = runtime_identity(params);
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
        let mut selections: HashMap<String, String> = HashMap::new();
        if let Some(map) = params.get("selections").and_then(Value::as_object) {
            for (key, value) in map {
                if let Some(value) = value.as_str() {
                    selections.insert(key.clone(), value.to_string());
                }
            }
        }
        let instance = self
            .instance(antigravity_acp::RUNTIME_TYPE, &runtime_id)
            .await;
        {
            let mut guard = instance.lock().await;
            guard.running = true;
            if guard.config.is_null() || !guard.config.is_object() {
                guard.config = json!({});
            }
        }
        let prompt_blocks = if content.is_empty() {
            Vec::new()
        } else {
            self.acp_prompt_input(antigravity_acp::RUNTIME_TYPE, params, &session_id, &content)
                .await?
        };
        let has_content = !prompt_blocks.is_empty();
        // The platform session id doubles as the slot / driver key until agy
        // assigns the conversation id from `session/new`.
        let external = session_id.clone();
        let session = self
            .open_antigravity_session(&runtime_id, &session_id, &external, &cwd)
            .await?;
        let native_id = session
            .driver
            .native_id()
            .unwrap_or_else(|| external.clone());
        let mut record = SessionRecord {
            session_id: session_id.clone(),
            external_session_id: native_id.clone(),
            status: "idle".to_string(),
            selections,
            metadata: json!({"cwd": cwd}),
            order_seq: 0,
            run_id: None,
        };
        let created_run_id = if has_content {
            Some(record.start_run())
        } else {
            None
        };
        let initial_selections = record.selections.clone();
        instance
            .lock()
            .await
            .sessions
            .insert(session_id.clone(), record);
        session.driver.set_pending_selections(initial_selections);
        if has_content {
            if let Some(run_id) = created_run_id.clone() {
                let running = {
                    let mut host = session.host.lock().await;
                    host.begin_run(Some(run_id))
                };
                if let Some(notification) = running {
                    if let Some(reporter) = self.reporter().await {
                        if let (Some(method), Some(params)) = (
                            notification.get("method").and_then(Value::as_str),
                            notification.get("params"),
                        ) {
                            let _ = reporter.notify(method, params.clone()).await;
                        }
                    }
                }
            }
            session
                .driver
                .send_prompt(prompt_blocks, client_message_id.clone())
                .await?;
        }
        // agy assigns its own conversation id on `session/new`; keep the
        // platform record in sync so history lookup and sync find it.
        let assigned = session
            .driver
            .native_id()
            .unwrap_or_else(|| native_id.clone());
        if let Some(record) = instance.lock().await.sessions.get_mut(&session_id) {
            record.external_session_id = assigned.clone();
        }
        Ok(json!({
            "ok": true,
            "created": true,
            "messageAccepted": true,
            "phase": if has_content { "accepted" } else { "created" },
            "sessionId": session_id,
            "externalSessionId": assigned,
            "runtime": antigravity_acp::RUNTIME_TYPE,
            "runtimeId": runtime_id
        }))
    }

    async fn antigravity_session_send(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (_runtime_type, runtime_id) = runtime_identity(params);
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
        let prompt_blocks = self
            .acp_prompt_input(antigravity_acp::RUNTIME_TYPE, params, &session_id, &content)
            .await?;
        let instance = self
            .instance(antigravity_acp::RUNTIME_TYPE, &runtime_id)
            .await;
        let (external, cwd, run_id) = {
            let mut guard = instance.lock().await;
            let record = guard.sessions.get_mut(&session_id).ok_or_else(|| {
                RuntimeFailure::new("session_not_found", format!("unknown session {session_id}"))
            })?;
            if record.status == "running" {
                return Err(RuntimeFailure::new(
                    "session_busy",
                    "该 Antigravity 会话正在生成回复，请等待完成或先中断。",
                ));
            }
            let run_id = record.start_run();
            let external = record.external_session_id.clone();
            let cwd = record
                .metadata
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    params
                        .get("cwd")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .or_else(|| std::env::var("HOME").ok())
                .unwrap_or_else(|| ".".to_string());
            (external, cwd, run_id)
        };
        let session = match self
            .open_antigravity_session(&runtime_id, &session_id, &external, &cwd)
            .await
        {
            Ok(session) => session,
            Err(error) => {
                self.reset_antigravity_run(&instance, &session_id, &run_id)
                    .await;
                return Err(error);
            }
        };
        {
            let selections = instance
                .lock()
                .await
                .sessions
                .get(&session_id)
                .map(|record| record.selections.clone())
                .unwrap_or_default();
            session.driver.set_pending_selections(selections);
        }
        {
            let mut host = session.host.lock().await;
            if let Some(notification) = host.begin_run(Some(run_id.clone())) {
                if let Some(reporter) = self.reporter().await {
                    if let (Some(method), Some(params)) = (
                        notification.get("method").and_then(Value::as_str),
                        notification.get("params"),
                    ) {
                        let _ = reporter.notify(method, params.clone()).await;
                    }
                }
            }
        }
        if let Err(error) = session
            .driver
            .send_prompt(prompt_blocks, client_message_id.clone())
            .await
        {
            self.reset_antigravity_run(&instance, &session_id, &run_id)
                .await;
            return Err(error);
        }
        if let Some(assigned) = session.driver.native_id() {
            if assigned != external {
                if let Some(record) = instance.lock().await.sessions.get_mut(&session_id) {
                    record.external_session_id = assigned.clone();
                }
            }
        }
        Ok(json!({
            "ok": true,
            "messageAccepted": true,
            "phase": "accepted",
            "clientMessageId": client_message_id,
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": antigravity_acp::RUNTIME_TYPE,
            "runtimeId": runtime_id,
        }))
    }

    async fn reset_antigravity_run(
        &self,
        instance: &Arc<Mutex<Instance>>,
        session_id: &str,
        run_id: &str,
    ) {
        let mut guard = instance.lock().await;
        if let Some(record) = guard.sessions.get_mut(session_id) {
            if record.run_id.as_deref() == Some(run_id) {
                record.status = "idle".to_string();
                record.run_id = None;
            }
        }
    }

    async fn antigravity_session_interrupt(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (_runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let expected = params.get("expectedRunId").and_then(Value::as_str);
        let instance = self
            .instance(antigravity_acp::RUNTIME_TYPE, &runtime_id)
            .await;
        let session = self
            .antigravity_sessions
            .lock()
            .await
            .get(&(runtime_id.clone(), session_id.to_string()))
            .cloned();
        {
            let mut guard = instance.lock().await;
            let Some(record) = guard.sessions.get(session_id) else {
                return Ok(
                    json!({"ok": true, "sessionId": session_id, "runtime": antigravity_acp::RUNTIME_TYPE, "runtimeId": runtime_id}),
                );
            };
            if !record.matches_run(expected) {
                return Ok(json!({
                    "ok": false,
                    "code": "run_mismatch",
                    "message": "the targeted run is no longer active",
                    "sessionId": session_id,
                    "runtime": antigravity_acp::RUNTIME_TYPE,
                    "runtimeId": runtime_id,
                }));
            }
            if let Some(record) = guard.sessions.get_mut(session_id) {
                record.status = "idle".to_string();
                record.run_id = None;
            }
        }
        if let Some(session) = session {
            let _ = session.driver.interrupt(expected).await;
        }
        Ok(
            json!({"ok": true, "sessionId": session_id, "runtime": antigravity_acp::RUNTIME_TYPE, "runtimeId": runtime_id}),
        )
    }

    async fn antigravity_session_close(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (_runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let instance = self
            .instance(antigravity_acp::RUNTIME_TYPE, &runtime_id)
            .await;
        instance.lock().await.sessions.remove(session_id);
        let session = self
            .antigravity_sessions
            .lock()
            .await
            .remove(&(runtime_id.clone(), session_id.to_string()));
        if let Some(session) = session {
            session.driver.close().await;
        }
        Ok(json!({
            "sessionId": session_id,
            "ownerGeneration": params.get("ownerGeneration").cloned().unwrap_or(json!(1)),
            "phase": "closed",
            "runtime": antigravity_acp::RUNTIME_TYPE,
            "runtimeId": runtime_id,
        }))
    }

    async fn antigravity_session_notices(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (_runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let session = self
            .antigravity_sessions
            .lock()
            .await
            .get(&(runtime_id.clone(), session_id.to_string()))
            .cloned();
        let notices = match session {
            Some(session) => session.driver.pending_notices().await,
            None => Vec::new(),
        };
        Ok(json!({
            "notices": notices,
            "runtime": antigravity_acp::RUNTIME_TYPE,
            "runtimeId": runtime_id,
        }))
    }

    async fn antigravity_interaction_respond(
        &self,
        params: &Value,
    ) -> Result<Value, RuntimeFailure> {
        let (_runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let notice_id = params.get("noticeId").and_then(Value::as_str).unwrap_or("");
        let action_id = params
            .get("actionId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let input_data = params.get("inputData").cloned();
        let session = self
            .antigravity_sessions
            .lock()
            .await
            .get(&(runtime_id.clone(), session_id.to_string()))
            .cloned();
        let Some(session) = session else {
            return Ok(json!({
                "ok": false,
                "code": "notice_not_found",
                "message": "这个待处理请求已失效，请刷新会话。",
                "sessionId": session_id,
                "runtime": antigravity_acp::RUNTIME_TYPE,
                "runtimeId": runtime_id,
            }));
        };
        let request_id = {
            let host = session.host.lock().await;
            host.request_id_for_notice(notice_id).map(str::to_string)
        };
        let Some(request_id) = request_id else {
            return Ok(json!({
                "ok": false,
                "code": "notice_not_found",
                "message": "这个待处理请求已失效，请刷新会话。",
                "sessionId": session_id,
                "runtime": antigravity_acp::RUNTIME_TYPE,
                "runtimeId": runtime_id,
            }));
        };
        let answer = if action_id == "submit"
            || input_data
                .as_ref()
                .is_some_and(|value| value.get("answers").is_some())
        {
            driver::Answer::Question(input_data.clone().unwrap_or(json!({})))
        } else {
            driver::Answer::Approval {
                action_id: action_id.clone(),
                input: input_data,
            }
        };
        if let Err(error) = session.driver.respond(&request_id, answer).await {
            return Ok(json!({
                "ok": false,
                "code": error.code,
                "message": error.message,
                "sessionId": session_id,
                "runtime": antigravity_acp::RUNTIME_TYPE,
                "runtimeId": runtime_id,
            }));
        }
        let mut resolved_notice = session
            .driver
            .pending_notice(&request_id)
            .await
            .unwrap_or_else(|| json!({"noticeId": notice_id, "context": {"approvalSource": {"requestId": request_id}}}));
        resolved_notice["noticeId"] = json!(notice_id);
        resolved_notice["status"] = json!(if action_id.starts_with("reject")
            || action_id.starts_with("cancel")
        {
            "cancelled"
        } else {
            "resolved"
        });
        resolved_notice["metadata"] = json!({"outcome": action_id});
        let notifications = {
            let mut host = session.host.lock().await;
            host.forget_request(&request_id);
            host.on_event(driver::DriverEvent::NoticeUpdate {
                payload: resolved_notice,
            })
            .await
        };
        {
            let host = session.host.lock().await;
            let _guard = host.notice_chain.lock().await;
            if let Some(reporter) = self.reporter().await {
                let _ = reporter.notify_many(&notifications).await;
            }
        }
        Ok(json!({
            "ok": true,
            "noticeId": notice_id,
            "actionId": action_id,
            "sessionId": session_id,
            "runtime": antigravity_acp::RUNTIME_TYPE,
            "runtimeId": runtime_id,
        }))
    }

    async fn antigravity_selections_update(&self, params: &Value) -> Result<Value, RuntimeFailure> {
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
        let instance = self
            .instance(antigravity_acp::RUNTIME_TYPE, &runtime_id)
            .await;
        let mut guard = instance.lock().await;
        let Some(record) = guard.sessions.get_mut(session_id) else {
            return Err(RuntimeFailure::new(
                "session_not_found",
                "session not found",
            ));
        };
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
        let model = record.selections.get("model").cloned();
        let permission = record.selections.get("permission").cloned();
        let record_selections = record.selections.clone();
        let state = json!({
            "sessionId": record.session_id,
            "runtime": runtime_type,
            "runtimeId": runtime_id,
            "externalSessionId": record.external_session_id,
            "status": record.status,
            "runId": record.run_id,
            "selections": record.selections,
            "statusReason": null,
            "error": null,
            "metadata": record.metadata,
        });
        drop(guard);
        if let Some(session) = self
            .antigravity_sessions
            .lock()
            .await
            .get(&(runtime_id.clone(), session_id.to_string()))
            .cloned()
        {
            // Store the confirmed selections so a later spawn applies them
            // before the first prompt (the ACP process may be idle-reclaimed).
            session
                .driver
                .set_pending_selections(record_selections.clone());
            let patch = driver::SelectionPatch {
                model,
                effort: None,
                permission_mode: permission,
            };
            if session.driver.is_connected().await
                && (patch.model.is_some() || patch.permission_mode.is_some())
            {
                session.driver.set_options(patch).await?;
            }
        }
        Ok(json!({"ok": true, "state": state, "runtime": runtime_type, "runtimeId": runtime_id}))
    }

    async fn antigravity_session_sync(
        &self,
        params: &Value,
        instance: &Arc<Mutex<Instance>>,
    ) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params.get("sessionId").cloned().unwrap_or(Value::Null);
        let external = {
            let guard = instance.lock().await;
            let from_record = session_id
                .as_str()
                .and_then(|id| guard.sessions.get(id))
                .map(|record| record.external_session_id.clone());
            from_record.or_else(|| {
                params
                    .get("externalSessionId")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            })
        };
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
        let session = session_id.as_str().and_then(|id| {
            self.antigravity_sessions
                .try_lock()
                .ok()
                .and_then(|map| map.get(&(runtime_id.clone(), id.to_string())).cloned())
        });
        let state = instance.lock().await.antigravity.clone();
        let gemini = match (&session, &state) {
            (Some(session), _) => session.driver.driver_gemini_dir(),
            (None, Some(state)) => state.gemini_dir.clone(),
            (None, None) => antigravity_acp::gemini_dir(&json!({})),
        };
        let platform_id = session_id
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| external.clone());
        let ext = external.clone();
        let path = {
            let gemini = gemini.clone();
            let ext = ext.clone();
            tokio::task::spawn_blocking(move || {
                antigravity_acp::find_transcript_in_store(&gemini, &ext)
            })
            .await
            .ok()
            .flatten()
        };
        let Some(path) = path else {
            return Ok(json!({
                "accepted": true,
                "background": false,
                "sessionId": platform_id,
                "externalSessionId": external,
                "items": 0,
                "complete": true,
                "pending": false,
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            }));
        };
        let ext = external.clone();
        let items = match tokio::task::spawn_blocking(move || {
            antigravity_acp::project_history(&ext, &path)
        })
        .await
        {
            Ok(Ok(items)) => items,
            Ok(Err(error)) => {
                return Err(RuntimeFailure::new(
                    "runtime_upstream_error",
                    format!("读取历史失败：{error}"),
                ))
            }
            Err(error) => {
                return Err(RuntimeFailure::new(
                    "runtime_upstream_error",
                    format!("读取历史失败：{error}"),
                ))
            }
        };
        let count = items.len();
        if count > 0 {
            let source_observed = items.iter().rev().find_map(|item| item.updated_at.clone());
            let wire: Vec<Value> = items
                .into_iter()
                .map(|item| {
                    item.to_json(
                        &platform_id,
                        antigravity_acp::RUNTIME_TYPE,
                        &external,
                        &item.id,
                    )
                })
                .collect();
            let payload = json!({
                "sessionId": platform_id,
                "externalSessionId": external,
                "runtime": antigravity_acp::RUNTIME_TYPE,
                "runtimeId": runtime_id,
                "complete": true,
                "items": wire,
                "sourceObservedAt": source_observed,
            });
            if let Some(reporter) = self.reporter().await {
                let _ = reporter.notify("timeline.sync", payload).await;
            }
        }
        Ok(json!({
            "accepted": true,
            "background": false,
            "sessionId": platform_id,
            "externalSessionId": external,
            "items": count,
            "complete": true,
            "pending": false,
            "runtime": runtime_type,
            "runtimeId": runtime_id,
        }))
    }

    /// Select the driver for `runtime_type`. P1 knows `claude` (resident
    /// stream-json driver); the other runtimes keep their dedicated adapters
    /// until P2/P3 move them behind `AgentDriver`.
    pub(crate) fn driver_kind(runtime_type: &str) -> Option<driver::DriverKind> {
        driver::DriverKind::parse(runtime_type)
    }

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
            "runtime.modelCatalog" => {
                // Only refresh through an already running ACP child: read-only
                // discovery RPCs must never spawn the DSH process.
                if state.model_catalog_is_empty() && instance.lock().await.acp.is_some() {
                    if let Err(error) = self.dsh_refresh_model_catalog(&instance, &state).await {
                        tracing::warn!(%error.code, %error.message, "DSH model catalog refresh failed");
                    }
                }
                Ok(json!({
                    "catalog": state.model_catalog_payload(),
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                }))
            }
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

    /// Fetch the DSH model catalog when the in-memory cache is empty (e.g.
    /// right after the Connector restarts and before any session is opened).
    /// ACP only exposes configOptions from session/new; spawn a throwaway
    /// session, read them, then close it again.
    async fn dsh_refresh_model_catalog(
        &self,
        instance: &Arc<Mutex<Instance>>,
        state: &Arc<dsh::DshState>,
    ) -> Result<(), RuntimeFailure> {
        let (client, op_guard) = self.dsh_ensure_acp(instance, state).await?;
        let cwd = instance
            .lock()
            .await
            .config
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| std::env::var("HOME").ok())
            .unwrap_or_else(|| "/tmp".to_string());
        let result = match client.new_session(&cwd, json!({})).await {
            Ok(result) => result,
            Err(error) => {
                drop(op_guard);
                return Err(map_acp_error(&error));
            }
        };
        let options = result.get("configOptions").cloned().unwrap_or(json!([]));
        if !options.as_array().is_some_and(|items| items.is_empty()) {
            state.update_config_options(&options);
        }
        if let Some(external) = result.get("sessionId").and_then(Value::as_str) {
            let _ = client.close_session(external).await;
        }
        drop(op_guard);
        Ok(())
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
        let prompt_blocks = self
            .acp_prompt_input("dsh", params, &session_id, &content)
            .await?;
        let has_content = !prompt_blocks.is_empty();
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
        let mut record = SessionRecord {
            session_id: session_id.clone(),
            external_session_id: external.clone(),
            status: "idle".to_string(),
            selections,
            metadata: json!({
                "cwd": cwd,
                "configOptions": config_options,
                "modes": result.get("modes").cloned().unwrap_or(Value::Null)
            }),
            order_seq: 0,
            run_id: None,
        };
        let created_run_id = if has_content {
            Some(record.start_run())
        } else {
            None
        };
        instance
            .lock()
            .await
            .sessions
            .insert(session_id.clone(), record);
        if has_content {
            let reporter = self.reporter().await;
            let client_for_turn = client.clone();
            let instance_for_turn = instance.clone();
            let state_for_turn = state.clone();
            let external_for_turn = external.clone();
            let session_for_turn = session_id.clone();
            let runtime_id_for_turn = runtime_id.clone();
            let blocks_for_turn = prompt_blocks;
            let message_id_for_turn = client_message_id.clone();
            let run_id_for_turn = created_run_id;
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
                        blocks_for_turn,
                        message_id_for_turn,
                        run_id_for_turn,
                    )
                    .await;
                });
            } else {
                let mut guard = instance_for_turn.lock().await;
                if let Some(record) = guard.sessions.get_mut(&session_for_turn) {
                    record.status = "idle".to_string();
                    record.run_id = None;
                }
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
        let prompt_blocks = self
            .acp_prompt_input("dsh", params, &session_id, &content)
            .await?;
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
        let (external, cwd, send_run_id) = {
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
            let run_id = guard.sessions.get_mut(&session_id).unwrap().start_run();
            (external, cwd, run_id)
        };
        let (client, op_guard) = match self.dsh_ensure_acp(&instance, &state).await {
            Ok(value) => value,
            Err(error) => {
                let mut guard = instance.lock().await;
                if let Some(record) = guard.sessions.get_mut(&session_id) {
                    record.status = "idle".to_string();
                    record.run_id = None;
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
                        record.run_id = None;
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
            let mut guard = instance.lock().await;
            if let Some(record) = guard.sessions.get_mut(&session_id) {
                record.status = "idle".to_string();
                record.run_id = None;
            }
            drop(guard);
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
        let blocks_for_turn = prompt_blocks;
        let message_id_for_turn = client_message_id.clone();
        let run_id_for_turn = Some(send_run_id);
        tokio::spawn(async move {
            finish_dsh_turn(
                client_for_turn,
                instance_for_turn,
                state_for_turn,
                reporter,
                runtime_id_for_turn,
                session_for_turn,
                external_for_turn,
                blocks_for_turn,
                message_id_for_turn,
                run_id_for_turn,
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
        let expected = params.get("expectedRunId").and_then(Value::as_str);
        // The same instance lock covers the target check and the cancel send,
        // so a new run cannot start between them and receive the old stop.
        let mut guard = instance.lock().await;
        let Some(record) = guard.sessions.get(session_id) else {
            return Ok(json!({
                "ok": true,
                "sessionId": session_id,
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            }));
        };
        if !record.matches_run(expected) {
            return Ok(json!({
                "ok": false,
                "code": "run_mismatch",
                "message": "the targeted run is no longer active",
                "sessionId": session_id,
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            }));
        }
        let external = record.external_session_id.clone();
        let active = guard
            .dsh
            .as_ref()
            .is_some_and(|state| state.is_active(&external));
        if active {
            if let Some(client) = guard.acp.clone() {
                let _ = client.cancel(&external).await;
            }
        }
        if let Some(record) = guard.sessions.get_mut(session_id) {
            record.status = "idle".to_string();
            record.run_id = None;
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
            "runId": record.run_id,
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
            if config.is_object() {
                self.remember_runtime_for_archive_sync(&runtime_type, &runtime_id, config)
                    .await;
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
        // Record the target before validating the executable/bridge so archive
        // sync still runs when the conversation process cannot start.
        self.remember_runtime_for_archive_sync(&runtime_type, &runtime_id, &config)
            .await;
        if runtime_type == "dsh" {
            return self.start_dsh(params, &runtime_id, &config).await;
        }
        if runtime_type == "codex" {
            return self.start_codex(&runtime_id, &config).await;
        }
        if runtime_type == antigravity_acp::RUNTIME_TYPE {
            return self.start_antigravity(&runtime_id, &config).await;
        }
        if Self::driver_kind(&runtime_type) == Some(driver::DriverKind::Claude) {
            return self.start_claude(&runtime_id, &config).await;
        }
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let mut guard = instance.lock().await;
        guard.runtime_type = runtime_type.clone();
        guard.config = if config.is_object() {
            config
        } else {
            json!({})
        };
        guard.running = true;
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

    /// Start (or keep) the Antigravity ACP runtime: probe `agy acp`, store
    /// config, register the transcript sync state and start the scan loop.
    async fn start_antigravity(
        &self,
        runtime_id: &str,
        config: &Value,
    ) -> Result<Value, RuntimeFailure> {
        let config = if config.is_object() {
            config.clone()
        } else {
            json!({})
        };
        let probe = antigravity_acp::probe(&config).await;
        if let Some(reason) = probe.reason.clone() {
            return Err(RuntimeFailure::new(
                "runtime_unavailable",
                format!("Antigravity ACP 不可用：{reason}"),
            ));
        }
        let connector_id = self.connector_id.read().await.clone();
        let gemini = antigravity_acp::gemini_dir(&config);
        let instance = self.instance("antigravity-acp", runtime_id).await;
        let already_syncing = {
            let mut guard = instance.lock().await;
            guard.runtime_type = "antigravity-acp".to_string();
            guard.config = config.clone();
            guard.running = true;
            guard.antigravity.is_some()
        };
        if !already_syncing {
            let namespace = format!(
                "{connector_id}:antigravity-acp:{runtime_id}:{}",
                gemini.display()
            );
            let state = Arc::new(antigravity_acp::AgySyncState::new(
                namespace,
                runtime_id.to_string(),
                gemini,
            ));
            instance.lock().await.antigravity = Some(state.clone());
            let reporter = self.reporter.clone();
            tokio::spawn(async move {
                loop {
                    let current_reporter = reporter.read().await.clone();
                    agy_sync_once(&state, current_reporter).await;
                    tokio::time::sleep(DSH_SYNC_INTERVAL).await;
                }
            });
        }
        Ok(json!({
            "runtimeId": runtime_id,
            "runtime": "antigravity-acp",
            "status": "running",
            "phase": {"code": "ready", "message": "Antigravity ACP 已就绪", "retryable": false},
            "instanceId": format!("native-{runtime_id}"),
        }))
    }

    /// Route `antigravity-acp` session RPCs to the ACP driver. Lifecycle and
    /// config RPCs stay in the generic path.
    async fn dispatch_antigravity(
        &self,
        method: &str,
        params: &Value,
    ) -> Option<Result<Value, RuntimeFailure>> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        if runtime_type != antigravity_acp::RUNTIME_TYPE {
            return None;
        }
        match method {
            "runtime.start"
            | "runtime.stop"
            | "runtime.configSchema"
            | "runtime.validateConfig"
            | "runtime.config"
            | "runtime.discover"
            | "runtime.capabilities"
            | "runtime.permissionCatalog"
            | "runtime.commands"
            | "session.commands"
            | "session.capabilities"
            | "session.state"
            | "session.planning.get"
            | "session.planning.execute"
            | "session.planning.operation"
            | "session.goal.get"
            | "session.goal.execute"
            | "session.goal.operation"
            | "session.goal.forget" => return None,
            _ => {}
        }
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let result = match method {
            "runtime.modelCatalog" => {
                // Build the catalog from the live ACP `configOptions` of any
                // connected session in this runtime; never spawn for it.
                let sessions: Vec<Arc<AntigravitySession>> = self
                    .antigravity_sessions
                    .lock()
                    .await
                    .iter()
                    .filter(|((rt, _), _)| rt == &runtime_id)
                    .map(|(_, session)| session.clone())
                    .collect();
                let mut catalog = json!({
                    "catalog": {"runtime": runtime_type, "runtimeId": runtime_id, "revision": 1, "models": []},
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                });
                for session in sessions {
                    let candidate = session.driver.model_catalog(&runtime_id);
                    if candidate["catalog"]["models"]
                        .as_array()
                        .is_some_and(|models| !models.is_empty())
                    {
                        catalog = candidate;
                        break;
                    }
                }
                Ok(catalog)
            }
            "session.discover" => self.antigravity_session_discover(params).await,
            "session.create" => self.antigravity_session_create(params).await,
            "session.send_message" => self.antigravity_session_send(params).await,
            "session.interrupt" => self.antigravity_session_interrupt(params).await,
            "session.close" => self.antigravity_session_close(params).await,
            "session.notices" => self.antigravity_session_notices(params).await,
            "interaction.respond" => self.antigravity_interaction_respond(params).await,
            "session.sync" => self.antigravity_session_sync(params, &instance).await,
            "session.selections.update" => self.antigravity_selections_update(params).await,
            "session.steer" => Err(RuntimeFailure::new(
                "agent_capability_unsupported",
                "这个 Agent 不支持运行中追加指令",
            )),
            _ => return None,
        };
        Some(result)
    }

    async fn stop(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let (dsh_state, codex_runtime, client) = {
            let mut guard = instance.lock().await;
            guard.running = false;
            guard.sessions.clear();
            (guard.dsh.take(), guard.codex.take(), guard.acp.take())
        };
        if let Some(dsh_state) = dsh_state {
            dsh_state.stop().await;
        }
        if let Some(codex_runtime) = codex_runtime {
            codex_runtime.stop().await;
        }
        if let Some(client) = client {
            client.shutdown().await;
        }
        if runtime_type == antigravity_acp::RUNTIME_TYPE {
            self.close_all_antigravity_sessions(&runtime_id).await;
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
        if Self::driver_kind(&runtime_type) == Some(driver::DriverKind::Claude) {
            let instance = self.instance(&runtime_type, &runtime_id).await;
            let config = instance.lock().await.config.clone();
            let configured = config
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty());
            // The real model list lives in the Agentary gateway
            // (`/control/claude-models`), which is the same model list the
            // Claude Desktop bridge serves through `/v1/models`. Prefer the
            // bridge for claude-facing selection ids (claude --model accepts
            // those ids); when the bridge is unavailable, build the catalog
            // from the gateway's enabled models directly; finally fall back
            // to built-in aliases.
            let bridge = claude::discover_bridge_models().await;
            if !bridge.is_empty() {
                models = claude_models_from_bridge(&bridge, configured);
            } else {
                let gateway = claude::discover_gateway_models().await;
                if !gateway.is_empty() {
                    models = claude_models_from_gateway(&gateway, configured);
                } else {
                    models = claude_models(configured);
                }
            }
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
        let permissions: Vec<Value> = if runtime_type == claude::RUNTIME_TYPE {
            claude_protocol::PERMISSION_MODES
                .iter()
                .map(|(mode, label, description, default)| {
                    json!({
                        "id": mode,
                        "selectionId": claude_protocol::permission_selection_id(mode),
                        "displayName": label,
                        "description": description,
                        "default": default,
                        "metadata": {
                            "source": "claude.static-permissions",
                            "enabled": true,
                            "i18n": {
                                "labelKey": format!("dashboard.new.permissionModes.claude.{mode}.label"),
                                "descriptionKey": format!("dashboard.new.permissionModes.claude.{mode}.description"),
                            },
                        },
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        Ok(json!({
            "catalog": {
                "runtime": runtime_type,
                "runtimeId": runtime_id,
                "revision": 1,
                "permissions": permissions
            },
            "runtime": runtime_type,
            "runtimeId": runtime_id
        }))
    }

    async fn session_create(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, _runtime_id) = runtime_identity(params);
        match Self::driver_kind(&runtime_type) {
            Some(driver::DriverKind::Dsh) => self.dsh_session_create(params).await,
            Some(driver::DriverKind::Claude) => self.claude_session_create(params).await,
            Some(driver::DriverKind::AntigravityAcp) => {
                return self.antigravity_session_create(params).await
            }
            _ => Err(RuntimeFailure::new(
                "runtime_unavailable",
                format!("{runtime_type} native session adapter is not available in this build"),
            )),
        }
    }

    async fn session_send_message(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let (runtime_type, runtime_id) = runtime_identity(params);
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| RuntimeFailure::new("invalid_request", "sessionId is required"))?;
        match Self::driver_kind(&runtime_type) {
            Some(driver::DriverKind::Claude) => return self.claude_session_send(params).await,
            Some(driver::DriverKind::Dsh) => {}
            _ => {}
        }
        if runtime_type == "dsh" {
            return self.dsh_session_send_message(params).await;
        }
        let content = params
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let client_message_id = params
            .get("clientMessageId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let prompt_blocks = self
            .acp_prompt_input(&runtime_type, params, session_id, &content)
            .await?;
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let (external, client, send_run_id) = {
            let mut guard = instance.lock().await;
            let record = guard.sessions.get_mut(session_id).ok_or_else(|| {
                RuntimeFailure::new("session_not_found", format!("unknown session {session_id}"))
            })?;
            let run_id = record.start_run();
            let external = record.external_session_id.clone();
            drop(guard);
            let client = match self.acp_client(&instance).await {
                Ok(client) => client,
                Err(error) => {
                    let mut guard = instance.lock().await;
                    if let Some(record) = guard.sessions.get_mut(session_id) {
                        record.status = "idle".to_string();
                        record.run_id = None;
                    }
                    return Err(error);
                }
            };
            (external, client, run_id)
        };
        let reporter = self.reporter().await;
        let client_for_turn = client.clone();
        let instance_for_turn = instance.clone();
        let session_for_turn = session_id.to_string();
        let external_for_turn = external.clone();
        let blocks_for_turn = prompt_blocks;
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
                blocks_for_turn,
                client_message_id_for_turn,
                Some(send_run_id),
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
        let record = guard
            .sessions
            .get(session_id)
            .ok_or_else(|| RuntimeFailure::new("session_not_found", "session not found"))?;
        let external = record.external_session_id.clone();
        let expected = params.get("expectedRunId").and_then(Value::as_str);
        if !record.matches_run(expected) {
            // Do not mutate the record: a mismatched stop must not make a
            // newer running session idle.
            return Ok(json!({
                "ok": false,
                "code": "run_mismatch",
                "message": "the targeted run is no longer active",
                "sessionId": session_id,
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            }));
        }
        if Self::driver_kind(&runtime_type) == Some(driver::DriverKind::Claude) {
            drop(guard);
            return self.claude_session_interrupt(params).await;
        } else if let Some(client) = guard.acp.clone() {
            let _ = client.cancel(&external).await;
        }
        if let Some(record) = guard.sessions.get_mut(session_id) {
            record.status = "idle".to_string();
            record.run_id = None;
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
        if Self::driver_kind(&runtime_type) == Some(driver::DriverKind::Claude) {
            let has_record = {
                let instance = self.instance(&runtime_type, &runtime_id).await;
                let guard = instance.lock().await;
                guard.sessions.contains_key(session_id)
            };
            if !has_record {
                if let Some(external) = params
                    .get("externalSessionId")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                {
                    // A Claude transcript on disk is a real session even when
                    // the Connector has no in-memory record for it yet.
                    let _ = self
                        .hydrate_claude_record(&runtime_id, session_id, external, params)
                        .await;
                }
            }
        }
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
                "runId": record.run_id,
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
        if Self::driver_kind(&runtime_type) == Some(driver::DriverKind::Claude) {
            let has_record = {
                let instance = self.instance(&runtime_type, &runtime_id).await;
                let guard = instance.lock().await;
                guard.sessions.contains_key(session_id)
            };
            if !has_record {
                if let Some(external) = params
                    .get("externalSessionId")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                {
                    self.hydrate_claude_record(&runtime_id, session_id, external, params)
                        .await?;
                }
            }
        }
        let instance = self.instance(&runtime_type, &runtime_id).await;
        let mut guard = instance.lock().await;
        let Some(record) = guard.sessions.get_mut(session_id) else {
            return Err(RuntimeFailure::new(
                "session_not_found",
                "session not found",
            ));
        };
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
        let (model_selection, permission_selection) = (
            record.selections.get("model").cloned(),
            record.selections.get("permission").cloned(),
        );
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
            "runId": record.run_id,
            "selections": selections_map,
            "statusReason": null,
            "error": null,
            "metadata": record.metadata,
        });
        drop(guard);
        if Self::driver_kind(&runtime_type) == Some(driver::DriverKind::Claude) {
            self.apply_claude_selection(
                &runtime_id,
                session_id,
                model_selection.as_deref(),
                permission_selection.as_deref(),
            )
            .await?;
        }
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
        if let Some(record) = guard.sessions.remove(session_id) {
            if Self::driver_kind(&runtime_type) == Some(driver::DriverKind::Claude) {
                let external = record.external_session_id.clone();
                drop(guard);
                self.close_claude_session(&runtime_id, session_id, &external)
                    .await;
                return Ok(json!({
                    "sessionId": session_id,
                    "ownerGeneration": params.get("ownerGeneration").cloned().unwrap_or(json!(1)),
                    "phase": "closed",
                    "runtime": runtime_type,
                    "runtimeId": runtime_id,
                }));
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
    blocks: Vec<Value>,
    client_message_id: Option<String>,
    run_id: Option<String>,
) {
    let mut binding = json!({
        "sessionId": session_id,
        "runtime": runtime_type,
        "runtimeId": runtime_id,
        "externalSessionId": external_session_id,
    });
    if let Some(run_id) = &run_id {
        binding["runId"] = json!(run_id);
    }
    if let Some(reporter) = reporter.as_ref() {
        let mut running = binding.clone();
        running["status"] = json!("running");
        // Enqueue only: delivery runs on its own worker, so a slow Server does
        // not delay prompt start, while the queue preserves ordering.
        let _ = reporter.notify("session.state.updated", running).await;
    }
    let result = client
        .prompt_blocks(&external_session_id, blocks, client_message_id.as_deref())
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
        if record.run_id == run_id {
            record.status = if ok { "idle" } else { "error" }.to_string();
            record.run_id = None;
        }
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
    if raw.contains("already active") || raw.contains("already owned by an active write handle") {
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

/// Reconcile App messages delivered into the desktop CLI's peer inbox with
/// the transcript: the desktop CLI (2.1.35x) may write the peer user row as
/// an isMeta envelope row outside the projected chain, or re-anchor the
/// branch so the App message never shows up in the phone timeline. While the
/// row is not visible in the transcript, splice a synthetic user row in so
/// projection and title calculation keep the message; retire the synthetic
/// row as soon as the CLI's own row with the same text appears (or after the
/// reply has been projected once from the spliced state).
async fn apply_pending_peer_rows(state: &Arc<claude::ClaudeSyncState>) {
    let pending: Vec<(String, Vec<claude::PendingPeerUser>)> = state
        .pending_peer
        .lock()
        .unwrap()
        .iter()
        .map(|(external, entries)| (external.clone(), entries.clone()))
        .collect();
    if pending.is_empty() {
        return;
    }
    let home = state.home.clone();
    for (external, entries) in pending {
        let home = home.clone();
        let external_for_scan = external.clone();
        // (entry, Some(line) written to the transcript, None = only update)
        let outcome: Option<Vec<(claude::PendingPeerUser, Option<String>)>> =
            tokio::task::spawn_blocking(move || {
                let starting = entries.clone();
                let path = claude::find_transcript(&home, &external_for_scan)?;
                let mut next: Vec<(claude::PendingPeerUser, Option<String>)> = Vec::new();
                for (index, original) in entries.into_iter().enumerate() {
                    let mut entry = original.clone();
                    match claude::pending_peer_state(&path, &entry) {
                        claude::PendingPeerState::RowWritten => {
                            // The CLI wrote its own row with the text. While
                            // a synthetic row from an earlier pass is inside,
                            // the boundary scan (when it ran) carried the
                            // entry into the new conversation; otherwise the
                            // fingerprint change makes this scan project it.
                            let carried = original.injected_iters > 0
                                && starting
                                    .get(index + 1)
                                    .is_some_and(|later| later.injected_iters == 0);
                            if carried {
                                next.push((entry, None));
                            }
                        }
                        claude::PendingPeerState::ReplyWithoutRow => {
                            if entry.injected_iters == 0 {
                                let row = claude::inject_pending_peer_row(
                                    &path,
                                    &entry,
                                    claude::PendingPeerState::ReplyWithoutRow,
                                );
                                entry.injected_iters = 1;
                                entry.saw_reply = true;
                                next.push((entry, row));
                            } else {
                                entry.saw_reply = true;
                                next.push((entry, None));
                            }
                        }
                        claude::PendingPeerState::Pending => {
                            if entry.injected_iters == 0 {
                                let row = claude::inject_pending_peer_row(
                                    &path,
                                    &entry,
                                    claude::PendingPeerState::Pending,
                                );
                                entry.injected_iters = 1;
                                next.push((entry, row));
                            } else {
                                next.push((entry, None));
                            }
                        }
                    }
                }
                Some(next)
            })
            .await
            .ok()
            .flatten();
        if let Some(next) = outcome {
            let mut guard = state.pending_peer.lock().unwrap();
            if next.is_empty() {
                guard.remove(&external);
            } else {
                guard.insert(external, next.into_iter().map(|(entry, _)| entry).collect());
            }
        }
    }
}

/// One round of the periodic Claude transcript sync: scan `~/.claude/projects`
/// and publish metadata/inventory/timeline for every session.
async fn claude_sync_once(state: &Arc<claude::ClaudeSyncState>, reporter: Option<IngestReporter>) {
    let Some(reporter) = reporter else {
        return;
    };
    apply_pending_peer_rows(state).await;
    let scan_state = state.clone();
    let scan =
        match tokio::task::spawn_blocking(move || claude::scan_sessions(&scan_state.home)).await {
            Ok(sessions) => sessions,
            Err(error) => {
                tracing::warn!(%error, "claude transcript scan failed");
                return;
            }
        };
    // Mirror App-created transcripts into the Claude desktop's CCD session
    // store (see `claude::apply_desktop_sync`): without a record there the
    // phone-started conversation never shows in the desktop sidebar.
    {
        let home = state.home.clone();
        let sessions = scan.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let Some(root) = claude::desktop_sessions_root(&home) else {
                return;
            };
            let index = claude::scan_desktop_index(&root);
            let (removed, written) = claude::apply_desktop_sync(&root, &sessions, &index);
            if removed > 0 || written > 0 {
                tracing::info!(removed, written, "claude desktop session records synced");
            }
        })
        .await;
    }
    let now = crate::time::utc_now();
    let mut notifications: Vec<Value> = Vec::new();
    let mut inventory: Vec<Value> = Vec::new();
    let mut changed: Vec<(String, String)> = Vec::new();
    for session in &scan {
        let platform = claude::platform_session_id(&state.namespace, &session.external_id);
        let last_iso = dsh::millis_iso(session.last_activity_ms.max(session.created_at_ms));
        let created_iso = dsh::millis_iso(session.created_at_ms);
        let meta = json!({
            "runtime": "claude",
            "runtimeId": state.runtime_id,
            "sessionId": platform,
            "externalSessionId": session.external_id,
            "title": session.title,
            "cwd": session.cwd,
            "orderingTime": created_iso,
            "lastActivityAt": last_iso,
            "sourceObservedAt": last_iso,
            "sourceState": {
                "availability": "available",
                "reason": "claude.local_sessions",
                "observedAt": now,
                "observationOrigin": "inventory"
            },
            "metadata": {
                "source": "claude.transcripts",
                "hidden": false,
                "local_state": "active",
                "subagent": false
            }
        });
        let previous = state
            .published
            .lock()
            .unwrap()
            .get(&session.external_id)
            .cloned();
        let transcript_changed = previous.as_deref() != Some(session.fingerprint.as_str());
        if transcript_changed {
            notifications.push(json!({"method": "session.meta.upsert", "params": meta}));
            changed.push((platform.clone(), session.external_id.clone()));
        }
        // Claude Code writes the transcript while a turn is running. Derive
        // "running" from a transcript change observed since the last scan, and
        // fall back to "idle" once a scan sees no change. On the first scan
        // after startup, only a very recently written transcript counts as
        // running so a restart doesn't mark every session busy.
        let seen_before = previous.is_some();
        let fresh_startup_activity = !seen_before
            && session
                .log_path
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|changed| changed.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| {
                    let modified = duration.as_millis() as i64;
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|value| value.as_millis() as i64)
                        .unwrap_or(modified);
                    now_ms.saturating_sub(modified) <= 120_000
                })
                .unwrap_or(false);
        let derived_status = if (transcript_changed && seen_before) || fresh_startup_activity {
            "running"
        } else {
            "idle"
        };
        let previous_status = state
            .last_status
            .lock()
            .unwrap()
            .get(&session.external_id)
            .cloned();
        if previous_status.as_deref() != Some(derived_status) {
            state
                .last_status
                .lock()
                .unwrap()
                .insert(session.external_id.clone(), derived_status.to_string());
            notifications.push(json!({
                "method": "session.state.updated",
                "params": {
                    "sessionId": platform,
                    "externalSessionId": session.external_id,
                    "runtime": "claude",
                    "runtimeId": state.runtime_id,
                    "status": derived_status,
                }
            }));
        }
        inventory.push(json!({
            "sessionId": platform,
            "externalSessionId": session.external_id,
            "runtime": "claude",
            "runtimeId": state.runtime_id,
            "sourceState": {
                "availability": "available",
                "reason": "claude.local_sessions",
                "observedAt": now,
                "observationOrigin": "inventory"
            }
        }));
    }
    notifications.push(json!({
        "method": "session.inventory.begin",
        "params": {"runtime": "claude", "runtimeId": state.runtime_id},
    }));
    notifications.push(json!({
        "method": "session.inventory.complete",
        "params": {
            "runtime": "claude",
            "runtimeId": state.runtime_id,
            "complete": true,
            "sessions": inventory,
        },
    }));
    let _ = post_dsh_notifications(&reporter, &notifications).await;
    // Publish timelines for the sessions whose transcript changed.
    for (platform, external) in changed {
        let Some(session) = scan.iter().find(|s| s.external_id == external) else {
            continue;
        };
        let ext = external.clone();
        let plat = platform.clone();
        let path = session.log_path.clone();
        let items =
            match tokio::task::spawn_blocking(move || claude::project_history(&ext, &plat, &path))
                .await
            {
                Ok(Ok(items)) => items,
                Ok(Err(error)) => {
                    tracing::warn!(%error, "claude history projection failed");
                    continue;
                }
                Err(error) => {
                    tracing::warn!(%error, "claude history projection panicked");
                    continue;
                }
            };
        if items.is_empty() {
            continue;
        }
        let source_observed = items.iter().rev().find_map(|item| item.updated_at.clone());
        let items: Vec<Value> = items
            .into_iter()
            .map(|item| item.to_json(&platform, "claude", &external, &item.id))
            .collect();
        let params = json!({
            "sessionId": platform,
            "externalSessionId": external,
            "runtime": "claude",
            "runtimeId": state.runtime_id,
            "complete": true,
            "items": items,
            "sourceObservedAt": source_observed,
        });
        let _ = reporter.notify("timeline.sync", params).await;
    }
    {
        let mut published = state.published.lock().unwrap();
        for session in &scan {
            published.insert(session.external_id.clone(), session.fingerprint.clone());
        }
    }
    // Sessions seen in a previous scan (persisted across Connector restarts)
    // but gone from the local transcript directory now (deleted on this
    // machine) must stop showing on phones: report them as `missing` once so
    // the Server archives the row.
    let present: HashSet<String> = scan
        .iter()
        .map(|session| session.external_id.clone())
        .collect();
    let seen_before = state.load_seen();
    let gone: Vec<String> = seen_before.difference(&present).cloned().collect();
    if !gone.is_empty() {
        let mut missing: Vec<Value> = Vec::new();
        for external_id in &gone {
            let platform = claude::platform_session_id(&state.namespace, external_id);
            missing.push(json!({
                "method": "session.meta.upsert",
                "params": {
                    "runtime": "claude",
                    "runtimeId": state.runtime_id,
                    "sessionId": platform,
                    "externalSessionId": external_id,
                    "sourceState": {
                        "availability": "missing",
                        "reason": "claude.transcript missing",
                        "observedAt": now,
                        "observationOrigin": "inventory"
                    },
                    "metadata": {
                        "source": "claude.transcripts",
                        "hidden": true,
                        "local_state": "deleted",
                        "subagent": false
                    }
                }
            }));
        }
        let _ = post_dsh_notifications(&reporter, &missing).await;
        let mut published = state.published.lock().unwrap();
        let mut status = state.last_status.lock().unwrap();
        for external_id in &gone {
            published.remove(external_id);
            status.remove(external_id);
        }
    }
    state.save_seen(&present);
}

/// One round of the periodic agy transcript sync: scan
/// `<gemini_dir>/antigravity-cli/brain` and publish meta/inventory/timeline.
async fn agy_sync_once(
    state: &Arc<antigravity_acp::AgySyncState>,
    reporter: Option<IngestReporter>,
) {
    let Some(reporter) = reporter else {
        return;
    };
    let scan_state = state.clone();
    let scan = match tokio::task::spawn_blocking(move || {
        antigravity_acp::scan_sessions(&scan_state.gemini_dir)
    })
    .await
    {
        Ok(sessions) => sessions,
        Err(error) => {
            tracing::warn!(%error, "agy transcript scan failed");
            return;
        }
    };
    let now = crate::time::utc_now();
    let mut notifications: Vec<Value> = Vec::new();
    let mut inventory: Vec<Value> = Vec::new();
    let mut changed: Vec<(String, String, PathBuf)> = Vec::new();
    for session in &scan {
        let platform = antigravity_acp::platform_session_id(&state.namespace, &session.external_id);
        let last_iso = dsh::millis_iso(session.last_activity_ms.max(session.created_at_ms));
        let created_iso = dsh::millis_iso(session.created_at_ms);
        let meta = json!({
            "runtime": antigravity_acp::RUNTIME_TYPE,
            "runtimeId": state.runtime_id,
            "sessionId": platform,
            "externalSessionId": session.external_id,
            "title": session.title,
            "cwd": Value::Null,
            "orderingTime": created_iso,
            "lastActivityAt": last_iso,
            "sourceObservedAt": last_iso,
            "sourceState": {
                "availability": "available",
                "reason": "antigravity.local_conversations",
                "observedAt": now,
                "observationOrigin": "inventory"
            },
            "metadata": {
                "source": "antigravity.transcripts",
                "hidden": false,
                "local_state": "active",
                "subagent": false
            }
        });
        let previous = state
            .published
            .lock()
            .unwrap()
            .get(&session.external_id)
            .cloned();
        if previous.as_deref() != Some(session.fingerprint.as_str()) {
            notifications.push(json!({"method": "session.meta.upsert", "params": meta}));
            changed.push((
                platform.clone(),
                session.external_id.clone(),
                session.log_path.clone(),
            ));
        }
        inventory.push(json!({
            "sessionId": platform,
            "externalSessionId": session.external_id,
            "runtime": antigravity_acp::RUNTIME_TYPE,
            "runtimeId": state.runtime_id,
            "sourceState": {
                "availability": "available",
                "reason": "antigravity.local_conversations",
                "observedAt": now,
                "observationOrigin": "inventory"
            }
        }));
    }
    notifications.push(json!({
        "method": "session.inventory.begin",
        "params": {"runtime": antigravity_acp::RUNTIME_TYPE, "runtimeId": state.runtime_id},
    }));
    notifications.push(json!({
        "method": "session.inventory.complete",
        "params": {
            "runtime": antigravity_acp::RUNTIME_TYPE,
            "runtimeId": state.runtime_id,
            "complete": true,
            "sessions": inventory,
        },
    }));
    let _ = post_dsh_notifications(&reporter, &notifications).await;
    for (platform, external, path) in changed {
        let ext = external.clone();
        let items = match tokio::task::spawn_blocking(move || {
            antigravity_acp::project_history(&ext, &path)
        })
        .await
        {
            Ok(Ok(items)) => items,
            _ => continue,
        };
        if items.is_empty() {
            continue;
        }
        let source_observed = items.iter().rev().find_map(|item| item.updated_at.clone());
        let items: Vec<Value> = items
            .into_iter()
            .map(|item| {
                item.to_json(
                    &platform,
                    antigravity_acp::RUNTIME_TYPE,
                    &external,
                    &item.id,
                )
            })
            .collect();
        let params = json!({
            "sessionId": platform,
            "externalSessionId": external,
            "runtime": antigravity_acp::RUNTIME_TYPE,
            "runtimeId": state.runtime_id,
            "complete": true,
            "items": items,
            "sourceObservedAt": source_observed,
        });
        let _ = reporter.notify("timeline.sync", params).await;
    }
    {
        let mut published = state.published.lock().unwrap();
        for session in &scan {
            published.insert(session.external_id.clone(), session.fingerprint.clone());
        }
    }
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
                    run_id: None,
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
    let fingerprint = metadata.as_ref().map(|metadata| {
        let len = metadata.len();
        let mtime = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        format!("{len}:{mtime}")
    });
    // Resume from the saved event cursor when the log was only appended to.
    // Any other fingerprint (rewrite, rotation) falls back to a full
    // projection. While a prompt is still running its live items are not in
    // the log yet, so only the turn-end calibration runs.
    if state.is_prompting(external_id) {
        return Ok(());
    }
    // Live ACP items are transient: the next history sync is a complete
    // calibration that replaces them with the authoritative log projection.
    let live_pending = state.live_items_pending(external_id);
    let resume = if live_pending {
        None
    } else {
        let len = metadata
            .as_ref()
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        let mtime_ns = metadata
            .as_ref()
            .and_then(|metadata| metadata.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        state.history_resume(external_id, len, mtime_ns)
    };
    let (start_event, base_order, full) = match resume {
        Some((next_event, order_seq)) => (next_event, order_seq, false),
        None => (0, 0, true),
    };
    let path = log_path.clone();
    let external = external_id.to_string();
    let platform = platform_id.to_string();
    let projected = tokio::task::spawn_blocking(move || {
        dsh::project_history_from(&external, &platform, &path, start_event, base_order)
    })
    .await
    .map_err(|error| {
        RuntimeFailure::new("runtime_unavailable", format!("DSH 历史读取失败：{error}"))
    })?;
    let projected = projected.map_err(|message| {
        RuntimeFailure::new(
            "runtime_unavailable",
            format!("DSH 历史解析失败：{message}"),
        )
    })?;
    let items = projected.items;
    if items.is_empty() && !full {
        // Nothing new was appended (the log grew by non-projected events).
        if let Some(fingerprint) = fingerprint {
            state.set_history_offset(
                external_id,
                &fingerprint,
                projected.next_event,
                projected.max_order,
            );
        }
        return Ok(());
    }
    let max_order = projected.max_order;
    let source_observed = items.iter().rev().find_map(|item| {
        item.get("updatedAt")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    let params = if full {
        json!({
            "sessionId": platform_id,
            "externalSessionId": external_id,
            "runtime": "dsh",
            "runtimeId": runtime_id,
            "complete": true,
            "items": items,
            "sourceObservedAt": source_observed,
        })
    } else {
        // Incremental append: publish only the new items and let the Server
        // merge them without resetting the timeline.
        json!({
            "sessionId": platform_id,
            "externalSessionId": external_id,
            "runtime": "dsh",
            "runtimeId": runtime_id,
            "complete": false,
            "items": items,
            "sourceObservedAt": source_observed,
        })
    };
    reporter
        .notify("timeline.sync", params)
        .await
        .map_err(|error| RuntimeFailure::new("runtime_unavailable", error.to_string()))?;
    if let Some(fingerprint) = fingerprint {
        state.set_history_marker(external_id, &fingerprint);
        state.set_history_offset(external_id, &fingerprint, projected.next_event, max_order);
    }
    if full {
        state.clear_live_items(external_id);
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

#[derive(Default)]
struct DshLiveTurn {
    /// Stable timeline item id of the assistant message currently streaming.
    message_item_id: Option<String>,
    /// Current `orderSeq` of the streaming assistant item.
    order_seq: i64,
    revision: i64,
    text: String,
    /// Tool call id → (last status, orderSeq) so updates keep their slot.
    tools: HashMap<String, (String, i64)>,
    wrote_message: bool,
}

impl DshLiveTurn {
    fn next_message_item_id(&self, external_session_id: &str) -> String {
        dsh::item_id(
            external_session_id,
            "live",
            &format!("message:{}", uuid::Uuid::new_v4()),
        )
    }
}

const LIVE_PROJECTION_INTERVAL: Duration = Duration::from_millis(150);

/// Convert one drained batch of ACP `session/update` payloads into Server
/// `timeline.itemUpsert` notifications for a DSH turn.
#[allow(clippy::too_many_arguments)]
async fn project_dsh_live_updates(
    instance: &Arc<Mutex<Instance>>,
    reporter: &Option<IngestReporter>,
    session_id: &str,
    external_session_id: &str,
    runtime_id: &str,
    live: &mut DshLiveTurn,
    updates: &[Value],
) {
    let notifications = build_dsh_live_notifications(
        instance,
        session_id,
        external_session_id,
        runtime_id,
        live,
        updates,
    )
    .await;
    let Some(reporter) = reporter.as_ref() else {
        return;
    };
    if !notifications.is_empty() {
        if let Err(error) = reporter.notify_many(&notifications).await {
            tracing::warn!(%error, "DSH live timeline notifications failed");
        }
    }
}

async fn build_dsh_live_notifications(
    instance: &Arc<Mutex<Instance>>,
    session_id: &str,
    external_session_id: &str,
    runtime_id: &str,
    live: &mut DshLiveTurn,
    updates: &[Value],
) -> Vec<Value> {
    let mut notifications: Vec<Value> = Vec::new();
    for update in updates {
        let kind = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or("");
        match kind {
            "agent_message_chunk" | "agent_message" => {
                let Some(chunk) = update
                    .get("content")
                    .and_then(|value| value.get("text"))
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                else {
                    continue;
                };
                let item_id = if let Some(id) = live.message_item_id.clone() {
                    id
                } else {
                    let id = live.next_message_item_id(external_session_id);
                    live.message_item_id = Some(id.clone());
                    let mut guard = instance.lock().await;
                    if let Some(record) = guard.sessions.get_mut(session_id) {
                        record.order_seq += 1;
                        live.order_seq = record.order_seq;
                    }
                    live.revision = 1;
                    id
                };
                live.text.push_str(chunk);
                live.wrote_message = true;
                live.revision += 1;
                let now = crate::time::utc_now();
                let content = json!({"kind": "markdown", "format": "markdown", "text": live.text});
                let digest = content_hash_text(&live.text);
                notifications.push(json!({
                    "method": "timeline.itemUpsert",
                    "params": {
                        "sessionId": session_id,
                        "runtime": "dsh",
                        "runtimeId": runtime_id,
                        "externalSessionId": external_session_id,
                        "item": {
                            "id": item_id,
                            "sessionId": session_id,
                            "type": "message",
                            "status": "done",
                            "role": "assistant",
                            "content": content,
                            "source": {
                                "runtime": "dsh",
                                "sessionId": external_session_id,
                                "itemId": item_id,
                                "itemType": "assistant/live",
                                "seq": 0,
                                "lastSeq": 0,
                                "streaming": true,
                            },
                            "orderSeq": live.order_seq,
                            "revision": live.revision,
                            "contentHash": digest,
                            "createdAt": now,
                            "updatedAt": now,
                        }
                    }
                }));
            }
            "tool_call" | "tool_call_update" => {
                let Some(tool_call_id) = update
                    .get("toolCallId")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                else {
                    continue;
                };
                let status = update
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("in_progress");
                let existing = live.tools.get(tool_call_id).cloned();
                if let Some((previous_status, _)) = &existing {
                    if previous_status == status {
                        continue;
                    }
                }
                let order_seq = match &existing {
                    Some((_, order)) => *order,
                    None => {
                        let mut guard = instance.lock().await;
                        let next = guard
                            .sessions
                            .get_mut(session_id)
                            .map(|record| {
                                record.order_seq += 1;
                                record.order_seq
                            })
                            .unwrap_or(0);
                        next
                    }
                };
                live.tools
                    .insert(tool_call_id.to_string(), (status.to_string(), order_seq));
                let title = update.get("title").and_then(Value::as_str);
                let tool_kind = update.get("kind").and_then(Value::as_str);
                let item_id = dsh::item_id(external_session_id, "tool", tool_call_id);
                let now = crate::time::utc_now();
                let content = json!({
                    "kind": "tool",
                    "toolCallId": tool_call_id,
                    "title": title,
                    "toolKind": tool_kind,
                    "status": status,
                    "input": update.get("rawInput").cloned().unwrap_or(Value::Null),
                    "output": update.get("rawOutput").cloned().unwrap_or(Value::Null),
                });
                let digest = content_hash_text(&content.to_string());
                notifications.push(json!({
                    "method": "timeline.itemUpsert",
                    "params": {
                        "sessionId": session_id,
                        "runtime": "dsh",
                        "runtimeId": runtime_id,
                        "externalSessionId": external_session_id,
                        "item": {
                            "id": item_id,
                            "sessionId": session_id,
                            "type": "tool",
                            "status": status,
                            "role": null,
                            "content": content,
                            "source": {
                                "runtime": "dsh",
                                "sessionId": external_session_id,
                                "itemId": item_id,
                                "itemType": "tool/live",
                                "seq": 0,
                                "lastSeq": 0,
                            },
                            "orderSeq": order_seq,
                            "revision": 1,
                            "contentHash": digest,
                            "createdAt": now,
                            "updatedAt": now,
                        }
                    }
                }));
            }
            "agent_thought_chunk" => {
                // Reasoning deltas stay out of the durable timeline; the
                // final history projection keeps only user/assistant text.
            }
            _ => {}
        }
    }
    notifications
}

fn content_hash_text(text: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(text.as_bytes()))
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
    blocks: Vec<Value>,
    client_message_id: Option<String>,
    run_id: Option<String>,
) {
    let mut binding = json!({
        "sessionId": session_id,
        "runtime": "dsh",
        "runtimeId": runtime_id,
        "externalSessionId": external_session_id,
    });
    if let Some(run_id) = &run_id {
        binding["runId"] = json!(run_id);
    }
    if let Some(reporter) = reporter.as_ref() {
        let mut running = binding.clone();
        running["status"] = json!("running");
        // Enqueue only: delivery runs on its own worker, so a slow Server does
        // not delay prompt start, while the queue preserves ordering.
        let _ = reporter.notify("session.state.updated", running).await;
    }
    let mut live = DshLiveTurn::default();
    let result = {
        let prompt_future =
            client.prompt_blocks(&external_session_id, blocks, client_message_id.as_deref());
        tokio::pin!(prompt_future);
        // Consume ACP session/update payloads while the prompt is still
        // running so the phone sees streaming text and tool activity instead
        // of nothing until the turn finishes.
        let mut poll = tokio::time::interval(LIVE_PROJECTION_INTERVAL);
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                result = &mut prompt_future => break result,
                _ = poll.tick() => {
                    let updates = client.take_updates(&external_session_id).await;
                    if !updates.is_empty() {
                        project_dsh_live_updates(
                            &instance,
                            &reporter,
                            &session_id,
                            &external_session_id,
                            &runtime_id,
                            &mut live,
                            &updates,
                        )
                        .await;
                    }
                }
            }
        }
    };
    // Flush whatever arrived between the last poll and the prompt response.
    let tail = client.take_updates(&external_session_id).await;
    if !tail.is_empty() {
        project_dsh_live_updates(
            &instance,
            &reporter,
            &session_id,
            &external_session_id,
            &runtime_id,
            &mut live,
            &tail,
        )
        .await;
    }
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
            if record.run_id == run_id {
                record.status = if ok { "idle" } else { "error" }.to_string();
                record.run_id = None;
            }
        }
    }
    state.end_prompt(&external_session_id);
    if live.wrote_message || !live.tools.is_empty() {
        // The turn wrote transient live items; the turn-end history sync is a
        // complete calibration that replaces them with the log projection.
        state.mark_live_items(&external_session_id);
    }
    schedule_dsh_idle_shutdown(instance.clone(), state.clone(), DSH_IDLE_TIMEOUT).await;
    if let Some(reporter) = reporter.as_ref() {
        let mut updated = binding.clone();
        updated["status"] = json!(if ok { "idle" } else { "error" });
        let mut ended = binding;
        ended["outcome"] = json!(outcome);
        if let Some(message_id) = client_message_id {
            ended["sourceEventId"] = json!(format!("{session_id}:{message_id}:turnEnd"));
        }
        // End-of-turn state is published before the history resync so the
        // phone stops showing "running" even while the snapshot upload lags.
        let notifications = [
            json!({"method": "session.state.updated", "params": updated}),
            json!({"method": "session.turnEnded", "params": ended}),
        ];
        if let Err(error) = reporter.notify_many(&notifications).await {
            tracing::warn!(%error, "DSH turn notifications failed");
        }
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
    }
}

/// Built-in Claude Code model aliases offered to the client when the runtime
/// config has no explicit `model`. `claude --model` accepts both the aliases
/// and full model names; the configured value (when present) is listed first.
const CLAUDE_MODEL_ALIASES: &[&str] = &["opus", "sonnet", "haiku", "fable"];

/// Convert ACP-style prompt blocks into Claude CLI stream-json user content
/// blocks. Images stay inline (base64 `image` source); other attachments
/// become a text note with their local path.
pub(crate) fn claude_user_blocks(blocks: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    out.push(json!({"type": "text", "text": text}));
                }
            }
            Some("image") => {
                if let (Some(data), Some(media_type)) = (
                    block.get("data").and_then(Value::as_str),
                    block
                        .get("mimeType")
                        .or_else(|| block.get("mediaType"))
                        .and_then(Value::as_str),
                ) {
                    out.push(json!({
                        "type": "image",
                        "source": {"type": "base64", "media_type": media_type, "data": data},
                    }));
                }
            }
            Some("resource_link") => {
                let name = block
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("attachment");
                let uri = block.get("uri").and_then(Value::as_str).unwrap_or("");
                out.push(json!({
                    "type": "text",
                    "text": format!("[Attached file: {name}] {uri}"),
                }));
            }
            _ => {}
        }
    }
    out
}

/// Reasoning-effort choices for a Claude model, mirroring what `claude
/// --effort` accepts. Each item's selectionId encodes both the model and the
/// reasoning level (`<model>|<level>`) so the client's single "model" selection
/// carries both; the connector splits it back in `finish_claude_turn`.
const CLAUDE_EFFORT_SENTINEL: &str = "effort";
const CLAUDE_EFFORT_LEVELS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

/// Split a client selection id (`<model>` or `<model>|effort:<level>`) into
/// `(model, Option<effort>)`. Unknown shapes return `(raw, None)`.
pub(crate) fn split_claude_selection(selection: &str) -> (String, Option<String>) {
    match selection.rsplit_once('|') {
        Some((model, tail)) => match tail.strip_prefix("effort:") {
            Some(level) if !level.is_empty() && !model.is_empty() => {
                (model.to_string(), Some(level.to_string()))
            }
            _ => (selection.to_string(), None),
        },
        None => (selection.to_string(), None),
    }
}

/// Build one model selection id for `(model, effort)`. The plain model id is
/// kept for `effort == None` so existing sessions keep working.
fn claude_model_selection_id(model: &str, effort: Option<&str>) -> String {
    match effort {
        Some(level) if !level.is_empty() => {
            format!("{model}|{}:{level}", CLAUDE_EFFORT_SENTINEL)
        }
        _ => model.to_string(),
    }
}

fn claude_reasoning_items(model: &str) -> Vec<Value> {
    CLAUDE_EFFORT_LEVELS
        .iter()
        .enumerate()
        .map(|(index, level)| {
            json!({
                "id": *level,
                "selectionId": claude_model_selection_id(model, Some(level)),
                "fullModelId": model,
                "displayName": *level,
                "description": Value::Null,
                "default": index == 2, // "high"
                "metadata": {"enabled": true, "source": "claude.effort"}
            })
        })
        .collect()
}

fn claude_model_entry(model: &str, display: &str, default: bool, source: &str) -> Value {
    json!({
        "id": model,
        "displayName": display,
        "selectionId": Value::Null,
        "default": default,
        "reasoningItems": claude_reasoning_items(model),
        "group": null,
        "metadata": {"enabled": true, "source": source},
    })
}

fn claude_models(configured: Option<&str>) -> Vec<Value> {
    let mut seen: Vec<String> = Vec::new();
    if let Some(model) = configured {
        seen.push(model.to_string());
    }
    for alias in CLAUDE_MODEL_ALIASES {
        if !seen.iter().any(|value| value == alias) {
            seen.push((*alias).to_string());
        }
    }
    seen.iter()
        .enumerate()
        .map(|(index, model)| claude_model_entry(model, model, index == 0, "claude.aliases"))
        .collect()
}

/// Model catalog derived from the local Claude Desktop gateway bridge: each
/// entry keeps the bridge's Claude-facing id (`claude-opus-5-6`, …) and shows
/// its human label (`渠道 · 真实模型名`) as the display name.
fn claude_models_from_bridge(bridge: &[(String, String)], configured: Option<&str>) -> Vec<Value> {
    let mut ordered: Vec<(String, String)> = Vec::new();
    if let Some(model) = configured {
        let name = bridge
            .iter()
            .find(|(id, _)| id == model)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| model.to_string());
        ordered.push((model.to_string(), name));
    }
    for (id, name) in bridge {
        if !ordered.iter().any(|(existing, _)| existing == id) {
            ordered.push((id.clone(), name.clone()));
        }
    }
    ordered
        .iter()
        .enumerate()
        .map(|(index, (id, name))| claude_model_entry(id, name, index == 0, "claude.bridge.models"))
        .collect()
}

/// Model catalog derived directly from the Agentary gateway when the local
/// Claude Desktop bridge is not serving `/v1/models`. Gateway ids
/// (`channel/model`) become the display-name suffix so the picker still
/// shows which channel serves each model.
fn claude_models_from_gateway(
    gateway: &[(String, String)],
    configured: Option<&str>,
) -> Vec<Value> {
    let mut ordered: Vec<(String, String)> = Vec::new();
    if let Some(model) = configured {
        let name = gateway
            .iter()
            .find(|(id, _)| id == model)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| model.to_string());
        ordered.push((model.to_string(), name));
    }
    for (id, name) in gateway {
        if !ordered.iter().any(|(existing, _)| existing == id) {
            ordered.push((id.clone(), name.clone()));
        }
    }
    ordered
        .iter()
        .enumerate()
        .map(|(index, (id, name))| {
            claude_model_entry(id, name, index == 0, "agentary.gateway.models")
        })
        .collect()
}

#[allow(dead_code)]
fn _unused_local_marker() -> &'static [&'static str] {
    local::LOCAL_METHODS
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::TokenSource;

    #[test]
    fn claude_permission_catalog_publishes_every_mode() {
        let manager = RuntimeManager::new();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let response = runtime
            .block_on(manager.dispatch(
                "runtime.permissionCatalog",
                &json!({"runtime": "claude", "runtimeId": "claude"}),
            ))
            .unwrap();
        let permissions = response["catalog"]["permissions"].as_array().unwrap();
        let ids: Vec<&str> = permissions
            .iter()
            .filter_map(|item| item["id"].as_str())
            .collect();
        assert_eq!(
            ids,
            vec![
                "default",
                "acceptEdits",
                "plan",
                "auto",
                "bypassPermissions"
            ]
        );
        let default = permissions
            .iter()
            .find(|p| p["id"] == json!("default"))
            .unwrap();
        assert_eq!(default["default"], json!(true));
        for item in permissions {
            let selection = item["selectionId"].as_str().unwrap();
            let mode = item["id"].as_str().unwrap();
            assert_eq!(
                claude_protocol::resolve_permission_selection(selection),
                Some(mode)
            );
        }
        // Non-Claude runtimes keep the empty catalog.
        let empty = runtime
            .block_on(manager.dispatch(
                "runtime.permissionCatalog",
                &json!({"runtime": "dsh", "runtimeId": "dsh"}),
            ))
            .unwrap();
        assert!(empty["catalog"]["permissions"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn claude_model_catalog_defaults_to_aliases_and_prefers_configured() {
        // Without a configured model the catalog still lists usable aliases,
        // so the client's model picker is not empty.
        let models = claude_models(None);
        let ids: Vec<&str> = models.iter().filter_map(|m| m["id"].as_str()).collect();
        assert_eq!(ids, vec!["opus", "sonnet", "haiku", "fable"]);
        assert_eq!(models[0]["default"], json!(true));
        assert_eq!(models[1]["default"], json!(false));

        // A configured model is listed first and marked default, without
        // duplicating its alias entry.
        let models = claude_models(Some("sonnet"));
        let ids: Vec<&str> = models.iter().filter_map(|m| m["id"].as_str()).collect();
        assert_eq!(ids, vec!["sonnet", "opus", "haiku", "fable"]);
        assert_eq!(models[0]["default"], json!(true));
        assert_eq!(ids.iter().filter(|id| **id == "sonnet").count(), 1);
    }

    #[test]
    fn claude_models_expose_reasoning_effort_items() {
        for models in [
            claude_models(None),
            claude_models_from_bridge(&[("claude-opus-5-6".to_string(), "x".to_string())], None),
            claude_models_from_gateway(&[("trae/m".to_string(), "TRAE · M".to_string())], None),
        ] {
            let model = &models[0];
            // The model itself has no plain selectionId: the client picks a
            // (model, effort) pair, each carrying its own selectionId.
            assert!(model["selectionId"].is_null());
            let items = model["reasoningItems"].as_array().unwrap();
            assert_eq!(items.len(), 5);
            let levels: Vec<&str> = items.iter().filter_map(|i| i["id"].as_str()).collect();
            assert_eq!(levels, vec!["low", "medium", "high", "xhigh", "max"]);
            assert_eq!(items[2]["default"], json!(true));
            let id = model["id"].as_str().unwrap();
            for item in items {
                let selection = item["selectionId"].as_str().unwrap();
                let (m, effort) = split_claude_selection(selection);
                assert_eq!(m, id);
                assert_eq!(effort.as_deref(), item["id"].as_str());
            }
        }
        // A plain model id (no suffix) still parses to itself.
        assert_eq!(
            split_claude_selection("claude-opus-5-6"),
            ("claude-opus-5-6".to_string(), None)
        );
        // A model id that contains "|" but no effort marker is not a pair.
        assert_eq!(
            split_claude_selection("odd|model"),
            ("odd|model".to_string(), None)
        );
    }

    #[test]
    fn claude_bridge_models_keep_real_ids_and_labels() {
        let bridge = vec![
            (
                "claude-opus-5-6".to_string(),
                "商汤小浣熊 · DeepSeek-V4.1-Flash".to_string(),
            ),
            (
                "claude-sonnet-5-6".to_string(),
                "WorkBuddy · DeepSeek-V4.1-Flash".to_string(),
            ),
        ];
        let models = claude_models_from_bridge(&bridge, None);
        let ids: Vec<&str> = models.iter().filter_map(|m| m["id"].as_str()).collect();
        assert_eq!(ids, vec!["claude-opus-5-6", "claude-sonnet-5-6"]);
        assert_eq!(
            models[0]["displayName"],
            json!("商汤小浣熊 · DeepSeek-V4.1-Flash")
        );
        assert_eq!(models[0]["default"], json!(true));

        // A configured model already present in the bridge list is not duplicated.
        let models = claude_models_from_bridge(&bridge, Some("claude-sonnet-5-6"));
        let ids: Vec<&str> = models.iter().filter_map(|m| m["id"].as_str()).collect();
        assert_eq!(ids, vec!["claude-sonnet-5-6", "claude-opus-5-6"]);
        assert_eq!(models[0]["default"], json!(true));
    }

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
        assert_eq!(names, vec!["codex", "dsh", "antigravity-acp", "claude"]);
        assert!(!names.contains(&"antigravity-desktop"));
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
        for runtime in ["claude"] {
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
        // Claude publishes a permission catalog; DSH/ACP runs answer it empty.
        let claude_ids = capability_set("claude", "claude", None);
        assert!(claude_ids["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["capabilityId"] == json!("catalog.permission")));
        let dsh_ids = capability_set("dsh", "dsh", None);
        assert!(!dsh_ids["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["capabilityId"] == json!("catalog.permission")));
        assert_eq!(
            descriptor("claude")["capabilities"]["permissionCatalog"],
            json!(true)
        );
        let manager = RuntimeManager::new();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let discovery = runtime.block_on(manager.discover());
        for item in discovery["runtimeTypes"].as_array().unwrap() {
            if matches!(
                item["runtimeType"].as_str(),
                Some("codex" | "claude" | "antigravity-acp" | "dsh")
            ) {
                assert_eq!(item["capabilities"]["workspacePreparation"], json!(false));
                assert_eq!(item["capabilities"]["asyncCreation"], json!(false));
            }
        }
    }

    #[test]
    fn antigravity_descriptor_is_acp_stdio_with_expected_config_schema() {
        let descriptor = descriptor("antigravity-acp");
        assert_eq!(descriptor["runtimeType"], json!("antigravity-acp"));
        assert_eq!(descriptor["displayName"], json!("Antigravity"));
        assert_eq!(descriptor["implementationType"], json!("acp-stdio"));
        assert!(descriptor["available"].is_boolean());
        if descriptor["available"] == json!(true) {
            assert_eq!(descriptor["reason"], Value::Null);
        } else {
            assert!(descriptor["reason"].is_string());
        }
        let schema = config_schema("antigravity-acp");
        for key in [
            "agyPath",
            "geminiDir",
            "authMode",
            "permissionMode",
            "extraArgs",
            "environment",
        ] {
            assert!(
                schema["schema"]["properties"].get(key).is_some(),
                "missing antigravity-acp config property {key}"
            );
        }
        assert_eq!(
            schema["schema"]["properties"]["authMode"]["enum"],
            json!(["agy-login", "api-key", "agent-platform"])
        );
        assert_eq!(schema["defaults"]["authMode"], json!("agy-login"));
        assert_eq!(schema["defaults"]["permissionMode"], json!("default"));
        assert_eq!(
            schema["schema"]["properties"]["environment"]["type"],
            json!("object")
        );
        let ids: Vec<&str> = descriptor["configSchema"]["uiSchema"]["order"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(ids.len(), 6);
    }

    #[tokio::test]
    async fn antigravity_dispatch_routes_and_read_only_rpcs_do_not_spawn_agy() {
        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join("spawned");
        let script = directory.path().join("fake-agy.sh");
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
        let manager = RuntimeManager::new();
        manager.set_connector_id("conn_test").await;
        manager.set_state_dir(directory.path().join("state")).await;
        let instance = manager.instance("antigravity-acp", "antigravity-acp").await;
        let gemini = directory.path().join("gemini");
        {
            let mut guard = instance.lock().await;
            guard.config =
                json!({"agyPath": script.to_string_lossy(), "geminiDir": gemini.to_string_lossy()});
            guard.antigravity = Some(Arc::new(antigravity_acp::AgySyncState::new(
                "conn_test".to_string(),
                "antigravity-acp".to_string(),
                gemini.clone(),
            )));
        }
        for (method, params) in [
            (
                "session.discover",
                json!({"runtime": "antigravity-acp", "runtimeId": "antigravity-acp"}),
            ),
            (
                "session.notices",
                json!({"runtime": "antigravity-acp", "runtimeId": "antigravity-acp", "sessionId": "s1"}),
            ),
            (
                "session.state",
                json!({"runtime": "antigravity-acp", "runtimeId": "antigravity-acp", "sessionId": "s1"}),
            ),
        ] {
            let _ = manager.dispatch(method, &params).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(
            !marker.exists(),
            "read-only antigravity RPCs must not spawn agy"
        );
        // session.discover returns agy conversations from the transcript store.
        let brain = directory
            .path()
            .join("gemini")
            .join("antigravity-cli")
            .join("brain")
            .join("conv-x")
            .join(".system_generated")
            .join("logs");
        std::fs::create_dir_all(&brain).unwrap();
        std::fs::write(
            brain.join("transcript.jsonl"),
            r#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"hi","created_at":"2026-12-24T10:00:00Z"}"#,
        )
        .unwrap();
        let discovered = manager
            .dispatch(
                "session.discover",
                &json!({"runtime": "antigravity-acp", "runtimeId": "antigravity-acp"}),
            )
            .await
            .unwrap();
        let sessions = discovered["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0]["externalSessionId"], json!("conv-x"));
        assert_eq!(sessions[0]["runtime"], json!("antigravity-acp"));
        assert!(sessions[0]["sessionId"]
            .as_str()
            .unwrap()
            .starts_with("sess_agy_"));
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
            antigravity: None,
            claude: None,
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

    #[test]
    fn codex_local_archived_ids_read_state_db_without_app_server() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("codex");
        std::fs::create_dir_all(&home).unwrap();
        let old = rusqlite::Connection::open(home.join("state_4.sqlite")).unwrap();
        old.execute_batch(
            "CREATE TABLE threads (id TEXT PRIMARY KEY, archived INTEGER NOT NULL);
             INSERT INTO threads (id, archived) VALUES ('old-archived', 1);",
        )
        .unwrap();
        let db = rusqlite::Connection::open(home.join("state_5.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE threads (id TEXT PRIMARY KEY, archived INTEGER NOT NULL);
             INSERT INTO threads (id, archived) VALUES ('thread-archived', 1);
             INSERT INTO threads (id, archived) VALUES ('thread-active', 0);",
        )
        .unwrap();
        assert_eq!(
            codex::local_archived_thread_ids(&home),
            Some(BTreeSet::from(["thread-archived".to_string()]))
        );
        assert_eq!(
            codex::local_archived_thread_ids(&directory.path().join("missing")),
            None
        );
    }

    #[tokio::test]
    async fn archive_sync_target_is_persisted_without_secrets() {
        let directory = tempfile::tempdir().unwrap();
        let state_dir = directory.path().join("state");
        let manager = RuntimeManager::new();
        manager.set_state_dir(state_dir.clone()).await;
        manager
            .dispatch(
                "runtime.validateConfig",
                &json!({
                    "runtime": "codex",
                    "runtimeId": "rti_codex_1",
                    "config": {
                        "codexHome": "/tmp/codex-home",
                        "environment": {"SECRET_TOKEN": "must-not-persist"}
                    }
                }),
            )
            .await
            .unwrap();
        let text = std::fs::read_to_string(state_dir.join(ARCHIVE_SYNC_TARGETS_FILE)).unwrap();
        assert!(text.contains("rti_codex_1"));
        assert!(text.contains("/tmp/codex-home"));
        assert!(!text.contains("SECRET_TOKEN"));
        assert!(!text.contains("must-not-persist"));

        let restored = RuntimeManager::new();
        restored.set_state_dir(state_dir).await;
        restored.load_archive_targets().await;
        let targets = restored.archive_sync_targets.read().await;
        let target = targets.get("rti_codex_1").expect("persisted target");
        assert_eq!(target.runtime, "codex");
        assert_eq!(
            target.config.get("codexHome").and_then(Value::as_str),
            Some("/tmp/codex-home")
        );
    }

    #[derive(Clone, Default)]
    struct MockIngestState {
        notifications: Arc<Mutex<Vec<Value>>>,
    }

    async fn mock_auth() -> impl axum::response::IntoResponse {
        axum::Json(json!({
            "accessToken": format!("conn_1.{}.sig", chrono::Utc::now().timestamp() + 3600),
            "expiresIn": 3600
        }))
    }

    async fn mock_ingest(
        axum::extract::State(state): axum::extract::State<MockIngestState>,
        axum::Json(body): axum::Json<Value>,
    ) -> impl axum::response::IntoResponse {
        if let Some(items) = body.get("notifications").and_then(Value::as_array) {
            state
                .notifications
                .lock()
                .await
                .extend(items.iter().cloned());
        }
        axum::Json(json!({"accepted": 1, "rejected": []}))
    }

    async fn spawn_mock_ingest() -> (String, MockIngestState, tokio::task::JoinHandle<()>) {
        let state = MockIngestState::default();
        let app = axum::Router::new()
            .route("/api/v2/connector/auth", axum::routing::post(mock_auth))
            .route("/api/v2/connector/ingest", axum::routing::post(mock_ingest))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), state, server)
    }

    fn make_sync_state(home: &std::path::Path) -> Arc<claude::ClaudeSyncState> {
        Arc::new(claude::ClaudeSyncState::new(
            format!("conn_test:claude:rti_claude:{}", home.display()),
            "rti_claude".into(),
            home.to_path_buf(),
        ))
    }

    #[tokio::test]
    async fn pending_peer_row_ribbon_across_three_phases() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("claude-home");
        let projects = home.join("projects/-tmp-proj");
        std::fs::create_dir_all(&projects).unwrap();
        let external = "ext-ribbon-1";
        let sent_at = chrono::Utc::now().timestamp_millis() - 120_000;
        let sent_iso = dsh::millis_iso(sent_at).unwrap();
        let reply_iso = dsh::millis_iso(sent_at + 30_000).unwrap();
        let transcript = projects.join(format!("{external}.jsonl"));
        let base = [
            json!({"type":"user","uuid":"u1","sessionId":external,"timestamp":sent_iso,"origin":{"kind":"human"},"message":{"role":"user","content":"你好"}}),
            json!({"type":"assistant","uuid":"a1","sessionId":external,"timestamp":sent_iso,"message":{"id":"m1","stop_reason":"end_turn","content":[{"type":"text","text":"你好"}]}}),
        ]
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n")
            + "\n";
        std::fs::write(&transcript, base).unwrap();
        let state = make_sync_state(&home);
        let fresh = |injected_iters: u8, saw_reply: bool| claude::PendingPeerUser {
            text: "app 消息".into(),
            sent_at_ms: sent_at,
            saw_reply,
            injected_iters,
        };
        let put = |entry: claude::PendingPeerUser| {
            state
                .pending_peer
                .lock()
                .unwrap()
                .insert(external.into(), vec![entry]);
        };
        // Phase 1: pending, no reply yet → spliced at the end.
        put(fresh(0, false));
        apply_pending_peer_rows(&state).await;
        assert_eq!(
            std::fs::read_to_string(&transcript)
                .unwrap()
                .lines()
                .count(),
            3
        );
        let entry = state.pending_peer.lock().unwrap()[external][0].clone();
        assert_eq!(entry.injected_iters, 1);
        assert!(!entry.saw_reply);
        // Phase 2: CLI answered but wrote no user row → splice above reply.
        let reply = json!({"type":"assistant","uuid":"a2","sessionId":external,"timestamp":reply_iso,"message":{"id":"m2","stop_reason":"end_turn","content":[{"type":"text","text":"收到"}]}});
        let body = std::fs::read_to_string(&transcript).unwrap() + &reply.to_string() + "\n";
        std::fs::write(&transcript, body).unwrap();
        put(fresh(1, false));
        apply_pending_peer_rows(&state).await;
        let text = std::fs::read_to_string(&transcript).unwrap();
        assert_eq!(text.lines().count(), 4);
        let entry = state.pending_peer.lock().unwrap()[external][0].clone();
        assert!(entry.saw_reply);
        // Phase 3: the CLI wrote its own row after the reply. A sync that
        // alternates splice → scan → splice → scan produces, at the second
        // scan: a stale splice at the tail (starting entry, iters=1) followed
        // by the new conversation entry (iters=0) that the CLI row satisfied.
        let cli_row = json!({"type":"user","uuid":"u9","sessionId":external,"origin":{"kind":"peer"},"timestamp":reply_iso,"message":{"role":"user","content":"Another Claude session sent a message\n<cross-session-message from-mode=\"prompting\">\napp 消息\n</cross-session-message>"}});
        let body = text.clone() + &cli_row.to_string() + "\n";
        std::fs::write(&transcript, body).unwrap();
        state
            .pending_peer
            .lock()
            .unwrap()
            .insert(external.into(), vec![fresh(1, true), fresh(0, false)]);
        apply_pending_peer_rows(&state).await;
        let list = state
            .pending_peer
            .lock()
            .unwrap()
            .get(external)
            .cloned()
            .unwrap_or_default();
        // The stale splice does not duplicate: exactly one entry survives.
        assert_eq!(list.len(), 1, "entry is carried, not duplicated");
        assert!(list[0].saw_reply);
        // A further scan finds the row written and retires the entry.
        put(fresh(1, false));
        apply_pending_peer_rows(&state).await;
        assert!(!state.pending_peer.lock().unwrap().contains_key(external));
    }

    #[tokio::test]
    async fn session_sync_projects_pending_peer_message_into_timeline() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("claude-home");
        let projects = home.join("projects/-tmp-proj");
        std::fs::create_dir_all(&projects).unwrap();
        let external = "ext-peer-1";
        let namespace = format!("conn_test:claude:rti_claude:{}", home.display());
        let platform = claude::platform_session_id(&namespace, external);
        let transcript = projects.join(format!("{external}.jsonl"));
        let sent_at = chrono::Utc::now().timestamp_millis() - 60_000;
        let sent_iso = dsh::millis_iso(sent_at).unwrap();
        let reply_iso = dsh::millis_iso(sent_at + 30_000).unwrap();
        let body = [
            json!({"type":"user","uuid":"u1","sessionId":external,"timestamp":sent_iso,"origin":{"kind":"human"},"message":{"role":"user","content":"你好"}}),
            json!({"type":"assistant","uuid":"a1","sessionId":external,"timestamp":sent_iso,"message":{"id":"m1","stop_reason":"end_turn","content":[{"type":"text","text":"你好，有什么可以帮你"}]}}),
            // The CLI answered the App message but never wrote a user row for it.
            json!({"type":"assistant","uuid":"a2","sessionId":external,"timestamp":reply_iso,"message":{"id":"m2","stop_reason":"end_turn","content":[{"type":"text","text":"收到了"}]}}),
        ]
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n")
            + "\n";
        std::fs::write(&transcript, body).unwrap();

        let (server_url, mock, server) = spawn_mock_ingest().await;
        let manager = RuntimeManager::new();
        manager
            .set_reporter(IngestReporter::new(TokenSource::new(
                server_url,
                "conn_test",
                "connector-token",
            )))
            .await;
        manager.set_connector_id("conn_test").await;
        // A sleep binary stands in for the claude CLI: starting only validates it.
        let started = manager
            .dispatch(
                "runtime.start",
                &json!({
                    "runtime": "claude",
                    "runtimeId": "rti_claude",
                    "config": {"cliPath": "/bin/sleep", "claudeHome": home.to_string_lossy()}
                }),
            )
            .await;
        assert!(started.is_ok(), "runtime.start failed: {started:?}");
        let state = {
            let instance = manager.instance("claude", "rti_claude").await;
            let guard = instance.lock().await;
            guard.claude.clone().expect("claude sync state")
        };
        state.pending_peer.lock().unwrap().insert(
            external.to_string(),
            vec![claude::PendingPeerUser {
                text: "从手机发的".into(),
                sent_at_ms: sent_at,
                saw_reply: false,
                injected_iters: 0,
            }],
        );
        let synced = manager
            .dispatch(
                "session.sync",
                &json!({
                    "runtime": "claude",
                    "runtimeId": "rti_claude",
                    "sessionId": platform,
                    "externalSessionId": external,
                }),
            )
            .await
            .expect("session.sync");
        assert_eq!(synced["items"], 4, "sync result: {synced}");
        // The transcript now carries the spliced row below the CLI reply.
        let on_disk = std::fs::read_to_string(&transcript).unwrap();
        assert_eq!(on_disk.lines().count(), 4);
        let notes = mock.notifications.lock().await.clone();
        let sync = notes
            .iter()
            .find(|n| n.get("method").and_then(Value::as_str) == Some("timeline.sync"))
            .expect("timeline.sync notification");
        let items = sync["params"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 4);
        let texts: Vec<String> = items
            .iter()
            .filter_map(|item| {
                item.get("content")
                    .and_then(|c| c.get("text"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect();
        // The App message is projected right above the CLI reply it caused.
        assert_eq!(
            texts,
            vec!["你好", "你好，有什么可以帮你", "从手机发的", "收到了"]
        );
        // A later scan (backup) sees the spliced row through project_history.
        let projected = claude::project_history(external, &platform, &transcript).unwrap();
        assert!(projected
            .iter()
            .any(|item| item.content["text"] == "从手机发的"));
        server.abort();
    }

    #[tokio::test]
    async fn archive_sync_reports_native_archives_without_runtime_start() {
        let directory = tempfile::tempdir().unwrap();
        let state_dir = directory.path().join("state");
        let dsh_home = directory.path().join("dsh");
        std::fs::create_dir_all(dsh_home.join("storages")).unwrap();
        std::fs::write(
            dsh_home.join("storages/workspace.json"),
            serde_json::to_string(&json!({
                "global": {"archivedSessionIds": ["dsh-archived-1"]}
            }))
            .unwrap(),
        )
        .unwrap();

        let codex_home = directory.path().join("codex");
        std::fs::create_dir_all(&codex_home).unwrap();
        let codex_db = rusqlite::Connection::open(codex_home.join("state_5.sqlite")).unwrap();
        codex_db
            .execute_batch(
                "CREATE TABLE threads (id TEXT PRIMARY KEY, archived INTEGER NOT NULL);
                 INSERT INTO threads (id, archived) VALUES ('codex-archived-1', 1);",
            )
            .unwrap();

        let manager = Arc::new(RuntimeManager::new());
        manager.set_connector_id("conn_test").await;
        manager.set_state_dir(state_dir).await;
        {
            let mut targets = manager.archive_sync_targets.write().await;
            for (runtime, runtime_id, config) in [
                (
                    "dsh",
                    "rti_dsh",
                    json!({"dshHome": dsh_home.to_string_lossy()}),
                ),
                (
                    "codex",
                    "rti_codex",
                    json!({"codexHome": codex_home.to_string_lossy()}),
                ),
            ] {
                targets.insert(
                    runtime_id.to_string(),
                    ArchiveSyncTarget {
                        runtime: runtime.to_string(),
                        runtime_id: runtime_id.to_string(),
                        config,
                    },
                );
            }
        }
        let (server_url, mock, server) = spawn_mock_ingest().await;
        manager
            .set_reporter(IngestReporter::new(TokenSource::new(
                server_url,
                "conn_1",
                "connector-token",
            )))
            .await;
        let reporter = manager.reporter().await.expect("reporter");
        let mut last_reported = HashMap::new();
        manager
            .archive_sync_cycle(&reporter, &mut last_reported)
            .await;

        // No runtime instance or ACP/app-server process was started.
        assert!(manager.instances.lock().await.is_empty());
        let reported: Vec<(String, String)> = mock
            .notifications
            .lock()
            .await
            .iter()
            .filter(|notification| {
                notification.get("method").and_then(Value::as_str)
                    == Some("session.inventory.complete")
            })
            .flat_map(|notification| {
                let runtime = notification["params"]["runtime"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                notification["params"]["sessions"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(move |entry| {
                        let external = entry["externalSessionId"].as_str()?.to_string();
                        assert_eq!(entry["sourceState"]["availability"], json!("archived"));
                        Some((runtime.clone(), external))
                    })
            })
            .collect();
        let reported_set: BTreeSet<(String, String)> = reported.into_iter().collect();
        assert_eq!(
            reported_set,
            BTreeSet::from([
                ("codex".to_string(), "codex-archived-1".to_string()),
                ("dsh".to_string(), "dsh-archived-1".to_string()),
            ])
        );
        let initial_count = mock.notifications.lock().await.len();
        manager
            .archive_sync_cycle(&reporter, &mut last_reported)
            .await;
        assert_eq!(
            mock.notifications.lock().await.len(),
            initial_count,
            "unchanged archive sets must not be republished"
        );

        std::fs::write(
            dsh_home.join("storages/workspace.json"),
            serde_json::to_string(&json!({
                "global": {"archivedSessionIds": ["dsh-archived-1", "dsh-archived-2"]}
            }))
            .unwrap(),
        )
        .unwrap();
        manager
            .archive_sync_cycle(&reporter, &mut last_reported)
            .await;
        let notifications = mock.notifications.lock().await;
        let added: Vec<&Value> = notifications
            .iter()
            .filter(|notification| {
                notification["params"]["runtime"] == json!("dsh")
                    && notification["params"]["sessions"]
                        .as_array()
                        .is_some_and(|items| items.len() == 2)
            })
            .collect();
        assert_eq!(added.len(), 1);
        assert!(added[0]["params"]["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["externalSessionId"] == json!("dsh-archived-2")));
        drop(notifications);
        server.abort();
    }

    #[tokio::test]
    async fn interrupt_target_check_keeps_newer_run_and_clears_matching_run() {
        let manager = RuntimeManager::new();
        let instance = manager.instance("claude", "claude").await;
        {
            let mut guard = instance.lock().await;
            guard.sessions.insert(
                "s1".into(),
                SessionRecord {
                    session_id: "s1".into(),
                    external_session_id: "ext-1".into(),
                    status: "running".into(),
                    selections: HashMap::new(),
                    metadata: json!({}),
                    order_seq: 0,
                    run_id: Some("run-b".into()),
                },
            );
        }
        let stale = manager
            .session_interrupt(&json!({
                "runtime": "claude",
                "runtimeId": "claude",
                "sessionId": "s1",
                "expectedRunId": "run-a",
            }))
            .await
            .expect("stale stop is reported, not an error");
        assert_eq!(stale["ok"], json!(false));
        assert_eq!(stale["code"], json!("run_mismatch"));
        {
            let guard = instance.lock().await;
            let record = guard.sessions.get("s1").unwrap();
            assert_eq!(record.status, "running");
            assert_eq!(record.run_id.as_deref(), Some("run-b"));
        }
        let current = manager
            .session_interrupt(&json!({
                "runtime": "claude",
                "runtimeId": "claude",
                "sessionId": "s1",
                "expectedRunId": "run-b",
            }))
            .await
            .expect("matching stop");
        assert_eq!(current["ok"], json!(true));
        {
            let guard = instance.lock().await;
            let record = guard.sessions.get("s1").unwrap();
            assert_eq!(record.status, "idle");
            assert!(record.run_id.is_none());
        }
    }

    #[tokio::test]
    async fn dsh_interrupt_with_stale_target_reports_mismatch_without_changing_state() {
        let manager = RuntimeManager::new();
        let instance = manager.instance("dsh", "dsh").await;
        {
            let mut guard = instance.lock().await;
            guard.sessions.insert(
                "s1".into(),
                SessionRecord {
                    session_id: "s1".into(),
                    external_session_id: "ext-1".into(),
                    status: "running".into(),
                    selections: HashMap::new(),
                    metadata: json!({}),
                    order_seq: 0,
                    run_id: Some("run-b".into()),
                },
            );
        }
        let stale = manager
            .dsh_session_interrupt(&json!({
                "runtime": "dsh",
                "runtimeId": "dsh",
                "sessionId": "s1",
                "expectedRunId": "run-a",
            }))
            .await
            .unwrap();
        assert_eq!(stale["code"], json!("run_mismatch"));
        let record = instance.lock().await.sessions.get("s1").unwrap().clone();
        assert_eq!(record.status, "running");
        assert_eq!(record.run_id.as_deref(), Some("run-b"));
    }

    #[test]
    fn session_record_runs_receive_distinct_identities() {
        let mut record = SessionRecord {
            session_id: "s".into(),
            external_session_id: "e".into(),
            status: "idle".into(),
            selections: HashMap::new(),
            metadata: json!({}),
            order_seq: 0,
            run_id: None,
        };
        let first = record.start_run();
        assert!(!first.is_empty());
        let mut snapshot: Value = serde_json::to_value(&record.run_id).unwrap();
        assert_eq!(snapshot.as_str(), Some(first.as_str()));
        let second = record.start_run();
        assert_ne!(first, second);
        snapshot = json!(record.run_id);
        assert_eq!(snapshot.as_str(), Some(second.as_str()));
        assert!(record.matches_run(None));
        assert!(record.matches_run(Some(second.as_str())));
        assert!(!record.matches_run(Some(first.as_str())));
        record.run_id = None;
        assert!(!record.matches_run(Some(second.as_str())));
        assert!(record.matches_run(None));
    }

    #[tokio::test]
    async fn runtime_dispatch_replays_and_rejects_reused_message_ids() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(
            crate::state::StateStore::open(&directory.path().join("operations.sqlite3")).unwrap(),
        );
        let manager = RuntimeManager::new();
        manager.set_operations_store(store.clone()).await;
        let params = json!({
            "sessionId": "sess-dedupe",
            "runtime": "claude",
            "runtimeId": "claude",
            "content": "hello",
            "clientMessageId": "cm-dedupe",
        });
        let key = "session.send_message:claude:claude:sess-dedupe:cm-dedupe";
        let fingerprint = RuntimeManager::operation_fingerprint("session.send_message", &params);
        let now = RuntimeManager::epoch_seconds();
        store
            .operation_put(
                key,
                &fingerprint,
                "accepted",
                Some(&json!({"ok": true, "messageAccepted": true, "replayed": true})),
                now,
                now + OPERATION_ACCEPTED_TTL_SECONDS,
            )
            .unwrap();
        let replayed = manager
            .dispatch("session.send_message", &params)
            .await
            .expect("accepted result is replayed");
        assert_eq!(replayed["replayed"], json!(true));

        let mut conflicting = params.clone();
        conflicting["content"] = json!("different");
        let error = manager
            .dispatch("session.send_message", &conflicting)
            .await
            .expect_err("different content conflicts");
        assert_eq!(error.code, "idempotency_key_conflict");

        store
            .operation_put(key, &fingerprint, "pending", None, now, now + 60)
            .unwrap();
        let error = manager
            .dispatch("session.send_message", &params)
            .await
            .expect_err("live pending row blocks execution");
        assert_eq!(error.code, "outcome_unknown");
    }

    #[tokio::test]
    async fn runtime_dispatch_clears_ledger_after_definitive_failure() {
        let directory = tempfile::tempdir().unwrap();
        let store = Arc::new(
            crate::state::StateStore::open(&directory.path().join("operations.sqlite3")).unwrap(),
        );
        let manager = RuntimeManager::new();
        manager.set_operations_store(store.clone()).await;
        let params = json!({
            "sessionId": "sess-fail",
            "runtime": "dsh",
            "runtimeId": "dsh",
            "content": "hello",
            "clientMessageId": "cm-fail",
        });
        let error = manager
            .dispatch("session.send_message", &params)
            .await
            .expect_err("unstarted dsh runtime rejects");
        assert_eq!(error.code, "runtime_unavailable");
        let key = "session.send_message:dsh:dsh:sess-fail:cm-fail";
        assert!(
            store.operation_get(key).unwrap().is_none(),
            "definitive failure must remove the pending receipt"
        );
    }
}

#[cfg(test)]
mod live_projection_tests {
    use super::*;

    #[tokio::test]
    async fn dsh_live_turn_projects_text_and_tool_updates_into_stable_items() {
        let directory = tempfile::tempdir().unwrap();
        let state = std::sync::Arc::new(dsh::DshState::new(
            "dsh".to_string(),
            "conn_test".to_string(),
            "conn_test".to_string(),
            directory.path().to_path_buf(),
            directory.path().join("map.json"),
        ));
        let mut sessions = HashMap::new();
        sessions.insert(
            "sess_1".to_string(),
            SessionRecord {
                session_id: "sess_1".to_string(),
                external_session_id: "ext-1".to_string(),
                status: "running".to_string(),
                selections: HashMap::new(),
                metadata: json!({}),
                order_seq: 5,
                run_id: Some("run-1".to_string()),
            },
        );
        let instance = std::sync::Arc::new(Mutex::new(Instance {
            runtime_type: "dsh".to_string(),
            config: json!({}),
            running: true,
            acp: None,
            dsh: Some(state),
            codex: None,
            antigravity: None,
            claude: None,
            sessions,
        }));
        let mut live = DshLiveTurn::default();
        let updates = vec![
            json!({"sessionUpdate": "agent_chunk", "content": {"text": "ignored"}}),
            json!({"sessionUpdate": "agent_message_chunk", "content": {"text": "您好"}}),
            json!({"sessionUpdate": "agent_message_chunk", "content": {"text": "，世界"}}),
            json!({"sessionUpdate": "tool_call", "toolCallId": "c1", "title": "shell", "status": "in_progress"}),
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed", "rawOutput": "ok"}),
            json!({"sessionUpdate": "agent_message_chunk", "content": {"text": " 完成"}}),
        ];
        let notifications =
            build_dsh_live_notifications(&instance, "sess_1", "ext-1", "dsh", &mut live, &updates)
                .await;
        assert!(live.wrote_message);
        assert_eq!(live.text, "您好，世界 完成");
        assert_eq!(live.order_seq, 6);
        // Two assistant chunks coalesce into one item id; the tool call is
        // one item whose second update keeps the original slot.
        let assistant_items: Vec<&Value> = notifications
            .iter()
            .filter(|notification| notification["params"]["item"]["role"] == json!("assistant"))
            .collect();
        assert_eq!(assistant_items.len(), 3);
        let first_id = assistant_items[0]["params"]["item"]["id"].clone();
        assert_eq!(assistant_items[1]["params"]["item"]["id"].clone(), first_id);
        assert_eq!(assistant_items[2]["params"]["item"]["id"].clone(), first_id);
        assert_eq!(assistant_items[2]["params"]["item"]["revision"], json!(4));
        assert_eq!(
            assistant_items[2]["params"]["item"]["content"]["text"],
            json!("您好，世界 完成")
        );
        let tool_items: Vec<&Value> = notifications
            .iter()
            .filter(|notification| notification["params"]["item"]["type"] == json!("tool"))
            .collect();
        assert_eq!(tool_items.len(), 2);
        assert_eq!(tool_items[0]["params"]["item"]["orderSeq"], json!(7));
        assert_eq!(tool_items[1]["params"]["item"]["orderSeq"], json!(7));
        assert_eq!(
            tool_items[1]["params"]["item"]["status"],
            json!("completed")
        );
        assert_eq!(
            tool_items[1]["params"]["item"]["content"]["output"],
            json!("ok")
        );
    }
}
