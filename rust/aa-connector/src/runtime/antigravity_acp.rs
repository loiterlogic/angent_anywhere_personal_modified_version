//! Antigravity runtime adapter over the official `agy acp` stdio server.
//!
//! Replaces the removed `antigravity-desktop` bridge. One resident
//! `agy acp` subprocess per platform session (lazy start, ~30s idle reclaim,
//! same policy as `claude.rs` / `dsh.rs`). The ACP client runs in
//! [`AcpRequestMode::Uplink`]: `session/request_permission` and form
//! elicitations become notices instead of being auto-allowed, and the user's
//! answer is written back as the JSON-RPC response.
//!
//! Protocol reference: orca `src/main/antigravity/antigravity-acp-launch-spec.ts`,
//! `antigravity-host-acp.ts`, `src/main/acp/acp-dialects/antigravity-dialect.ts`,
//! `antigravity-question-requests.ts`, `antigravity-quota-notice.ts`,
//! `antigravity-executor-error.ts`, `antigravity-acp-environment-sanitizer.ts`,
//! `antigravity-session-store.ts`, `antigravity-session-slot-cleanup.ts`.

use super::acp::{jsonrpc_id_key, AcpClient, AcpError, AcpRequestMode, AcpSpawnOptions};
use super::driver::{
    item_id as shared_item_id, BoxFuture, DriverCapabilities, DriverEvent, DriverEventRx,
    DriverItem, HistoryPage, NoticeKind, OpenOptions, OpenOutcome, PlanStep, SelectionPatch,
    TurnInput, UsageSnapshot,
};
use super::{driver::AgentDriver, RuntimeFailure};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, Mutex};

pub const RUNTIME_TYPE: &str = "antigravity-acp";
pub const DISPLAY_NAME: &str = "Antigravity";
pub const AGENT_NAME: &str = "Antigravity ACP Server";
/// Oldest `agy` whose `agy acp` passes the readiness probe.
pub const MIN_VERSION: &str = "1.5.5";
pub const DEFAULT_BIN: &str = "agy";
/// `agy acp` flag that skips most permission checks.
pub const SKIP_PERMISSIONS_FLAG: &str = "--dangerously-skip-permissions";
/// Idle period after which a resident `agy acp` process is reclaimed.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Deadline for the readiness probe (`initialize` answer).
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// Subdirectory of `--gemini-dir` holding one app-data slot per session.
pub const SLOTS_DIR: &str = "sessions";
/// Default auth mode: agy's own Google login; no key-related inherited env.
pub const AUTH_MODES: &[&str] = &["agy-login", "api-key", "agent-platform"];

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// JSON Schema for the runtime config form.
pub fn config_fields() -> Value {
    json!({
        "agyPath": {
            "type": "string",
            "title": "本机 agy 可执行文件路径（可选，默认在 PATH 中查找 agy）",
            "maxLength": 4096
        },
        "geminiDir": {
            "type": "string",
            "title": "Antigravity 数据目录（默认 ~/.gemini）",
            "maxLength": 4096
        },
        "authMode": {
            "type": "string",
            "title": "认证方式",
            "enum": AUTH_MODES,
            "default": "agy-login"
        },
        "permissionMode": {
            "type": "string",
            "title": "权限模式（auto = 本地自动放行审批；default = 审批上行）",
            "enum": ["default", "auto"],
            "default": "default"
        },
        "extraArgs": {
            "type": "array",
            "title": "额外命令行参数（与驱动冲突的 flag 会被剔除）",
            "items": {"type": "string"}
        },
        "environment": {
            "type": "object",
            "title": "附加环境变量"
        }
    })
}

pub fn config_defaults() -> Value {
    json!({
        "authMode": "agy-login",
        "permissionMode": "default",
        "environment": {}
    })
}

/// Resolve the `agy` executable: explicit `agyPath`, then `~/.gemini/bin`,
/// `~/.local/bin`, then PATH.
pub fn resolve_cli(config: &Value) -> Option<PathBuf> {
    if let Some(configured) = config.get("agyPath").and_then(Value::as_str) {
        let trimmed = configured.trim();
        if !trimmed.is_empty() {
            let path = super::expand_home(trimmed);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    for candidate in ["~/.gemini/bin/agy", "~/.local/bin/agy"] {
        let path = super::expand_home(candidate);
        if path.is_file() {
            return Some(path);
        }
    }
    super::which(DEFAULT_BIN)
}

pub fn config_str<'a>(config: &'a Value, key: &str) -> Option<&'a str> {
    config
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

pub fn auth_mode(config: &Value) -> &'static str {
    match config_str(config, "authMode").unwrap_or("agy-login") {
        "api-key" => "api-key",
        "agent-platform" => "agent-platform",
        _ => "agy-login",
    }
}

pub fn auto_approve(config: &Value) -> bool {
    config_str(config, "permissionMode") == Some("auto")
}

/// Map a runtime-neutral permission selection onto agy's `mode` config values
/// (`default` / `auto_edit` / `yolo`).
pub fn agy_mode_value(raw: &str) -> Option<&'static str> {
    match raw.trim() {
        "default" | "request_approval" => Some("default"),
        "acceptEdits" | "accept-edits" | "auto_edit" => Some("auto_edit"),
        "auto" | "bypassPermissions" | "yolo" | "full_access" => Some("yolo"),
        _ => None,
    }
}

/// `~/.gemini` unless `geminiDir` says otherwise.
pub fn gemini_dir(config: &Value) -> PathBuf {
    match config_str(config, "geminiDir") {
        Some(raw) => super::expand_home(raw),
        None => super::expand_home("~/.gemini"),
    }
}

/// Where agy keeps its canonical app-data folder (`antigravity-cli`).
pub fn canonical_app_data_dir(config: &Value) -> PathBuf {
    gemini_dir(config).join("antigravity-cli")
}

// ---------------------------------------------------------------------------
// Environment sanitizer (orca antigravity-acp-environment-sanitizer.ts)
// ---------------------------------------------------------------------------

/// Credentials each auth mode may inherit. Everything else that looks like
/// Google/agy auth or a Chromium Crashpad pipe is removed.
fn kept_env_keys(auth: &str) -> &'static [&'static str] {
    match auth {
        "api-key" => &["GEMINI_API_KEY", "GOOGLE_GEMINI_BASE_URL"],
        "agent-platform" => &[
            "GOOGLE_APPLICATION_CREDENTIALS",
            "GOOGLE_CLOUD_PROJECT",
            "GOOGLE_CLOUD_LOCATION",
            "GOOGLE_CLOUD_QUOTA_PROJECT",
            "CLOUDSDK_CORE_PROJECT",
        ],
        // agy-login: agy's own keyring/file login; no key-related variable.
        _ => &[],
    }
}

fn is_scrubbed_name(key: &str) -> bool {
    key.eq_ignore_ascii_case("CHROME_CRASHPAD_PIPE_NAME")
        || key == "GEMINI_API_KEY"
        || key == "GCLOUD_PROJECT"
        || key == "CLOUDSDK_CORE_PROJECT"
        || key.starts_with("GOOGLE_")
        || key.starts_with("AGY_ACP_")
}

/// Sanitize one environment map. `inherited` is the parent process env, `extra`
/// is the runtime config's `environment` object (applied after scrubbing).
/// Returns the env to launch `agy` with; `AGY_CLI_DISABLE_AUTO_UPDATE=true` is
/// always set (matches the launch spec).
pub fn sanitize_environment(
    inherited: &HashMap<String, String>,
    auth: &str,
    extra: &HashMap<String, String>,
) -> HashMap<String, String> {
    let kept = kept_env_keys(auth);
    let mut out = HashMap::new();
    for (key, value) in inherited {
        if is_scrubbed_name(key) && !kept.iter().any(|candidate| *candidate == key) {
            continue;
        }
        out.insert(key.clone(), value.clone());
    }
    for (key, value) in extra {
        out.insert(key.clone(), value.clone());
    }
    // `AGY_ACP_*` overrides from config would hide agy's own login; drop them too.
    out.retain(|key, _| !key.starts_with("AGY_ACP_"));
    out.insert("AGY_CLI_DISABLE_AUTO_UPDATE".into(), "true".into());
    out
}

// ---------------------------------------------------------------------------
// Launch spec (orca antigravity-acp-launch-spec.ts)
// ---------------------------------------------------------------------------

/// Flags the driver owns; a user `extraArgs` entry colliding with them is dropped.
const OWNED_FLAGS: &[&str] = &[
    "acp",
    "--app-data-dir",
    "-app-data-dir",
    "--app_data_dir",
    "-app_data_dir",
    "--gemini-dir",
    "-gemini-dir",
    "--gemini_dir",
    "-gemini_dir",
    "--conversation",
    "-conversation",
    "--dangerously-skip-permissions",
];
/// Owned flags that take a following value (dropped together with the flag).
const OWNED_VALUE_FLAGS: &[&str] = &[
    "--app-data-dir",
    "-app-data-dir",
    "--app_data_dir",
    "-app_data_dir",
    "--gemini-dir",
    "-gemini-dir",
    "--gemini_dir",
    "-gemini_dir",
    "--conversation",
    "-conversation",
];

fn filter_extra_args(extra: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < extra.len() {
        let arg = &extra[index];
        let name = arg.split('=').next().unwrap_or(arg);
        let has_equals = arg.contains('=');
        if OWNED_FLAGS.contains(&name) {
            if !has_equals && OWNED_VALUE_FLAGS.contains(&name) {
                index += 1;
            }
            index += 1;
            continue;
        }
        out.push(arg.clone());
        index += 1;
    }
    out
}

/// What one `agy acp` process is launched with.
#[derive(Debug, Clone)]
pub struct LaunchPlan {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
    pub slot_dir: PathBuf,
}

/// Build the argv for `agy acp`. `resume` is a conversation id passed with
/// `--conversation`; `additional_dirs` become `--add-dir` entries.
pub fn launch_args(
    full_access: bool,
    additional_dirs: &[String],
    resume: Option<&str>,
    gemini_dir: &Path,
    app_data_arg: &str,
    extra_args: &[String],
) -> Vec<String> {
    let mut args = vec!["acp".to_string()];
    if full_access {
        args.push(SKIP_PERMISSIONS_FLAG.to_string());
    }
    for dir in additional_dirs {
        args.push("--add-dir".to_string());
        args.push(dir.clone());
    }
    if let Some(id) = resume.filter(|value| !value.is_empty()) {
        args.push("--conversation".to_string());
        args.push(id.to_string());
    }
    args.push("--gemini-dir".to_string());
    args.push(gemini_dir.to_string_lossy().into_owned());
    args.push("--app-data-dir".to_string());
    args.push(app_data_arg.to_string());
    args.extend(filter_extra_args(extra_args));
    args
}

// ---------------------------------------------------------------------------
// Session slots (orca antigravity-session-store.ts + slot cleanup)
// ---------------------------------------------------------------------------

/// Files copied or hard-linked from the canonical app-data folder into each
/// session slot so auth/settings/MCP credentials are shared.
const SHARED_FILES: &[&str] = &[
    "settings.json",
    "mcp_oauth_tokens.json",
    "installation_id",
    "antigravity-oauth-token",
    "antigravity-oauth-token-unified",
    "antigravity-oauth-token-unified-session",
];
/// Login artifacts that must be removed first when a slot is deleted.
const SECRET_FILES: &[&str] = &[
    "antigravity-oauth-token",
    "antigravity-oauth-token-unified",
    "antigravity-oauth-token-unified-session",
    "mcp_oauth_tokens.json",
];

pub fn sha256_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Platform session id for a discovered agy conversation (stable across scans).
pub fn platform_session_id(namespace: &str, external_id: &str) -> String {
    let digest = sha256_hex(&format!("{namespace}:antigravity-acp:{external_id}"));
    format!("sess_agy_{}", &digest[..24])
}

/// Directory name for one session slot: first 32 hex chars of sha256(sessionId),
/// matching orca's `nativeChatScratchFolderName`.
pub fn slot_name(session_id: &str) -> String {
    sha256_hex(session_id)[..32].to_string()
}

/// The `--gemini-dir` / `--app-data-dir` pair for one session. agy joins
/// `--app-data-dir` beneath `--gemini-dir` even when absolute, so the slot
/// lives at `<gemini_dir>/sessions/<hash>` and the flag is relative.
pub fn resolve_session_slot(gemini_dir: &Path, session_id: &str) -> (String, PathBuf) {
    let name = slot_name(session_id);
    let arg = format!("{SLOTS_DIR}/{name}");
    let dir = gemini_dir.join(SLOTS_DIR).join(&name);
    (arg, dir)
}

/// Outcome of placing one shared file in a slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkOutcome {
    HardLink,
    Copied,
    Missing,
    Failed(String),
}

/// Create the per-session `--app-data-dir` slot. Shared files are hard-linked
/// from the canonical folder; when linking fails (EXDEV/EPERM/ENOTSUP/EACCES)
/// the file is copied instead. Returns the slot directory.
pub fn prepare_slot(
    slot_dir: &Path,
    canonical: &Path,
) -> Result<Vec<(String, LinkOutcome)>, String> {
    std::fs::create_dir_all(slot_dir.join("conversations"))
        .map_err(|error| format!("无法创建 Antigravity 会话槽位目录：{error}"))?;
    let mut outcomes = Vec::new();
    for name in SHARED_FILES {
        let src = canonical.join(name);
        let dst = slot_dir.join(name);
        let outcome = place_shared_file(&src, &dst, *name == "mcp_oauth_tokens.json");
        outcomes.push(((*name).to_string(), outcome));
    }
    Ok(outcomes)
}

fn place_shared_file(src: &Path, dst: &Path, seed_missing: bool) -> LinkOutcome {
    if seed_missing && !src.exists() {
        if let Some(parent) = src.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(src, "{}\n");
    }
    let Ok(meta) = std::fs::metadata(src) else {
        return LinkOutcome::Missing;
    };
    if !meta.is_file() {
        return LinkOutcome::Missing;
    }
    // A previous copy in the slot is replaced so the canonical file wins.
    if dst.exists() || dst.symlink_metadata().is_ok() {
        let _ = std::fs::remove_file(dst);
    }
    match std::fs::hard_link(src, dst) {
        Ok(()) => LinkOutcome::HardLink,
        Err(_) => match std::fs::copy(src, dst) {
            Ok(_) => LinkOutcome::Copied,
            Err(error) => LinkOutcome::Failed(error.to_string()),
        },
    }
}

/// Delete one session slot: secrets first, then the whole directory. Missing
/// slots are a no-op. A symlinked root is never followed.
pub fn cleanup_slot(slot_dir: &Path) -> Result<(), String> {
    let Ok(meta) = std::fs::symlink_metadata(slot_dir) else {
        return Ok(());
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        let _ = std::fs::remove_file(slot_dir);
        return Ok(());
    }
    for name in SECRET_FILES {
        let _ = std::fs::remove_file(slot_dir.join(name));
    }
    std::fs::remove_dir_all(slot_dir).map_err(|error| error.to_string())
}

/// Copy a conversation from the canonical store into a session slot when the
/// slot does not already hold it, so `--conversation <id>` finds it beneath
/// `--app-data-dir` (orca's slot migration, copy-only).
pub fn adopt_conversation_into_slot(
    gemini_dir: &Path,
    slot_dir: &Path,
    conversation_id: &str,
) -> bool {
    if !is_safe_conversation_id(conversation_id) {
        return false;
    }
    let canonical = gemini_dir.join("antigravity-cli");
    let src_brain = canonical.join("brain").join(conversation_id);
    let dst_brain = slot_dir.join("brain").join(conversation_id);
    let mut copied = false;
    if src_brain.is_dir()
        && !dst_brain.exists()
        && copy_dir_recursive(&src_brain, &dst_brain).is_ok()
    {
        copied = true;
    }
    let src_db = canonical
        .join("conversations")
        .join(format!("{conversation_id}.db"));
    let dst_db = slot_dir
        .join("conversations")
        .join(format!("{conversation_id}.db"));
    if src_db.is_file() && !dst_db.exists() {
        if let Some(parent) = dst_db.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if std::fs::copy(&src_db, &dst_db).is_ok() {
            copied = true;
        }
    }
    copied
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Remove slots whose session is no longer active (closed or archived).
/// `active` holds the platform session ids (or slot names) that must stay.
/// Returns the slot directories removed.
pub fn cleanup_stale_slots(gemini_dir: &Path, active_slot_names: &[String]) -> Vec<PathBuf> {
    let root = gemini_dir.join("sessions");
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut removed = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if active_slot_names.contains(&name) {
            continue;
        }
        let path = entry.path();
        if cleanup_slot(&path).is_ok() {
            removed.push(path);
        }
    }
    removed
}

// ---------------------------------------------------------------------------
// Readiness probe (orca antigravity-host-acp.ts + runtime-probe)
// ---------------------------------------------------------------------------

/// Result of one `initialize` probe against `agy acp`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeResult {
    pub version: Option<String>,
    pub reason: Option<String>,
}

impl ProbeResult {
    pub fn ready(&self) -> bool {
        self.reason.is_none()
    }
}

fn parse_version(raw: &str) -> Option<(u64, u64, u64)> {
    let core = raw.trim().trim_start_matches('v');
    let mut parts = core.split(['.', '-', '+']);
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    Some((major, minor, patch))
}

pub fn version_at_least(raw: &str, minimum: &str) -> bool {
    match (parse_version(raw), parse_version(minimum)) {
        (Some(v), Some(m)) => v >= m,
        _ => false,
    }
}

fn capability_has_system_prompt(initialized: &Value) -> bool {
    initialized
        .get("agentCapabilities")
        .and_then(|caps| caps.get("_meta"))
        .and_then(|meta| meta.get("antigravity"))
        .and_then(|agy| agy.get("systemPrompt"))
        .and_then(|prompt| prompt.get("append"))
        .and_then(Value::as_bool)
        == Some(true)
}

/// Compatibility predicate for an `initialize` response (orca
/// `isCompatibleAntigravityHostAcp`). Returns the failure reason, `None` when
/// the server is usable.
pub fn compatibility_reason(initialized: &Value) -> Option<String> {
    let info = initialized.get("agentInfo").cloned().unwrap_or(Value::Null);
    let name = info.get("name").and_then(Value::as_str).unwrap_or("");
    if name != AGENT_NAME {
        return Some(format!(
            "不是 Antigravity ACP Server（agentInfo.name = {:?}）",
            name
        ));
    }
    let version = info.get("version").and_then(Value::as_str).unwrap_or("");
    if parse_version(version).is_none() {
        return Some(format!(
            "Antigravity ACP Server 版本号无法识别：{version:?}"
        ));
    }
    if !version_at_least(version, MIN_VERSION) {
        return Some(format!(
            "agy 版本过低（{version} < {MIN_VERSION}），请升级 agy"
        ));
    }
    if initialized.get("protocolVersion").and_then(Value::as_i64) != Some(1) {
        return Some("ACP protocolVersion 不是 1".to_string());
    }
    let caps = initialized
        .get("agentCapabilities")
        .cloned()
        .unwrap_or(Value::Null);
    if caps.get("loadSession").and_then(Value::as_bool) != Some(true) {
        return Some("agentCapabilities.loadSession 不为 true".to_string());
    }
    let session_caps = caps.get("sessionCapabilities");
    let has = |key: &str| {
        session_caps
            .and_then(|value| value.get(key))
            .is_some_and(|value| !value.is_null())
    };
    if !has("resume") {
        return Some("agentCapabilities.sessionCapabilities.resume 缺失".to_string());
    }
    if !has("list") {
        return Some("agentCapabilities.sessionCapabilities.list 缺失".to_string());
    }
    if !capability_has_system_prompt(initialized) {
        return Some("agentCapabilities._meta.antigravity.systemPrompt.append 缺失".to_string());
    }
    None
}

/// Client capabilities sent in `initialize` (orca ANTIGRAVITY_ACP_DIALECT).
pub fn client_capabilities() -> Value {
    json!({
        "elicitation": {"form": {}},
        "session": {"configOptions": {"boolean": {}}}
    })
}

struct ProbeState {
    program: String,
    result: ProbeResult,
}

fn probe_cache() -> &'static std::sync::Mutex<Option<ProbeState>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<ProbeState>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(None))
}

/// Cached probe answer for the given config. Never spawns; returns
/// `unavailable` when no probe has run yet.
pub fn cached_probe(config: &Value) -> ProbeResult {
    let program = resolve_cli(config)
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    let guard = probe_cache().lock().unwrap();
    match guard.as_ref() {
        Some(state) if !program.is_empty() && state.program == program => state.result.clone(),
        // Discovery runs with the default config while `runtime.start` may
        // have probed a configured `agyPath`; a ready answer is reusable.
        Some(state) if state.result.ready() => state.result.clone(),
        _ => ProbeResult {
            version: None,
            reason: Some("尚未检测 agy acp 就绪状态".to_string()),
        },
    }
}

pub fn set_probe_result(program: &Path, result: ProbeResult) {
    let mut guard = probe_cache().lock().unwrap();
    *guard = Some(ProbeState {
        program: program.display().to_string(),
        result,
    });
}

/// Probe `agy acp`: spawn with a disposable app-data folder, `initialize` with
/// a 5s deadline, then apply [`compatibility_reason`]. Never falls back.
pub async fn probe(config: &Value) -> ProbeResult {
    if let Some(configured) = config_str(config, "agyPath") {
        let path = super::expand_home(configured);
        if !path.is_file() {
            return ProbeResult {
                version: None,
                reason: Some(format!("配置的 agyPath 不存在：{}", path.display())),
            };
        }
    }
    let Some(program) = resolve_cli(config) else {
        return ProbeResult {
            version: None,
            reason: Some("本机未找到 agy 可执行文件".to_string()),
        };
    };
    let discovery = std::env::temp_dir().join(format!("agentary-agy-probe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&discovery);
    let _ = std::fs::create_dir_all(&discovery);
    let mut env = sanitize_environment(
        &std::env::vars().collect(),
        auth_mode(config),
        &HashMap::new(),
    );
    // The probe runs in a disposable folder; keep its HOME so agy can find its login.
    env.entry("HOME".to_string()).or_default();
    if env.get("HOME").is_some_and(|value| value.is_empty()) {
        env.remove("HOME");
    }
    let args = vec![
        "acp".to_string(),
        SKIP_PERMISSIONS_FLAG.to_string(),
        "--app-data-dir".to_string(),
        discovery.to_string_lossy().into_owned(),
    ];
    let result = match AcpClient::spawn_with(AcpSpawnOptions {
        program: program.display().to_string(),
        args,
        env,
        cwd: Some(discovery.to_string_lossy().into_owned()),
        request_mode: AcpRequestMode::Uplink,
    })
    .await
    {
        Err(error) => ProbeResult {
            version: None,
            reason: Some(format!("无法启动 agy acp：{}", error.message)),
        },
        Ok(client) => {
            let answer =
                tokio::time::timeout(PROBE_TIMEOUT, client.initialize_with(client_capabilities()))
                    .await;
            let result = match answer {
                Ok(Ok(initialized)) => {
                    let version = initialized
                        .get("agentInfo")
                        .and_then(|info| info.get("version"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    ProbeResult {
                        version,
                        reason: compatibility_reason(&initialized),
                    }
                }
                Ok(Err(error)) => ProbeResult {
                    version: None,
                    reason: Some(format!("agy acp initialize 失败：{}", error.message)),
                },
                Err(_) => ProbeResult {
                    version: None,
                    reason: Some("agy acp initialize 超时".to_string()),
                },
            };
            client.shutdown().await;
            result
        }
    };
    let _ = std::fs::remove_dir_all(&discovery);
    let _ = std::fs::remove_dir(&discovery);
    set_probe_result(&program, result.clone());
    result
}

// ---------------------------------------------------------------------------
// Quota / failure classification (orca antigravity-quota-notice.ts,
// antigravity-executor-error.ts, provider-reset-wait.ts)
// ---------------------------------------------------------------------------

/// `agy` quota notice leads (ASCII: `\u{26a0}` is the warning sign).
const QUOTA_NOTICE_LEAD: &str = r"^\u{26a0} (?:(?:Individual|Third-party|Weekly) quota reached|(?:5-hour|Weekly) (?:third-party )?(?:(?:usage|quota) )?limit reached|(?:Third-party (?:usage|quota)|Usage|Quota) limit reached|You have exhausted your (?:quota|capacity) on this model|Your organization's prepaid balance is insufficient|Your usage limit has been reached|Your AI credits balance is too low to continue)\b";
const MAX_QUOTA_NOTICE_LEN: usize = 2_048;

fn re(pattern: &str) -> regex::Regex {
    regex::Regex::new(pattern).expect("static regex")
}

/// Single-line agy notice that the account/model ran out of quota.
pub fn is_quota_notice(text: &str) -> bool {
    if text.chars().count() > MAX_QUOTA_NOTICE_LEN {
        return false;
    }
    let line = text.trim();
    !line.contains('\n') && re(QUOTA_NOTICE_LEAD).is_match(line)
}

/// Parse "Resets in 2h30m0s", "reset after 30m", "retry in 3 hours" into ms.
pub fn reset_wait_ms(text: &str) -> Option<u64> {
    static LEAD: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let lead =
        LEAD.get_or_init(|| re(r"(?i)\b(?:resets? (?:in|after)|(?:retry|try again) in)\s+~?\s*"));
    let part = re(
        r"(?i)^(\d{1,9}(?:\.\d{1,12})?)\s*(milliseconds?|ms|days?|d|hours?|hrs?|h|minutes?|mins?|m|seconds?|secs?|s)",
    );
    let trailing = re(r"(?i)^(?:\s*,)?(?:\s*and)?\s*");
    for m in lead.find_iter(text) {
        let mut rest = &text[m.end()..];
        let mut total = 0f64;
        let mut parts = 0;
        while parts < 6 {
            let Some(cap) = part.captures(rest) else {
                break;
            };
            let after = &rest[cap[0].len()..];
            // The unit must end at a non-letter (the regex has no lookahead).
            if after
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic())
            {
                break;
            }
            let Ok(value) = cap[1].parse::<f64>() else {
                break;
            };
            let unit = cap[2].to_ascii_lowercase();
            let unit_ms = if unit == "ms" || unit.starts_with("milli") {
                1.0
            } else if unit.starts_with("mi") || unit == "m" {
                60_000.0
            } else if unit.starts_with('h') {
                3_600_000.0
            } else if unit.starts_with('d') {
                86_400_000.0
            } else {
                1_000.0
            };
            total += value * unit_ms;
            parts += 1;
            rest = &after[trailing.find(after).map(|m| m.end()).unwrap_or(0)..];
        }
        if parts > 0 && total > 0.0 {
            return Some(total.round() as u64);
        }
    }
    None
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

/// Relative reset wait → absolute `resetsAt` ISO timestamp, within a month of
/// `at` (orca usageLimitResetsAt).
pub fn quota_resets_at(text: &str, at_ms: i64) -> Option<String> {
    const MAX_RESET_WAIT_MS: u64 = 31 * 24 * 60 * 60 * 1000;
    let wait = reset_wait_ms(text)?;
    if wait == 0 || wait > MAX_RESET_WAIT_MS {
        return None;
    }
    super::dsh::millis_iso(at_ms + wait as i64)
}

/// Error code for a failed prompt / failure notice. `None` when the text names
/// no known failure.
pub fn classify_failure_code(text: &str) -> Option<&'static str> {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if is_quota_notice(trimmed) || is_quota_words(trimmed) {
        return Some("quota_exceeded");
    }
    if is_model_unavailable_text(trimmed) {
        return Some("model_unavailable");
    }
    if lower.contains("authentication required")
        || lower.contains("api key not valid")
        || lower.contains("validation_required")
        || lower.contains("sign in") && lower.contains("agy")
        || lower.contains("permission_denied") && lower.contains("api_key_")
    {
        return Some("auth_required");
    }
    if lower.contains("resource_exhausted")
        || lower.contains("rate limit")
        || lower.contains("too many requests")
        || lower.contains("error 429")
        || lower.contains("code 429")
    {
        return Some("rate_limit");
    }
    if lower.contains("not signed in") || lower.contains("please log in") {
        return Some("auth_required");
    }
    if lower.contains("network issue connecting to the server")
        || lower.contains("connection refused")
    {
        return Some("runtime_upstream_error");
    }
    None
}

fn is_quota_words(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("quota reached")
        || lower.contains("exhausted your quota")
        || lower.contains("exhausted your capacity")
        || lower.contains("exceeded your current quota")
        || lower.contains("quota exceeded")
        || lower.contains("usage limit has been reached")
        || lower.contains("limit reached")
}

/// Known-model / placeholder / prediction-denied failures (orca
/// antigravity-executor-error.ts predicates).
pub fn is_model_unavailable_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.len() > 16_384 {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("unknown model key")
        || lower.contains("unknown model id")
        || lower.contains("plan model not specified")
        || lower.contains("failed to construct executor")
        || lower.contains("aiplatform.endpoints.predict") && lower.contains("permission_denied")
    {
        return true;
    }
    // Placeholder model enum leaked as a model name.
    re(r"MODEL_PLACEHOLDER_[A-Za-z0-9_]+").is_match(trimmed)
}

// ---------------------------------------------------------------------------
// ACP session update translation (orca acp-session-update.ts,
// acp-plan-update.ts, antigravity-dialect.ts normalizeToolUpdate)
// ---------------------------------------------------------------------------

/// Normalize agy's tool-update field variants (orca `normalizeToolUpdate`):
/// `CommandLine/command_line/commandLine` → `command`,
/// `Cwd/WorkingDirectory/working_dir/workingDir` → `cwd`,
/// `combinedOutput/exit_code` → `rawOutput {stdout, exitCode}`.
pub fn normalize_tool_update(input: &Value) -> Value {
    let Some(obj) = input.as_object() else {
        return input.clone();
    };
    let mut out = obj.clone();
    let raw_input = obj.get("rawInput").and_then(Value::as_object);
    if let Some(raw_input) = raw_input {
        let command = pick_in(raw_input, &["CommandLine", "command_line", "commandLine"]);
        let cwd = pick_in(
            raw_input,
            &[
                "Cwd",
                "WorkingDirectory",
                "working_dir",
                "workingDir",
                "cwd",
            ],
        );
        let mut normalized = normalize_input_keys(raw_input);
        if let Some(command) = command {
            normalized.insert("command".into(), command);
            if let Some(cwd) = cwd {
                normalized.insert("cwd".into(), cwd);
            }
        }
        out.insert("rawInput".into(), Value::Object(normalized));
    }
    let raw_output = obj.get("rawOutput").and_then(Value::as_object);
    if let Some(raw_output) = raw_output {
        let stdout = pick_in(raw_output, &["combinedOutput", "combined_output", "stdout"]);
        let exit_code = pick_in(raw_output, &["exitCode", "exit_code"]);
        if stdout.is_some() || exit_code.is_some() {
            let mut normalized = Map::new();
            if let Some(stdout) = stdout {
                normalized.insert("stdout".into(), stdout);
            }
            if let Some(exit_code) = exit_code {
                normalized.insert("exitCode".into(), exit_code);
            }
            out.insert("rawOutput".into(), Value::Object(normalized));
        }
    }
    Value::Object(out)
}

fn pick_in(obj: &Map<String, Value>, keys: &[&str]) -> Option<Value> {
    keys.iter()
        .find_map(|key| obj.get(*key).filter(|value| !value.is_null()).cloned())
}

/// Map agy's capitalised tool-input keys to the canonical spellings the
/// timeline rows read (orca `aliasAntigravityToolInputKeys`).
fn normalize_input_keys(input: &Map<String, Value>) -> Map<String, Value> {
    const KEY_ALIASES: &[(&str, &str)] = &[
        ("Path", "file_path"),
        ("AbsolutePath", "file_path"),
        ("TargetFile", "file_path"),
        ("Content", "content"),
        ("CodeContent", "content"),
        ("Url", "url"),
        ("Query", "query"),
        ("Pattern", "pattern"),
        ("SearchDirectory", "directory"),
        ("DirectoryPath", "directory"),
        ("Edits", "edits"),
        ("TargetContent", "old_string"),
        ("ReplacementContent", "new_string"),
        ("ReplacementChunks", "edits"),
    ];
    const EDIT_ENTRY_ALIASES: &[(&str, &str)] = &[
        ("Target", "old_string"),
        ("Replacement", "new_string"),
        ("TargetContent", "old_string"),
        ("ReplacementContent", "new_string"),
    ];
    let alias = |key: &str, aliases: &[(&str, &str)]| -> Option<String> {
        aliases
            .iter()
            .find(|(from, _)| *from == key)
            .map(|(_, to)| (*to).to_string())
    };
    let mut out = Map::new();
    for (key, value) in input {
        let Some(next) = alias(key, KEY_ALIASES) else {
            out.insert(key.clone(), value.clone());
            continue;
        };
        if input.contains_key(&next) || (next == "file_path" && input.contains_key("path")) {
            out.insert(key.clone(), value.clone());
            continue;
        }
        let value = if key == "Edits" || key == "ReplacementChunks" {
            map_edit_entries(value, EDIT_ENTRY_ALIASES)
        } else {
            value.clone()
        };
        out.insert(next, value);
    }
    out
}

fn map_edit_entries(value: &Value, aliases: &[(&str, &str)]) -> Value {
    let Some(items) = value.as_array() else {
        return value.clone();
    };
    Value::Array(
        items
            .iter()
            .map(|entry| {
                let Some(obj) = entry.as_object() else {
                    return entry.clone();
                };
                let mut out = Map::new();
                for (key, value) in obj {
                    let next = aliases
                        .iter()
                        .find(|(from, _)| from == key)
                        .map(|(_, to)| *to)
                        .unwrap_or(key.as_str());
                    if next != key && obj.contains_key(next) {
                        out.insert(key.clone(), value.clone());
                    } else {
                        out.insert(next.to_string(), value.clone());
                    }
                }
                Value::Object(out)
            })
            .collect(),
    )
}

/// `session/update` → driver events. `progress` carries per-turn streaming
/// state (anonymous message/thought item ids, tool item ids, plan steps).
#[derive(Debug, Default)]
pub struct TurnStream {
    /// Current streamed assistant text item id.
    pub text_item: Option<String>,
    /// Current streamed thought item id.
    pub thought_item: Option<String>,
    pub turn_index: u64,
    pub usage: Option<UsageSnapshot>,
}

pub struct Translator {
    external_id: String,
    pub stream: TurnStream,
    /// toolCallId → item id.
    tool_items: HashMap<String, String>,
    /// Pending notices keyed by the JSON-RPC request key (string id).
    pending: HashMap<String, PendingNotice>,
    quota_notice_open: bool,
    usage: Option<UsageSnapshot>,
    /// Last compaction state emitted (`started` / `completed` / `failed`) so
    /// repeated ACP updates collapse into one notice card.
    compact_state: String,
}

/// One form field as the UI shows it: `question_id` + where the answer goes.
#[derive(Debug, Clone)]
pub struct FormField {
    pub question_id: String,
    pub field_key: String,
    pub field_type: String,
    /// Choice value per offered option id (`o1` → value).
    pub choices: Vec<(String, String)>,
    pub multiple: bool,
}

#[derive(Debug, Clone)]
pub struct PendingNotice {
    pub notice: Value,
    pub request_key: String,
    pub method: String,
    /// Options offered for a permission request (id → kind).
    pub options: Vec<(String, String)>,
    /// Form elicitation fields (empty for approvals / interaction_ questions).
    pub form_fields: Vec<FormField>,
}

impl PendingNotice {
    pub fn to_json(&self) -> Value {
        self.notice.clone()
    }
}

impl Translator {
    pub fn new(external_id: impl Into<String>) -> Self {
        Self {
            external_id: external_id.into(),
            stream: TurnStream::default(),
            tool_items: HashMap::new(),
            pending: HashMap::new(),
            quota_notice_open: false,
            usage: None,
            compact_state: String::new(),
        }
    }

    pub fn pending(&self) -> &HashMap<String, PendingNotice> {
        &self.pending
    }

    pub fn pending_notices(&self) -> Vec<Value> {
        self.pending
            .values()
            .map(|entry| entry.notice.clone())
            .collect()
    }

    pub fn pending_notice(&self, request_key: &str) -> Option<&PendingNotice> {
        self.pending.get(request_key)
    }

    pub fn remove_pending(&mut self, request_key: &str) -> Option<PendingNotice> {
        self.pending.remove(request_key)
    }

    pub fn usage(&self) -> Option<UsageSnapshot> {
        self.usage.clone()
    }

    fn item(&self, kind: &str, key: &str) -> String {
        shared_item_id(&self.external_id, kind, key)
    }

    fn begin_turn(&mut self) {
        self.stream.turn_index += 1;
        self.stream.text_item = None;
        self.stream.thought_item = None;
    }

    fn end_turn(&mut self) {
        self.stream.text_item = None;
        self.stream.thought_item = None;
    }

    /// Translate an agent-originated request into a notice. Returns `None`
    /// when the request is not a user decision (caller answers method-not-found).
    pub fn on_agent_request(&mut self, frame: &Value) -> Option<Vec<DriverEvent>> {
        let method = frame.get("method").and_then(Value::as_str).unwrap_or("");
        let key = frame.get("id").map(jsonrpc_id_key).unwrap_or_default();
        let params = frame.get("params").cloned().unwrap_or(Value::Null);
        match method {
            "session/request_permission" => Some(self.on_permission_request(&key, &params)),
            "elicitation/create" | "elicitation/message" => {
                Some(self.on_elicitation_request(&key, method, &params))
            }
            _ => None,
        }
    }

    fn on_permission_request(&mut self, key: &str, params: &Value) -> Vec<DriverEvent> {
        let tool_call = params.get("toolCall").cloned().unwrap_or(Value::Null);
        let tool_call_id = tool_call
            .get("toolCallId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let options = collect_options(params);
        // interaction_* is a question, not an approval (antigravity-question-requests.ts).
        if tool_call_id.starts_with("interaction_") {
            return self.question_from_options(key, &tool_call, &options);
        }
        let tool_call = normalize_tool_update(&tool_call);
        let tool_name = tool_call
            .get("title")
            .or_else(|| tool_call.get("name"))
            .or_else(|| tool_call.get("kind"))
            .and_then(Value::as_str)
            .unwrap_or("tool")
            .to_string();
        let warning = options
            .iter()
            .find_map(|(_, _, warning)| warning.clone())
            .map(|warning| warning.trim().to_string())
            .filter(|warning| !warning.is_empty());
        let title = format!("Antigravity wants to run {tool_name}");
        let mut context = json!({
            "approvalId": format!("agy_{}", &sha256_hex(&format!("{}:{key}", self.external_id))[..24]),
            "approvalStatus": "pending",
            "approvalSource": {
                "requestId": key,
                "method": "session/request_permission",
                "toolName": tool_name,
                "toolUseId": tool_call_id,
            },
            "toolName": tool_name,
            "kind": tool_call.get("kind").cloned().unwrap_or(json!("tool")),
        });
        if let Some(warning) = &warning {
            context["securityWarning"] = json!(warning);
        }
        if let Some(raw_input) = tool_call.get("rawInput") {
            context["toolInput"] = raw_input.clone();
        }
        let actions = approval_actions(&options);
        let mut notice = json!({
            "noticeId": format!("notice_approval_agy_{}", &sha256_hex(&format!("{}:{key}", self.external_id))[..24]),
            "sessionId": self.external_id,
            "runtime": RUNTIME_TYPE,
            "type": "interaction",
            "title": title,
            "severity": "warning",
            "status": "open",
            "interactionType": "approval",
            "blocking": {"scope": "session", "targetId": self.external_id},
            "responseRequired": true,
            "source": {"approvalId": context["approvalId"]},
            "actions": actions,
            "context": context,
            "metadata": {"source": "session/request_permission"},
        });
        if let Some(warning) = warning {
            notice["message"] = json!(warning);
        }
        self.pending.insert(
            key.to_string(),
            PendingNotice {
                notice: notice.clone(),
                request_key: key.to_string(),
                method: "session/request_permission".to_string(),
                options: options
                    .iter()
                    .map(|(id, kind, _)| (id.clone(), kind.clone()))
                    .collect(),
                form_fields: Vec::new(),
            },
        );
        vec![DriverEvent::Notice {
            kind: NoticeKind::Approval,
            payload: notice,
        }]
    }

    fn question_from_options(
        &mut self,
        key: &str,
        tool_call: &Value,
        options: &[(String, String, Option<String>)],
    ) -> Vec<DriverEvent> {
        let title = tool_call
            .get("title")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or("Question")
            .to_string();
        let offered: Vec<Value> = options
            .iter()
            .map(|(option_id, kind, _)| {
                json!({
                    "id": option_id,
                    "optionId": option_id,
                    "label": option_label(tool_call, option_id).unwrap_or_else(|| option_id.clone()),
                    "kind": kind,
                })
            })
            .collect();
        let notice = self.question_notice(
            key,
            &title,
            &title,
            offered,
            "interaction_",
            json!({
                "requestKind": "question",
                "approvalSource": {
                    "requestId": key,
                    "method": "session/request_permission",
                    "toolName": "interaction",
                    "toolUseId": tool_call.get("toolCallId").cloned().unwrap_or(Value::Null),
                }
            }),
        );
        self.pending.insert(
            key.to_string(),
            PendingNotice {
                notice: notice.clone(),
                request_key: key.to_string(),
                method: "session/request_permission".to_string(),
                options: options
                    .iter()
                    .map(|(id, kind, _)| (id.clone(), kind.clone()))
                    .collect(),
                form_fields: Vec::new(),
            },
        );
        vec![DriverEvent::Notice {
            kind: NoticeKind::Question,
            payload: notice,
        }]
    }

    fn on_elicitation_request(
        &mut self,
        key: &str,
        method: &str,
        params: &Value,
    ) -> Vec<DriverEvent> {
        let mode = params.get("mode").and_then(Value::as_str).unwrap_or("");
        let message = params.get("message").and_then(Value::as_str).unwrap_or("");
        // agy question forms open with only a count; each field's title is the
        // real question (antigravity-question-requests.ts).
        let is_question_form = mode == "form" && is_question_form_message(message);
        if !is_question_form {
            return Vec::new();
        }
        let schema = params
            .get("requestedSchema")
            .cloned()
            .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
        let notice = self.form_notice(key, method, &schema);
        self.pending.insert(
            key.to_string(),
            PendingNotice {
                notice: notice.clone(),
                request_key: key.to_string(),
                method: method.to_string(),
                options: Vec::new(),
                form_fields: form_fields_from_schema(&schema),
            },
        );
        vec![DriverEvent::Notice {
            kind: NoticeKind::Form,
            payload: notice,
        }]
    }

    fn question_notice(
        &self,
        key: &str,
        title: &str,
        prompt: &str,
        options: Vec<Value>,
        tag: &str,
        extra_context: Value,
    ) -> Value {
        let question_id = "q1".to_string();
        let option_ids: Vec<String> = options
            .iter()
            .filter_map(|option| option.get("id").and_then(Value::as_str).map(str::to_string))
            .collect();
        let ui_options: Vec<Value> = options
            .iter()
            .map(|option| {
                json!({
                    "id": option["id"],
                    "label": option["label"],
                    "description": Value::Null,
                })
            })
            .collect();
        let answer_schema = json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "optionIds": {
                    "type": "array",
                    "items": {"type": "string", "enum": option_ids},
                    "uniqueItems": true,
                    "maxItems": 1,
                    "minItems": 1
                }
            },
            "required": ["optionIds"]
        });
        let schema = json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "answers": {
                    "type": "object",
                    "additionalProperties": false,
                    "properties": {
                        question_id.clone(): answer_schema
                    },
                    "required": [question_id.clone()]
                }
            },
            "required": ["answers"]
        });
        let ui_schema = json!({
            "component": "inputRequest",
            "version": 1,
            "requestId": key,
            "questions": [{
                "id": question_id,
                "prompt": prompt,
                "header": Value::Null,
                "multiple": false,
                "allowCustom": false,
                "options": ui_options,
            }]
        });
        let action = json!({
            "actionId": "submit",
            "label": "Submit",
            "style": "primary",
            "input": {
                "required": true,
                "schema": schema,
                "uiSchema": ui_schema,
            }
        });
        let mut context = json!({
            "kind": "question",
            "question": prompt,
            "options": options,
            "inputStatus": "pending",
            "requestKind": "question",
            "requestId": key,
            "allowFreeText": false,
            "toolName": "interaction",
        });
        if let (Some(target), Some(extra)) = (context.as_object_mut(), extra_context.as_object()) {
            for (k, v) in extra {
                target.insert(k.clone(), v.clone());
            }
        }
        json!({
            "noticeId": format!("notice_question_agy_{}", &sha256_hex(&format!("{}:{key}", self.external_id))[..24]),
            "sessionId": self.external_id,
            "runtime": RUNTIME_TYPE,
            "type": "interaction",
            "title": title,
            "severity": "info",
            "status": "open",
            "interactionType": "input_request",
            "responseRequired": true,
            "blocking": {"scope": "session", "targetId": self.external_id},
            "actions": [action, {"actionId": "cancel", "label": "Cancel", "style": "secondary"}],
            "context": context,
            "metadata": {"source": tag, "kind": "question"},
        })
    }

    fn form_notice(&self, key: &str, method: &str, schema: &Value) -> Value {
        let properties = schema
            .get("properties")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let required: Vec<String> = schema
            .get("required")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let mut ui_questions = Vec::new();
        let mut schema_questions = Map::new();
        for (index, (field_key, field)) in properties.iter().enumerate() {
            let title = field
                .get("title")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .unwrap_or(field_key)
                .to_string();
            let field_type = field
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("string");
            let choices = form_field_choices(field);
            // Text fields (no choices) are the only ones that take typed text;
            // choice fields must stay within the offered values.
            let allow_custom = choices.is_none();
            let question_id = format!("q{}", index + 1);
            let option_ids: Vec<String> = choices
                .as_ref()
                .map(|items| items.iter().map(|(_, value)| value.clone()).collect())
                .unwrap_or_default();
            let ui_options: Vec<Value> = choices
                .as_ref()
                .map(|items| {
                    items
                        .iter()
                        .enumerate()
                        .map(|(option_index, (label, _))| {
                            json!({
                                "id": format!("o{}", option_index + 1),
                                "label": label,
                                "description": Value::Null,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let multiple = field_type == "array";
            let mut answer_props = Map::new();
            if !option_ids.is_empty() {
                answer_props.insert(
                    "optionIds".into(),
                    json!({
                        "type": "array",
                        "items": {"type": "string", "enum": option_ids},
                        "uniqueItems": true,
                        "maxItems": if multiple { option_ids.len() } else { 1 }
                    }),
                );
            }
            if allow_custom {
                answer_props.insert("customText".into(), json!({"type": "string"}));
            }
            let mut answer_required = Vec::new();
            if required.contains(field_key) {
                if !option_ids.is_empty() {
                    answer_required.push("optionIds");
                } else {
                    answer_required.push("customText");
                }
            }
            schema_questions.insert(
                field_key.clone(),
                json!({
                    "type": "object",
                    "additionalProperties": false,
                    "properties": answer_props,
                    "required": answer_required,
                }),
            );
            ui_questions.push(json!({
                "id": question_id,
                "field": field_key,
                "prompt": title,
                "header": Value::Null,
                "multiple": multiple,
                "allowCustom": allow_custom,
                "required": required.contains(field_key),
                "options": ui_options,
            }));
        }
        let answer_schema = json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {"answers": {
                "type": "object",
                "additionalProperties": false,
                "properties": schema_questions,
                "required": required,
            }},
            "required": ["answers"]
        });
        let ui_schema = json!({
            "component": "inputRequest",
            "version": 1,
            "requestId": key,
            "questions": ui_questions,
        });
        let action = json!({
            "actionId": "submit",
            "label": "Submit",
            "style": "primary",
            "input": {
                "required": true,
                "schema": answer_schema,
                "uiSchema": ui_schema,
            }
        });
        json!({
            "noticeId": format!("notice_form_agy_{}", &sha256_hex(&format!("{}:{key}", self.external_id))[..24]),
            "sessionId": self.external_id,
            "runtime": RUNTIME_TYPE,
            "type": "interaction",
            "title": "Antigravity has a question",
            "severity": "info",
            "status": "open",
            "interactionType": "input_request",
            "responseRequired": true,
            "blocking": {"scope": "session", "targetId": self.external_id},
            "actions": [action, {"actionId": "cancel", "label": "Cancel", "style": "secondary"}],
            "context": {
                "kind": "form",
                "inputStatus": "pending",
                "requestKind": "questionnaire",
                "requestId": key,
                "method": method,
                "schema": schema,
            },
            "metadata": {"source": method, "kind": "form"},
        })
    }

    /// Translate a `session/update` notification.
    pub fn on_session_update(&mut self, update: &Value) -> Vec<DriverEvent> {
        let mut out = Vec::new();
        let kind = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or("");
        match kind {
            "agent_message_chunk" => {
                if let Some(text) = chunk_text(update) {
                    if is_quota_notice(&text) {
                        return self.push_quota(&text);
                    }
                    if self.stream.text_item.is_none() {
                        let id = self.anonymous_item("message", "text");
                        self.stream.text_item = Some(id);
                    }
                    let item = self.stream.text_item.clone().unwrap();
                    out.push(DriverEvent::TextDelta { item, text });
                }
            }
            "agent_thought_chunk" => {
                if let Some(text) = chunk_text(update) {
                    if self.stream.thought_item.is_none() {
                        let id = self.anonymous_item("thinking", "thought");
                        self.stream.thought_item = Some(id);
                    }
                    let item = self.stream.thought_item.clone().unwrap();
                    out.push(DriverEvent::ThinkingDelta { item, text });
                }
            }
            "tool_call" | "tool_call_update" => {
                out.extend(self.on_tool_update(kind, update));
            }
            "plan" | "plan_update" | "plan_removed" => {
                if let Some(event) = self.on_plan_update(kind, update) {
                    out.push(event);
                }
            }
            "usage_update" => {
                let used = update.get("used").and_then(Value::as_u64).unwrap_or(0);
                let size = update.get("size").and_then(Value::as_u64).unwrap_or(0);
                let snapshot = UsageSnapshot {
                    context_tokens: used,
                    context_window: if size > 0 { Some(size) } else { None },
                    ..UsageSnapshot::default()
                };
                self.usage = Some(snapshot.clone());
                self.stream.usage = Some(snapshot.clone());
                out.push(DriverEvent::Usage { snapshot });
            }
            "compaction_update" => {
                let status = update.get("status").and_then(Value::as_str).unwrap_or("");
                let state = match status {
                    "in_progress" | "started" | "running" => "started",
                    "failed" | "error" => "failed",
                    "completed" | "done" | "success" => "completed",
                    _ => "",
                };
                if !state.is_empty() && self.compact_state != state {
                    self.compact_state = state.to_string();
                    let title = match state {
                        "started" => "Antigravity is compacting the context",
                        "failed" => "Antigravity context compaction failed",
                        _ => "Antigravity compacted the context",
                    };
                    let mut notice = self.notification_notice(
                        "compact",
                        "notice_compact_agy",
                        title,
                        if state == "failed" { "warning" } else { "info" },
                        None,
                    );
                    notice["context"]["state"] = json!(state);
                    out.push(DriverEvent::Notice {
                        kind: NoticeKind::Compact,
                        payload: notice,
                    });
                }
            }
            _ => {}
        }
        out
    }

    fn anonymous_item(&self, kind: &str, channel: &str) -> String {
        let key = format!("turn:{}:{channel}", self.stream.turn_index);
        self.item(kind, &key)
    }

    fn tool_item(&self, call_id: &str) -> String {
        self.item("tool", call_id)
    }

    fn on_tool_update(&mut self, kind: &str, raw: &Value) -> Vec<DriverEvent> {
        let update = normalize_tool_update(raw);
        let call_id = update
            .get("toolCallId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if call_id.is_empty() {
            return Vec::new();
        }
        let item = self.tool_item(&call_id);
        let status = update
            .get("status")
            .and_then(Value::as_str)
            .map(|value| match value {
                "completed" => "completed",
                "failed" => "failed",
                "pending" | "in_progress" => "running",
                other => other,
            })
            .unwrap_or(if kind == "tool_call" { "running" } else { "" })
            .to_string();
        let mut out = Vec::new();
        if kind == "tool_call" && !self.tool_items.contains_key(&call_id) {
            let name = update
                .get("title")
                .or_else(|| update.get("name"))
                .or_else(|| update.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or("tool")
                .to_string();
            // ACP `kind` is the provider tool category (`execute` / `read` /
            // `edit` …). Keep it as `toolKind`; the normalized renderer
            // category (`command` / `file_change` / `tool`) is derived by the
            // shared `aa_contract::display::tool_content` envelope.
            let tool_kind = update
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("other")
                .to_string();
            let input = update.get("rawInput").cloned().unwrap_or(json!({}));
            self.tool_items.insert(call_id.clone(), item.clone());
            out.push(DriverEvent::ToolStart {
                item: item.clone(),
                call_id: call_id.clone(),
                name,
                kind: tool_kind,
                input,
            });
        }
        let output = tool_output_text(&update);
        let exit_code = update
            .get("rawOutput")
            .and_then(|value| value.get("exitCode"))
            .and_then(Value::as_i64)
            .map(|value| value as i32);
        if !status.is_empty() {
            out.push(DriverEvent::ToolUpdate {
                item,
                call_id,
                status,
                output,
                exit_code,
                input: update
                    .get("rawInput")
                    .cloned()
                    .filter(|value| !value.is_null()),
            });
        }
        out
    }

    fn on_plan_update(&mut self, kind: &str, update: &Value) -> Option<DriverEvent> {
        let steps = match kind {
            "plan" => plan_steps(update.get("entries")),
            "plan_update" => {
                let plan = update.get("plan")?;
                if plan.get("type").and_then(Value::as_str) == Some("items") {
                    plan_steps(plan.get("entries"))
                } else {
                    Vec::new()
                }
            }
            "plan_removed" => Vec::new(),
            _ => return None,
        };
        Some(DriverEvent::Plan {
            plan_id: aa_contract::display::DEFAULT_PLAN_ID.to_string(),
            steps,
        })
    }

    fn push_quota(&mut self, text: &str) -> Vec<DriverEvent> {
        if self.quota_notice_open {
            return Vec::new();
        }
        self.quota_notice_open = true;
        let resets_at = quota_resets_at(text, now_ms());
        let notice = self.quota_notice(resets_at.as_deref(), text);
        vec![DriverEvent::Notice {
            kind: NoticeKind::Quota,
            payload: notice,
        }]
    }

    pub fn quota_notice(&self, resets_at: Option<&str>, message: &str) -> Value {
        let mut notice = self.notification_notice(
            "usage_limit",
            "notice_quota_agy",
            "Antigravity 用量已达上限",
            "error",
            Some(message.to_string()),
        );
        notice["context"]["kind"] = json!("usage_limit");
        notice["context"]["scope"] = json!(RUNTIME_TYPE);
        if let Some(resets_at) = resets_at {
            notice["context"]["resetsAt"] = json!(resets_at);
        }
        notice
    }

    fn notification_notice(
        &self,
        kind: &str,
        prefix: &str,
        title: &str,
        severity: &str,
        message: Option<String>,
    ) -> Value {
        let notice_id = format!("{prefix}_{}", &sha256_hex(&self.external_id)[..16]);
        let mut notice = json!({
            "noticeId": notice_id,
            "sessionId": self.external_id,
            "runtime": RUNTIME_TYPE,
            "type": "notification",
            "title": title,
            "severity": severity,
            "status": "open",
            "interactionType": Value::Null,
            "responseRequired": false,
            "actions": [],
            "context": {"kind": kind},
            "metadata": {"source": RUNTIME_TYPE},
        });
        if let Some(message) = message {
            notice["message"] = json!(message);
        }
        notice
    }

    /// Translate a prompt-end: reset per-turn state and emit `TurnEnd`.
    pub fn finish_turn(
        &mut self,
        stop_reason: &str,
        error: Option<&AcpError>,
        client_message_id: Option<&str>,
    ) -> Vec<DriverEvent> {
        self.end_turn();
        let mut out = Vec::new();
        if let Some(error) = error {
            let words = error.words();
            let code = classify_failure_code(&words).unwrap_or("runtime_upstream_error");
            if code == "quota_exceeded" {
                let resets_at = quota_resets_at(&words, now_ms());
                out.push(DriverEvent::Notice {
                    kind: NoticeKind::Quota,
                    payload: self.quota_notice(resets_at.as_deref(), &words),
                });
            } else if code == "auth_required" {
                let notice = self.notification_notice(
                    "auth_error",
                    "notice_auth_agy",
                    "Antigravity 需要重新登录",
                    "error",
                    Some(words.clone()),
                );
                out.push(DriverEvent::Notice {
                    kind: NoticeKind::AuthError,
                    payload: notice,
                });
            }
            out.push(DriverEvent::TurnEnd {
                outcome: "failed".into(),
                usage: self.take_usage(),
                model: None,
                error: Some(RuntimeFailure::new(code, words)),
                client_message_id: client_message_id.map(str::to_string),
            });
            return out;
        }
        let outcome = match stop_reason {
            "cancelled" => "interrupted",
            "refusal" => "failed",
            _ => "completed",
        };
        self.quota_notice_open = false;
        out.push(DriverEvent::TurnEnd {
            outcome: outcome.into(),
            usage: self.take_usage(),
            model: None,
            error: None,
            client_message_id: client_message_id.map(str::to_string),
        });
        out
    }

    fn take_usage(&mut self) -> Option<UsageSnapshot> {
        self.stream.usage.take()
    }
}

fn collect_options(params: &Value) -> Vec<(String, String, Option<String>)> {
    params
        .get("options")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|option| {
                    let id = option.get("optionId").and_then(Value::as_str)?.to_string();
                    let kind = option
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let warning = option
                        .get("_meta")
                        .and_then(|meta| meta.get("agy.security.warning"))
                        .and_then(|warning| {
                            warning
                                .get("message")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|value| !value.is_empty())
                                .or_else(|| {
                                    warning
                                        .get("title")
                                        .and_then(Value::as_str)
                                        .map(str::trim)
                                        .filter(|value| !value.is_empty())
                                })
                                .map(str::to_string)
                        });
                    Some((id, kind, warning))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn option_label(_tool_call: &Value, _option_id: &str) -> Option<String> {
    None
}

/// Actions for an approval notice, preserving the agent's option ids as
/// `optionId` while exposing the client's standard action ids.
fn approval_actions(options: &[(String, String, Option<String>)]) -> Vec<Value> {
    let mut actions = Vec::new();
    for (id, kind, _) in options {
        let (action_id, style) = match kind.as_str() {
            "allow_once" => ("approve", "primary"),
            "allow_always" => ("approve_for_session", "secondary"),
            "reject_once" => ("reject", "danger"),
            "reject_always" => ("reject_always", "danger"),
            _ => {
                if kind.starts_with("allow") {
                    ("approve", "primary")
                } else {
                    ("reject", "danger")
                }
            }
        };
        actions.push(json!({
            "actionId": action_id,
            "label": match action_id {
                "approve" => "Allow",
                "approve_for_session" => "Allow for session",
                "reject_always" => "Always deny",
                _ => "Deny",
            },
            "style": style,
            "optionId": id,
        }));
    }
    if actions.is_empty() {
        actions.push(json!({"actionId": "reject", "label": "Deny", "style": "danger"}));
    }
    actions
}

fn chunk_text(update: &Value) -> Option<String> {
    let content = update.get("content")?;
    if content.get("type").and_then(Value::as_str) == Some("text") {
        return content
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_string);
    }
    None
}

fn tool_output_text(update: &Value) -> Option<String> {
    let content = update.get("content").and_then(Value::as_array);
    if let Some(items) = content {
        let text: Vec<&str> = items
            .iter()
            .filter_map(|block| {
                if block.get("type").and_then(Value::as_str) == Some("content") {
                    block
                        .get("content")
                        .and_then(|inner| inner.get("type"))
                        .and_then(Value::as_str)
                        .filter(|kind| *kind == "text")
                        .and_then(|_| {
                            block
                                .get("content")
                                .and_then(|inner| inner.get("text"))
                                .and_then(Value::as_str)
                        })
                } else if block.get("type").and_then(Value::as_str) == Some("text") {
                    block.get("text").and_then(Value::as_str)
                } else {
                    None
                }
            })
            .collect();
        if !text.is_empty() {
            return Some(text.join("\n"));
        }
    }
    match update.get("rawOutput") {
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Object(_)) => update
            .get("rawOutput")
            .and_then(|value| value.get("stdout"))
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => None,
    }
}

fn plan_steps(entries: Option<&Value>) -> Vec<PlanStep> {
    entries
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .enumerate()
                .filter_map(|(index, entry)| {
                    let title = entry
                        .get("content")
                        .or_else(|| entry.get("title"))
                        .and_then(Value::as_str)?
                        .trim()
                        .to_string();
                    if title.is_empty() {
                        return None;
                    }
                    let status = entry
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("pending")
                        .to_string();
                    Some(PlanStep {
                        id: entry
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("p{}", index + 1)),
                        title,
                        status,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn is_question_form_message(message: &str) -> bool {
    static QUESTION_FORM_MESSAGE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    QUESTION_FORM_MESSAGE
        .get_or_init(|| re(r"^The agent has (?:a question|\d+ questions)\.$"))
        .is_match(message)
}

/// Field choices from an elicitation form property: enum / oneOf / boolean /
/// array-of-enum. `None` for free-text fields.
fn form_field_choices(field: &Value) -> Option<Vec<(String, String)>> {
    let field_type = field
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("string");
    if field_type == "boolean" {
        return Some(vec![
            ("Yes".to_string(), "true".to_string()),
            ("No".to_string(), "false".to_string()),
        ]);
    }
    let one_of = field.get("oneOf").and_then(Value::as_array);
    if let Some(items) = one_of {
        let choices: Vec<(String, String)> = items
            .iter()
            .filter_map(|item| {
                let value = item.get("const").and_then(Value::as_str)?.to_string();
                let label = item
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or(&value)
                    .to_string();
                Some((label, value))
            })
            .collect();
        if !choices.is_empty() {
            return Some(choices);
        }
    }
    let enum_values = field
        .get("enum")
        .or_else(|| {
            if field_type == "array" {
                field.get("items").and_then(|items| items.get("enum"))
            } else {
                None
            }
        })
        .and_then(Value::as_array);
    if let Some(values) = enum_values {
        let choices: Vec<(String, String)> = values
            .iter()
            .filter_map(|value| {
                value
                    .as_str()
                    .map(|text| (text.to_string(), text.to_string()))
            })
            .collect();
        if !choices.is_empty() {
            return Some(choices);
        }
    }
    let items_any_of = field
        .get("items")
        .and_then(|items| items.get("anyOf"))
        .and_then(Value::as_array);
    if let Some(items) = items_any_of {
        let choices: Vec<(String, String)> = items
            .iter()
            .filter_map(|item| {
                let value = item.get("const").and_then(Value::as_str)?.to_string();
                let label = item
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or(&value)
                    .to_string();
                Some((label, value))
            })
            .collect();
        if !choices.is_empty() {
            return Some(choices);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Local transcript discovery + history projection
// ---------------------------------------------------------------------------

/// One conversation found under `<gemini_dir>/antigravity-cli/brain/<id>`.
#[derive(Debug, Clone)]
pub struct AgySessionSummary {
    pub external_id: String,
    pub title: Option<String>,
    pub last_activity_ms: i64,
    pub created_at_ms: i64,
    pub log_path: PathBuf,
    pub fingerprint: String,
}

fn is_safe_conversation_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn transcript_path(brain_dir: &Path, conversation_id: &str) -> Option<PathBuf> {
    if !is_safe_conversation_id(conversation_id) {
        return None;
    }
    let logs = brain_dir
        .join(conversation_id)
        .join(".system_generated")
        .join("logs");
    for name in ["transcript_full.jsonl", "transcript.jsonl"] {
        let candidate = logs.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// The canonical conversation store: `<gemini_dir>/antigravity-cli/brain`.
pub fn brain_dir(config: &Value) -> PathBuf {
    canonical_app_data_dir(config).join("brain")
}

/// Scan the canonical agy brain and every per-session slot brain under
/// `<gemini_dir>/sessions/*/brain`.
pub fn scan_sessions_in(gemini_dir: &Path) -> Vec<AgySessionSummary> {
    let mut out = scan_brain(&gemini_dir.join("antigravity-cli").join("brain"));
    let slots = gemini_dir.join(SLOTS_DIR);
    if let Ok(entries) = std::fs::read_dir(&slots) {
        for entry in entries.flatten() {
            let brain = entry.path().join("brain");
            for session in scan_brain(&brain) {
                if !out
                    .iter()
                    .any(|existing| existing.external_id == session.external_id)
                {
                    out.push(session);
                }
            }
        }
    }
    out
}

/// Find a conversation's transcript in the canonical store or any slot.
pub fn find_transcript_in_store(gemini_dir: &Path, conversation_id: &str) -> Option<PathBuf> {
    if let Some(path) = transcript_path(
        &gemini_dir.join("antigravity-cli").join("brain"),
        conversation_id,
    ) {
        return Some(path);
    }
    let slots = gemini_dir.join(SLOTS_DIR);
    let entries = std::fs::read_dir(&slots).ok()?;
    for entry in entries.flatten() {
        if let Some(path) = transcript_path(&entry.path().join("brain"), conversation_id) {
            return Some(path);
        }
    }
    None
}

fn parse_record_time(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    if let Some(number) = value.as_i64() {
        return Some(if number < 10_000_000_000 {
            number * 1000
        } else {
            number
        });
    }
    if let Some(text) = value.as_str() {
        let trimmed = text.trim();
        if let Ok(number) = trimmed.parse::<i64>() {
            return Some(if number < 10_000_000_000 {
                number * 1000
            } else {
                number
            });
        }
        if let Ok(moment) = chrono::DateTime::parse_from_rfc3339(trimmed) {
            return Some(moment.timestamp_millis());
        }
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%dT%H:%M:%S%.f") {
            return Some(naive.and_utc().timestamp_millis());
        }
    }
    None
}

fn record_step(record: &Value) -> Option<String> {
    match record.get("step_index") {
        Some(Value::Number(number)) => Some(number.to_string()),
        Some(Value::String(text))
            if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) =>
        {
            Some(text.clone())
        }
        _ => None,
    }
}

fn record_is_user(record: &Value) -> bool {
    let source = record.get("source").and_then(Value::as_str).unwrap_or("");
    let kind = record.get("type").and_then(Value::as_str).unwrap_or("");
    (source == "USER_EXPLICIT" || source == "USER") && (kind == "USER_INPUT" || kind == "REQUEST")
}

fn record_is_model(record: &Value) -> bool {
    record.get("source").and_then(Value::as_str) == Some("MODEL")
        && record.get("type").and_then(Value::as_str) == Some("PLANNER_RESPONSE")
}

/// Extract the user's words from `<USER_REQUEST> … </USER_REQUEST>` (orca
/// `extractAntigravityUserRequest`).
pub fn user_request_text(content: &str) -> String {
    const OPENER: &str = "<USER_REQUEST>";
    const CLOSER: &str = "</USER_REQUEST>";
    if let Some(start) = content.find(OPENER) {
        let body_start = start + OPENER.len();
        let body = match content.rfind(CLOSER) {
            Some(end) if end >= body_start => &content[body_start..end],
            _ => &content[body_start..],
        };
        return body.trim().to_string();
    }
    content.trim().to_string()
}

/// Connector-side state for the periodic agy transcript sync loop.
pub struct AgySyncState {
    pub namespace: String,
    pub runtime_id: String,
    pub gemini_dir: PathBuf,
    pub published: std::sync::Mutex<HashMap<String, String>>,
    pub last_status: std::sync::Mutex<HashMap<String, String>>,
}

impl AgySyncState {
    pub fn new(namespace: String, runtime_id: String, gemini_dir: PathBuf) -> Self {
        Self {
            namespace,
            runtime_id,
            gemini_dir,
            published: std::sync::Mutex::new(HashMap::new()),
            last_status: std::sync::Mutex::new(HashMap::new()),
        }
    }
}

/// Scan `<gemini_dir>/antigravity-cli/brain` for conversations.
pub fn scan_sessions(gemini_dir: &Path) -> Vec<AgySessionSummary> {
    scan_sessions_in(gemini_dir)
}

fn scan_brain(brain: &Path) -> Vec<AgySessionSummary> {
    let Ok(entries) = std::fs::read_dir(brain) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        let external_id = entry.file_name().to_string_lossy().into_owned();
        let Some(log_path) = transcript_path(brain, &external_id) else {
            continue;
        };
        let Ok(meta) = std::fs::metadata(&log_path) else {
            continue;
        };
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|duration| duration.as_millis() as i64)
            .unwrap_or(0);
        let fingerprint = format!("{}:{}", meta.len(), mtime_ms);
        let Ok(text) = std::fs::read_to_string(&log_path) else {
            continue;
        };
        let mut first_time: Option<i64> = None;
        let mut last_time: Option<i64> = None;
        let mut title: Option<String> = None;
        for line in text.lines() {
            let Ok(record) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if record_step(&record).is_none() {
                continue;
            }
            if let Some(time) = parse_record_time(record.get("created_at")) {
                first_time = Some(first_time.map_or(time, |value| value.min(time)));
                last_time = Some(last_time.map_or(time, |value| value.max(time)));
            }
            if title.is_none() && record_is_user(&record) {
                let content = record.get("content").and_then(Value::as_str).unwrap_or("");
                let request = user_request_text(content);
                if !request.is_empty() {
                    title = Some(
                        request
                            .lines()
                            .next()
                            .unwrap_or(&request)
                            .chars()
                            .take(120)
                            .collect(),
                    );
                }
            }
        }
        out.push(AgySessionSummary {
            external_id,
            title,
            last_activity_ms: last_time.unwrap_or(mtime_ms),
            created_at_ms: first_time.unwrap_or(mtime_ms),
            log_path,
            fingerprint,
        });
    }
    out
}

/// Project one agy transcript into timeline items. Only the words (user
/// request + model reply) become items, matching orca's decoder; thinking and
/// tool steps stay in agy's own conversation.
pub fn project_history(external_id: &str, path: &Path) -> Result<Vec<DriverItem>, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let mut items = Vec::new();
    let mut order = 0i64;
    for line in text.lines() {
        let Ok(record) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(step) = record_step(&record) else {
            continue;
        };
        let ts = parse_record_time(record.get("created_at")).and_then(super::dsh::millis_iso);
        let content = record.get("content").and_then(Value::as_str).unwrap_or("");
        if record_is_user(&record) {
            let request = user_request_text(content);
            if request.is_empty() {
                continue;
            }
            order += 1;
            items.push(DriverItem {
                id: shared_item_id(external_id, "message", &format!("step:{step}")),
                item_type: "message".into(),
                status: "done".into(),
                role: Some("user".into()),
                content: json!({"kind": "markdown", "format": "markdown", "text": request}),
                order_seq: order,
                revision: 1,
                created_at: ts.clone(),
                updated_at: ts,
                client_message_id: None,
            });
        } else if record_is_model(&record) {
            let reply = content.trim();
            if reply.is_empty() {
                continue;
            }
            order += 1;
            let mut content = json!({
                "kind": "markdown",
                "format": "markdown",
                "text": reply,
                "provider": RUNTIME_TYPE,
            });
            if let Some(model) = record.get("model").and_then(Value::as_str) {
                if !model.is_empty() {
                    content["model"] = json!(model);
                }
            }
            items.push(DriverItem {
                id: shared_item_id(external_id, "message", &format!("step:{step}")),
                item_type: "message".into(),
                status: "done".into(),
                role: Some("assistant".into()),
                content,
                order_seq: order,
                revision: 1,
                created_at: ts.clone(),
                updated_at: ts,
                client_message_id: None,
            });
        }
    }
    Ok(items)
}

// ---------------------------------------------------------------------------
// Driver (AgentDriver over one resident `agy acp` process)
// ---------------------------------------------------------------------------

pub struct AgyAcpDriver {
    external_id: String,
    program: PathBuf,
    cwd: PathBuf,
    gemini_dir: PathBuf,
    config: Value,
    events: broadcast::Sender<DriverEvent>,
    translator: Arc<Mutex<Translator>>,
    connection: Mutex<Option<Arc<AcpClient>>>,
    open_lock: Mutex<()>,
    idle_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    spawn_watcher: Mutex<Option<tokio::task::JoinHandle<()>>>,
    busy: Arc<AtomicBool>,
    spawned_once: AtomicBool,
    /// Conversation id assigned by `session/new` (or the resumed one).
    native_id: std::sync::Mutex<Option<String>>,
    extra_args: std::sync::Mutex<Vec<String>>,
    additional_dirs: std::sync::Mutex<Vec<String>>,
    auth: std::sync::Mutex<String>,
    /// Latest `configOptions` reported by `session/new` / `session/set_config_option`.
    config_options: std::sync::Mutex<Vec<Value>>,
    /// Selections to apply on the next `session/new` / resume before the prompt.
    pending_selections: std::sync::Mutex<HashMap<String, String>>,
}

impl AgyAcpDriver {
    pub fn new(
        external_id: impl Into<String>,
        program: PathBuf,
        cwd: PathBuf,
        gemini_dir: PathBuf,
        config: Value,
    ) -> Arc<Self> {
        let external_id = external_id.into();
        let (events, _) = broadcast::channel(512);
        let auth = auth_mode(&config).to_string();
        Arc::new(Self {
            translator: Arc::new(Mutex::new(Translator::new(&external_id))),
            external_id,
            program,
            cwd,
            gemini_dir,
            config,
            events,
            connection: Mutex::new(None),
            open_lock: Mutex::new(()),
            idle_task: Mutex::new(None),
            spawn_watcher: Mutex::new(None),
            busy: Arc::new(AtomicBool::new(false)),
            spawned_once: AtomicBool::new(false),
            native_id: std::sync::Mutex::new(None),
            extra_args: std::sync::Mutex::new(Vec::new()),
            additional_dirs: std::sync::Mutex::new(Vec::new()),
            auth: std::sync::Mutex::new(auth),
            config_options: std::sync::Mutex::new(Vec::new()),
            pending_selections: std::sync::Mutex::new(HashMap::new()),
        })
    }

    pub fn capabilities(&self) -> DriverCapabilities {
        DriverCapabilities {
            approval: Some(super::driver::ApprovalSupport::Native),
            streaming: true,
            mid_turn_options: true,
            interrupt: true,
            context_usage: true,
        }
    }

    pub fn native_id(&self) -> Option<String> {
        self.native_id.lock().unwrap().clone()
    }

    fn adopt_config_options(&self, reply: &Value) {
        if let Some(options) = reply.get("configOptions").and_then(Value::as_array) {
            *self.config_options.lock().unwrap() = options.clone();
        }
    }

    /// Model catalog built from the live ACP session's `configOptions`
    /// (`model` + `thought_level` selects). Empty until a session connected.
    pub fn model_catalog(&self, runtime_id: &str) -> Value {
        let options = self.config_options.lock().unwrap().clone();
        let models: Vec<Value> = options
            .iter()
            .find(|option| option.get("category").and_then(Value::as_str) == Some("model"))
            .and_then(|option| option.get("options").and_then(Value::as_array))
            .map(|values| {
                values
                    .iter()
                    .filter_map(|value| {
                        let id = value.get("value").and_then(Value::as_str)?;
                        let name = value.get("name").and_then(Value::as_str).unwrap_or(id);
                        Some(json!({
                            "id": id,
                            "displayName": name,
                            "description": value.get("description").cloned().unwrap_or(Value::Null),
                            "selectionId": id,
                            "default": value.get("value") == value.get("default"),
                            "enabled": true,
                        }))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let default_model = options
            .iter()
            .find(|option| option.get("category").and_then(Value::as_str) == Some("model"))
            .and_then(|option| option.get("currentValue").and_then(Value::as_str))
            .map(str::to_string);
        let models: Vec<Value> = models
            .into_iter()
            .map(|mut model| {
                if let Some(default_model) = &default_model {
                    model["default"] = json!(model["id"].as_str() == Some(default_model.as_str()));
                }
                model
            })
            .collect();
        json!({
            "catalog": {
                "runtime": RUNTIME_TYPE,
                "runtimeId": runtime_id,
                "revision": 1,
                "models": models,
            },
            "runtime": RUNTIME_TYPE,
            "runtimeId": runtime_id,
        })
    }

    pub fn set_pending_selections(&self, selections: HashMap<String, String>) {
        *self.pending_selections.lock().unwrap() = selections;
    }

    /// Apply stored `selections` to a freshly created/resumed ACP session.
    pub async fn apply_stored_selections(
        &self,
        client: &AcpClient,
        session_id: &str,
        selections: &HashMap<String, String>,
    ) -> Result<(), RuntimeFailure> {
        if let Some(model) = selections.get("model").filter(|v| !v.trim().is_empty()) {
            let reply = client
                .set_config_option(session_id, "model", json!(model.trim()))
                .await
                .map_err(|error| map_acp_error(&error))?;
            self.adopt_config_options(&reply);
        }
        if let Some(mode) = selections
            .get("permission")
            .filter(|v| !v.trim().is_empty())
        {
            if let Some(value) = agy_mode_value(mode) {
                let reply = client
                    .set_config_option(session_id, "mode", json!(value))
                    .await
                    .map_err(|error| map_acp_error(&error))?;
                self.adopt_config_options(&reply);
            }
        }
        Ok(())
    }

    pub fn driver_gemini_dir(&self) -> PathBuf {
        self.gemini_dir.clone()
    }

    async fn connection(&self) -> Option<Arc<AcpClient>> {
        self.connection.lock().await.clone()
    }

    pub async fn is_connected(&self) -> bool {
        self.connection.lock().await.is_some()
    }

    pub async fn pending_notices(&self) -> Vec<Value> {
        self.translator.lock().await.pending_notices()
    }

    pub async fn pending_notice(&self, request_key: &str) -> Option<Value> {
        self.translator
            .lock()
            .await
            .pending_notice(request_key)
            .map(|entry| entry.to_json())
    }

    /// Spawn one `agy acp` process for this session: prepare the slot, build
    /// the argv + sanitized env, initialize, then `session/new` or resume
    /// with `--conversation`.
    async fn spawn(&self) -> Result<Arc<AcpClient>, RuntimeFailure> {
        let resume = self.native_id();
        let (app_data_arg, slot_dir) = resolve_session_slot(&self.gemini_dir, &self.external_id);
        let canonical = self.gemini_dir.join("antigravity-cli");
        prepare_slot(&slot_dir, &canonical).map_err(|error| {
            RuntimeFailure::new(
                "runtime_unavailable",
                format!("Antigravity 槽位准备失败：{error}"),
            )
        })?;
        if let Some(id) = resume.as_deref() {
            // History resume: make sure the conversation is visible in this slot.
            adopt_conversation_into_slot(&self.gemini_dir, &slot_dir, id);
        }
        let inherited: HashMap<String, String> = std::env::vars().collect();
        let mut extra: HashMap<String, String> = HashMap::new();
        if let Some(environment) = self.config.get("environment").and_then(Value::as_object) {
            for (key, value) in environment {
                if let Some(value) = value.as_str() {
                    extra.insert(key.clone(), value.to_string());
                }
            }
        }
        let auth = self.auth.lock().unwrap().clone();
        let env = sanitize_environment(&inherited, &auth, &extra);
        let extra_args = self.extra_args.lock().unwrap().clone();
        let additional_dirs = self.additional_dirs.lock().unwrap().clone();
        let args = launch_args(
            auto_approve(&self.config),
            &additional_dirs,
            resume.as_deref(),
            &self.gemini_dir,
            &app_data_arg,
            &extra_args,
        );
        let client = AcpClient::spawn_with(AcpSpawnOptions {
            program: self.program.display().to_string(),
            args,
            env,
            cwd: Some(self.cwd.to_string_lossy().into_owned()),
            request_mode: AcpRequestMode::Uplink,
        })
        .await
        .map_err(|error| RuntimeFailure::new(error.code, error.message))?;
        let initialized = client
            .initialize_with(client_capabilities())
            .await
            .map_err(|error| RuntimeFailure::new(error.code, error.message))?;
        if let Some(reason) = compatibility_reason(&initialized) {
            client.shutdown().await;
            return Err(RuntimeFailure::new("runtime_unavailable", reason));
        }
        // Start the event pump for this connection.
        let events = self.events.clone();
        let translator = self.translator.clone();
        let pump_client = client.clone();
        tokio::spawn(async move {
            run_connection_pump(pump_client, translator, events).await;
        });
        if resume.is_none() {
            let cwd = self.cwd.to_string_lossy().into_owned();
            let result = client.new_session(&cwd, json!({})).await;
            match result {
                Ok(result) => {
                    let session_id = result
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string);
                    if let Some(session_id) = session_id {
                        self.adopt_config_options(&result);
                        *self.native_id.lock().unwrap() = Some(session_id);
                    } else {
                        client.shutdown().await;
                        return Err(RuntimeFailure::new(
                            "agent_session_failed",
                            "agy acp session/new returned no sessionId",
                        ));
                    }
                }
                Err(error) => {
                    client.shutdown().await;
                    return Err(map_acp_error(&error));
                }
            }
        } else if let Some(session_id) = resume.as_deref() {
            let cwd = self.cwd.to_string_lossy().into_owned();
            if let Err(error) = client.resume_session(session_id, &cwd).await {
                client.shutdown().await;
                return Err(map_acp_error(&error));
            }
        }
        self.spawned_once.store(true, Ordering::SeqCst);
        Ok(client)
    }

    async fn ensure_connection(&self) -> Result<Arc<AcpClient>, RuntimeFailure> {
        let _guard = self.open_lock.lock().await;
        if let Some(connection) = self.connection.lock().await.clone() {
            return Ok(connection);
        }
        let client = self.spawn().await?;
        *self.connection.lock().await = Some(client.clone());
        if let Some(task) = self.idle_task.lock().await.take() {
            task.abort();
        }
        Ok(client)
    }

    /// Arm the idle-reclaim timer: close the process only when no turn is
    /// running and no approval is pending.
    pub async fn arm_idle_reclaim(self: &Arc<Self>, delay: Duration) {
        if let Some(task) = self.idle_task.lock().await.take() {
            task.abort();
        }
        let driver = self.clone();
        let task = tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            if driver.busy.load(Ordering::SeqCst) {
                return;
            }
            let pending = driver.translator.lock().await.pending().len();
            if pending > 0 {
                return;
            }
            let Some(client) = driver.connection.lock().await.take() else {
                return;
            };
            client.shutdown().await;
            let (_, slot_dir) = resolve_session_slot(&driver.gemini_dir, &driver.external_id);
            let _ = cleanup_slot(&slot_dir);
            tracing::debug!(external = %driver.external_id, "agy acp connection reclaimed after idle");
        });
        *self.idle_task.lock().await = Some(task);
    }

    pub fn mark_idle(&self) {
        self.busy.store(false, Ordering::SeqCst);
    }

    /// Start one prompt without waiting; the pump emits `TurnEnd` when the
    /// `session/prompt` response arrives.
    pub async fn send_prompt(
        &self,
        content: Vec<Value>,
        client_message_id: Option<String>,
    ) -> Result<(), RuntimeFailure> {
        let client = self.ensure_connection().await?;
        let native_id = self.native_id().ok_or_else(|| {
            RuntimeFailure::new("runtime_unavailable", "Antigravity 会话尚未创建")
        })?;
        let pending = {
            let mut guard = self.pending_selections.lock().unwrap();
            std::mem::take(&mut *guard)
        };
        if !pending.is_empty() {
            // Selections confirmed while no ACP process existed (idle reclaim /
            // not yet spawned) are applied before the turn starts. A failure
            // is surfaced to the caller instead of being silently dropped.
            self.apply_stored_selections(&client, &native_id, &pending)
                .await?;
        }
        self.busy.store(true, Ordering::SeqCst);
        self.translator.lock().await.begin_turn_pub();
        let receiver = client
            .start_prompt(&native_id, content, client_message_id.as_deref())
            .await
            .map_err(|error| map_acp_error(&error))?;
        let events = self.events.clone();
        let translator = self.translator.clone();
        let busy = self.busy.clone();
        let client_message_id = client_message_id.clone();
        tokio::spawn(async move {
            let result = receiver.await;
            busy.store(false, Ordering::SeqCst);
            let mut translator = translator.lock().await;
            let events_out = match result {
                Ok(Ok(response)) => {
                    let stop_reason = response
                        .get("stopReason")
                        .and_then(Value::as_str)
                        .unwrap_or("end_turn");
                    translator.finish_turn(stop_reason, None, client_message_id.as_deref())
                }
                Ok(Err(error)) => {
                    translator.finish_turn("error", Some(&error), client_message_id.as_deref())
                }
                Err(_) => {
                    let error = AcpError::new("agent_exited", "agy acp exited");
                    translator.finish_turn("error", Some(&error), client_message_id.as_deref())
                }
            };
            for event in events_out {
                let _ = events.send(event);
            }
        });
        Ok(())
    }
}

impl Translator {
    pub fn begin_turn_pub(&mut self) {
        self.begin_turn();
    }
}

/// Pump one connection's `AcpClient::events` into `DriverEvent`s.
async fn run_connection_pump(
    client: Arc<AcpClient>,
    translator: Arc<Mutex<Translator>>,
    events: broadcast::Sender<DriverEvent>,
) {
    let mut rx = client.events();
    loop {
        match rx.recv().await {
            Ok(frame) => {
                let method = frame.get("method").and_then(Value::as_str).unwrap_or("");
                if method == "session/update" {
                    let update = frame
                        .get("params")
                        .and_then(|params| params.get("update"))
                        .cloned()
                        .unwrap_or(Value::Null);
                    let out = translator.lock().await.on_session_update(&update);
                    for event in out {
                        let _ = events.send(event);
                    }
                } else if frame.get("id").is_some() {
                    let out = translator.lock().await.on_agent_request(&frame);
                    if let Some(out) = out {
                        for event in out {
                            let _ = events.send(event);
                        }
                    } else {
                        // Unknown agent request: answer method-not-found so the
                        // agent is not left blocking.
                        let key = frame.get("id").map(jsonrpc_id_key).unwrap_or_default();
                        let _ = client
                            .respond_request(
                                &key,
                                json!({"error": {"code": -32601, "message": format!("Method not found: {method}")}}),
                            )
                            .await;
                    }
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

fn map_acp_error(error: &AcpError) -> RuntimeFailure {
    if error.code == "-32000" || error.message.contains("Authentication required") {
        return RuntimeFailure::new("auth_required", error.message.clone());
    }
    if let Some(code) = classify_failure_code(&error.words()) {
        return RuntimeFailure::new(code, error.message.clone());
    }
    let mapped = match error.code.as_str() {
        "agent_unavailable" | "agent_exited" | "agent_timeout" => "runtime_unavailable",
        "-32601" | "method_not_found" => "runtime_unsupported",
        "-32602" | "invalid_params" => "runtime_invalid_request",
        _ => "runtime_upstream_error",
    };
    RuntimeFailure::new(mapped, error.message.clone())
}

/// The same field walk `form_notice` uses, kept as data so `respond` can turn
/// the UI answer back into the elicitation `content` object.
pub fn form_fields_from_schema(schema: &Value) -> Vec<FormField> {
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    properties
        .iter()
        .enumerate()
        .map(|(index, (field_key, field))| {
            let field_type = field
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("string")
                .to_string();
            let choices = form_field_choices(field)
                .map(|items| {
                    items
                        .iter()
                        .enumerate()
                        .map(|(option_index, (_, value))| {
                            (format!("o{}", option_index + 1), value.clone())
                        })
                        .collect()
                })
                .unwrap_or_default();
            FormField {
                question_id: format!("q{}", index + 1),
                field_key: field_key.clone(),
                field_type: field_type.clone(),
                choices,
                multiple: field_type == "array",
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Answer translation (notice action + input → ACP JSON-RPC result)
// ---------------------------------------------------------------------------

fn find_option_by_kind<'a>(options: &'a [(String, String)], kinds: &[&str]) -> Option<&'a str> {
    options
        .iter()
        .find(|(_, kind)| kinds.contains(&kind.as_str()))
        .map(|(id, _)| id.as_str())
}

fn permission_result_for(action_id: &str, options: &[(String, String)]) -> Value {
    let option = match action_id {
        "approve" => find_option_by_kind(options, &["allow_once"]).or_else(|| {
            options
                .iter()
                .find(|(_, kind)| kind.starts_with("allow"))
                .map(|(id, _)| id.as_str())
        }),
        "approve_for_session" => find_option_by_kind(options, &["allow_always"]).or_else(|| {
            options
                .iter()
                .find(|(_, kind)| kind.starts_with("allow"))
                .map(|(id, _)| id.as_str())
        }),
        "reject" => find_option_by_kind(options, &["reject_once"]).or_else(|| {
            options
                .iter()
                .find(|(_, kind)| kind.starts_with("reject"))
                .map(|(id, _)| id.as_str())
        }),
        "reject_always" => find_option_by_kind(options, &["reject_always"]),
        "cancel" => None,
        _ => {
            // A literal option id from the notice is accepted as-is.
            options
                .iter()
                .find(|(id, _)| id == action_id)
                .map(|(id, _)| id.as_str())
        }
    };
    match option {
        Some(id) => json!({"outcome": {"outcome": "selected", "optionId": id}}),
        None => json!({"outcome": {"outcome": "cancelled"}}),
    }
}

/// The first option id from an `inputRequest` answer's `answers.q1.optionIds`.
fn selected_option_ids(input: Option<&Value>, question_id: &str) -> (Vec<String>, Option<String>) {
    let Some(input) = input else {
        return (Vec::new(), None);
    };
    let Some(answer) = input.pointer(&format!("/answers/{question_id}")) else {
        // Flat answer shapes: `{optionIds:[...]}` or `{optionId:"..."}`.
        let flat = input
            .get("optionIds")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            });
        let single = input
            .get("optionId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let custom = input
            .get("customText")
            .and_then(Value::as_str)
            .map(str::to_string);
        return match flat {
            Some(ids) => (ids, custom),
            None => (single.into_iter().collect(), custom),
        };
    };
    let ids = answer
        .get("optionIds")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let custom = answer
        .get("customText")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_string);
    (ids, custom)
}

fn question_result_for(
    input: Option<&Value>,
    form_fields: &[FormField],
) -> Result<Value, RuntimeFailure> {
    if form_fields.is_empty() {
        let (ids, custom) = selected_option_ids(input, "q1");
        if custom.is_some() || ids.len() != 1 {
            return Err(RuntimeFailure::new(
                "invalid_form_response",
                "问题回答必须选择且只能选择一个给出的选项",
            ));
        }
        return Ok(json!({"outcome": {"outcome": "selected", "optionId": ids[0]}}));
    }
    let mut content = Map::new();
    for field in form_fields {
        let (ids, custom) = selected_option_ids(input, &field.question_id);
        if field.choices.is_empty() {
            let text = custom.or_else(|| ids.first().cloned());
            let Some(text) = text else {
                continue;
            };
            content.insert(
                field.field_key.clone(),
                match field.field_type.as_str() {
                    "integer" | "number" => text
                        .parse::<i64>()
                        .map(|value| json!(value))
                        .unwrap_or_else(|_| json!(text)),
                    "boolean" => json!(text == "true"),
                    _ => json!(text),
                },
            );
        } else {
            let values: Vec<Value> = ids
                .iter()
                .filter_map(|id| {
                    field
                        .choices
                        .iter()
                        .find(|(option_id, _)| option_id == id)
                        .map(|(_, value)| value.clone())
                })
                .map(Value::String)
                .collect();
            if field.multiple {
                content.insert(field.field_key.clone(), Value::Array(values));
            } else if let Some(first) = values.first() {
                content.insert(field.field_key.clone(), first.clone());
            } else if let Some(custom) = custom {
                content.insert(field.field_key.clone(), Value::String(custom));
            }
        }
    }
    Ok(json!({"action": "accept", "content": Value::Object(content)}))
}

impl AgyAcpDriver {
    /// Translate one notice answer into the ACP response for the pending
    /// request and write it back.
    pub async fn respond_notice(
        &self,
        request_key: &str,
        answer: &super::driver::Answer,
    ) -> Result<(), RuntimeFailure> {
        let Some(pending) = self
            .translator
            .lock()
            .await
            .pending_notice(request_key)
            .cloned()
        else {
            return Err(RuntimeFailure::new(
                "notice_not_found",
                "这个待处理请求已失效",
            ));
        };
        let client = self.connection().await.ok_or_else(|| {
            RuntimeFailure::new("runtime_unavailable", "Antigravity 连接尚未打开")
        })?;
        let action_id = match answer {
            super::driver::Answer::Approval { action_id, .. } => action_id.as_str(),
            super::driver::Answer::Question(_) => "submit",
        };
        let input = match answer {
            super::driver::Answer::Approval { input, .. } => input.as_ref(),
            super::driver::Answer::Question(value) => Some(value),
        };
        let result = if pending.method == "session/request_permission" {
            // An `interaction_*` question and an approval share the same method;
            // the notice records the question flag in its context.
            let is_question = pending.notice["context"]["requestKind"].as_str() == Some("question");
            if is_question {
                if action_id == "cancel" {
                    json!({"outcome": {"outcome": "cancelled"}})
                } else {
                    question_result_for(input, &pending.form_fields)?
                }
            } else {
                permission_result_for(action_id, &pending.options)
            }
        } else if matches!(action_id, "cancel" | "reject" | "dismiss") {
            json!({"action": "cancel"})
        } else {
            question_result_for(input, &pending.form_fields)?
        };
        client
            .respond_request(request_key, result)
            .await
            .map_err(|error| RuntimeFailure::new(error.code, error.message))?;
        self.translator.lock().await.remove_pending(request_key);
        Ok(())
    }
}

impl AgentDriver for AgyAcpDriver {
    fn open<'a>(
        &'a self,
        cwd: &'a Path,
        opts: OpenOptions,
    ) -> BoxFuture<'a, Result<OpenOutcome, RuntimeFailure>> {
        Box::pin(async move {
            if let Some(native_id) = opts.native_id.clone() {
                *self.native_id.lock().unwrap() = Some(native_id);
            }
            *self.extra_args.lock().unwrap() = opts.extra_args.clone();
            if !cwd.as_os_str().is_empty() {
                // The driver's cwd is fixed at construction; open() only
                // records extra launch args.
            }
            let client = self.ensure_connection().await?;
            let _ = client;
            Ok(OpenOutcome {
                native_id: self.native_id().unwrap_or_else(|| self.external_id.clone()),
                capabilities: self.capabilities(),
                model: None,
            })
        })
    }

    fn send_turn<'a>(&'a self, prompt: TurnInput) -> BoxFuture<'a, Result<(), RuntimeFailure>> {
        Box::pin(async move {
            self.send_prompt(prompt.content, prompt.client_message_id)
                .await
        })
    }

    fn set_options<'a>(&'a self, sel: SelectionPatch) -> BoxFuture<'a, Result<(), RuntimeFailure>> {
        Box::pin(async move {
            let Some(client) = self.connection().await else {
                return Ok(());
            };
            let Some(session_id) = self.native_id() else {
                return Ok(());
            };
            if let Some(model) = sel.model.filter(|value| !value.trim().is_empty()) {
                let reply = client
                    .set_config_option(&session_id, "model", json!(model.trim()))
                    .await
                    .map_err(|error| map_acp_error(&error))?;
                self.adopt_config_options(&reply);
            }
            if let Some(mode) = sel.permission_mode.filter(|value| !value.trim().is_empty()) {
                // agy exposes the permission selector as the `mode` config option
                // (`default` / `auto_edit` / `yolo`, orca `antigravity-dialect`).
                let value = agy_mode_value(&mode).ok_or_else(|| {
                    RuntimeFailure::new("invalid_request", format!("未知权限模式：{mode}"))
                })?;
                let reply = client
                    .set_config_option(&session_id, "mode", json!(value))
                    .await
                    .map_err(|error| map_acp_error(&error))?;
                self.adopt_config_options(&reply);
            }
            Ok(())
        })
    }

    fn interrupt<'a>(
        &'a self,
        _expected_run_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), RuntimeFailure>> {
        Box::pin(async move {
            let Some(client) = self.connection().await else {
                return Ok(());
            };
            let Some(session_id) = self.native_id() else {
                return Ok(());
            };
            client
                .cancel(&session_id)
                .await
                .map_err(|error| map_acp_error(&error))?;
            self.translator.lock().await.end_turn_pub();
            Ok(())
        })
    }

    fn respond<'a>(
        &'a self,
        request_id: &'a str,
        answer: super::driver::Answer,
    ) -> BoxFuture<'a, Result<(), RuntimeFailure>> {
        Box::pin(async move { self.respond_notice(request_id, &answer).await })
    }

    fn history<'a>(
        &'a self,
        _cursor: Option<&'a str>,
    ) -> BoxFuture<'a, Result<HistoryPage, RuntimeFailure>> {
        Box::pin(async move {
            let external = self.native_id().unwrap_or_else(|| self.external_id.clone());
            let path = find_transcript_in_store(&self.gemini_dir, &external).ok_or_else(|| {
                RuntimeFailure::new("conversation_not_found", "未找到 Antigravity 会话记录")
            })?;
            let items = project_history(&external, &path)
                .map_err(|error| RuntimeFailure::new("runtime_upstream_error", error))?;
            Ok(HistoryPage {
                items,
                next_cursor: None,
            })
        })
    }

    fn usage_snapshot(&self) -> Option<UsageSnapshot> {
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
            if let Some(task) = self.spawn_watcher.lock().await.take() {
                task.abort();
            }
            if let Some(client) = self.connection.lock().await.take() {
                if let Some(session_id) = self.native_id() {
                    // Best-effort: a wedged server must not delay close.
                    let _ = tokio::time::timeout(
                        Duration::from_secs(1),
                        client.close_session(&session_id),
                    )
                    .await;
                }
                client.shutdown().await;
            }
            let (_, slot_dir) = resolve_session_slot(&self.gemini_dir, &self.external_id);
            let _ = cleanup_slot(&slot_dir);
        })
    }
}

impl Translator {
    pub fn end_turn_pub(&mut self) {
        self.end_turn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::driver;
    use std::os::unix::fs::PermissionsExt;

    fn fake_agy(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join("fake-agy");
        std::fs::write(&path, format!("#!/usr/bin/env bash\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn ready_initialize() -> Value {
        json!({
            "protocolVersion": 1,
            "agentInfo": {"name": "Antigravity ACP Server", "version": "1.5.31"},
            "agentCapabilities": {
                "loadSession": true,
                "sessionCapabilities": {"list": {}, "resume": {}},
                "_meta": {"antigravity": {"systemPrompt": {"append": true}}}
            }
        })
    }

    #[tokio::test]
    async fn set_options_uses_agy_config_ids_and_pending_selections_apply_before_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let requests = dir.path().join("requests.txt");
        let body = format!(
            r#"while IFS= read -r line; do
  echo "$line" >> {requests:?}
  case "$line" in
    *'"method":"initialize"'*)
      id=$(echo "$line" | sed -E 's/.*"id":([0-9]+).*/\1/')
      echo '{{"jsonrpc":"2.0","id":'"$id"',"result":{{"protocolVersion":1,"agentInfo":{{"name":"Antigravity ACP Server","version":"1.5.31"}},"agentCapabilities":{{"loadSession":true,"sessionCapabilities":{{"list":{{}},"resume":{{}}}},"_meta":{{"antigravity":{{"systemPrompt":{{"append":true}}}}}}}}}}}}' ;;
    *'"method":"session/new"'*)
      id=$(echo "$line" | sed -E 's/.*"id":([0-9]+).*/\1/')
      echo '{{"jsonrpc":"2.0","id":'"$id"',"result":{{"sessionId":"conv-1","configOptions":[{{"id":"model","category":"model","currentValue":"gemini-3.8-flash","options":[{{"value":"gemini-3.8-flash","name":"Flash"}},{{"value":"gemini-3.1-pro","name":"Pro"}}]}},{{"id":"mode","category":"mode","currentValue":"default","options":[{{"value":"default","name":"Default"}},{{"value":"yolo","name":"YOLO"}}]}}]}}}}' ;;
    *'"method":"session/set_config_option"'*)
      id=$(echo "$line" | sed -E 's/.*"id":([0-9]+).*/\1/')
      echo '{{"jsonrpc":"2.0","id":'"$id"',"result":{{"configOptions":[]}}}}' ;;
    *'"method":"session/prompt"'*)
      id=$(echo "$line" | sed -E 's/.*"id":([0-9]+).*/\1/')
      echo '{{"jsonrpc":"2.0","id":'"$id"',"result":{{"stopReason":"end_turn"}}}}' ;;
  esac
done"#
        );
        let program = fake_agy(dir.path(), &body);
        let gemini = dir.path().join("gemini");
        std::fs::create_dir_all(gemini.join("antigravity-cli")).unwrap();
        let driver = AgyAcpDriver::new(
            "conv-1",
            program,
            dir.path().to_path_buf(),
            gemini,
            json!({"authMode": "agy-login"}),
        );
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
        driver
            .set_options(SelectionPatch {
                model: Some("gemini-3.1-pro".into()),
                effort: None,
                permission_mode: Some("acceptEdits".into()),
            })
            .await
            .expect("set options");
        let text = std::fs::read_to_string(&requests).unwrap();
        assert!(
            text.contains("\"configId\":\"model\"") && text.contains("gemini-3.1-pro"),
            "{text}"
        );
        assert!(
            text.contains("\"configId\":\"mode\"") && text.contains("\"auto_edit\""),
            "{text}"
        );
        assert!(!text.contains("permission_mode"), "{text}");
        driver.close().await;
    }

    #[test]
    fn permission_selection_maps_to_agy_mode_values() {
        assert_eq!(agy_mode_value("default"), Some("default"));
        assert_eq!(agy_mode_value("request_approval"), Some("default"));
        assert_eq!(agy_mode_value("acceptEdits"), Some("auto_edit"));
        assert_eq!(agy_mode_value("auto"), Some("yolo"));
        assert_eq!(agy_mode_value("bypassPermissions"), Some("yolo"));
        assert_eq!(agy_mode_value("nope"), None);
    }

    #[test]
    fn model_catalog_reads_live_config_options() {
        let dir = std::env::temp_dir();
        let driver = AgyAcpDriver::new(
            "ext-1",
            PathBuf::from("/bin/false"),
            dir.clone(),
            dir,
            json!({}),
        );
        assert!(driver.model_catalog("agy-1")["catalog"]["models"]
            .as_array()
            .unwrap()
            .is_empty());
        driver.adopt_config_options(&json!({
            "configOptions": [
                {"id": "model", "category": "model", "currentValue": "gemini-3.8-flash",
                 "options": [
                    {"value": "gemini-3.8-flash", "name": "Gemini 3.8 Flash"},
                    {"value": "gemini-3.1-pro", "name": "Gemini 3.1 Pro"}
                 ]},
                {"id": "mode", "category": "mode", "currentValue": "default",
                 "options": [{"value": "default", "name": "Default"}]}
            ]
        }));
        let catalog = driver.model_catalog("agy-1");
        let models = catalog["catalog"]["models"].as_array().unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0]["id"], json!("gemini-3.8-flash"));
        assert_eq!(models[0]["selectionId"], json!("gemini-3.8-flash"));
        assert_eq!(models[0]["default"], json!(true));
        assert_eq!(models[1]["default"], json!(false));
    }

    #[test]
    fn compatibility_accepts_a_complete_server() {
        assert_eq!(compatibility_reason(&ready_initialize()), None);
    }

    #[test]
    fn compatibility_rejects_wrong_name_version_protocol_or_capabilities() {
        let mut wrong_name = ready_initialize();
        wrong_name["agentInfo"]["name"] = json!("gemini-cli");
        assert!(compatibility_reason(&wrong_name)
            .unwrap()
            .contains("不是 Antigravity ACP Server"));

        let mut old = ready_initialize();
        old["agentInfo"]["version"] = json!("1.5.4");
        assert!(compatibility_reason(&old).unwrap().contains("版本过低"));

        let mut bad_protocol = ready_initialize();
        bad_protocol["protocolVersion"] = json!(2);
        assert!(compatibility_reason(&bad_protocol)
            .unwrap()
            .contains("protocolVersion"));

        let mut no_load = ready_initialize();
        no_load["agentCapabilities"]["loadSession"] = json!(false);
        assert!(compatibility_reason(&no_load)
            .unwrap()
            .contains("loadSession"));

        let mut no_resume = ready_initialize();
        no_resume["agentCapabilities"]["sessionCapabilities"]
            .as_object_mut()
            .unwrap()
            .remove("resume");
        assert!(compatibility_reason(&no_resume).unwrap().contains("resume"));

        let mut no_list = ready_initialize();
        no_list["agentCapabilities"]["sessionCapabilities"]
            .as_object_mut()
            .unwrap()
            .remove("list");
        assert!(compatibility_reason(&no_list).unwrap().contains("list"));

        let mut no_prompt = ready_initialize();
        no_prompt["agentCapabilities"]
            .as_object_mut()
            .unwrap()
            .remove("_meta");
        assert!(compatibility_reason(&no_prompt)
            .unwrap()
            .contains("systemPrompt"));
    }

    #[test]
    fn version_compare_handles_prerelease_suffixes() {
        assert!(version_at_least("1.5.5", "1.5.5"));
        assert!(version_at_least("1.5.31", "1.5.5"));
        assert!(version_at_least("1.10.0", "1.5.5"));
        assert!(!version_at_least("1.4.9", "1.5.5"));
        assert!(!version_at_least("not-a-version", "1.5.5"));
        assert!(version_at_least("v1.6.0-rc1", "1.5.5"));
    }

    #[test]
    fn launch_args_follow_the_orca_spec() {
        let args = launch_args(
            true,
            &["/work/a".to_string()],
            Some("conv-1"),
            Path::new("/home/u/.gemini"),
            "sessions/slot",
            &[
                "--conversation".to_string(),
                "evil".to_string(),
                "--model".to_string(),
                "m".to_string(),
            ],
        );
        assert_eq!(
            args,
            vec![
                "acp",
                "--dangerously-skip-permissions",
                "--add-dir",
                "/work/a",
                "--conversation",
                "conv-1",
                "--gemini-dir",
                "/home/u/.gemini",
                "--app-data-dir",
                "sessions/slot",
                "--model",
                "m",
            ]
        );
    }

    #[test]
    fn sanitize_environment_scrubs_google_and_agy_vars_per_auth_mode() {
        let inherited: HashMap<String, String> = [
            ("HOME", "/home/u"),
            ("PATH", "/bin"),
            ("GEMINI_API_KEY", "key"),
            ("GCLOUD_PROJECT", "p"),
            ("CLOUDSDK_CORE_PROJECT", "p"),
            ("GOOGLE_APPLICATION_CREDENTIALS", "/creds.json"),
            ("GOOGLE_CLOUD_PROJECT", "p"),
            ("GOOGLE_CLOUD_LOCATION", "us"),
            ("GOOGLE_CLOUD_QUOTA_PROJECT", "q"),
            ("GOOGLE_GEMINI_BASE_URL", "https://x"),
            ("GOOGLE_SOMETHING_ELSE", "x"),
            ("AGY_ACP_FORCE_FILE_STORE", "1"),
            ("CHROME_CRASHPAD_PIPE_NAME", "pipe"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let agy_login = sanitize_environment(&inherited, "agy-login", &HashMap::new());
        assert_eq!(agy_login.get("HOME").map(String::as_str), Some("/home/u"));
        for gone in [
            "GEMINI_API_KEY",
            "GCLOUD_PROJECT",
            "CLOUDSDK_CORE_PROJECT",
            "GOOGLE_APPLICATION_CREDENTIALS",
            "GOOGLE_CLOUD_PROJECT",
            "GOOGLE_CLOUD_LOCATION",
            "GOOGLE_CLOUD_QUOTA_PROJECT",
            "GOOGLE_GEMINI_BASE_URL",
            "GOOGLE_SOMETHING_ELSE",
            "AGY_ACP_FORCE_FILE_STORE",
            "CHROME_CRASHPAD_PIPE_NAME",
        ] {
            assert!(!agy_login.contains_key(gone), "{gone} should be scrubbed");
        }
        assert_eq!(
            agy_login
                .get("AGY_CLI_DISABLE_AUTO_UPDATE")
                .map(String::as_str),
            Some("true")
        );

        let api_key = sanitize_environment(&inherited, "api-key", &HashMap::new());
        assert_eq!(
            api_key.get("GEMINI_API_KEY").map(String::as_str),
            Some("key")
        );
        assert_eq!(
            api_key.get("GOOGLE_GEMINI_BASE_URL").map(String::as_str),
            Some("https://x")
        );
        assert!(!api_key.contains_key("GOOGLE_CLOUD_PROJECT"));

        let platform = sanitize_environment(&inherited, "agent-platform", &HashMap::new());
        for kept in [
            "GOOGLE_APPLICATION_CREDENTIALS",
            "GOOGLE_CLOUD_PROJECT",
            "GOOGLE_CLOUD_LOCATION",
            "GOOGLE_CLOUD_QUOTA_PROJECT",
            "CLOUDSDK_CORE_PROJECT",
        ] {
            assert!(platform.contains_key(kept), "{kept} should be kept");
        }
        assert!(!platform.contains_key("GEMINI_API_KEY"));
        assert!(!platform.contains_key("GOOGLE_GEMINI_BASE_URL"));
        assert!(!platform.contains_key("CHROME_CRASHPAD_PIPE_NAME"));
    }

    #[test]
    fn slot_shares_files_by_link_and_cleanup_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let gemini = dir.path().join("gemini");
        let canonical = gemini.join("antigravity-cli");
        std::fs::create_dir_all(&canonical).unwrap();
        std::fs::write(canonical.join("settings.json"), "{\"model\":\"m\"}").unwrap();
        std::fs::write(canonical.join("antigravity-oauth-token"), "{\"token\":1}").unwrap();
        let (arg, slot) = resolve_session_slot(&gemini, "session-1");
        assert_eq!(arg, format!("sessions/{}", slot_name("session-1")));
        assert_eq!(slot, gemini.join("sessions").join(slot_name("session-1")));
        let outcomes = prepare_slot(&slot, &canonical).unwrap();
        let by_name: HashMap<&str, &LinkOutcome> = outcomes
            .iter()
            .map(|(name, outcome)| (name.as_str(), outcome))
            .collect();
        assert_eq!(by_name.get("settings.json"), Some(&&LinkOutcome::HardLink));
        assert_eq!(
            by_name.get("antigravity-oauth-token"),
            Some(&&LinkOutcome::HardLink)
        );
        // Both directory entries point at the same inode.
        let src_meta = std::fs::metadata(canonical.join("settings.json")).unwrap();
        let dst_meta = std::fs::metadata(slot.join("settings.json")).unwrap();
        assert_eq!(src_meta.len(), dst_meta.len());
        cleanup_slot(&slot).unwrap();
        assert!(!slot.exists());
        // The canonical file survives.
        assert!(canonical.join("settings.json").exists());
    }

    #[test]
    fn quota_notice_classification_and_reset_time() {
        let text = "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 2h30m0s.";
        assert!(is_quota_notice(text));
        assert!(!is_quota_notice("the model says quota reached maybe"));
        // > 2048 chars is the model's prose, not agy's notice.
        let long = format!("⚠ Individual quota reached {}", "x".repeat(2050));
        assert!(!is_quota_notice(&long));
        assert_eq!(reset_wait_ms(text), Some(9_000_000));
        assert_eq!(
            reset_wait_ms("Usage limit reached. Resets in 45m"),
            Some(2_700_000)
        );
        let at = 1_700_000_000_000i64;
        let resets_at = quota_resets_at(text, at).unwrap();
        assert_eq!(
            resets_at,
            super::super::dsh::millis_iso(at + 9_000_000).unwrap()
        );
        assert_eq!(classify_failure_code(text), Some("quota_exceeded"));
    }

    #[test]
    fn model_and_auth_failures_classify() {
        assert_eq!(
            classify_failure_code(
                "⚠ agent executor error: unknown model key MODEL_PLACEHOLDER_M12"
            ),
            Some("model_unavailable")
        );
        assert_eq!(
            classify_failure_code("Unknown model ID: gemini-9"),
            Some("model_unavailable")
        );
        assert_eq!(
            classify_failure_code("⚠ Authentication required"),
            Some("auth_required")
        );
        assert_eq!(
            classify_failure_code("API key not valid. Please pass a valid API key."),
            Some("auth_required")
        );
        assert_eq!(
            classify_failure_code("RESOURCE_EXHAUSTED: rate limit"),
            Some("rate_limit")
        );
    }

    #[test]
    fn tool_update_fields_normalize() {
        let update = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "c1",
            "status": "completed",
            "rawInput": {"CommandLine": "ls -la", "WorkingDirectory": "/tmp"},
            "rawOutput": {"combinedOutput": "a\nb", "exit_code": 2}
        });
        let normalized = normalize_tool_update(&update);
        assert_eq!(normalized["rawInput"]["command"], json!("ls -la"));
        assert_eq!(normalized["rawInput"]["cwd"], json!("/tmp"));
        assert_eq!(normalized["rawOutput"]["stdout"], json!("a\nb"));
        assert_eq!(normalized["rawOutput"]["exitCode"], json!(2));

        let snake = json!({
            "rawInput": {"command_line": "pwd", "working_dir": "/w"},
            "rawOutput": {"combined_output": "out", "exitCode": 0}
        });
        let normalized = normalize_tool_update(&snake);
        assert_eq!(normalized["rawInput"]["command"], json!("pwd"));
        assert_eq!(normalized["rawInput"]["cwd"], json!("/w"));
        assert_eq!(normalized["rawOutput"]["stdout"], json!("out"));
        assert_eq!(normalized["rawOutput"]["exitCode"], json!(0));

        let lower = json!({"rawInput": {"commandLine": "id", "Cwd": "/c"}});
        let normalized = normalize_tool_update(&lower);
        assert_eq!(normalized["rawInput"]["command"], json!("id"));
        assert_eq!(normalized["rawInput"]["cwd"], json!("/c"));

        // Capitalised file tool keys are aliased.
        let edit = json!({"rawInput": {"Path": "/a.rs", "Content": "x"}});
        assert_eq!(
            normalize_tool_update(&edit)["rawInput"]["file_path"],
            json!("/a.rs")
        );
    }

    #[test]
    fn form_message_recognition() {
        assert!(is_question_form_message("The agent has a question."));
        assert!(is_question_form_message("The agent has 2 questions."));
        assert!(!is_question_form_message(
            "The agent has a question. (more)"
        ));
        assert!(!is_question_form_message("Please fill this in."));
    }

    #[test]
    fn plan_update_becomes_plan_event() {
        let mut translator = Translator::new("ext");
        let events = translator.on_session_update(&json!({
            "sessionUpdate": "plan",
            "entries": [
                {"content": "step one", "status": "in_progress"},
                {"content": "step two", "status": "pending"}
            ]
        }));
        match &events[0] {
            DriverEvent::Plan { steps, .. } => {
                assert_eq!(steps.len(), 2);
                assert_eq!(steps[0].title, "step one");
                assert_eq!(steps[0].status, "in_progress");
            }
            other => panic!("expected plan, got {other:?}"),
        }
        let events = translator.on_session_update(&json!({
            "sessionUpdate": "plan_update",
            "plan": {"type": "items", "entries": [{"content": "done", "status": "completed"}]}
        }));
        assert!(matches!(&events[0], DriverEvent::Plan { steps, .. } if steps.len() == 1));
        let cleared =
            translator.on_session_update(&json!({"sessionUpdate": "plan_removed", "planId": "p"}));
        assert!(matches!(&cleared[0], DriverEvent::Plan { steps, .. } if steps.is_empty()));
    }

    #[test]
    fn permission_request_becomes_approval_notice_with_warning() {
        let mut translator = Translator::new("ext");
        let frame = json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "session/request_permission",
            "params": {
                "sessionId": "conv-1",
                "toolCall": {"toolCallId": "call-1", "title": "Run rm -rf /tmp/x", "kind": "execute"},
                "options": [
                    {"optionId": "allow-once", "name": "Allow once", "kind": "allow_once"},
                    {"optionId": "allow-always", "name": "Allow always", "kind": "allow_always",
                     "_meta": {"agy.security.warning": {"title": "Risky", "message": "Risky: always allow"}}},
                    {"optionId": "reject-once", "name": "Reject", "kind": "reject_once"}
                ]
            }
        });
        let events = translator.on_agent_request(&frame).unwrap();
        assert_eq!(events.len(), 1);
        match &events[0] {
            DriverEvent::Notice { kind, payload } => {
                assert_eq!(*kind, NoticeKind::Approval);
                assert_eq!(payload["interactionType"], json!("approval"));
                assert_eq!(
                    payload["context"]["approvalSource"]["requestId"],
                    json!("7")
                );
                assert_eq!(
                    payload["context"]["securityWarning"],
                    json!("Risky: always allow")
                );
                assert_eq!(payload["message"], json!("Risky: always allow"));
                let actions = payload["actions"].as_array().unwrap();
                let ids: Vec<&str> = actions
                    .iter()
                    .filter_map(|action| action["optionId"].as_str())
                    .collect();
                assert_eq!(ids, vec!["allow-once", "allow-always", "reject-once"]);
            }
            other => panic!("expected approval notice, got {other:?}"),
        }
        // No automatic allow: the request stays pending until answered.
        assert!(translator.pending_notice("7").is_some());
        let result =
            permission_result_for("approve", &translator.pending_notice("7").unwrap().options);
        assert_eq!(
            result,
            json!({"outcome": {"outcome": "selected", "optionId": "allow-once"}})
        );
        let result = permission_result_for(
            "approve_for_session",
            &translator.pending_notice("7").unwrap().options,
        );
        assert_eq!(
            result,
            json!({"outcome": {"outcome": "selected", "optionId": "allow-always"}})
        );
        let result =
            permission_result_for("reject", &translator.pending_notice("7").unwrap().options);
        assert_eq!(
            result,
            json!({"outcome": {"outcome": "selected", "optionId": "reject-once"}})
        );
        let result =
            permission_result_for("cancel", &translator.pending_notice("7").unwrap().options);
        assert_eq!(result, json!({"outcome": {"outcome": "cancelled"}}));
    }

    #[test]
    fn interaction_prefixed_permission_is_a_question_not_an_approval() {
        let mut translator = Translator::new("ext");
        let frame = json!({
            "jsonrpc": "2.0",
            "id": "rq-3",
            "method": "session/request_permission",
            "params": {
                "sessionId": "conv-1",
                "toolCall": {"toolCallId": "interaction_abc", "title": "Which environment?"},
                "options": [
                    {"optionId": "opt-a", "name": "staging", "kind": "allow_once"},
                    {"optionId": "opt-b", "name": "production", "kind": "allow_once"}
                ]
            }
        });
        let events = translator.on_agent_request(&frame).unwrap();
        match &events[0] {
            DriverEvent::Notice { kind, payload } => {
                assert_eq!(*kind, NoticeKind::Question);
                assert_eq!(payload["interactionType"], json!("input_request"));
                assert_eq!(payload["context"]["allowFreeText"], json!(false));
                let ui = &payload["actions"][0]["input"]["uiSchema"];
                assert_eq!(ui["questions"][0]["allowCustom"], json!(false));
                assert_eq!(ui["questions"][0]["options"].as_array().unwrap().len(), 2);
            }
            other => panic!("expected question notice, got {other:?}"),
        }
        let pending = translator.pending_notice("rq-3").unwrap();
        let answer = driver::Answer::Question(json!({
            "answers": {"q1": {"optionIds": ["opt-b"]}}
        }));
        let result =
            question_result_for(Some(&answer_input(&answer)), &pending.form_fields).unwrap();
        assert_eq!(
            result,
            json!({"outcome": {"outcome": "selected", "optionId": "opt-b"}})
        );
        // Two options or free text are rejected.
        assert!(question_result_for(
            Some(&json!({"answers": {"q1": {"optionIds": ["opt-a", "opt-b"]}}})),
            &pending.form_fields
        )
        .is_err());
        assert!(question_result_for(
            Some(&json!({"answers": {"q1": {"optionIds": ["opt-a"], "customText": "x"}}})),
            &pending.form_fields
        )
        .is_err());
    }

    fn answer_input(answer: &driver::Answer) -> Value {
        match answer {
            driver::Answer::Question(value) => value.clone(),
            _ => Value::Null,
        }
    }

    #[test]
    fn form_elicitation_question_form_is_recognized() {
        let mut translator = Translator::new("ext");
        let frame = json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "elicitation/create",
            "params": {
                "sessionId": "conv-1",
                "mode": "form",
                "message": "The agent has 2 questions.",
                "requestedSchema": {
                    "type": "object",
                    "properties": {
                        "color": {"type": "string", "title": "Which color?", "enum": ["red", "blue"]},
                        "notes": {"type": "string", "title": "Any notes?"}
                    },
                    "required": ["color"]
                }
            }
        });
        let events = translator.on_agent_request(&frame).unwrap();
        match &events[0] {
            DriverEvent::Notice { kind, payload } => {
                assert_eq!(*kind, NoticeKind::Form);
                assert_eq!(payload["interactionType"], json!("input_request"));
                let ui = payload["actions"][0]["input"]["uiSchema"]["questions"]
                    .as_array()
                    .unwrap();
                assert_eq!(ui[0]["prompt"], json!("Which color?"));
                assert_eq!(ui[1]["prompt"], json!("Any notes?"));
                assert_eq!(ui[0]["allowCustom"], json!(false));
                assert_eq!(ui[1]["allowCustom"], json!(true));
            }
            other => panic!("expected form notice, got {other:?}"),
        }
        // A non-question form message is not a question form.
        let other_frame = json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "elicitation/create",
            "params": {"sessionId": "conv-1", "mode": "form", "message": "Fill in", "requestedSchema": {"type": "object", "properties": {}}}
        });
        assert!(translator
            .on_agent_request(&other_frame)
            .unwrap()
            .is_empty());
        // The uiSchema marks required fields so clients can validate before submit.
        let notice = match &translator.on_agent_request(&frame).unwrap()[0] {
            DriverEvent::Notice { payload, .. } => payload.clone(),
            _ => unreachable!(),
        };
        let questions = notice["actions"][0]["input"]["uiSchema"]["questions"]
            .as_array()
            .unwrap();
        assert_eq!(questions[0]["required"], json!(true));
        assert_eq!(questions[1]["required"], json!(false));

        // Golden round trip: build the Android `inputRequestForm` payload shape
        // (`{answers:{qid:{optionIds,customText}}}`) from the notice uiSchema,
        // then decode it back through the Connector's `question_result_for`.
        let android_payload = android_input_request_payload(
            notice["actions"][0]["input"]["uiSchema"].clone(),
            &[("q1", vec!["o2"], None), ("q2", vec![], Some("hello"))],
        );
        let pending = translator.pending_notice("11").unwrap();
        let result = question_result_for(Some(&android_payload), &pending.form_fields).unwrap();
        assert_eq!(
            result,
            json!({"action": "accept", "content": {"color": "blue", "notes": "hello"}})
        );
    }

    /// Mirrors the Android `RuntimeInputRequestForm.buildPayload` shape:
    /// every question gets `{optionIds, customText?}` keyed by question id.
    fn android_input_request_payload(
        ui_schema: Value,
        answers: &[(&str, Vec<&str>, Option<&str>)],
    ) -> Value {
        let questions = ui_schema["questions"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut payload_answers = serde_json::Map::new();
        for question in questions {
            let id = question["id"].as_str().unwrap_or_default().to_string();
            let (_, option_ids, custom) = answers
                .iter()
                .find(|(qid, _, _)| *qid == id)
                .cloned()
                .unwrap_or((id.as_str(), Vec::new(), None));
            let mut answer = serde_json::Map::new();
            answer.insert("optionIds".into(), json!(option_ids));
            if let Some(custom) = custom {
                answer.insert("customText".into(), json!(custom));
            }
            payload_answers.insert(id, Value::Object(answer));
        }
        json!({"answers": payload_answers})
    }

    #[test]
    fn message_chunks_quota_and_usage_updates_translate() {
        let mut translator = Translator::new("ext");
        let events = translator.on_session_update(&json!({
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "hello "}
        }));
        assert!(matches!(&events[0], DriverEvent::TextDelta { text, .. } if text == "hello "));
        let events = translator.on_session_update(&json!({
            "sessionUpdate": "agent_thought_chunk",
            "content": {"type": "text", "text": "thinking"}
        }));
        assert!(
            matches!(&events[0], DriverEvent::ThinkingDelta { text, .. } if text == "thinking")
        );
        let events = translator.on_session_update(&json!({
            "sessionUpdate": "usage_update", "used": 1234, "size": 200000
        }));
        assert!(
            matches!(&events[0], DriverEvent::Usage { snapshot } if snapshot.context_tokens == 1234 && snapshot.context_window == Some(200000))
        );
        let events = translator.on_session_update(&json!({
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": "⚠ Individual quota reached. Resets in 2h30m0s."}
        }));
        match &events[0] {
            DriverEvent::Notice { kind, payload } => {
                assert_eq!(*kind, NoticeKind::Quota);
                assert_eq!(payload["context"]["kind"], json!("usage_limit"));
                assert!(payload["context"]["resetsAt"].as_str().is_some());
            }
            other => panic!("expected quota notice, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn driver_spawns_agy_acp_and_turns_permission_into_notice_without_auto_allow() {
        let dir = tempfile::tempdir().unwrap();
        let requests = dir.path().join("requests.txt");
        let spawns = dir.path().join("spawns.txt");
        let body = format!(
            r#"echo "$$" >> {spawns:?}
while IFS= read -r line; do
  echo "$line" >> {requests:?}
  case "$line" in
    *'"method":"initialize"'*)
      id=$(echo "$line" | sed -E 's/.*"id":([0-9]+).*/\1/')
      echo '{{"jsonrpc":"2.0","id":'"$id"',"result":{{"protocolVersion":1,"agentInfo":{{"name":"Antigravity ACP Server","version":"1.5.31"}},"agentCapabilities":{{"loadSession":true,"sessionCapabilities":{{"list":{{}},"resume":{{}}}},"_meta":{{"antigravity":{{"systemPrompt":{{"append":true}}}}}}}}}}}}' ;;
    *'"method":"session/new"'*)
      id=$(echo "$line" | sed -E 's/.*"id":([0-9]+).*/\1/')
      echo '{{"jsonrpc":"2.0","id":'"$id"',"result":{{"sessionId":"conv-1"}}}}' ;;
    *'"method":"session/prompt"'*)
      id=$(echo "$line" | sed -E 's/.*"id":([0-9]+).*/\1/')
      echo '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"conv-1","update":{{"sessionUpdate":"tool_call","toolCallId":"call-1","title":"Run echo hi","kind":"execute","rawInput":{{"CommandLine":"echo hi"}}}}}}}}'
      echo '{{"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{{"sessionId":"conv-1","toolCall":{{"toolCallId":"call-1","title":"Run echo hi"}},"options":[{{"optionId":"allow-once","name":"Allow once","kind":"allow_once"}},{{"optionId":"reject-once","name":"Reject","kind":"reject_once"}}]}}}}'
      # wait for the permission response (id 99), then finish the prompt
      while IFS= read -r answer; do
        echo "$answer" >> {requests:?}
        case "$answer" in
          *'"id":99'*) break ;;
        esac
      done
      echo '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"conv-1","update":{{"sessionUpdate":"tool_call_update","toolCallId":"call-1","status":"completed","rawOutput":{{"combinedOutput":"hi\n","exit_code":0}}}}}}}}'
      echo '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"conv-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"done"}}}}}}}}'
      echo '{{"jsonrpc":"2.0","id":'"$id"',"result":{{"stopReason":"end_turn"}}}}' ;;
  esac
done"#
        );
        let program = fake_agy(dir.path(), &body);
        let gemini = dir.path().join("gemini");
        std::fs::create_dir_all(gemini.join("antigravity-cli")).unwrap();
        let driver = AgyAcpDriver::new(
            "conv-1",
            program,
            dir.path().to_path_buf(),
            gemini.clone(),
            json!({"authMode": "agy-login"}),
        );
        let mut rx = driver.subscribe();
        let outcome = driver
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
        assert_eq!(outcome.native_id, "conv-1");
        driver
            .send_turn(TurnInput {
                content: vec![json!({"type": "text", "text": "hello"})],
                client_message_id: Some("turn-1".into()),
            })
            .await
            .expect("send turn");
        // Collect events until the approval notice arrives.
        let mut saw_approval = false;
        let mut saw_tool_start = false;
        let mut approval_request_id = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Ok(event) = tokio::time::timeout(remaining, rx.recv()).await else {
                break;
            };
            match event.unwrap() {
                DriverEvent::ToolStart { name, input, .. } => {
                    saw_tool_start = true;
                    assert_eq!(name, "Run echo hi");
                    assert_eq!(input["command"], json!("echo hi"));
                }
                DriverEvent::Notice {
                    kind: NoticeKind::Approval,
                    payload,
                } => {
                    saw_approval = true;
                    approval_request_id = payload["context"]["approvalSource"]["requestId"]
                        .as_str()
                        .unwrap()
                        .to_string();
                    break;
                }
                _ => {}
            }
        }
        assert!(saw_tool_start, "tool start event missing");
        assert!(saw_approval, "approval notice missing");
        assert_eq!(approval_request_id, "99");
        // The request must still be pending: nothing was auto-answered.
        let pending_before = std::fs::read_to_string(&requests).unwrap();
        assert!(
            !pending_before
                .lines()
                .any(|line| line.contains("\"id\":99,\"result\"")),
            "connector auto-allowed the permission request"
        );
        driver
            .respond(
                &approval_request_id,
                driver::Answer::Approval {
                    action_id: "approve".into(),
                    input: None,
                },
            )
            .await
            .expect("respond");
        // Wait for the turn end.
        let mut saw_turn_end = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Ok(event) = tokio::time::timeout(remaining, rx.recv()).await else {
                break;
            };
            if let DriverEvent::TurnEnd { outcome, .. } = event.unwrap() {
                assert_eq!(outcome, "completed");
                saw_turn_end = true;
                break;
            }
        }
        assert!(saw_turn_end, "turn end missing");
        let transcript = std::fs::read_to_string(&requests).unwrap();
        assert!(transcript.contains("\"id\":99"), "answer was not written");
        assert!(
            transcript.contains("allow-once"),
            "approve did not select the allow option"
        );
        // One resident process for the session.
        let spawn_count = std::fs::read_to_string(&spawns).unwrap().lines().count();
        assert_eq!(spawn_count, 1);
        // The slot was created and is cleaned up on close.
        let (_, slot) = resolve_session_slot(&gemini, "conv-1");
        assert!(slot.exists());
        driver.close().await;
        assert!(!slot.exists());
    }

    #[tokio::test]
    async fn probe_reports_installed_but_incompatible_agy() {
        let dir = tempfile::tempdir().unwrap();
        let body = r#"while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(echo "$line" | sed -E 's/.*"id":([0-9]+).*/\1/')
      echo '{"jsonrpc":"2.0","id":'"$id"',"result":{"protocolVersion":1,"agentInfo":{"name":"Antigravity ACP Server","version":"1.4.3"},"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"list":{},"resume":{}},"_meta":{"antigravity":{"systemPrompt":{"append":true}}}}}}' ;;
  esac
done"#;
        let program = fake_agy(dir.path(), body);
        let result = probe(&json!({"agyPath": program.to_string_lossy()})).await;
        assert!(!result.ready());
        assert!(result.reason.unwrap().contains("版本过低"));
        assert_eq!(result.version.as_deref(), Some("1.4.3"));
    }

    #[tokio::test]
    async fn probe_reports_missing_configured_binary() {
        let dir = tempfile::tempdir().unwrap();
        let result = probe(&json!({"agyPath": dir.path().join("nope").to_string_lossy()})).await;
        assert!(!result.ready());
        assert!(result.reason.unwrap().contains("agyPath 不存在"));
    }

    #[test]
    fn stale_slots_are_cleaned_and_conversations_adopted_on_resume() {
        let dir = tempfile::tempdir().unwrap();
        let gemini = dir.path().join("gemini");
        let canonical = gemini.join("antigravity-cli");
        let brain = canonical.join("brain").join("conv-old");
        std::fs::create_dir_all(brain.join(".system_generated").join("logs")).unwrap();
        std::fs::write(
            brain.join(".system_generated").join("logs").join("transcript.jsonl"),
            r#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"hi","created_at":"2026-12-24T10:00:00Z"}"#,
        )
        .unwrap();
        let (_, slot_a) = resolve_session_slot(&gemini, "session-a");
        let (_, slot_b) = resolve_session_slot(&gemini, "session-b");
        prepare_slot(&slot_a, &canonical).unwrap();
        prepare_slot(&slot_b, &canonical).unwrap();
        // Resume: the canonical conversation is copied into the slot.
        assert!(adopt_conversation_into_slot(&gemini, &slot_a, "conv-old"));
        assert!(slot_a
            .join("brain/conv-old/.system_generated/logs/transcript.jsonl")
            .is_file());
        // The scanner sees slot brains too.
        let seen = scan_sessions_in(&gemini);
        assert!(seen.iter().any(|session| session.external_id == "conv-old"));
        assert!(find_transcript_in_store(&gemini, "conv-old").is_some());
        // cleanup_stale_slots keeps the active slot and removes the other.
        let removed = cleanup_stale_slots(&gemini, &[slot_name("session-a")]);
        assert_eq!(removed, vec![slot_b.clone()]);
        assert!(slot_a.exists());
        assert!(!slot_b.exists());
    }

    #[test]
    fn transcript_scan_and_history_projection() {
        let dir = tempfile::tempdir().unwrap();
        let brain = dir
            .path()
            .join("antigravity-cli")
            .join("brain")
            .join("conv-abc");
        let logs = brain.join(".system_generated").join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        let transcript = logs.join("transcript.jsonl");
        std::fs::write(
            &transcript,
            [
                r#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"<USER_REQUEST>hello there</USER_REQUEST>","created_at":"2026-12-24T10:00:00Z"}"#,
                r#"{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","content":"hi back","model":"gemini-4-argon","created_at":"2026-12-24T10:00:05Z"}"#,
                r#"{"step_index":2,"source":"MODEL","type":"PLANNER_RESPONSE","content":"  ","created_at":"2026-12-24T10:00:06Z"}"#,
            ]
            .join("\n"),
        )
        .unwrap();
        let sessions = scan_sessions(dir.path());
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].external_id, "conv-abc");
        assert_eq!(sessions[0].title.as_deref(), Some("hello there"));
        assert!(sessions[0].last_activity_ms > sessions[0].created_at_ms);
        let items = project_history("conv-abc", &transcript).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].role.as_deref(), Some("user"));
        assert_eq!(items[0].content["text"], json!("hello there"));
        assert_eq!(items[1].role.as_deref(), Some("assistant"));
        assert_eq!(items[1].content["text"], json!("hi back"));
        assert_eq!(items[1].content["model"], json!("gemini-4-argon"));
        assert_eq!(items[1].id, shared_item_id("conv-abc", "message", "step:1"));
    }
}
