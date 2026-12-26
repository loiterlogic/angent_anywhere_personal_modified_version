//! Claude Code runtime adapter over a resident `claude --print --input-format
//! stream-json --output-format stream-json` connection.
//!
//! One long-lived CLI subprocess per platform session (lazy start, ~30s idle
//! reclaim, same policy as `dsh.rs`). Each line from stdout is decoded and
//! fed to [`ClaudeTranslator`], which yields [`DriverEvent`]s; the driver
//! emits them on its broadcast channel and [`super::driver_host::DriverHost`]
//! turns them into the Server notification contract.
//!
//! Protocol reference: orca `src/main/claude/{claude-stream-json-connection.ts,
//! sdk-transport/claude-agent-sdk-control-requests.ts, structured/launch/
//! claude-structured-launch-args.ts}`. Verified against `claude 2.1.354`.

use super::claude_protocol as proto;
use super::claude_translate::ClaudeTranslator;
use super::driver::{
    BoxFuture, DriverCapabilities, DriverEvent, DriverEventRx, DriverItem, HistoryPage,
    OpenOptions, OpenOutcome, SelectionPatch, TurnInput, UsageSnapshot,
};
use super::{driver::AgentDriver, RuntimeFailure};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{broadcast, oneshot, Mutex};

pub const RUNTIME_TYPE: &str = "claude";
pub const DISPLAY_NAME: &str = "Claude Code";
pub const DEFAULT_BIN: &str = "claude";

/// Idle period after which a resident CLI process is reclaimed.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// How long `initialize` may take before the connection is considered dead.
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(20);
/// Default control-request deadline.
const CONTROL_TIMEOUT: Duration = Duration::from_secs(30);
/// Ring of recent stderr lines kept for failure diagnostics.
const STDERR_TAIL_LINES: usize = 40;

/// Resolve the Claude Code CLI: explicit `cliPath`, then candidates, then PATH.
pub fn resolve_cli(config: &Value) -> Option<PathBuf> {
    if let Some(configured) = config.get("cliPath").and_then(Value::as_str) {
        let trimmed = configured.trim();
        if !trimmed.is_empty() {
            let path = super::expand_home(trimmed);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    for candidate in ["~/.local/bin/claude", "~/.claude/local/claude"] {
        let path = super::expand_home(candidate);
        if path.is_file() {
            return Some(path);
        }
    }
    super::which(DEFAULT_BIN)
}

/// JSON Schema for the runtime config form.
pub fn config_fields() -> Value {
    json!({
        "cliPath": {"type": "string", "title": "本机 claude 可执行文件路径（可选）", "maxLength": 4096},
        "claudeHome": {"type": "string", "title": "Claude 数据目录（默认 ~/.claude）", "maxLength": 4096},
        "model": {"type": "string", "title": "默认模型（可选）", "maxLength": 256},
        "effort": {
            "type": "string",
            "title": "默认思考强度（可选）",
            "enum": EFFORT_LEVELS,
            "default": "high"
        },
        "permissionMode": {
            "type": "string",
            "title": "权限模式（auto = 本地自动放行所有审批）",
            "enum": ["default", "acceptEdits", "bypassPermissions", "plan", "auto"],
            "default": "default"
        },
        "extraArgs": {
            "type": "array",
            "title": "额外命令行参数（与驱动冲突的 flag 会被剔除）",
            "items": {"type": "string"}
        }
    })
}

/// Reasoning effort levels accepted by `claude --effort`.
pub const EFFORT_LEVELS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

// ---------------------------------------------------------------------------
// Model discovery (unchanged: local gateway + bridge)
// ---------------------------------------------------------------------------

/// Where the local Claude Desktop gateway bridge listens.
pub fn bridge_base_url() -> String {
    std::env::var("ANTHROPIC_BASE_URL")
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:18765".to_string())
}

fn bridge_api_key() -> String {
    std::env::var("CLAUDE_LOCAL_KEY")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "claude-desktop-local-key".to_string())
}

/// Read the Agentary model gateway configuration (`~/.agentary/desktop/gateway.json`).
fn gateway_endpoint() -> Option<(u16, String)> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let path = home.join(".agentary").join("desktop").join("gateway.json");
    let text = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    let port = value.get("port").and_then(Value::as_u64).unwrap_or(18832) as u16;
    let key = value
        .get("apiKey")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    Some((port, key))
}

/// Fetch the enabled models from the Agentary gateway (`GET /control/claude-models`).
pub async fn discover_gateway_models() -> Vec<(String, String)> {
    let Some((port, key)) = gateway_endpoint() else {
        return Vec::new();
    };
    let base = format!("http://127.0.0.1:{port}");
    let client = crate::http::HttpClient::new();
    let authorization = format!("Bearer {key}");
    let Ok((status, bytes)) = client
        .get_bytes(
            &base,
            "/control/claude-models",
            &authorization,
            std::time::Duration::from_secs(3),
        )
        .await
    else {
        return Vec::new();
    };
    if status != 200 {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(items) = value.get("models").and_then(Value::as_array) {
        for item in items {
            let Some(id) = item
                .get("id")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())
            else {
                continue;
            };
            let display = item
                .get("display")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())
                .map(str::to_string)
                .or_else(|| {
                    let name = item.get("name").and_then(Value::as_str)?;
                    let channel = item.get("channel").and_then(Value::as_str).unwrap_or("");
                    Some(if channel.is_empty() {
                        name.to_string()
                    } else {
                        format!("{channel} · {name}")
                    })
                })
                .unwrap_or_else(|| id.to_string());
            out.push((id.to_string(), display));
        }
    }
    out
}

/// Fetch the model list from the local Claude Desktop gateway bridge `/v1/models`.
pub async fn discover_bridge_models() -> Vec<(String, String)> {
    let base = bridge_base_url();
    let client = crate::http::HttpClient::new();
    let authorization = format!("Bearer {}", bridge_api_key());
    let Ok((status, bytes)) = client
        .get_bytes(
            &base,
            "/v1/models",
            &authorization,
            std::time::Duration::from_secs(3),
        )
        .await
    else {
        return Vec::new();
    };
    if status != 200 {
        return Vec::new();
    }
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(items) = value.get("data").and_then(Value::as_array) {
        for item in items {
            let Some(id) = item
                .get("id")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())
            else {
                continue;
            };
            let name = item
                .get("display_name")
                .and_then(Value::as_str)
                .filter(|v| !v.trim().is_empty())
                .unwrap_or(id)
                .to_string();
            out.push((id.to_string(), name));
        }
    }
    out
}

/// Run `claude --version` and return the version token (e.g. `2.1.354`).
pub async fn probe_cli_version(program: &PathBuf) -> Option<String> {
    let output = tokio::time::timeout(
        Duration::from_secs(5),
        Command::new(program).arg("--version").output(),
    )
    .await
    .ok()?
    .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    proto::parse_cli_version(&text)
}

/// Probe the CLI version and whether it answers the stream-json
/// `initialize` handshake (which gates `can_use_tool`, mid-turn control
/// requests and `get_context_usage`).
pub async fn probe_cli(program: &PathBuf) -> Option<ProbeResult> {
    if std::env::var_os("AGENTARY_CLAUDE_NO_PROBE").is_some() {
        return None;
    }
    let cli_version = probe_cli_version(program).await;
    let mut command = Command::new(program);
    command
        .args([
            "--print",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--permission-prompt-tool",
            "stdio",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn().ok()?;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let line = proto::control_request("probe-init", "initialize", json!({}));
    let _ = stdin.write_all(format!("{line}\n").as_bytes()).await;
    let _ = stdin.flush().await;
    let mut lines = BufReader::new(stdout).lines();
    let result = tokio::time::timeout(Duration::from_secs(6), lines.next_line()).await;
    let _ = child.start_kill();
    let Ok(Ok(Some(text))) = result else {
        return Some(ProbeResult {
            supports_can_use_tool: false,
            cli_version,
        });
    };
    let Ok(frame) = serde_json::from_str::<Value>(&text) else {
        return Some(ProbeResult {
            supports_can_use_tool: false,
            cli_version,
        });
    };
    let response = frame.get("response").cloned().unwrap_or(Value::Null);
    let ok = response.get("subtype").and_then(Value::as_str) == Some("success");
    let answered = response.get("response").cloned().unwrap_or(Value::Null);
    Some(ProbeResult {
        supports_can_use_tool: ok && can_use_tool_supported(&answered),
        cli_version,
    })
}

// ---------------------------------------------------------------------------
// Local transcript discovery (unchanged) + history projection (extended)
// ---------------------------------------------------------------------------

pub fn claude_home(config: &Value) -> PathBuf {
    config
        .get("claudeHome")
        .or_else(|| config.get("dshHome"))
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(super::expand_home)
        .unwrap_or_else(|| super::expand_home("~/.claude"))
}

fn transcript_files(root: &std::path::Path) -> Vec<PathBuf> {
    let projects = root.join("projects");
    let Ok(entries) = std::fs::read_dir(&projects) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().and_then(|v| v.to_str()) == Some("jsonl") {
                out.push(path);
            }
        }
    }
    out
}

fn parse_iso_ms(value: Option<&str>) -> Option<i64> {
    let raw = value?;
    chrono::DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

/// App message delivered into a desktop CLI peer inbox whose row has not been
/// confirmed in the transcript yet. While it is pending, the sync/projection
/// layers inject it as a user row (dropped by `origin.kind == "peer"`); once
/// the CLI writes the row the same text shows up in the transcript and the
/// pending entry is no longer injected, so the App message never disappears
/// from the phone view.
#[derive(Debug, Clone)]
pub struct PendingPeerUser {
    pub text: String,
    pub sent_at_ms: i64,
    /// The CLI's own reply row after delivery proves the row belongs to this
    /// branch (the CLI may anchor a peer turn above its written row). The
    /// pending row is then retired without patching the transcript.
    pub saw_reply: bool,
    /// Patches applied to the transcript so far (first-turn and after-reply).
    pub injected_iters: u8,
}

/// Connector-side state for the local transcript sync loop (one per namespace).
pub struct ClaudeSyncState {
    pub namespace: String,
    pub runtime_id: String,
    pub home: PathBuf,
    /// Fingerprint last published per external session id.
    pub published: StdMutex<HashMap<String, String>>,
    /// Last derived live status per external session id ("running" / "idle").
    pub last_status: StdMutex<HashMap<String, String>>,
    /// External session ids seen in the previous scan, persisted across
    /// Connector restarts so a transcript deleted while the Connector was
    /// down is still reported as `missing` on the next scan.
    pub seen_path: Option<PathBuf>,
    /// external session id → App messages delivered into the peer inbox and
    /// not yet confirmed in the transcript.
    pub pending_peer: StdMutex<HashMap<String, Vec<PendingPeerUser>>>,
}

impl ClaudeSyncState {
    pub fn new(namespace: String, runtime_id: String, home: PathBuf) -> Self {
        Self {
            namespace,
            runtime_id,
            home,
            published: StdMutex::new(HashMap::new()),
            last_status: StdMutex::new(HashMap::new()),
            seen_path: None,
            pending_peer: StdMutex::new(HashMap::new()),
        }
    }

    /// Load the persisted seen-id set (empty when the file is absent or
    /// unreadable — a corrupt cache just behaves like a fresh start).
    pub fn load_seen(&self) -> HashSet<String> {
        let Some(path) = &self.seen_path else {
            return HashSet::new();
        };
        let Ok(text) = std::fs::read_to_string(path) else {
            return HashSet::new();
        };
        serde_json::from_str::<Vec<String>>(&text)
            .map(|ids| ids.into_iter().collect())
            .unwrap_or_default()
    }

    /// Persist the current scan's ids atomically (temp file + rename) so the
    /// next scan (or restart) knows which transcripts disappeared.
    pub fn save_seen(&self, ids: &HashSet<String>) {
        let Some(path) = &self.seen_path else {
            return;
        };
        let mut list: Vec<&String> = ids.iter().collect();
        list.sort();
        let Ok(encoded) = serde_json::to_string(&list) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, encoded).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

// ---------------------------------------------------------------------------
// Desktop session records (Claude-3p "Code" tab)
// ---------------------------------------------------------------------------
//
// A transcript in `~/.claude/projects/**/<id>.jsonl` is not by itself a
// session the desktop lists: the Claude desktop app (Claude-3p, Code tab)
// renders its sidebar from `claude-code-sessions/<account>/<org>/local_*.json`
// CCD records, one `cliSessionId` each. Records are written by the Electron
// main process only, so a transcript created by a Connector-launched CLI (or
// by a peer-delivered App turn) never gets one and the desktop stays blind to
// it. The connector sync writes a pointer record for such transcripts so the
// App-started conversation shows up on the desktop; once the desktop writes
// its own record for the same `cliSessionId`, the pointer is redundant and is
// dropped.

/// Desktop (Claude-3p "Code" tab) session pointer written for the App-created
/// transcripts the sync loop sees.
#[derive(Debug, Clone)]
pub struct DesktopSessionWrite {
    /// Full path of the `local_<uuid>.json` record.
    pub path: PathBuf,
    /// Serialized record body.
    pub body: String,
    /// `cliSessionId` of the transcript the record points at.
    pub cli_session_id: String,
}

/// One `local_*.json` CCD record found under the desktop session store.
#[derive(Debug, Clone)]
pub struct DesktopIndexEntry {
    pub path: PathBuf,
    pub cli_session_id: Option<String>,
    pub created_at: i64,
    pub last_activity: i64,
    /// The record body carries the marker written by this connector; a
    /// desktop-owned record never has it.
    pub connector_pointer: bool,
}

fn parse_ms_value(value: Option<&Value>) -> Option<i64> {
    match value {
        Some(Value::Number(number)) => number.as_i64(),
        Some(Value::String(text)) => text.parse::<i64>().ok(),
        _ => None,
    }
}

/// Locate the desktop's CCD session store. The desktop keeps its Electron
/// `userData` at `~/.config/Claude-3p` (or `Claude` on older installs); a
/// custom `CLAUDE_CONFIG_DIR` puts `claude-code-sessions` in its parent
/// directory instead, so that sibling is checked first.
pub fn desktop_sessions_root(home: &std::path::Path) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(parent) = home.parent() {
        candidates.push(parent.to_path_buf());
    }
    if let Some(config_dir) = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
        candidates.push(config_dir.join("Claude-3p"));
        candidates.push(config_dir.join("Claude"));
    } else if let Some(user_home) = std::env::var_os("HOME").map(PathBuf::from) {
        candidates.push(user_home.join(".config").join("Claude-3p"));
        candidates.push(user_home.join(".config").join("Claude"));
    }
    for candidate in candidates {
        let dir = candidate.join("claude-code-sessions");
        if dir.is_dir() {
            return Some(dir);
        }
    }
    None
}

/// Read every CCD record under `<root>/<account>/<org>/local_*.json`.
/// Corrupt or foreign records are skipped: a broken pointer must never take
/// down the sync loop.
pub fn scan_desktop_index(root: &std::path::Path) -> Vec<DesktopIndexEntry> {
    let mut out = Vec::new();
    let Ok(accounts) = std::fs::read_dir(root) else {
        return out;
    };
    for account in accounts.flatten() {
        if !account.path().is_dir() {
            continue;
        }
        let Ok(orgs) = std::fs::read_dir(account.path()) else {
            continue;
        };
        for org in orgs.flatten() {
            if !org.path().is_dir() {
                continue;
            }
            let Ok(files) = std::fs::read_dir(org.path()) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name();
                let Some(name) = name.to_str() else { continue };
                if !name.starts_with("local_") || !name.ends_with(".json") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(file.path()) else {
                    continue;
                };
                let Ok(record) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                // A pointer written by an earlier connector version predates
                // the marker: `local_<cliSessionId>.json` named after the
                // transcript itself was never written by the desktop.
                let cli_session_id = record
                    .get("cliSessionId")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string);
                let marked = record
                    .get("connectorKeyHolders")
                    .and_then(|holders| holders.get("agentaryConnectorSync"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let named_after_transcript = cli_session_id
                    .as_deref()
                    .is_some_and(|cli| name == format!("local_{cli}.json"));
                out.push(DesktopIndexEntry {
                    path: file.path(),
                    cli_session_id,
                    created_at: parse_ms_value(record.get("createdAt")).unwrap_or(0),
                    last_activity: parse_ms_value(record.get("lastActivityAt")).unwrap_or(0),
                    connector_pointer: marked || named_after_transcript,
                });
            }
        }
    }
    out
}

/// Pick the account/org directory new records go to: the one holding the most
/// records (there is one in practice; an empty directory could exist from a
/// previous sign-in).
pub fn desktop_account_dir(root: &std::path::Path, index: &[DesktopIndexEntry]) -> Option<PathBuf> {
    let mut counts: HashMap<PathBuf, usize> = HashMap::new();
    for entry in index {
        if let Some(dir) = entry.path.parent() {
            *counts.entry(dir.to_path_buf()).or_default() += 1;
        }
    }
    if let Some((dir, _)) = counts
        .into_iter()
        .max_by(|(a, a_count), (b, b_count)| a_count.cmp(b_count).then_with(|| b.cmp(a)))
    {
        return Some(dir);
    }
    for account in std::fs::read_dir(root).ok()?.flatten() {
        if !account.path().is_dir() {
            continue;
        }
        for org in std::fs::read_dir(account.path()).ok()?.flatten() {
            if org.path().is_dir() {
                return Some(org.path());
            }
        }
    }
    None
}

/// A CCD record body for a transcript that has no desktop record yet. The
/// shape mirrors the desktop's own records so its loader accepts the file;
/// `connectorKeyHolders.agentaryConnectorSync` marks it as our pointer (the
/// desktop never sets that key, so once the desktop writes its own record for
/// the same `cliSessionId` the pointer can be told apart and dropped).
fn desktop_record_body(cli_session_id: &str, summary: &ClaudeSessionSummary, now_ms: i64) -> Value {
    let cwd = summary
        .cwd
        .clone()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| std::env::var("HOME").unwrap_or_else(|_| "/".to_string()));
    let created = if summary.created_at_ms > 0 {
        summary.created_at_ms
    } else {
        now_ms
    };
    let last_activity = if summary.last_activity_ms > 0 {
        summary.last_activity_ms.max(created)
    } else {
        now_ms.max(created)
    };
    let title = summary
        .title
        .clone()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "会话".to_string());
    json!({
        "recordKind": "ccd",
        "sessionId": format!("local_{cli_session_id}"),
        "cliSessionId": cli_session_id,
        "cwd": cwd,
        "originCwd": cwd,
        "folderPlace": {"cwd": cwd, "realPath": cwd},
        "lastFocusedAt": now_ms,
        "createdAt": created,
        "lastActivityAt": last_activity,
        "lastTurnEdgeAt": last_activity,
        "isArchived": false,
        "title": title,
        "titleSource": "auto",
        "permissionMode": "default",
        "remoteMcpServersConfig": [],
        "completedTurns": 0,
        "usedBeforeMcpScan": false,
        "interruptedAwaitingPerson": null,
        "lastSpawnRootDetected": false,
        "bypassChosenInApp": false,
        "autoChosenInApp": false,
        "appSpokeLast": false,
        "startedFromEnvironmentId": null,
        "remoteControlAutoEligible": false,
        "steeredByRemoteClient": false,
        "alwaysAllowedReasons": [],
        "sessionPermissionUpdates": [],
        "classifierSummaryEnabled": true,
        "reportFindingsCard": true,
        "turnBoxDeclared": true,
        "turnBoxMounted": true,
        "autoModeServerFallbackPrompt": true,
        "spawnSeed": {},
        "connectorKeyHolders": {"agentaryConnectorSync": true},
    })
}

/// Plan the desktop session record work for one sync pass.
///
/// * a transcript that has a CCD record (its own or the desktop's) is left
///   alone — the desktop list already shows it;
/// * a transcript with none gets a pointer record in `account_dir`;
/// * a pointer record whose transcript now has a desktop-owned record for the
///   same `cliSessionId` is removed (the desktop adopted the session under its
///   own `local_<uuid>.json`);
/// * a pointer record whose transcript disappeared is removed.
///
/// `sessions` is the full scan (so "disappeared" is judged against it), not
/// just the changed subset.
/// Scratch transcripts (`/tmp/...`, e2e harness runs) never get a pointer.
fn summary_is_scratch(summary: &ClaudeSessionSummary) -> bool {
    let cwd = summary.cwd.as_deref().unwrap_or("");
    cwd == "/tmp" || cwd.starts_with("/tmp/") || cwd.starts_with("/private/tmp/")
}

pub fn plan_desktop_sync(
    root: &std::path::Path,
    sessions: &[ClaudeSessionSummary],
    index: &[DesktopIndexEntry],
) -> (Vec<PathBuf>, Vec<DesktopSessionWrite>) {
    let _ = root;
    let mut remove: Vec<PathBuf> = Vec::new();
    let mut writes: Vec<DesktopSessionWrite> = Vec::new();
    let desktop_owned: HashSet<&str> = index
        .iter()
        .filter(|entry| !entry.connector_pointer)
        .filter_map(|entry| entry.cli_session_id.as_deref())
        .collect();
    let account_dir = desktop_account_dir(root, index);
    let now_ms = chrono::Utc::now().timestamp_millis();
    for entry in index {
        if !entry.connector_pointer {
            continue;
        }
        let cli = entry.cli_session_id.as_deref().unwrap_or("");
        let transcript = sessions.iter().find(|session| session.external_id == cli);
        let transcript_live = transcript.is_some();
        let adopted = desktop_owned.contains(cli);
        // A pointer whose transcript lives in `/tmp` was written by an older
        // build (or a harness run); it should never be in the desktop list.
        let scratch = transcript.is_some_and(summary_is_scratch);
        if adopted || !transcript_live || scratch {
            remove.push(entry.path.clone());
        }
    }
    let Some(account_dir) = account_dir else {
        return (remove, writes);
    };
    let has_pointer: HashSet<&str> = index
        .iter()
        .filter(|entry| entry.connector_pointer)
        .filter_map(|entry| entry.cli_session_id.as_deref())
        .collect();
    for session in sessions {
        let cli = session.external_id.as_str();
        // Scratch transcripts (`/tmp/...`, e2e harness runs) are not real
        // conversations; listing them in the desktop sidebar is noise.
        if summary_is_scratch(session) {
            continue;
        }
        if desktop_owned.contains(cli)
            || has_pointer.contains(cli)
            || remove.iter().any(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name == format!("local_{cli}.json"))
            })
        {
            continue;
        }
        let path = account_dir.join(format!("local_{cli}.json"));
        if path.exists() {
            continue;
        }
        writes.push(DesktopSessionWrite {
            path,
            body: desktop_record_body(cli, session, now_ms).to_string(),
            cli_session_id: cli.to_string(),
        });
    }
    (remove, writes)
}

/// Apply a plan to disk. Writes are atomic (temp + rename) and never
/// overwrite a record that appeared after the scan; removal only touches
/// files carrying the connector pointer marker.
pub fn apply_desktop_sync(
    root: &std::path::Path,
    sessions: &[ClaudeSessionSummary],
    index: &[DesktopIndexEntry],
) -> (usize, usize) {
    let (remove, writes) = plan_desktop_sync(root, sessions, index);
    let mut removed = 0;
    for path in remove {
        // Re-check the marker: a desktop-owned record must never be deleted
        // even if its cliSessionId matched a pointer's.
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(record) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let still_ours = record
            .get("connectorKeyHolders")
            .and_then(|holders| holders.get("agentaryConnectorSync"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if still_ours && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    let mut written = 0;
    for write in writes {
        if write.path.exists() {
            continue;
        }
        if let Some(parent) = write.path.parent() {
            if std::fs::create_dir_all(parent).is_err() {
                continue;
            }
        }
        let tmp = write.path.with_extension("json.tmp");
        if std::fs::write(&tmp, &write.body).is_ok() && std::fs::rename(&tmp, &write.path).is_ok() {
            written += 1;
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    (removed, written)
}

/// One Claude Code conversation discovered from `~/.claude/projects`.
#[derive(Debug, Clone)]
pub struct ClaudeSessionSummary {
    pub external_id: String,
    pub cwd: Option<String>,
    pub title: Option<String>,
    pub last_activity_ms: i64,
    pub created_at_ms: i64,
    pub log_path: PathBuf,
    pub fingerprint: String,
}

/// Scan every transcript and produce one summary per session.
pub fn scan_sessions(root: &std::path::Path) -> Vec<ClaudeSessionSummary> {
    let mut out = Vec::new();
    for path in transcript_files(root) {
        if let Some(summary) = scan_one(&path) {
            out.push(summary);
        }
    }
    out
}

fn scan_one(path: &std::path::Path) -> Option<ClaudeSessionSummary> {
    let meta = std::fs::metadata(path).ok()?;
    let len = meta.len();
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let fingerprint = format!("{len}:{mtime_ns}");
    let text = std::fs::read_to_string(path).ok()?;
    let mut external_id: Option<String> = None;
    let mut cwd: Option<String> = None;
    let mut title: Option<String> = None;
    let mut first_time: Option<i64> = None;
    let mut last_time: Option<i64> = None;
    let mut first_user_text: Option<String> = None;
    for line in text.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let kind = entry.get("type").and_then(Value::as_str).unwrap_or("");
        if external_id.is_none() {
            if let Some(id) = entry.get("sessionId").and_then(Value::as_str) {
                if !id.is_empty() {
                    external_id = Some(id.to_string());
                }
            }
        }
        if cwd.is_none() {
            if let Some(value) = entry.get("cwd").and_then(Value::as_str) {
                if !value.is_empty() {
                    cwd = Some(value.to_string());
                }
            }
        }
        if let Some(ms) = parse_iso_ms(entry.get("timestamp").and_then(Value::as_str)) {
            first_time = Some(first_time.map_or(ms, |v| v.min(ms)));
            last_time = Some(last_time.map_or(ms, |v| v.max(ms)));
        }
        match kind {
            "custom-title" => {
                if let Some(value) = entry.get("customTitle").and_then(Value::as_str) {
                    if !value.trim().is_empty() {
                        title = Some(value.trim().to_string());
                    }
                }
            }
            "user" if first_user_text.is_none() => {
                if entry.get("isSidechain").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                if proto::is_injected_user_message(&entry) {
                    continue;
                }
                if let Some(msg) = entry.get("message") {
                    if let Some(content) = msg.get("content") {
                        let text = if let Some(s) = content.as_str() {
                            Some(s.to_string())
                        } else if let Some(blocks) = content.as_array() {
                            blocks.iter().find_map(|b| {
                                (b.get("type").and_then(Value::as_str) == Some("text"))
                                    .then(|| b.get("text").and_then(Value::as_str))
                                    .flatten()
                                    .map(str::to_string)
                            })
                        } else {
                            None
                        };
                        if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
                            first_user_text = Some(text);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let external_id = external_id.or_else(|| {
        path.file_stem()
            .and_then(|v| v.to_str())
            .map(str::to_string)
    })?;
    let title = title.or_else(|| {
        first_user_text.as_deref().map(|t| {
            t.lines()
                .next()
                .unwrap_or(t)
                .chars()
                .take(120)
                .collect::<String>()
        })
    });
    Some(ClaudeSessionSummary {
        external_id,
        cwd,
        title,
        last_activity_ms: last_time.unwrap_or(0),
        created_at_ms: first_time.unwrap_or(0),
        log_path: path.to_path_buf(),
        fingerprint,
    })
}

/// Lightweight metadata for one transcript, used when the Connector meets a
/// Claude session row it has no in-memory record for yet (imported inventory
/// row or a transcript created outside the Connector). Parses the file once.
#[derive(Debug, Clone, Default)]
pub struct ClaudeTranscriptMeta {
    pub cwd: Option<String>,
    pub title: Option<String>,
    pub created_at_ms: i64,
    pub last_activity_ms: i64,
}

pub fn read_transcript_meta(path: &std::path::Path) -> Option<ClaudeTranscriptMeta> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut meta = ClaudeTranscriptMeta::default();
    let mut first_user_text: Option<String> = None;
    for line in text.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if meta.cwd.is_none() {
            if let Some(value) = entry.get("cwd").and_then(Value::as_str) {
                if !value.is_empty() {
                    meta.cwd = Some(value.to_string());
                }
            }
        }
        if let Some(ms) = parse_iso_ms(entry.get("timestamp").and_then(Value::as_str)) {
            if meta.created_at_ms == 0 || ms < meta.created_at_ms {
                meta.created_at_ms = ms;
            }
            if ms > meta.last_activity_ms {
                meta.last_activity_ms = ms;
            }
        }
        let kind = entry.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "custom-title" => {
                if let Some(value) = entry.get("customTitle").and_then(Value::as_str) {
                    if !value.trim().is_empty() {
                        meta.title = Some(value.trim().to_string());
                    }
                }
            }
            "user" if first_user_text.is_none() => {
                if entry.get("isSidechain").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                if proto::is_injected_user_message(&entry) {
                    continue;
                }
                let text = entry
                    .get("message")
                    .and_then(|msg| msg.get("content"))
                    .and_then(|content| {
                        if let Some(s) = content.as_str() {
                            Some(s.to_string())
                        } else {
                            content.as_array().and_then(|blocks| {
                                blocks.iter().find_map(|b| {
                                    (b.get("type").and_then(Value::as_str) == Some("text"))
                                        .then(|| b.get("text").and_then(Value::as_str))
                                        .flatten()
                                        .map(str::to_string)
                                })
                            })
                        }
                    })
                    .filter(|t| !t.trim().is_empty());
                first_user_text = text;
            }
            _ => {}
        }
    }
    if meta.title.is_none() {
        meta.title = first_user_text.map(|t| {
            t.lines()
                .next()
                .unwrap_or(&t)
                .chars()
                .take(120)
                .collect::<String>()
        });
    }
    Some(meta)
}

/// Locate the transcript file for one Claude session id.
pub fn find_transcript(root: &std::path::Path, external_id: &str) -> Option<PathBuf> {
    transcript_files(root)
        .into_iter()
        .find(|path| path.file_stem().and_then(|v| v.to_str()) == Some(external_id))
}

/// A Claude Code CLI process started by Claude Desktop that currently has
/// `sessionId` loaded. That process owns the conversation's live branch: a
/// `--resume` from a second CLI forks a sibling branch at the same parent,
/// and the desktop UI (which renders the chain from its own leaf) never sees
/// the forked turn. Delivering into the desktop CLI's peer inbox instead runs
/// the turn in the same process, on the same branch both views share.
#[derive(Debug, Clone)]
pub struct DesktopCli {
    pub pid: u32,
    pub status: String,
    pub socket_path: PathBuf,
    pub peer_token: String,
    /// Peer parity class of the desktop CLI (`"bypass"` / `"prompting"`),
    /// read from its `--permission-mode` command-line flag. `None` when the
    /// mode could not be determined; peer delivery is then skipped.
    pub mode_class: Option<String>,
}

/// Read the permission-mode class the CLI process was launched with.
/// `/proc/<pid>/cmdline` is NUL separated and carries the launch flags the
/// CLI itself uses for its peer-message parity check.
fn proc_permission_mode(pid: u32) -> Option<String> {
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let args: Vec<String> = raw
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect();
    let mut mode: Option<String> = None;
    let mut dangerously_skip = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if let Some(value) = arg.strip_prefix("--permission-mode=") {
            mode = Some(value.to_string());
        } else if arg == "--permission-mode" {
            mode = iter.next().cloned();
        } else if arg == "--dangerously-skip-permissions" {
            dangerously_skip = true;
        }
    }
    let mode = mode.or_else(|| dangerously_skip.then(|| "bypassPermissions".to_string()))?;
    Some(proto::permission_mode_class(&mode).to_string())
}

/// Find the live Claude Desktop CLI attached to `external_id`.
///
/// Reads the CLI's own registry (`<home>/sessions/<pid>.json`): desktop
/// processes carry a `hostSessionId`, Connector-spawned ones do not. The peer
/// auth token sits next to it in `<pid>.<sha256(socket path)>.key`.
pub fn find_desktop_cli(home: &std::path::Path, external_id: &str) -> Option<DesktopCli> {
    let sessions = home.join("sessions");
    let entries = std::fs::read_dir(&sessions).ok()?;
    let mut best: Option<(u64, DesktopCli)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|v| v.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if value.get("sessionId").and_then(Value::as_str) != Some(external_id) {
            continue;
        }
        if value
            .get("hostSessionId")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
        {
            continue;
        }
        let Some(pid) = value.get("pid").and_then(Value::as_u64) else {
            continue;
        };
        let Some(socket) = value.get("messagingSocketPath").and_then(Value::as_str) else {
            continue;
        };
        if !std::path::Path::new(socket).exists()
            || !std::path::Path::new(&format!("/proc/{pid}")).exists()
        {
            continue;
        }
        let digest = super::dsh::sha256_hex(socket);
        let Ok(key_text) = std::fs::read_to_string(sessions.join(format!("{pid}.{digest}.key")))
        else {
            continue;
        };
        let Ok(key) = serde_json::from_str::<Value>(&key_text) else {
            continue;
        };
        let Some(token) = key.get("peerToken").and_then(Value::as_str) else {
            continue;
        };
        let updated = value.get("updatedAt").and_then(Value::as_u64).unwrap_or(0);
        let candidate = DesktopCli {
            pid: pid as u32,
            status: value
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("idle")
                .to_string(),
            socket_path: PathBuf::from(socket),
            peer_token: token.to_string(),
            mode_class: proc_permission_mode(pid as u32),
        };
        if best.as_ref().is_none_or(|(seen, _)| updated >= *seen) {
            best = Some((updated, candidate));
        }
    }
    best.map(|(_, cli)| cli)
}

/// Deliver one user message into a live Claude CLI's peer inbox: an auth line
/// (`{"type":"auth","token":...}`) followed by a stream-json user frame.
///
/// The text is wrapped in the CLI's `<cross-session-message from-mode="…">`
/// envelope so the recipient's permission-mode parity check passes: a
/// bypassPermissions desktop session holds peer messages that don't assert a
/// mode class (cause `no-mode-asserted`), and in a prompting session the
/// message is delivered directly. `from-mode` mirrors the recipient's own
/// class (the Connector is the user's App, not another agent), so same-class
/// delivery always holds. Without a known class we refuse to send and let the
/// caller fall back to the Connector-owned CLI path.
pub async fn peer_send_message(cli: &DesktopCli, text: &str) -> Result<(), String> {
    let mode_class = cli
        .mode_class
        .as_deref()
        .ok_or_else(|| format!("permission mode of desktop cli {} is unknown", cli.pid))?;
    let wrapped = proto::cross_session_message(mode_class, text);
    let mut stream = tokio::net::UnixStream::connect(&cli.socket_path)
        .await
        .map_err(|error| format!("connect {}: {error}", cli.socket_path.display()))?;
    let auth = json!({"type": "auth", "token": cli.peer_token});
    let message = json!({"type": "user", "message": {"role": "user", "content": wrapped}});
    let payload = format!(
        "{}\n{}\n",
        serde_json::to_string(&auth).map_err(|error| error.to_string())?,
        serde_json::to_string(&message).map_err(|error| error.to_string())?
    );
    stream
        .write_all(payload.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    stream.flush().await.map_err(|error| error.to_string())?;
    let _ = stream.shutdown().await;
    Ok(())
}

/// How far a peer-delivered turn has got in the transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerTurnStatus {
    /// The CLI has not written the peer user row yet (still queued behind a
    /// running turn, or the delivery never reached the inbox).
    Pending,
    /// The user row is in and the model has not finished its reply.
    Running,
    /// A final assistant row (stop_reason end_turn / stop_sequence) follows.
    Finished,
}

/// Inspect the transcript for the peer-delivered turn carrying `text`: a
/// `user` row with `origin.kind == "peer"` whose wrapped content contains the
/// text, then the first final (non-tool_use) assistant row after it.
pub fn peer_turn_status(path: &std::path::Path, text: &str, sent_at_ms: i64) -> PeerTurnStatus {
    let Ok(body) = std::fs::read_to_string(path) else {
        return PeerTurnStatus::Pending;
    };
    let mut user_ts: Option<i64> = None;
    let mut saw_assistant = false;
    // The peer row plus a final reply row (or only the reply row, once the
    // row itself has scrolled past whatever window we read) is what marks
    // the turn finished; the caller only invokes this for the text it just
    // delivered.
    for line in body.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let ts = parse_iso_ms(entry.get("timestamp").and_then(Value::as_str));
        let kind = entry.get("type").and_then(Value::as_str).unwrap_or("");
        if user_ts.is_none() {
            if kind != "user" {
                continue;
            }
            let is_peer = entry
                .get("origin")
                .and_then(|origin| origin.get("kind"))
                .and_then(Value::as_str)
                == Some("peer");
            if !is_peer || ts.is_some_and(|ms| ms < sent_at_ms - 5000) {
                continue;
            }
            let content = entry
                .get("message")
                .and_then(|msg| msg.get("content"))
                .and_then(|content| content.as_str())
                .unwrap_or("");
            if content.contains(text) {
                user_ts = ts;
            }
            continue;
        }
        if kind != "assistant" {
            continue;
        }
        let stop = entry
            .get("message")
            .and_then(|msg| msg.get("stop_reason"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let after_user = ts
            .zip(user_ts)
            .is_none_or(|(assistant_ms, user_ms)| assistant_ms >= user_ms);
        if after_user {
            if matches!(stop, "end_turn" | "stop_sequence" | "max_tokens") {
                return PeerTurnStatus::Finished;
            }
            saw_assistant = true;
        }
    }
    if saw_assistant || user_ts.is_some() {
        PeerTurnStatus::Running
    } else {
        PeerTurnStatus::Pending
    }
}

/// Project one transcript into timeline items. Text, thinking and tool
/// calls/results are emitted; item ids and the tool pairing rules are the
/// same as the live translator (same item id for the same tool_use id), so a
/// refresh after a live turn replaces rows instead of duplicating them.
pub fn project_history(
    external_id: &str,
    platform_id: &str,
    path: &std::path::Path,
) -> Result<Vec<DriverItem>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut items: Vec<DriverItem> = Vec::new();
    let mut order: i64 = 0;
    // tool_use_id → index in `items`.
    let mut tool_index: HashMap<String, usize> = HashMap::new();
    for line in text.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let kind = entry.get("type").and_then(Value::as_str).unwrap_or("");
        if kind != "user" && kind != "assistant" {
            continue;
        }
        if entry.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if kind == "user" && proto::is_injected_user_message(&entry) {
            continue;
        }
        let Some(msg) = entry.get("message") else {
            continue;
        };
        let blocks: Vec<Value> = match msg.get("content") {
            Some(Value::String(s)) => vec![json!({"type": "text", "text": s})],
            Some(Value::Array(arr)) => arr.clone(),
            _ => continue,
        };
        let ts = entry
            .get("timestamp")
            .and_then(Value::as_str)
            .map(str::to_string);
        let model = msg
            .get("model")
            .and_then(Value::as_str)
            .filter(|model| !model.is_empty() && *model != "<synthetic>")
            .map(str::to_string);
        let role = if kind == "user" { "user" } else { "assistant" };
        // A human prompt row (plain text, not a tool result) projects as a
        // role:"user" message so a refresh keeps the user side of the
        // conversation. Tool-result-only rows keep the existing handling.
        if kind == "user"
            && !blocks
                .iter()
                .any(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
            && (entry.get("isMeta").and_then(Value::as_bool) != Some(true)
                || proto::is_peer_user_message(&entry)
                || proto::is_peer_envelope_user_message(&entry))
        {
            let text = if proto::is_peer_user_message(&entry)
                || proto::is_peer_envelope_user_message(&entry)
            {
                // Peer-delivered App message: show what the user typed, not
                // the CLI's "Another Claude session sent a message" wrapper.
                match proto::peer_message_text(&entry) {
                    Some(text) => text,
                    None => continue,
                }
            } else {
                blocks
                    .iter()
                    .filter_map(|block| {
                        (block.get("type").and_then(Value::as_str) == Some("text"))
                            .then(|| block.get("text").and_then(Value::as_str))
                            .flatten()
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            if text.trim().is_empty() {
                continue;
            }
            order += 1;
            // Match the id the live translator emits for the echoed user
            // frame (`item_for("message", "user:<uuid>")`), so a refresh
            // reconciles the same row instead of duplicating it.
            let key = entry
                .get("uuid")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(|uuid| format!("user:{uuid}"))
                .unwrap_or_else(|| format!("user:{}", &super::dsh::sha256_hex(&text)[..16]));
            items.push(DriverItem {
                id: super::driver::item_id(external_id, "message", &key),
                item_type: "message".into(),
                status: "done".into(),
                role: Some("user".into()),
                content: json!({"kind": "markdown", "format": "markdown", "text": text}),
                order_seq: order,
                revision: 1,
                created_at: ts.clone(),
                updated_at: ts.clone(),
                client_message_id: None,
            });
            continue;
        }
        let message_id = msg.get("id").and_then(Value::as_str).unwrap_or("");
        // Block index is counted over *all* blocks in the transcript message,
        // exactly like the live `stream_event` content block index, so the
        // ids match (`block:{message_id}:{index}`).
        for (index, block) in blocks.iter().enumerate() {
            let block_index = index as u64;
            let block_type = block.get("type").and_then(Value::as_str).unwrap_or("");
            match block_type {
                "text" if kind == "assistant" => {
                    let Some(body) = block.get("text").and_then(Value::as_str) else {
                        continue;
                    };
                    if body.trim().is_empty() {
                        continue;
                    }
                    order += 1;
                    let key = if message_id.is_empty() {
                        format!("m{order}")
                    } else {
                        format!("block:{message_id}:{block_index}")
                    };
                    let content = json!({"kind": "markdown", "format": "markdown", "text": body});
                    let mut item = DriverItem {
                        id: super::driver::item_id(external_id, "message", &key),
                        item_type: "message".into(),
                        status: "done".into(),
                        role: Some(role.to_string()),
                        content,
                        order_seq: order,
                        revision: 1,
                        created_at: ts.clone(),
                        updated_at: ts.clone(),
                        client_message_id: None,
                    };
                    if let Some(model) = &model {
                        item.content["model"] = json!(model);
                        item.content["provider"] = json!("claude");
                    }
                    items.push(item);
                }
                "thinking" => {
                    let Some(body) = block.get("thinking").and_then(Value::as_str) else {
                        continue;
                    };
                    if body.trim().is_empty() {
                        continue;
                    }
                    order += 1;
                    let key = format!("block:{message_id}:{block_index}");
                    let content = json!({
                        "kind": "thinking",
                        "format": "markdown",
                        "text": body,
                        "collapsed": true,
                        "model": model,
                        "provider": "claude",
                    });
                    items.push(DriverItem {
                        id: super::driver::item_id(external_id, "thinking", &key),
                        item_type: "message".into(),
                        status: "done".into(),
                        role: Some("assistant".into()),
                        content,
                        order_seq: order,
                        revision: 1,
                        created_at: ts.clone(),
                        updated_at: ts.clone(),
                        client_message_id: None,
                    });
                }
                "tool_use" => {
                    let call_id = block.get("id").and_then(Value::as_str).unwrap_or("");
                    let name = block.get("name").and_then(Value::as_str).unwrap_or("tool");
                    if call_id.is_empty() {
                        continue;
                    }
                    let input = block.get("input").cloned().unwrap_or(json!({}));
                    order += 1;
                    let content =
                        tool_content(name, &input, "running", None, None, model.as_deref());
                    let item = DriverItem {
                        id: super::driver::item_id(external_id, "tool", call_id),
                        item_type: "tool".into(),
                        status: "running".into(),
                        role: Some("assistant".into()),
                        content,
                        order_seq: order,
                        revision: 1,
                        created_at: ts.clone(),
                        updated_at: ts.clone(),
                        client_message_id: None,
                    };
                    tool_index.insert(call_id.to_string(), items.len());
                    items.push(item);
                }
                "tool_result" => {
                    let call_id = block
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if call_id.is_empty() {
                        continue;
                    }
                    let output =
                        proto::tool_result_text(block.get("content").unwrap_or(&Value::Null));
                    let failed = proto::tool_result_failed(block);
                    let status = if failed { "failed" } else { "completed" };
                    match tool_index.get(call_id).copied() {
                        Some(index) => {
                            let item = &mut items[index];
                            item.status = status.into();
                            item.content["status"] = json!(status);
                            item.content["output"] = json!(output);
                            if failed {
                                item.content["error"] = json!(output);
                            }
                            if let Some(ts) = &ts {
                                item.updated_at = Some(ts.clone());
                            }
                        }
                        None => {
                            order += 1;
                            let content = json!({
                                "kind": "tool_result",
                                "tool":"tool",
                                "name": "tool",
                                "callId": call_id,
                                "status": status,
                                "input": {},
                                "output": output,
                                "provider": "claude",
                            });
                            items.push(DriverItem {
                                id: super::driver::item_id(external_id, "tool", call_id),
                                item_type: "tool".into(),
                                status: status.into(),
                                role: Some("assistant".into()),
                                content,
                                order_seq: order,
                                revision: 1,
                                created_at: ts.clone(),
                                updated_at: ts.clone(),
                                client_message_id: None,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        // Attach per-message usage to the last assistant text row of the turn.
        if kind == "assistant" {
            if let Some(usage) = msg.get("usage").and_then(|usage| {
                super::driver::UsageSnapshot::from_provider_usage(usage, model.as_deref())
            }) {
                if let Some(last) = items
                    .iter_mut()
                    .rev()
                    .find(|item| item.role.as_deref() == Some("assistant") && item.created_at == ts)
                {
                    last.content["usage"] = usage.to_json();
                }
            }
        }
    }
    let _ = platform_id;
    items.sort_by_key(|item| item.order_seq);
    Ok(items)
}

/// Whether the transcript already carries `text` as a real peer/app user row
/// written at or after `sent_at_ms`.
pub fn transcript_has_user_text(path: &std::path::Path, text: &str, sent_at_ms: i64) -> bool {
    let Ok(body) = std::fs::read_to_string(path) else {
        return false;
    };
    let needle = text.trim();
    if needle.is_empty() {
        return false;
    }
    for line in body.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if entry.get("type").and_then(Value::as_str) != Some("user") {
            continue;
        }
        if parse_iso_ms(entry.get("timestamp").and_then(Value::as_str))
            .is_some_and(|ms| ms + 2000 < sent_at_ms)
        {
            continue;
        }
        let extracted = proto::peer_message_text(&entry).or_else(|| {
            let content = entry.get("message").and_then(|m| m.get("content"))?;
            match content {
                Value::String(s) => Some(s.clone()),
                Value::Array(blocks) => blocks.iter().find_map(|b| {
                    (b.get("type").and_then(Value::as_str) == Some("text"))
                        .then(|| b.get("text").and_then(Value::as_str))
                        .flatten()
                        .map(str::to_string)
                }),
                _ => None,
            }
        });
        let from_app = entry
            .get("origin")
            .and_then(|origin| origin.get("kind"))
            .and_then(Value::as_str)
            .is_some_and(|kind| kind == "peer" || kind == "human");
        let wrapped = entry
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(|c| c.as_str())
            .is_some_and(|raw| raw.starts_with("Another Claude session sent a message"));
        if (from_app || wrapped) && extracted.is_some_and(|found| found.contains(needle)) {
            return true;
        }
    }
    false
}

/// The last final assistant reply at or after `sent_at_ms` — proof that the
/// desktop CLI received and answered a peer-delivered App message, also when
/// the CLI anchored its written user row above the projected conversation.
pub fn reply_after(path: &std::path::Path, sent_at_ms: i64) -> Option<i64> {
    let body = std::fs::read_to_string(path).ok()?;
    let mut last: Option<i64> = None;
    for line in body.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if entry.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let ts = parse_iso_ms(entry.get("timestamp").and_then(Value::as_str));
        // An assistant row counts as the answer only when it is written
        // after the message was sent. No skew allowance here: a reply
        // to an earlier message is timestamped before the send.
        if ts.is_some_and(|ms| ms <= sent_at_ms) {
            continue;
        }
        let stop = entry
            .get("message")
            .and_then(|msg| msg.get("stop_reason"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if matches!(stop, "end_turn" | "stop_sequence" | "max_tokens") {
            last = ts;
        }
    }
    last
}

/// How a pending peer-delivered App message reconciles with the transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingPeerState {
    /// Still waiting for the CLI to write the row or finish the reply.
    Pending,
    /// The CLI wrote its own row with the same text: nothing left to inject.
    RowWritten,
    /// The CLI re-anchored the row above the projected conversation and the
    /// reply is in: splice the user row right above the reply.
    ReplyWithoutRow,
}

/// Classify a pending entry against the transcript.
pub fn pending_peer_state(path: &std::path::Path, entry: &PendingPeerUser) -> PendingPeerState {
    if transcript_has_user_text(path, &entry.text, entry.sent_at_ms) {
        return PendingPeerState::RowWritten;
    }
    if entry.saw_reply || reply_after(path, entry.sent_at_ms).is_some() {
        return PendingPeerState::ReplyWithoutRow;
    }
    PendingPeerState::Pending
}

/// Splice one synthetic user row into the transcript so `project_history` and
/// `scan_one` (title) see the App message the CLI left out of its chain.
/// The row is anchored by `at_ms`: before the first entry newer than it, or
/// right above the CLI reply when `above_reply` is set. Returns the spliced
/// line, or None when the file could not be rewritten.
pub fn inject_pending_peer_row(
    path: &std::path::Path,
    entry: &PendingPeerUser,
    state: PendingPeerState,
) -> Option<String> {
    let Ok(mut lines) = std::fs::read_to_string(path).map(|body| {
        body.lines()
            .filter(|line| !line.contains("agentary-pending-peer"))
            .map(str::to_string)
            .collect::<Vec<_>>()
    }) else {
        return None;
    };
    let mut anchor = lines.len();
    let ts_ms = entry.sent_at_ms;
    match state {
        PendingPeerState::ReplyWithoutRow => {
            let mut reply_at = lines.len();
            for (index, line) in lines.iter().enumerate() {
                let Ok(value) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                if value.get("type").and_then(Value::as_str) == Some("assistant") {
                    let at = parse_iso_ms(value.get("timestamp").and_then(Value::as_str))
                        .unwrap_or(entry.sent_at_ms);
                    if at >= entry.sent_at_ms {
                        reply_at = index;
                    }
                }
            }
            anchor = reply_at;
        }
        PendingPeerState::Pending => {
            for (index, line) in lines.iter().enumerate() {
                let Ok(value) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                let at = parse_iso_ms(value.get("timestamp").and_then(Value::as_str));
                if at.is_some_and(|ms| ms > entry.sent_at_ms) {
                    anchor = index;
                    break;
                }
            }
        }
        PendingPeerState::RowWritten => return None,
    }
    let ts_ms = ts_ms.max(1);
    let uuid = pending_peer_uuid(entry);
    let user_line = json!({
        "type": "user",
        "uuid": uuid,
        "parentUuid": Value::Null,
        "isSidechain": false,
        "timestamp": super::dsh::millis_iso(ts_ms),
        "agentary-pending-peer": true,
        "message": {"role": "user", "content": entry.text},
    });
    let row = user_line.to_string();
    lines.insert(anchor.min(lines.len()), row.clone());
    let body = lines.join("\n") + "\n";
    std::fs::write(path, body).ok()?;
    Some(row)
}

/// Stable synthetic row uuid for one pending entry (same id in the transcript
/// splice and the in-memory projection).
pub fn pending_peer_uuid(entry: &PendingPeerUser) -> String {
    format!(
        "pending-peer-{}",
        &super::dsh::sha256_hex(&format!("{}:{}", entry.sent_at_ms, entry.text))[..16]
    )
}

/// Append the pending App messages as user rows to a projected timeline, so a
/// `timeline.sync` built in memory (before any scan saw the spliced row) does
/// not drop them.
pub fn append_pending_items(
    items: &mut Vec<DriverItem>,
    external_id: &str,
    platform_id: &str,
    pending: &[PendingPeerUser],
) {
    let _ = platform_id;
    for entry in pending {
        let text = entry.text.trim();
        if text.is_empty() {
            continue;
        }
        let ts = super::dsh::millis_iso(entry.sent_at_ms.max(1));
        let uuid = pending_peer_uuid(entry);
        let id = super::driver::item_id(external_id, "message", &format!("user:{uuid}"));
        if items.iter().any(|item| item.id == id) {
            continue;
        }
        // Same anchor rule as the transcript splice: the first existing row
        // newer than the message (when the entry is at monotic index), and
        // when every row is older the row goes right after the last one.
        let anchor = items
            .iter()
            .position(|item| {
                item.created_at
                    .as_deref()
                    .and_then(|value| parse_iso_ms(Some(value)))
                    .is_some_and(|ms| ms > entry.sent_at_ms)
            })
            .unwrap_or(items.len());
        items.insert(
            anchor,
            DriverItem {
                id,
                item_type: "message".into(),
                status: "done".into(),
                role: Some("user".into()),
                content: json!({"kind": "markdown", "format": "markdown", "text": entry.text}),
                order_seq: anchor as i64 + 1,
                revision: 1,
                created_at: ts.clone(),
                updated_at: ts,
                client_message_id: None,
            },
        );
        for (index, item) in items.iter_mut().enumerate() {
            item.order_seq = index as i64 + 1;
        }
    }
}

/// Tool card content shared by live events (driver host) and history replay.
pub fn tool_content(
    name: &str,
    input: &Value,
    status: &str,
    output: Option<&str>,
    error: Option<&str>,
    model: Option<&str>,
) -> Value {
    // Shared tool content envelope (aa_contract::display::tool_content): the
    // provider category (`toolKind`) and normalized renderer category
    // (`kind` / `category`) are kept apart so clients render every runtime the
    // same way.
    let provider_kind = proto::tool_kind(name);
    let mut content = aa_contract::display::tool_content(
        name,
        &provider_kind,
        None,
        status,
        input,
        output,
        error,
        None,
        proto::tool_target(input).as_deref(),
        "claude",
    );
    if let Some(model) = model {
        content["model"] = json!(model);
    }
    content
}

pub fn platform_session_id(namespace: &str, external_id: &str) -> String {
    let digest = super::dsh::sha256_hex(&format!("{namespace}:claude:{external_id}"));
    format!("sess_claude_{}", &digest[..24])
}

// ---------------------------------------------------------------------------
// Resident connection
// ---------------------------------------------------------------------------

struct ChildHandle {
    child: Child,
    stdin: ChildStdin,
}

/// State shared by the stdin writer (control requests from the driver) and
/// the stdout reader.
struct Connection {
    handle: Mutex<Option<ChildHandle>>,
    /// `request_id` → waiter for CLI responses.
    pending_responses: Mutex<HashMap<String, oneshot::Sender<Result<Value, String>>>>,
    /// Incremented on every stdout frame; read by the idle timer.
    activity: AtomicU64,
    busy: AtomicBool,
    closed: AtomicBool,
    stderr_tail: Arc<StdMutex<Vec<String>>>,
}

impl Connection {
    async fn write_line(&self, value: &Value) -> Result<(), RuntimeFailure> {
        let mut guard = self.handle.lock().await;
        let Some(handle) = guard.as_mut() else {
            return Err(RuntimeFailure::new(
                "runtime_unavailable",
                "Claude 连接已关闭",
            ));
        };
        let mut line = serde_json::to_string(value).unwrap_or_default();
        line.push('\n');
        handle
            .stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|error| {
                RuntimeFailure::new("runtime_unavailable", format!("写入 Claude 失败：{error}"))
            })?;
        handle.stdin.flush().await.map_err(|error| {
            RuntimeFailure::new(
                "runtime_unavailable",
                format!("刷新 Claude 写入失败：{error}"),
            )
        })?;
        Ok(())
    }

    /// Send a `control_request` and wait for its `control_response`.
    async fn control_request(
        &self,
        subtype: proto::ControlSubtype,
        extra: Value,
        timeout: Duration,
    ) -> Result<Value, RuntimeFailure> {
        let request_id = uuid::Uuid::new_v4().to_string();
        let (sender, receiver) = oneshot::channel();
        self.pending_responses
            .lock()
            .await
            .insert(request_id.clone(), sender);
        self.write_line(&proto::control_request(
            &request_id,
            subtype.as_str(),
            extra,
        ))
        .await?;
        match tokio::time::timeout(timeout, receiver).await {
            Ok(Ok(Ok(response))) => Ok(response),
            Ok(Ok(Err(error))) => Err(RuntimeFailure::new(
                "runtime_upstream_error",
                format!("Claude 拒绝控制请求 {}：{error}", subtype.as_str()),
            )),
            Ok(Err(_)) => Err(RuntimeFailure::new(
                "runtime_unavailable",
                "Claude 连接已断开",
            )),
            Err(_) => {
                self.pending_responses.lock().await.remove(&request_id);
                Err(RuntimeFailure::new(
                    "runtime_upstream_error",
                    format!("Claude 控制请求 {} 超时", subtype.as_str()),
                ))
            }
        }
    }

    async fn shutdown(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut guard = self.handle.lock().await;
        if let Some(handle) = guard.take() {
            let mut child = handle.child;
            drop(handle.stdin);
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
        }
        let pending = std::mem::take(&mut *self.pending_responses.lock().await);
        for (_, sender) in pending {
            let _ = sender.send(Err("closed".into()));
        }
    }
}

/// What `spawn` negotiated with the CLI.
struct SpawnedConnection {
    connection: Arc<Connection>,
    capabilities: DriverCapabilities,
    model: Option<String>,
}

/// Build the per-connection settings file used for the `PermissionRequest`
/// hook fallback (kept in the connector temp dir and removed on close).
fn write_hook_settings(external_id: &str) -> Option<PathBuf> {
    let path = std::env::temp_dir().join(format!("agentary-claude-settings-{external_id}.json"));
    std::fs::write(&path, proto::permission_hook_settings().to_string()).ok()?;
    Some(path)
}

struct SpawnParams<'a> {
    program: &'a PathBuf,
    external_id: &'a str,
    cwd: &'a std::path::Path,
    resume: bool,
    model: Option<&'a str>,
    effort: Option<&'a str>,
    permission_mode: Option<&'a str>,
    environment: &'a HashMap<String, String>,
    extra_args: &'a [String],
    interactive_permissions: bool,
    settings_path: Option<&'a std::path::Path>,
    events: broadcast::Sender<DriverEvent>,
    translator: Arc<Mutex<ClaudeTranslator>>,
}

async fn spawn_connection(params: SpawnParams<'_>) -> Result<SpawnedConnection, RuntimeFailure> {
    let SpawnParams {
        program,
        external_id,
        cwd,
        resume,
        model,
        effort,
        permission_mode,
        environment,
        extra_args,
        interactive_permissions,
        settings_path,
        events,
        translator,
    } = params;
    let spec = proto::LaunchSpec {
        program: program.clone(),
        resume_session_id: if resume {
            Some(external_id.to_string())
        } else {
            None
        },
        session_id: external_id.to_string(),
        model: model.map(str::to_string),
        effort: effort.map(str::to_string),
        permission_mode: permission_mode.map(str::to_string),
        settings_path: settings_path.map(|path| path.to_path_buf()),
        interactive_permissions,
        extra_args: extra_args.to_vec(),
    };
    let args = proto::launch_args(&spec);
    let mut command = Command::new(program);
    command
        .args(&args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // The CLI is launched against the same local bridge the Claude Desktop
    // app uses (`/etc/claude-desktop/managed-settings.json`). Inherit the
    // ambient env (PATH/HOME), but drop Claude-Code session identity that
    // would make this child think it belongs to another host session, and pin
    // the entrypoint to the desktop 3p value so the bridge accepts the call.
    let strip_prefixes = [
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_CODE_HOST_SESSION_ID",
        "CLAUDE_CODE_MESSAGING_SOCKET",
        "CLAUDE_CODE_MESSAGING_TOKEN",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_ENTRYPOINT_ON_REQUESTS",
        "CLAUDE_CODE_SDK_HAS_HOST_AUTH_REFRESH",
        "CLAUDE_CODE_SDK_HAS_OAUTH_REFRESH",
        "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST",
        "CLAUDE_CODE_HOST_AUTH_ENV_VAR",
        "CLAUDE_CODE_CHILD_SESSION",
        "CLAUDE_CODE_SSE_PORT",
        "CLAUDE_CODE_EXECPATH",
        "CLAUDECODE",
        "CLAUDE_PID",
    ];
    for key in strip_prefixes {
        command.env_remove(key);
    }
    // Route the CLI at the same bridge the Claude Desktop app is configured
    // with, and drop any inherited Anthropic auth that would outrank it.
    command
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env("ANTHROPIC_BASE_URL", bridge_base_url())
        .env("ANTHROPIC_AUTH_TOKEN", bridge_api_key());
    for (key, value) in environment {
        command.env(key, value);
    }
    command
        .env("CLAUDE_CODE_ENTRYPOINT", "claude-desktop-3p")
        .env_remove("LD_LIBRARY_PATH")
        .env_remove("LD_PRELOAD");
    let mut child = command.spawn().map_err(|error| {
        RuntimeFailure::new(
            "runtime_unavailable",
            format!("无法启动 claude（{}）：{error}", program.display()),
        )
    })?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| RuntimeFailure::new("runtime_unavailable", "claude stdin unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| RuntimeFailure::new("runtime_unavailable", "claude stdout unavailable"))?;
    let stderr = child.stderr.take();
    let stderr_tail: Arc<StdMutex<Vec<String>>> = Arc::new(StdMutex::new(Vec::new()));
    if let Some(stderr) = stderr {
        let tail = stderr_tail.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let mut guard = tail.lock().unwrap();
                guard.push(line);
                if guard.len() > STDERR_TAIL_LINES {
                    guard.remove(0);
                }
            }
        });
    }
    let connection = Arc::new(Connection {
        handle: Mutex::new(Some(ChildHandle { child, stdin })),
        pending_responses: Mutex::new(HashMap::new()),
        activity: AtomicU64::new(0),
        busy: AtomicBool::new(false),
        closed: AtomicBool::new(false),
        stderr_tail: stderr_tail.clone(),
    });

    // stdout reader loop.
    {
        let connection = connection.clone();
        let events = events.clone();
        let translator = translator.clone();
        let external_id = external_id.to_string();
        let reader_connection = connection.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                connection.activity.fetch_add(1, Ordering::SeqCst);
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(frame) = serde_json::from_str::<Value>(trimmed) else {
                    tracing::debug!(%external_id, "claude stdout non-json line ignored");
                    continue;
                };
                // Resolve control responses before translation.
                if frame.get("type").and_then(Value::as_str) == Some("control_response") {
                    let response = frame.get("response").cloned().unwrap_or(Value::Null);
                    let request_id = response
                        .get("request_id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let subtype = response
                        .get("subtype")
                        .and_then(Value::as_str)
                        .unwrap_or("error");
                    let outcome = if subtype == "success" {
                        Ok(response.get("response").cloned().unwrap_or(Value::Null))
                    } else {
                        Err(response
                            .get("error")
                            .and_then(Value::as_str)
                            .unwrap_or("control request failed")
                            .to_string())
                    };
                    if let Some(sender) = connection
                        .pending_responses
                        .lock()
                        .await
                        .remove(&request_id)
                    {
                        let _ = sender.send(outcome);
                    }
                    continue;
                }
                // Hook callbacks: a `PermissionRequest` hook is only a
                // fallback channel for CLIs without `can_use_tool`. Answer
                // `proceed` so a converted decision can be applied, then let
                // the normal permission flow continue.
                if frame.get("type").and_then(Value::as_str) == Some("control_request")
                    && frame["request"]["subtype"].as_str() == Some("hook_callback")
                {
                    let request_id = frame
                        .get("request_id")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let _ = reader_connection
                        .write_line(&proto::control_response(
                            request_id,
                            json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "proceed"}}}),
                        ))
                        .await;
                }
                if frame.get("type").and_then(Value::as_str) == Some("control_request")
                    && !proto::known_cli_request(frame["request"]["subtype"].as_str().unwrap_or(""))
                {
                    let request_id = frame
                        .get("request_id")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let _ = reader_connection
                        .write_line(&proto::control_error(
                            request_id,
                            "unsupported control request",
                        ))
                        .await;
                }
                // A CLI control request / control_cancel_request is fed to the
                // translator (it produces pending approvals); the response is
                // written by the driver host through `respond`.
                let mut events_out = {
                    let mut translator = translator.lock().await;
                    translator.on_frame(&frame)
                };
                for event in events_out.drain(..) {
                    let _ = events.send(event);
                }
            }
            // EOF: stdin writer / driver observer notices through `closed`.
            connection.closed.store(true, Ordering::SeqCst);
            let tail = connection
                .stderr_tail
                .lock()
                .unwrap()
                .iter()
                .rev()
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join(" | ");
            let pending = std::mem::take(&mut *connection.pending_responses.lock().await);
            for (_, sender) in pending {
                let _ = sender.send(Err(if tail.is_empty() {
                    "claude process exited".to_string()
                } else {
                    format!("claude process exited: {tail}")
                }));
            }
            let _ = events.send(DriverEvent::State {
                status: "error".into(),
                run_id: None,
            });
        });
    }

    // initialize handshake. A build that does not answer `initialize` is an
    // old CLI: drop the interactive permission channel and keep the static
    // `--permission-mode` as the only approval policy.
    let mut capabilities = DriverCapabilities {
        approval: None,
        streaming: true,
        mid_turn_options: true,
        interrupt: true,
        context_usage: true,
    };
    let init = connection
        .control_request(
            proto::ControlSubtype::Initialize,
            json!({}),
            INITIALIZE_TIMEOUT,
        )
        .await;
    let hello = match init {
        Ok(response) => {
            capabilities.approval = Some(if can_use_tool_supported(&response) {
                super::driver::ApprovalSupport::Native
            } else {
                // Settings-file hook is injected; the CLI reads it on start.
                super::driver::ApprovalSupport::Hook
            });
            response
        }
        Err(error) => {
            tracing::debug!(%error.message, "claude initialize handshake failed; falling back to static permission mode");
            capabilities.approval = Some(super::driver::ApprovalSupport::Unsupported);
            capabilities.mid_turn_options = false;
            capabilities.context_usage = false;
            Value::Null
        }
    };
    let init_model = hello
        .get("models")
        .and_then(Value::as_array)
        .and_then(|models| {
            models
                .iter()
                .find(|model| model.get("value").and_then(Value::as_str) == Some("default"))
                .and_then(|model| model.get("resolvedModel").and_then(Value::as_str))
        })
        .map(str::to_string);
    Ok(SpawnedConnection {
        connection,
        capabilities,
        model: init_model,
    })
}

/// `initialize` response reports whether the CLI will send `can_use_tool`
/// requests. Claude Code >= 2.1 sends them once `--permission-prompt-tool
/// stdio` is passed; older builds reject that flag.
fn can_use_tool_supported(initialize: &Value) -> bool {
    if initialize.is_null() {
        return false;
    }
    if let Some(capabilities) = initialize.get("capabilities").and_then(Value::as_array) {
        if capabilities
            .iter()
            .any(|cap| cap.as_str() == Some("can_use_tool"))
        {
            return true;
        }
    }
    // Verified against claude 2.1.354: the `initialize` response has no
    // `can_use_tool` entry, but `--permission-prompt-tool stdio` makes the CLI
    // emit `control_request can_use_tool`. A real handshake response carries
    // `commands` / `models`; a stub or an old build does not.
    initialize.get("models").is_some() || initialize.get("commands").is_some()
}

// ---------------------------------------------------------------------------
// Driver
// ---------------------------------------------------------------------------

pub struct ClaudeDriver {
    external_id: String,
    program: PathBuf,
    cwd: PathBuf,
    events: broadcast::Sender<DriverEvent>,
    translator: Arc<Mutex<ClaudeTranslator>>,
    connection: Mutex<Option<Arc<Connection>>>,
    /// Serializes open/respawn.
    open_lock: Mutex<()>,
    capabilities: StdMutex<DriverCapabilities>,
    idle_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Launch options captured by `open`, reused on respawn.
    launch: StdMutex<LaunchState>,
    /// Whether a CLI process has ever been spawned for this driver.
    spawned_once: AtomicBool,
}

#[derive(Debug, Default)]
struct LaunchState {
    model: Option<String>,
    effort: Option<String>,
    permission_mode: Option<String>,
    extra_args: Vec<String>,
    environment: HashMap<String, String>,
    /// One-time probe of this CLI build (`initialize` handshake support).
    probe: Option<ProbeResult>,
    /// Temp settings file with a `PermissionRequest` hook (fallback when the
    /// CLI does not support `can_use_tool`).
    settings_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct ProbeResult {
    pub supports_can_use_tool: bool,
    pub cli_version: Option<String>,
}

impl ClaudeDriver {
    pub fn new(external_id: impl Into<String>, program: PathBuf, cwd: PathBuf) -> Arc<Self> {
        let external_id = external_id.into();
        let (events, _) = broadcast::channel(512);
        Arc::new(Self {
            translator: Arc::new(Mutex::new(ClaudeTranslator::new(&external_id))),
            external_id,
            program,
            cwd,
            events,
            connection: Mutex::new(None),
            open_lock: Mutex::new(()),
            capabilities: StdMutex::new(DriverCapabilities {
                approval: None,
                streaming: true,
                mid_turn_options: true,
                interrupt: true,
                context_usage: true,
            }),
            idle_task: Mutex::new(None),
            launch: StdMutex::new(LaunchState::default()),
            spawned_once: AtomicBool::new(false),
        })
    }

    pub fn capabilities(&self) -> DriverCapabilities {
        self.capabilities.lock().unwrap().clone()
    }

    /// A driver opened for a conversation whose transcript already exists on
    /// disk must `--resume` that session; `--session-id` would fail because
    /// the id is taken. Called before `open` for hydrated/imported sessions.
    pub fn mark_existing_session(&self) {
        self.spawned_once.store(true, Ordering::SeqCst);
    }

    async fn ensure_connection(
        &self,
        model: Option<&str>,
        effort: Option<&str>,
        permission_mode: Option<&str>,
    ) -> Result<Arc<Connection>, RuntimeFailure> {
        let _guard = self.open_lock.lock().await;
        if let Some(connection) = self.connection.lock().await.clone() {
            if !connection.closed.load(Ordering::SeqCst) {
                return Ok(connection);
            }
        }
        self.spawn_with(model, effort, permission_mode).await
    }

    async fn spawn_with(
        &self,
        model: Option<&str>,
        effort: Option<&str>,
        permission_mode: Option<&str>,
    ) -> Result<Arc<Connection>, RuntimeFailure> {
        let (
            extra_args,
            environment,
            stored_model,
            stored_effort,
            stored_mode,
            mut probe,
            settings_path,
        ) = {
            let launch = self.launch.lock().unwrap();
            (
                launch.extra_args.clone(),
                launch.environment.clone(),
                launch.model.clone(),
                launch.effort.clone(),
                launch.permission_mode.clone(),
                launch.probe.clone(),
                launch.settings_path.clone(),
            )
        };
        if probe.is_none() {
            probe = Some(probe_cli(&self.program).await.unwrap_or(ProbeResult {
                // Probe disabled or CLI unresponsive: assume the modern
                // stream-json protocol and let `initialize` decide.
                supports_can_use_tool: true,
                cli_version: None,
            }));
            self.launch.lock().unwrap().probe = probe.clone();
        }
        let probe = probe.unwrap();
        let interactive = probe.supports_can_use_tool;
        // The hook settings file is only passed when the CLI lacks
        // `can_use_tool`; otherwise it would shadow native approvals.
        let settings_path = if interactive { None } else { settings_path };
        let model = model.map(str::to_string).or(stored_model);
        let effort = effort.map(str::to_string).or(stored_effort);
        let permission_mode = permission_mode.map(str::to_string).or(stored_mode);
        // First spawn uses `--session-id`; any later (re)spawn resumes.
        let resume = self.spawned_once.load(Ordering::SeqCst);
        let spawned = spawn_connection(SpawnParams {
            program: &self.program,
            external_id: &self.external_id,
            cwd: &self.cwd,
            resume,
            model: model.as_deref(),
            effort: effort.as_deref(),
            permission_mode: permission_mode.as_deref(),
            environment: &environment,
            extra_args: &extra_args,
            interactive_permissions: interactive,
            settings_path: settings_path.as_deref(),
            events: self.events.clone(),
            translator: self.translator.clone(),
        })
        .await?;
        self.spawned_once.store(true, Ordering::SeqCst);
        *self.capabilities.lock().unwrap() = spawned.capabilities.clone();
        if let Some(model) = &spawned.model {
            self.translator.lock().await.model = Some(model.clone());
        }
        *self.connection.lock().await = Some(spawned.connection.clone());
        if let Some(task) = self.idle_task.lock().await.take() {
            task.abort();
        }
        Ok(spawned.connection)
    }

    /// Arm the idle-reclaim timer. Only closes when no turn is running and no
    /// approval is pending, and nothing happened on stdout since arming.
    pub async fn arm_idle_reclaim(self: &Arc<Self>, delay: Duration) {
        if let Some(task) = self.idle_task.lock().await.take() {
            task.abort();
        }
        let driver = self.clone();
        let task = tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            let Some(connection) = driver.connection.lock().await.clone() else {
                return;
            };
            if connection.busy.load(Ordering::SeqCst) || connection.closed.load(Ordering::SeqCst) {
                return;
            }
            let pending = driver.translator.lock().await.pending.len();
            if pending > 0 {
                return;
            }
            let activity_before = connection.activity.load(Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(50)).await;
            if connection.busy.load(Ordering::SeqCst)
                || connection.activity.load(Ordering::SeqCst) != activity_before
            {
                return;
            }
            connection.shutdown().await;
            driver.connection.lock().await.take();
            tracing::debug!(external = %driver.external_id, "claude connection reclaimed after idle");
        });
        *self.idle_task.lock().await = Some(task);
    }

    /// Wait until the CLI emits a given event the first time (used to
    /// synchronize tests and the open handshake on `system/init`).
    pub async fn wait_for_init(&self, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            let Some(connection) = self.connection.lock().await.clone() else {
                tokio::time::sleep(Duration::from_millis(20)).await;
                continue;
            };
            if connection.activity.load(Ordering::SeqCst) > 0
                && !connection.closed.load(Ordering::SeqCst)
            {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn connection(&self) -> Option<Arc<Connection>> {
        self.connection.lock().await.clone()
    }

    /// Whether a live CLI connection currently exists.
    pub async fn is_connected(&self) -> bool {
        self.connection
            .lock()
            .await
            .as_ref()
            .is_some_and(|connection| !connection.closed.load(Ordering::SeqCst))
    }

    /// Send one user turn, lazily (re)spawning the CLI if the idle reclaim
    /// closed the connection or the process died.
    pub async fn send_user_content(
        &self,
        content: Vec<Value>,
        client_message_id: Option<String>,
    ) -> Result<(), RuntimeFailure> {
        let connection = self.ensure_connection(None, None, None).await?;
        // Record the send id before writing: the CLI's first echoed frame
        // can arrive on the reader task before this call returns.
        self.translator
            .lock()
            .await
            .set_turn_client_message_id(client_message_id);
        connection
            .write_line(&proto::user_message_line(&content))
            .await?;
        connection.busy.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// Mark the turn finished (called by the host when a TurnEnd arrives).
    pub fn mark_idle(&self) {
        if let Ok(connection) = self.connection.try_lock() {
            if let Some(connection) = connection.as_ref() {
                connection.busy.store(false, Ordering::SeqCst);
            }
        }
        if let Ok(mut translator) = self.translator.try_lock() {
            translator.pending.clear();
        }
    }

    /// Current pending approval notice for a CLI request id.
    pub async fn pending_notice(&self, request_id: &str) -> Option<Value> {
        self.translator
            .lock()
            .await
            .pending
            .get(request_id)
            .cloned()
    }

    /// All pending approval notices in their open (`status: open`) shape.
    pub async fn pending_notices(&self) -> Vec<Value> {
        self.translator
            .lock()
            .await
            .pending
            .values()
            .cloned()
            .collect()
    }

    pub async fn remove_pending(&self, request_id: &str) -> Option<Value> {
        self.translator.lock().await.pending.remove(request_id)
    }
}

impl AgentDriver for ClaudeDriver {
    fn open<'a>(
        &'a self,
        _cwd: &'a std::path::Path,
        opts: OpenOptions,
    ) -> BoxFuture<'a, Result<OpenOutcome, RuntimeFailure>> {
        Box::pin(async move {
            {
                let mut launch = self.launch.lock().unwrap();
                launch.model = opts.model.clone();
                launch.effort = opts.effort.clone();
                launch.permission_mode = opts.permission_mode.clone();
                launch.extra_args = opts.extra_args.clone();
                launch.environment = opts.environment.clone();
                if launch.settings_path.is_none() {
                    launch.settings_path = write_hook_settings(&self.external_id);
                }
            }
            let connection = self
                .ensure_connection(
                    opts.model.as_deref(),
                    opts.effort.as_deref(),
                    opts.permission_mode.as_deref(),
                )
                .await?;
            let capabilities = self.capabilities();
            let model = self.translator.lock().await.model.clone();
            let _ = connection;
            Ok(OpenOutcome {
                native_id: self.external_id.clone(),
                capabilities,
                model,
            })
        })
    }

    fn send_turn<'a>(&'a self, prompt: TurnInput) -> BoxFuture<'a, Result<(), RuntimeFailure>> {
        Box::pin(async move {
            self.send_user_content(prompt.content, prompt.client_message_id)
                .await
        })
    }

    fn set_options<'a>(&'a self, sel: SelectionPatch) -> BoxFuture<'a, Result<(), RuntimeFailure>> {
        Box::pin(async move {
            let connection = self.ensure_connection(None, None, None).await?;
            if let Some(model) = sel
                .model
                .as_deref()
                .filter(|value| !value.trim().is_empty())
            {
                let response = connection
                    .control_request(
                        proto::ControlSubtype::SetModel,
                        json!({"model": model.trim()}),
                        CONTROL_TIMEOUT,
                    )
                    .await?;
                if let Some(resolved) = response.get("model").and_then(Value::as_str) {
                    self.translator.lock().await.model = Some(resolved.to_string());
                    self.launch.lock().unwrap().model = Some(resolved.to_string());
                }
            }
            if let Some(mode) = sel
                .permission_mode
                .as_deref()
                .filter(|value| !value.trim().is_empty())
            {
                let mode = proto::resolve_permission_selection(mode).ok_or_else(|| {
                    RuntimeFailure::new("invalid_request", format!("未知权限模式：{mode}"))
                })?;
                connection
                    .control_request(
                        proto::ControlSubtype::SetPermissionMode,
                        json!({"mode": mode}),
                        CONTROL_TIMEOUT,
                    )
                    .await?;
                // Idle reclaim kills the CLI; the next turn respawns from
                // `launch`, so a live pick must also become the stored mode or
                // the respawned process silently returns to the old one.
                self.launch.lock().unwrap().permission_mode = Some(mode.to_string());
            }
            if let Some(effort) = sel
                .effort
                .as_deref()
                .filter(|value| !value.trim().is_empty())
            {
                // Claude >= 2.1.50 applies effort mid-session through
                // `apply_flag_settings` (orca `claude-structured-options.ts`);
                // older builds never answer it. A refusal must surface as a
                // real failure instead of a silent success.
                connection
                    .control_request(
                        proto::ControlSubtype::ApplyFlagSettings,
                        json!({"settings": {"effortLevel": effort.trim()}}),
                        CONTROL_TIMEOUT,
                    )
                    .await
                    .map_err(|error| {
                        RuntimeFailure::new(
                            "capability_unavailable",
                            format!(
                                "当前 Claude CLI 不支持运行中修改思考强度：{}",
                                error.message
                            ),
                        )
                    })?;
            }
            Ok(())
        })
    }

    fn interrupt<'a>(
        &'a self,
        _expected_run_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), RuntimeFailure>> {
        Box::pin(async move {
            let Some(connection) = self.connection().await else {
                return Ok(());
            };
            if connection.closed.load(Ordering::SeqCst) {
                return Ok(());
            }
            match connection
                .control_request(
                    proto::ControlSubtype::Interrupt,
                    json!({}),
                    Duration::from_secs(5),
                )
                .await
            {
                Ok(_) => Ok(()),
                Err(_) => {
                    // Fall back to killing the child when the CLI does not
                    // answer the interrupt control request.
                    connection.shutdown().await;
                    self.connection.lock().await.take();
                    Ok(())
                }
            }
        })
    }

    fn respond<'a>(
        &'a self,
        request_id: &'a str,
        answer: super::driver::Answer,
    ) -> BoxFuture<'a, Result<(), RuntimeFailure>> {
        Box::pin(async move {
            let connection = self
                .connection()
                .await
                .ok_or_else(|| RuntimeFailure::new("runtime_unavailable", "Claude 连接尚未打开"))?;
            let notice = self
                .translator
                .lock()
                .await
                .pending
                .get(request_id)
                .cloned()
                .ok_or_else(|| RuntimeFailure::new("notice_not_found", "这个待处理请求已失效"))?;
            let tool_use_id = notice["context"]["approvalSource"]["toolUseId"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let input = notice["context"]["toolInput"].clone();
            let suggestions = notice["context"].get("permissionSuggestions").cloned();
            let response = match answer {
                super::driver::Answer::Approval { action_id, .. } => match action_id.as_str() {
                    proto::ACTION_APPROVE => proto::allow_tool_response(&tool_use_id, &input, None),
                    proto::ACTION_APPROVE_FOR_SESSION => {
                        let permissions = suggestions.map(|mut suggestions| {
                            if let Some(items) = suggestions.as_array_mut() {
                                for item in items {
                                    item["destination"] = json!("session");
                                }
                            }
                            suggestions
                        });
                        proto::allow_tool_response(&tool_use_id, &input, permissions.as_ref())
                    }
                    proto::ACTION_CANCEL => {
                        proto::deny_tool_response(&tool_use_id, "User cancelled this action.")
                    }
                    _ => proto::deny_tool_response(&tool_use_id, "User denied this action."),
                },
                super::driver::Answer::Question(_) => {
                    proto::deny_tool_response(&tool_use_id, "User denied this action.")
                }
            };
            connection
                .write_line(&proto::control_response(request_id, response))
                .await?;
            self.translator.lock().await.pending.remove(request_id);
            Ok(())
        })
    }

    fn history<'a>(
        &'a self,
        _cursor: Option<&'a str>,
    ) -> BoxFuture<'a, Result<HistoryPage, RuntimeFailure>> {
        Box::pin(async move {
            let root = super::expand_home("~/.claude");
            let external = self.external_id.clone();
            let path = find_transcript(&root, &external).ok_or_else(|| {
                RuntimeFailure::new("conversation_not_found", "未找到 Claude 会话记录")
            })?;
            let items = project_history(&external, &external, &path).map_err(|error| {
                RuntimeFailure::new("runtime_upstream_error", format!("读取历史失败：{error}"))
            })?;
            Ok(HistoryPage {
                items,
                next_cursor: None,
            })
        })
    }

    fn usage_snapshot(&self) -> Option<UsageSnapshot> {
        // try_lock: `usage_snapshot` is sync and called from the host; the
        // translator lock is only held while translating a frame.
        match self.translator.try_lock() {
            Ok(translator) => translator.usage(),
            Err(_) => None,
        }
    }

    fn subscribe(&self) -> DriverEventRx {
        self.events.subscribe()
    }

    fn close<'a>(&'a self) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some(task) = self.idle_task.lock().await.take() {
                task.abort();
            }
            if let Some(connection) = self.connection.lock().await.take() {
                connection.shutdown().await;
            }
            let _ = std::fs::remove_file(std::env::temp_dir().join(format!(
                "agentary-claude-settings-{}.json",
                self.external_id
            )));
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn disable_probe() {
        // Process-wide env; every test in this module shares the fake CLI.
        std::env::set_var("AGENTARY_CLAUDE_NO_PROBE", "1");
    }

    fn fake_cli(dir: &std::path::Path, body: &str) -> PathBuf {
        disable_probe();
        let path = dir.join("fake-claude");
        std::fs::write(&path, format!("#!/usr/bin/env bash\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[tokio::test]
    async fn driver_reuses_one_process_for_two_turns() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("spawns.txt");
        let body = format!(
            r#"echo "$$" >> {log:?}
while IFS= read -r line; do
  case "$line" in
    *'"subtype":"initialize"'*) echo '{{"type":"control_response","response":{{"subtype":"success","request_id":"'$(echo "$line" | sed -E 's/.*"request_id":"([^"]+)".*/\1/')'","response":{{"models":[]}}}}}}' ;;
    *'"role":"user"'*)
      req=$(echo "$line" | sed -E 's/.*"clientMessageId":"([^"]+)".*/\1/')
      echo '{{"type":"assistant","message":{{"id":"msg_'"$req"'","model":"claude-opus-5-6","content":[{{"type":"text","text":"pong '"$req"'"}}]}}}}'
      echo '{{"type":"result","subtype":"success","is_error":false,"session_id":"sid","result":"pong"}}' ;;
  esac
done"#
        );
        let cli = fake_cli(dir.path(), &body);
        let driver = ClaudeDriver::new("sid", cli.clone(), dir.path().to_path_buf());
        let events = driver.subscribe();
        driver
            .open(
                dir.path(),
                OpenOptions {
                    native_id: None,
                    cwd: dir.path().to_path_buf(),
                    model: None,
                    effort: None,
                    permission_mode: Some("default".into()),
                    environment: HashMap::new(),
                    extra_args: Vec::new(),
                },
            )
            .await
            .expect("open");
        driver
            .send_turn(TurnInput {
                content: vec![json!({"type": "text", "text": "one"})],
                client_message_id: Some("turn1".into()),
            })
            .await
            .expect("turn 1");
        let mut rx = events;
        let first = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let DriverEvent::TurnEnd { .. } = rx.recv().await.unwrap() {
                    break;
                }
            }
        })
        .await;
        assert!(first.is_ok());
        driver
            .send_turn(TurnInput {
                content: vec![json!({"type": "text", "text": "two"})],
                client_message_id: Some("turn2".into()),
            })
            .await
            .expect("turn 2");
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if matches!(rx.recv().await.unwrap(), DriverEvent::TurnEnd { .. }) {
                    break;
                }
            }
        })
        .await
        .expect("turn 2 end");
        let spawns = std::fs::read_to_string(&log).unwrap();
        assert_eq!(
            spawns.lines().count(),
            1,
            "expected one claude process, got {spawns:?}"
        );
        driver.close().await;
    }

    #[tokio::test]
    async fn idle_reclaim_closes_process_and_allows_respawn() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("spawns.txt");
        let body = format!(
            r#"echo "$$" >> {log:?}
while IFS= read -r line; do
  case "$line" in
    *'"subtype":"initialize"'*) echo '{{"type":"control_response","response":{{"subtype":"success","request_id":"'$(echo "$line" | sed -E 's/.*"request_id":"([^"]+)".*/\1/')'","response":{{"models":[],"commands":[]}}}}}}' ;;
  esac
done"#
        );
        let cli = fake_cli(dir.path(), &body);
        let driver = ClaudeDriver::new("sid-idle", cli.clone(), dir.path().to_path_buf());
        driver
            .open(
                dir.path(),
                OpenOptions {
                    native_id: None,
                    cwd: dir.path().to_path_buf(),
                    model: None,
                    effort: None,
                    permission_mode: None,
                    environment: HashMap::new(),
                    extra_args: Vec::new(),
                },
            )
            .await
            .expect("open");
        driver.arm_idle_reclaim(Duration::from_millis(100)).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(
            driver.connection().await.is_none(),
            "connection should be reclaimed"
        );
        // A second open respawns with `--resume`.
        driver
            .open(
                dir.path(),
                OpenOptions {
                    native_id: None,
                    cwd: dir.path().to_path_buf(),
                    model: None,
                    effort: None,
                    permission_mode: None,
                    environment: HashMap::new(),
                    extra_args: Vec::new(),
                },
            )
            .await
            .expect("respawn");
        assert!(driver.connection().await.is_some());
        let spawns = std::fs::read_to_string(&log).unwrap();
        assert_eq!(spawns.lines().count(), 2);
        driver.close().await;
    }

    #[tokio::test]
    async fn approval_allow_and_deny_write_control_responses() {
        let dir = tempfile::tempdir().unwrap();
        let requests = dir.path().join("requests.txt");
        let body = format!(
            r#"while IFS= read -r line; do
  echo "$line" >> {requests:?}
  case "$line" in
    *'"subtype":"initialize"'*) echo '{{"type":"control_response","response":{{"subtype":"success","request_id":"'$(echo "$line" | sed -E 's/.*"request_id":"([^"]+)".*/\1/')'","response":{{"models":[],"commands":[]}}}}}}' ;;
    *'"role":"user"'*) echo '{{"type":"control_request","request_id":"req_allow","request":{{"subtype":"can_use_tool","tool_name":"Bash","input":{{"command":"echo hi"}},"tool_use_id":"toolu_a","permission_suggestions":[{{"type":"addRules","destination":"localSettings"}}]}}}}' ;;
    *'"behavior":"allow"'*|*'"behavior":"deny"'*|*'"approve"'*) echo '{{"type":"result","subtype":"success","is_error":false,"session_id":"sid","result":"done"}}' ;;
  esac
done"#
        );
        let cli = fake_cli(dir.path(), &body);
        let driver = ClaudeDriver::new("sid-approve", cli.clone(), dir.path().to_path_buf());
        let mut events = driver.subscribe();
        driver
            .open(
                dir.path(),
                OpenOptions {
                    native_id: None,
                    cwd: dir.path().to_path_buf(),
                    model: None,
                    effort: None,
                    permission_mode: Some("default".into()),
                    environment: HashMap::new(),
                    extra_args: Vec::new(),
                },
            )
            .await
            .expect("open");
        driver
            .send_turn(TurnInput {
                content: vec![json!({"type": "text", "text": "run"})],
                client_message_id: None,
            })
            .await
            .unwrap();
        let mut saw_approval = false;
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Ok(event) = events.recv().await {
                if let DriverEvent::Notice {
                    kind: super::super::driver::NoticeKind::Approval,
                    ..
                } = event
                {
                    saw_approval = true;
                    break;
                }
            }
        })
        .await
        .expect("approval notice");
        assert!(saw_approval);
        driver
            .respond(
                "req_allow",
                super::super::driver::Answer::Approval {
                    action_id: "approve".into(),
                    input: None,
                },
            )
            .await
            .expect("respond");
        tokio::time::sleep(Duration::from_millis(200)).await;
        let text = std::fs::read_to_string(&requests).unwrap();
        assert!(text.contains("\"behavior\":\"allow\""), "{text}");
        assert!(text.contains("\"toolUseID\":\"toolu_a\""), "{text}");
        assert!(text.contains("\"request_id\":\"req_allow\""), "{text}");
        driver.close().await;
    }

    #[tokio::test]
    async fn control_request_initialize_and_set_model_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let requests = dir.path().join("requests.txt");
        let body = format!(
            r#"while IFS= read -r line; do
  echo "$line" >> {requests:?}
  rid=$(echo "$line" | sed -E 's/.*"request_id":"([^"]+)".*/\1/')
  case "$line" in
    *'"subtype":"initialize"'*) echo '{{"type":"control_response","response":{{"subtype":"success","request_id":"'"$rid"'","response":{{"models":[{{"value":"default","resolvedModel":"claude-opus-5-6"}}]}}}}}}' ;;
    *'"subtype":"set_model"'*) echo '{{"type":"control_response","response":{{"subtype":"success","request_id":"'"$rid"'","response":{{"model":"claude-sonnet-5-6"}}}}}}' ;;
    *'"subtype":"set_permission_mode"'*) echo '{{"type":"control_response","response":{{"subtype":"success","request_id":"'"$rid"'","response":{{"mode":"acceptEdits"}}}}}}' ;;
    *'"subtype":"apply_flag_settings"'*) echo '{{"type":"control_response","response":{{"subtype":"success","request_id":"'"$rid"'","response":{{}}}}}}' ;;
    *'"subtype":"interrupt"'*) echo '{{"type":"control_response","response":{{"subtype":"success","request_id":"'"$rid"'","response":{{"models":[],"commands":[]}}}}}}' ;;
  esac
done"#
        );
        let cli = fake_cli(dir.path(), &body);
        let driver = ClaudeDriver::new("sid-ctl", cli.clone(), dir.path().to_path_buf());
        let outcome = driver
            .open(
                dir.path(),
                OpenOptions {
                    native_id: Some("sid-ctl".into()),
                    cwd: dir.path().to_path_buf(),
                    model: None,
                    effort: None,
                    permission_mode: None,
                    environment: HashMap::new(),
                    extra_args: Vec::new(),
                },
            )
            .await
            .expect("open");
        assert_eq!(
            outcome.capabilities.approval,
            Some(super::super::driver::ApprovalSupport::Native)
        );
        assert_eq!(outcome.model.as_deref(), Some("claude-opus-5-6"));
        driver
            .set_options(SelectionPatch {
                model: Some("sonnet".into()),
                effort: Some("high".into()),
                permission_mode: Some("acceptEdits".into()),
            })
            .await
            .expect("set options");
        driver.interrupt(None).await.expect("interrupt");
        let text = std::fs::read_to_string(&requests).unwrap();
        assert!(text.contains("\"subtype\":\"initialize\""), "{text}");
        assert!(
            text.contains("\"subtype\":\"set_model\"") && text.contains("\"model\":\"sonnet\""),
            "{text}"
        );
        assert!(
            text.contains("\"subtype\":\"set_permission_mode\"")
                && text.contains("\"mode\":\"acceptEdits\""),
            "{text}"
        );
        assert!(
            text.contains("\"subtype\":\"apply_flag_settings\"")
                && text.contains("\"effortLevel\":\"high\""),
            "{text}"
        );
        assert!(text.contains("\"subtype\":\"interrupt\""), "{text}");
        driver.close().await;
    }

    #[test]
    fn project_history_matches_live_ids_for_text_thinking_and_tools() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let lines = [
            r#"{"type":"user","message":{"role":"user","content":[{"type":"text","text":"hi"}]},"uuid":"u1"}"#,
            r#"{"type":"assistant","message":{"id":"msg_1","model":"claude-sonnet-5-6","content":[{"type":"thinking","thinking":"plan"},{"type":"tool_use","id":"call_1","name":"Bash","input":{"command":"echo hi"}}],"usage":{"input_tokens":5,"output_tokens":2}},"uuid":"a1"}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"call_1","content":"hi","is_error":false}]},"uuid":"u2"}"#,
            r#"{"type":"assistant","message":{"id":"msg_2","model":"claude-sonnet-5-6","content":[{"type":"text","text":"done"}]},"uuid":"a2"}"#,
        ];
        std::fs::write(&path, lines.join("\n")).unwrap();
        let items = project_history("ext", "plat", &path).unwrap();
        let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
        let expect = [
            super::super::driver::item_id("ext", "message", "user:u1"),
            super::super::driver::item_id("ext", "thinking", "block:msg_1:0"),
            super::super::driver::item_id("ext", "tool", "call_1"),
            super::super::driver::item_id("ext", "message", "block:msg_2:0"),
        ];
        assert_eq!(ids, expect.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(items[0].role.as_deref(), Some("user"));
        assert_eq!(items[0].content["text"], "hi");
        assert_eq!(items[2].status, "completed");
        assert_eq!(items[2].content["output"], "hi");
        assert!(items[1].content["collapsed"].as_bool().unwrap_or(false));
    }

    #[test]
    fn project_history_unwraps_peer_app_messages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        let peer = serde_json::json!({
            "type": "user",
            "isMeta": true,
            "origin": {"kind": "peer", "from": "unknown"},
            "uuid": "pu1",
            "timestamp": "2026-12-25T02:19:23.226Z",
            "message": {"role": "user", "content": "Another Claude session sent a message:\nApp 里发的\n\nThis came from another Claude session — not typed"}
        });
        let task_note = serde_json::json!({
            "type": "user",
            "isMeta": true,
            "uuid": "tn1",
            "message": {"role": "user", "content": "injected"}
        });
        let lines = [peer.to_string(), task_note.to_string()];
        std::fs::write(&path, lines.join("\n")).unwrap();
        let items = project_history("ext", "plat", &path).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].role.as_deref(), Some("user"));
        assert_eq!(items[0].content["text"], "App 里发的");
        assert_eq!(
            items[0].id,
            super::super::driver::item_id("ext", "message", "user:pu1")
        );
    }

    fn desktop_summary(external_id: &str, title: &str) -> ClaudeSessionSummary {
        ClaudeSessionSummary {
            external_id: external_id.to_string(),
            cwd: Some("/work/project".into()),
            title: Some(title.into()),
            last_activity_ms: 1_700_000_100_000,
            created_at_ms: 1_700_000_000_000,
            log_path: PathBuf::from("/tmp/unused.jsonl"),
            fingerprint: "1:2".into(),
        }
    }

    #[test]
    fn desktop_sync_writes_pointer_only_for_unlisted_transcripts_and_drops_adopted_ones() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("claude-code-sessions");
        let account = root.join("acct").join("org");
        std::fs::create_dir_all(&account).unwrap();

        // Desktop's own record for a Desktop-created session.
        let desktop_record = serde_json::json!({
            "recordKind": "ccd",
            "sessionId": "local_desktop-session-1",
            "cliSessionId": "desktop-session-1",
            "cwd": "/work/project",
            "createdAt": 1_700_000_000_000i64,
            "lastActivityAt": 1_700_000_050_000i64,
            "title": "desktop",
        });
        std::fs::write(
            account.join("local_desktop-session-1.json"),
            desktop_record.to_string(),
        )
        .unwrap();

        let sessions = vec![
            desktop_summary("desktop-session-1", "desktop"),
            desktop_summary("app-session-1", "app"),
        ];
        let (removed, writes) = plan_desktop_sync(&root, &sessions, &scan_desktop_index(&root));
        assert!(removed.is_empty());
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].cli_session_id, "app-session-1");
        assert_eq!(writes[0].path, account.join("local_app-session-1.json"));

        // Apply: the pointer lands with the marker and the desktop fields.
        let index = scan_desktop_index(&root);
        let (removed, written) = apply_desktop_sync(&root, &sessions, &index);
        assert_eq!((removed, written), (0, 1));
        let written_record: Value = serde_json::from_str(
            &std::fs::read_to_string(account.join("local_app-session-1.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(written_record["recordKind"], json!("ccd"));
        assert_eq!(written_record["sessionId"], json!("local_app-session-1"));
        assert_eq!(written_record["cliSessionId"], json!("app-session-1"));
        assert_eq!(written_record["cwd"], json!("/work/project"));
        assert_eq!(written_record["isArchived"], json!(false));
        assert_eq!(
            written_record["connectorKeyHolders"]["agentaryConnectorSync"],
            json!(true)
        );

        // Second pass: idempotent, the pointer is kept.
        let index = scan_desktop_index(&root);
        assert!(index
            .iter()
            .any(|e| e.connector_pointer && e.cli_session_id.as_deref() == Some("app-session-1")));
        let (removed, writes) = plan_desktop_sync(&root, &sessions, &index);
        assert!(removed.is_empty() && writes.is_empty());

        // The desktop rescues the session under its own record name: the
        // pointer is now redundant and dropped, the desktop record stays.
        let adopted = serde_json::json!({
            "recordKind": "ccd",
            "sessionId": "local_other-uuid",
            "cliSessionId": "app-session-1",
            "cwd": "/work/project",
            "createdAt": 1_700_000_000_000i64,
            "lastActivityAt": 1_700_000_100_000i64,
            "isArchived": false,
            "title": "app",
        });
        std::fs::write(account.join("local_other-uuid.json"), adopted.to_string()).unwrap();
        let index = scan_desktop_index(&root);
        let (removed, writes) = plan_desktop_sync(&root, &sessions, &index);
        assert_eq!(removed, vec![account.join("local_app-session-1.json")]);
        assert!(writes.is_empty());
        let (removed, written) = apply_desktop_sync(&root, &sessions, &index);
        assert_eq!((removed, written), (1, 0));
        assert!(!account.join("local_app-session-1.json").exists());
        assert!(account.join("local_other-uuid.json").exists());
    }

    #[test]
    fn desktop_sync_never_deletes_a_desktop_owned_record() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("claude-code-sessions");
        let account = root.join("acct").join("org");
        std::fs::create_dir_all(&account).unwrap();
        // A desktop record whose name happens to match the transcript id
        // format but has no connector marker must survive removal.
        let record = serde_json::json!({
            "recordKind": "ccd",
            "sessionId": "local_gone-session",
            "cliSessionId": "gone-session",
            "cwd": "/work/project",
            "createdAt": 1_700_000_000_000i64,
            "lastActivityAt": 1_700_000_000_000i64,
            "title": "gone",
        });
        let path = account.join("local_gone-session.json");
        std::fs::write(&path, record.to_string()).unwrap();
        // `scan_desktop_index` classifies the name-matched record as a
        // pointer, so `apply_desktop_sync` must re-check the marker before
        // deleting — the record above has none and must stay.
        let index = scan_desktop_index(&root);
        let sessions = vec![desktop_summary("other-session", "other")];
        let (removed, written) = apply_desktop_sync(&root, &sessions, &index);
        assert_eq!(removed, 0);
        assert_eq!(written, 1);
        assert!(path.exists());
    }

    #[test]
    fn desktop_sync_skips_scratch_transcripts_and_drops_their_stale_pointers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("claude-code-sessions");
        let account = root.join("acct").join("org");
        std::fs::create_dir_all(&account).unwrap();
        // A real session already has a desktop record so the account dir is
        // the one chosen for new pointers.
        std::fs::write(
            account.join("local_desktop-1.json"),
            serde_json::json!({
                "recordKind": "ccd",
                "sessionId": "local_desktop-1",
                "cliSessionId": "desktop-1",
                "cwd": "/work/project",
                "createdAt": 1_700_000_000_000i64,
                "lastActivityAt": 1_700_000_000_000i64,
            })
            .to_string(),
        )
        .unwrap();
        // Stale pointer left by an older build for a /tmp harness session.
        let stale = account.join("local_scratch-1.json");
        std::fs::write(
            &stale,
            serde_json::json!({
                "recordKind": "ccd",
                "sessionId": "local_scratch-1",
                "cliSessionId": "scratch-1",
                "cwd": "/tmp/e2e-p1/work",
                "createdAt": 1_700_000_000_000i64,
                "lastActivityAt": 1_700_000_000_000i64,
                "connectorKeyHolders": {"agentaryConnectorSync": true},
            })
            .to_string(),
        )
        .unwrap();
        let mut scratch = desktop_summary("scratch-1", "pong");
        scratch.cwd = Some("/tmp/e2e-p1/work".into());
        let mut scratch_two = desktop_summary("scratch-2", "pong");
        scratch_two.cwd = Some("/tmp".into());
        let sessions = vec![
            desktop_summary("desktop-1", "desktop"),
            desktop_summary("app-1", "app"),
            scratch,
            scratch_two,
        ];
        let index = scan_desktop_index(&root);
        let (removed, writes) = plan_desktop_sync(&root, &sessions, &index);
        assert_eq!(removed, vec![stale.clone()]);
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].cli_session_id, "app-1");
        let (removed_count, written) = apply_desktop_sync(&root, &sessions, &index);
        assert_eq!((removed_count, written), (1, 1));
        assert!(!stale.exists());
        assert!(account.join("local_app-1.json").exists());
        assert!(!account.join("local_scratch-2.json").exists());
    }

    #[test]
    fn desktop_sync_removes_pointer_when_transcript_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("claude-code-sessions");
        let account = root.join("acct").join("org");
        std::fs::create_dir_all(&account).unwrap();
        let pointer = serde_json::json!({
            "recordKind": "ccd",
            "sessionId": "local_dead-session",
            "cliSessionId": "dead-session",
            "cwd": "/work/project",
            "createdAt": 1_700_000_000_000i64,
            "lastActivityAt": 1_700_000_000_000i64,
            "title": "dead",
            "connectorKeyHolders": {"agentaryConnectorSync": true},
        });
        let path = account.join("local_dead-session.json");
        std::fs::write(&path, pointer.to_string()).unwrap();
        let (removed, written) = apply_desktop_sync(&root, &[], &scan_desktop_index(&root));
        assert_eq!((removed, written), (1, 0));
        assert!(!path.exists());
    }

    #[test]
    fn peer_turn_status_walks_pending_running_finished() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.jsonl");
        std::fs::write(&path, "").unwrap();
        assert_eq!(
            peer_turn_status(&path, "ping", 1000),
            PeerTurnStatus::Pending
        );
        let user = serde_json::json!({
            "type": "user",
            "origin": {"kind": "peer"},
            "timestamp": "1970-01-01T00:00:02.000Z",
            "message": {"role": "user", "content": "Another Claude session sent a message:\nping\n\nsuffix"}
        });
        let thinking_tool = serde_json::json!({
            "type": "assistant",
            "timestamp": "1970-01-01T00:00:03.000Z",
            "message": {"stop_reason": "tool_use", "content": []}
        });
        let final_row = serde_json::json!({
            "type": "assistant",
            "timestamp": "1970-01-01T00:00:04.000Z",
            "message": {"stop_reason": "end_turn", "content": []}
        });
        std::fs::write(&path, user.to_string()).unwrap();
        assert_eq!(
            peer_turn_status(&path, "ping", 1000),
            PeerTurnStatus::Running
        );
        let both = [user.to_string(), thinking_tool.to_string()].join("\n");
        std::fs::write(&path, both).unwrap();
        assert_eq!(
            peer_turn_status(&path, "ping", 1000),
            PeerTurnStatus::Running
        );
        let done = [
            user.to_string(),
            thinking_tool.to_string(),
            final_row.to_string(),
        ]
        .join("\n");
        std::fs::write(&path, done).unwrap();
        assert_eq!(
            peer_turn_status(&path, "ping", 1000),
            PeerTurnStatus::Finished
        );
        // A row that is too old relative to the send is ignored (another
        // turn's transcript lines).
        std::fs::write(&path, user.to_string()).unwrap();
        assert_eq!(
            peer_turn_status(&path, "ping", 10_000_000),
            PeerTurnStatus::Pending
        );
    }

    #[tokio::test]
    async fn peer_send_message_writes_auth_and_user_frames() {
        use tokio::io::AsyncReadExt;
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("inbox.sock");
        let listener = tokio::net::UnixListener::bind(&sock).unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = String::new();
            stream.read_to_string(&mut buf).await.unwrap();
            buf
        });
        let cli = DesktopCli {
            pid: 1,
            status: "idle".into(),
            socket_path: sock,
            peer_token: "tok123".into(),
            mode_class: Some("bypass".into()),
        };
        peer_send_message(&cli, "hello\nworld").await.unwrap();
        let received = server.await.unwrap();
        let lines: Vec<Value> = received
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(
            lines[0],
            serde_json::json!({"type": "auth", "token": "tok123"})
        );
        assert_eq!(lines[1]["type"], "user");
        assert_eq!(
            lines[1]["message"]["content"],
            "<cross-session-message from-mode=\"bypass\">\nhello\nworld\n</cross-session-message>"
        );
    }

    #[test]
    fn envelope_peer_row_is_a_user_message_even_without_peer_origin() {
        // The App relay on the user's desktop writes the wrapped text as an
        // isMeta row without origin.kind=peer. It must project as the user's
        // own message (unwrapped), not be dropped as injected context.
        let row = serde_json::json!({
            "type": "user",
            "isMeta": true,
            "timestamp": "2026-12-26T02:20:19.204Z",
            "message": {
                "role": "user",
                "content": [{
                    "type": "text",
                    "text": "Another Claude session sent a message\n<cross-session-message from-mode=\"prompting\">\n这里可以看到两个问题\n</cross-session-message>"
                }]
            }
        });
        assert!(proto::is_peer_envelope_user_message(&row));
        assert!(!proto::is_injected_user_message(&row));
        assert_eq!(
            proto::peer_message_text(&row).as_deref(),
            Some("这里可以看到两个问题")
        );
        let meta = serde_json::json!({
            "type": "user",
            "isMeta": true,
            "message": {"role": "user", "content": [{"type": "text", "text": "[Image: ...]"}]}
        });
        assert!(!proto::is_peer_envelope_user_message(&meta));
        assert!(proto::is_injected_user_message(&meta));
        let note = serde_json::json!({
            "type": "user",
            "origin": {"kind": "task-notification"},
            "message": {"role": "user", "content": "Another Claude session sent a message\n<cross-session-message from-mode=\"prompting\">\nx\n</cross-session-message>"}
        });
        assert!(!proto::is_peer_envelope_user_message(&note));
        assert!(proto::is_injected_user_message(&note));
    }

    #[test]
    fn pending_peer_row_is_spliced_and_reconciled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ext-1.jsonl");
        let body = [
            serde_json::json!({"type":"user","uuid":"u1","timestamp":"2026-12-26T02:00:00.000Z","message":{"role":"user","content":[{"type":"text","text":"first"}]}}),
            serde_json::json!({"type":"assistant","uuid":"a1","timestamp":"2026-12-26T02:00:10.000Z","message":{"id":"m1","stop_reason":"end_turn","content":[{"type":"text","text":"one"}]}}),
            serde_json::json!({"type":"user","uuid":"u2","timestamp":"2026-12-26T02:10:00.000Z","message":{"role":"user","content":[{"type":"text","text":"second"}]}}),
            serde_json::json!({"type":"assistant","uuid":"a2","timestamp":"2026-12-26T02:10:10.000Z","message":{"id":"m2","stop_reason":"end_turn","content":[{"type":"text","text":"two"}]}}),
        ]
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n")
            + "\n";
        std::fs::write(&path, &body).unwrap();
        let sent_at = chrono::DateTime::parse_from_rfc3339("2026-12-26T02:20:19.204Z")
            .unwrap()
            .timestamp_millis();
        let mut entry = PendingPeerUser {
            text: "从手机发的".into(),
            sent_at_ms: sent_at,
            saw_reply: false,
            injected_iters: 0,
        };
        // No reply yet: pending, spliced at the end.
        assert_eq!(pending_peer_state(&path, &entry), PendingPeerState::Pending);
        let row = inject_pending_peer_row(&path, &entry, PendingPeerState::Pending).unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(after.lines().count(), 5);
        let items = project_history("ext-1", "plat", &path).unwrap();
        let texts: Vec<&str> = items
            .iter()
            .filter_map(|item| item.content.get("text").and_then(Value::as_str))
            .collect();
        assert_eq!(texts, vec!["first", "one", "second", "two", "从手机发的"]);
        let _ = row;
        entry.injected_iters = 1;
        // A reply lands but the CLI never wrote the user row.
        let reply = serde_json::json!({"type":"assistant","uuid":"a3","timestamp":"2026-12-26T02:20:40.000Z","message":{"id":"m3","stop_reason":"end_turn","content":[{"type":"text","text":"three"}]}});
        std::fs::write(&path, format!("{}{}\n", after, reply)).unwrap();
        assert_eq!(
            pending_peer_state(&path, &entry),
            PendingPeerState::ReplyWithoutRow
        );
        // Re-injecting above the CLI reply removes the old synthetic row and
        // places the user row right before the reply (order is by timestamp).
        let row =
            inject_pending_peer_row(&path, &entry, PendingPeerState::ReplyWithoutRow).unwrap();
        let after2 = std::fs::read_to_string(&path).unwrap();
        assert_eq!(after2.lines().count(), 6);
        assert!(after2.lines().any(|line| line == row));
        let items = project_history("ext-1", "plat", &path).unwrap();
        let texts: Vec<&str> = items
            .iter()
            .filter_map(|item| item.content.get("text").and_then(Value::as_str))
            .collect();
        assert!(texts.contains(&"从手机发的"));
        assert!(texts.contains(&"three"));
        // The CLI then writes its own row with the same text: row written.
        let written = serde_json::json!({"type":"user","uuid":"u9","origin":{"kind":"peer"},"timestamp":"2026-12-26T02:20:19.204Z","message":{"role":"user","content":"Another Claude session sent a message\n<cross-session-message from-mode=\"prompting\">\n从手机发的\n</cross-session-message>"}});
        std::fs::write(&path, format!("{}{}\n", after2, written)).unwrap();
        assert_eq!(
            pending_peer_state(&path, &entry),
            PendingPeerState::RowWritten
        );
        // In-memory append for a sync before any scan: orderSeq stays monotonic.
        let mut items = project_history("ext-1", "plat", &path).unwrap();
        let before = items.len();
        let extra = PendingPeerUser {
            text: "还没扫描到".into(),
            sent_at_ms: sent_at + 60000,
            saw_reply: false,
            injected_iters: 0,
        };
        append_pending_items(&mut items, "ext-1", "plat", &[extra]);
        assert_eq!(items.len(), before + 1);
        let orders: Vec<i64> = items.iter().map(|item| item.order_seq).collect();
        let mut sorted = orders.clone();
        sorted.sort();
        assert_eq!(orders, sorted);
    }

    #[tokio::test]
    async fn peer_send_message_refuses_without_a_known_mode_class() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("inbox.sock");
        let _listener = tokio::net::UnixListener::bind(&sock).unwrap();
        let cli = DesktopCli {
            pid: 1,
            status: "idle".into(),
            socket_path: sock,
            peer_token: "tok123".into(),
            mode_class: None,
        };
        assert!(peer_send_message(&cli, "hello").await.is_err());
    }

    #[test]
    fn permission_mode_class_maps_bypass_only() {
        assert_eq!(proto::permission_mode_class("bypassPermissions"), "bypass");
        assert_eq!(proto::permission_mode_class("default"), "prompting");
        assert_eq!(proto::permission_mode_class("acceptEdits"), "prompting");
        assert_eq!(proto::permission_mode_class("plan"), "prompting");
    }
}
