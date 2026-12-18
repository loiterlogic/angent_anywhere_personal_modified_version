//! Native runtime manager for the Rust connector.
//!
//! Replaces the Python runtime worker. The manager owns configured runtime
//! instances and routes the connector RPC surface to native adapters:
//!
//! * `raccoon` speaks ACP over stdio directly;
//! * `antigravity-desktop` drives the running Antigravity desktop through its
//!   official sidecar bridge (`antigravity_desktop`);
//! * `codex` and `dsh` expose discovery/config and lifecycle, with their
//!   session operations delegated to installed native processes when present.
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
use acp::AcpClient;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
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
    dsh: Option<Arc<dsh::DshRuntime>>,
    codex: Option<Arc<codex::CodexRuntime>>,
    desktop: Option<Arc<antigravity_desktop::DesktopBridge>>,
    sessions: HashMap<String, SessionRecord>,
}

pub struct RuntimeManager {
    instances: Mutex<HashMap<String, Arc<Mutex<Instance>>>>,
    reporter: Arc<RwLock<Option<IngestReporter>>>,
    harness: Arc<dsh::DshHarness>,
    connector_id: RwLock<String>,
}

const RACCOON_DEFAULT_HOME: &str = "~/.config/office-raccoon/agent";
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

fn raccoon_home(config: &Value) -> PathBuf {
    config
        .get("raccoonHome")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(expand_home)
        .unwrap_or_else(|| expand_home(RACCOON_DEFAULT_HOME))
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
        _ => (
            json!({
                "defaultAgentPreset": {"type": "string"},
                "dshHome": {"type": "string", "maxLength": 4096},
                "startupTimeoutMs": {"type": "integer"},
                "requestTimeoutMs": {"type": "integer"},
                "maxRestartAttempts": {"type": "integer"},
                "restartBackoffMs": {"type": "integer"}
            }),
            json!({}),
            3,
            json!([
                "defaultAgentPreset",
                "dshHome",
                "startupTimeoutMs",
                "requestTimeoutMs",
                "maxRestartAttempts",
                "restartBackoffMs"
            ]),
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
        "dsh" => json!({
            "runtimeType": "dsh",
            "displayName": "DeepSeek Harness",
            "description": "DeepSeek Harness local service runtime",
            "available": true,
            "reason": null,
            "recommended": false,
            "implementationType": "local-service",
            "configSchema": {
                "revision": 3,
                "schema": config_schema("dsh")["schema"],
                "uiSchema": config_schema("dsh")["uiSchema"],
                "defaults": config_schema("dsh")["defaults"],
                "metadata": {}
            },
            "capabilities": {
                "modelCatalog": false,
                "permissionCatalog": false,
                "sessionDiscovery": true,
                "sessionSnapshot": true,
                "sessionState": true,
                "sessionNotices": false,
                "createAndStartSession": false,
                "startTurn": false,
                "steerTurn": false,
                "interruptTurn": false,
                "commands": false,
                "interactions": false,
                "attachments": false,
                "ipc": true
            },
            "metadata": {
                "protocolVersion": "2.0",
                "storageMode": "dsh-native",
                "sameSessionWriterLimit": 1,
                "crossProcessWriterExclusion": false,
                "configured": true
            },
            "instancePolicy": "single",
            "maxInstances": 1
        }),
        "antigravity-desktop" => {
            let available = antigravity_desktop::sidecar_reachable();
            json!({
                "runtimeType": "antigravity-desktop",
                "displayName": "Antigravity Desktop (Bridge)",
                "description": "Drive the running Google Antigravity desktop through its official Agents Anywhere bridge plugin. Never launches Antigravity.",
                "available": available,
                "reason": if available { Value::Null } else { json!("Antigravity 桌面未运行，或 Agents Anywhere Bridge 插件未启用") },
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
        let reporter = Arc::new(RwLock::new(None));
        let harness = Arc::new(dsh::DshHarness::new(reporter.clone()));
        Self {
            instances: Mutex::new(HashMap::new()),
            reporter,
            harness,
            connector_id: RwLock::new(String::new()),
        }
    }

    pub fn harness(&self) -> Arc<dsh::DshHarness> {
        self.harness.clone()
    }

    pub async fn set_reporter(&self, reporter: IngestReporter) {
        *self.reporter.write().await = Some(reporter);
    }

    pub async fn set_connector_id(&self, connector_id: &str) {
        *self.connector_id.write().await = connector_id.to_string();
        self.harness.set_connector_id(connector_id).await;
    }

    pub async fn start_local_services(&self) {
        self.harness.start_services().await;
    }

    pub async fn stop_all(&self) {
        let instances: Vec<Arc<Mutex<Instance>>> =
            self.instances.lock().await.values().cloned().collect();
        for instance in instances {
            let dsh = instance.lock().await.dsh.take();
            if let Some(dsh) = dsh {
                dsh.stop().await;
            }
            let codex = instance.lock().await.codex.take();
            if let Some(codex) = codex {
                codex.stop().await;
            }
            let bridge = instance.lock().await.desktop.take();
            if let Some(bridge) = bridge {
                bridge.stop().await;
            }
        }
        self.harness.stop().await;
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
        let (program, args, mut env) = match name.as_str() {
            "raccoon" => {
                let program = find_executable(
                    &config,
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
                    raccoon_home(&config).display().to_string(),
                );
                (program, Vec::new(), env)
            }
            other => {
                return Err(RuntimeFailure::new(
                    "runtime_unsupported",
                    format!("{other} does not use the ACP transport"),
                ))
            }
        };
        if let Some(extra) = config.get("environment").and_then(Value::as_object) {
            for (key, value) in extra {
                if let Some(value) = value.as_str() {
                    env.insert(key.clone(), value.to_string());
                }
            }
        }
        let spawn_cwd = cwd.or_else(|| std::env::var("HOME").ok());
        let client = AcpClient::spawn(
            &program.display().to_string(),
            &args,
            &env,
            spawn_cwd.as_deref(),
        )
        .await
        .map_err(|error| RuntimeFailure::new(error.code, error.message))?;
        client
            .initialize()
            .await
            .map_err(|error| RuntimeFailure::new(error.code, error.message))?;
        guard.acp = Some(client.clone());
        Ok(client)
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

    /// DSH operations route to the native bridge instance when the requested
    /// runtime is `dsh`. `runtime.start`/`runtime.stop` stay in the generic path.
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
        let dsh = instance.lock().await.dsh.clone();
        let Some(dsh) = dsh else {
            // Without a started bridge, report the same shape Python produces.
            return Some(match method {
                "runtime.capabilities" | "session.capabilities" => Ok(json!({
                    "capabilitySet": capability_set(&runtime_type, &runtime_id, params.get("sessionId").and_then(Value::as_str)),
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
                "session.sync" => Ok(
                    json!({"accepted": true, "background": true, "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null), "externalSessionId": params.get("externalSessionId").cloned().unwrap_or(Value::Null)}),
                ),
                "session.steer" => Err(RuntimeFailure::new(
                    "agent_capability_unsupported",
                    "这个 Agent 不支持运行中追加指令",
                )),
                _ => Err(RuntimeFailure::new(
                    "runtime_unavailable",
                    "请启动 DSH，并启用手机连接插件。",
                )),
            });
        };
        let result = match method {
            "runtime.capabilities" => dsh.capabilities(params).await,
            "runtime.modelCatalog" => dsh.model_catalog(params).await,
            "runtime.permissionCatalog" => dsh.permission_catalog(params).await,
            "runtime.commands" => dsh.commands().await,
            "session.discover" => dsh.session_discover(params).await,
            "session.create" => dsh.session_create(params).await,
            "session.send_message" => dsh.session_send_message(params).await,
            "session.steer" => dsh.session_steer(params).await,
            "session.interrupt" => dsh.session_interrupt(params).await,
            "session.state" => dsh.session_state(params).await,
            "session.capabilities" => dsh.session_capabilities(params).await,
            "session.notices" => dsh.session_notices(params).await,
            "session.commands" => dsh.session_commands(params).await,
            "session.command.execute" => dsh.session_command_execute(params).await,
            "session.selections.update" => dsh.session_selections_update(params).await,
            "interaction.respond" => dsh.interaction_respond(params).await,
            "session.sync" => dsh.session_sync(params).await,
            "session.close" => Ok(json!({
                "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null),
                "ownerGeneration": params.get("ownerGeneration").cloned().unwrap_or(json!(1)),
                "phase": "closed",
                "runtime": runtime_type,
                "runtimeId": runtime_id,
            })),
            "session.configuration.get" => Ok(json!({
                "configuration": {"revision": 1, "options": []},
                "ownerGeneration": 1,
                "actions": [],
                "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null),
                "state": null
            })),
            "session.configuration.update" => Ok(json!({
                "operationId": params.get("operationId").cloned().unwrap_or(Value::Null),
                "phase": "completed",
                "configuration": {"revision": 1, "options": []}
            })),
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
            other => {
                return Some(Err(RuntimeFailure::new(
                    "unsupported_method",
                    format!("native connector does not implement {other}"),
                )))
            }
        };
        Some(result)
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
        let existing = instance.lock().await.dsh.clone();
        if let Some(existing) = existing {
            let status = existing.status().await;
            if existing.status().await.get("status") != Some(&json!("stopped")) {
                return Ok(status);
            }
        }
        {
            let mut guard = instance.lock().await;
            guard.runtime_type = "dsh".to_string();
            guard.config = if config.is_object() {
                config.clone()
            } else {
                json!({})
            };
            guard.running = true;
        }
        self.harness
            .set_connector_id(&self.connector_id.read().await.clone())
            .await;
        let runtime =
            dsh::DshRuntime::start(self.harness.clone(), runtime_id.to_string(), config).await?;
        instance.lock().await.dsh = Some(runtime);
        Ok(json!({
            "runtimeId": runtime_id,
            "runtime": "dsh",
            "status": "running",
            "phase": {"code": "syncing", "message": "正在同步 DSH 会话…", "retryable": true},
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
                    "请打开 Antigravity 桌面，并启用 Agents Anywhere Bridge 插件。",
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
        let mut guard = instance.lock().await;
        if let Some(dsh) = guard.dsh.take() {
            dsh.stop().await;
        }
        if let Some(codex) = guard.codex.take() {
            codex.stop().await;
        }
        if let Some(client) = guard.acp.take() {
            client.shutdown().await;
        }
        if let Some(bridge) = guard.desktop.take() {
            bridge.stop().await;
        }
        guard.running = false;
        guard.sessions.clear();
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
                Some("codex" | "raccoon" | "antigravity-desktop")
            ) {
                assert_eq!(item["capabilities"]["workspacePreparation"], json!(false));
                assert_eq!(item["capabilities"]["asyncCreation"], json!(false));
            }
        }
    }
}
