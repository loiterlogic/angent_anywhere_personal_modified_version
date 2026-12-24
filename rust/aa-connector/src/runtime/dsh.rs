//! Native DSH runtime adapters for the Rust connector.
//!
//! Drives the official DSH ACP stdio profile (`dsh --profile acp`) and projects
//! local persisted session logs under `~/.dsh/sessions` into Server timeline
//! items. Archived sessions (`workspace.json` `archivedSessionIds` and the
//! `session-archive` directory) and `origin=subagent` logs are ignored.

use super::{expand_home, which};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;
use tokio::task::JoinHandle;

pub const DSH_RUNTIME: &str = "dsh";
pub const DEFAULT_DSH_EXECUTABLE: &str = "/opt/DSH NEXT/dsh-desktop-next";
pub const DEFAULT_DSH_CLI_JS: &str =
    "/opt/DSH NEXT/resources/app.asar/node_modules/@deepseek-ai/dsh/lib/bin.js";
const DEFAULT_APP_ASAR: &str = "/opt/DSH NEXT/resources/app.asar";
pub const DEFAULT_DSH_HOME: &str = "~/.dsh";
pub const DEFAULT_SESSION_MAP_PATH: &str = "~/.agentary/desktop/connector/dsh-session-map.json";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn sha256_hex(text: &str) -> String {
    hex(&Sha256::digest(text.as_bytes()))
}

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

pub fn content_hash(item_type: &str, status: &str, role: Option<&str>, content: &Value) -> String {
    let mut payload = Map::new();
    payload.insert("type".into(), json!(item_type));
    payload.insert("status".into(), json!(status));
    payload.insert("role".into(), json!(role));
    payload.insert("content".into(), content.clone());
    format!(
        "sha256:{}",
        sha256_hex(&canonical_json(&Value::Object(payload)))
    )
}

pub fn millis_iso(milliseconds: i64) -> Option<String> {
    if milliseconds <= 0 {
        return None;
    }
    chrono::DateTime::from_timestamp_millis(milliseconds)
        .map(|moment| moment.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
}

fn expand_home_string(raw: &str) -> String {
    expand_home(raw).to_string_lossy().into_owned()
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
    absolute.to_string_lossy().into_owned()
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
            .unwrap_or_else(|| expand_home(DEFAULT_DSH_HOME))
    });
    PathBuf::from(canonical_path(&path))
}

pub fn legacy_endpoint_path(home: &Path) -> PathBuf {
    home.join("agentary").join("bridge").join("endpoint.json")
}

/// Session namespace identifying this runtime instance to the Server.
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

/// Platform session identity for one DSH native session, kept compatible with
/// the historical DSH plugin identity rule.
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

/// Deterministic DSH timeline item identity, matching the old plugin formula.
pub fn item_id(external_id: &str, kind: &str, business_id: &str) -> String {
    format!(
        "dsh_{}",
        sha256_hex(&format!("{external_id}\0{kind}\0{business_id}"))
    )
}

// ---------------------------------------------------------------------------
// DSH ACP launch probing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DshLaunch {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
}

fn config_text(config: &Value, key: &str) -> Option<String> {
    config
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

/// Resolve the command line and environment used to spawn `dsh --profile acp`.
pub fn resolve_launch(config: &Value) -> Result<DshLaunch, String> {
    let cli_path = config_text(config, "cliPath");
    let cli_js = config_text(config, "cliJsPath");
    let mut env: HashMap<String, String> = HashMap::new();
    let (program, args) = match (cli_path, cli_js) {
        (Some(executable), Some(script)) => {
            let program = expand_home(&executable);
            if !program.is_file() {
                return Err(format!("DSH executable not found at {}", program.display()));
            }
            env.insert("ELECTRON_RUN_AS_NODE".into(), "1".into());
            (
                program,
                vec![
                    expand_home_string(&script),
                    "--profile".into(),
                    "acp".into(),
                ],
            )
        }
        (Some(executable), None) => {
            let program = expand_home(&executable);
            if !program.is_file() {
                return Err(format!("DSH executable not found at {}", program.display()));
            }
            (program, vec!["--profile".into(), "acp".into()])
        }
        (None, Some(script)) => {
            let program = PathBuf::from(DEFAULT_DSH_EXECUTABLE);
            if !program.is_file() {
                return Err(format!(
                    "DSH executable not found at {}; configure cliPath",
                    program.display()
                ));
            }
            env.insert("ELECTRON_RUN_AS_NODE".into(), "1".into());
            (
                program,
                vec![
                    expand_home_string(&script),
                    "--profile".into(),
                    "acp".into(),
                ],
            )
        }
        (None, None) => {
            let default_executable = PathBuf::from(DEFAULT_DSH_EXECUTABLE);
            if default_executable.is_file() && Path::new(DEFAULT_APP_ASAR).is_file() {
                env.insert("ELECTRON_RUN_AS_NODE".into(), "1".into());
                (
                    default_executable,
                    vec![
                        DEFAULT_DSH_CLI_JS.to_string(),
                        "--profile".into(),
                        "acp".into(),
                    ],
                )
            } else if let Some(found) = which("dsh") {
                (found, vec!["--profile".into(), "acp".into()])
            } else {
                return Err(format!(
                    "DSH was not found (checked {} and `dsh`)",
                    DEFAULT_DSH_EXECUTABLE
                ));
            }
        }
    };
    env.insert(
        "DSH_HOME".into(),
        dsh_home(config).to_string_lossy().into_owned(),
    );
    if let Some(extra) = config.get("environment").and_then(Value::as_object) {
        for (key, value) in extra {
            if let Some(value) = value.as_str() {
                env.insert(key.clone(), value.to_string());
            }
        }
    }
    Ok(DshLaunch { program, args, env })
}

// ---------------------------------------------------------------------------
// Persisted external <-> platform session mapping
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SessionMapFile {
    #[serde(default = "default_map_version")]
    version: u32,
    #[serde(default)]
    mappings: HashMap<String, HashMap<String, String>>,
}

fn default_map_version() -> u32 {
    1
}

impl Default for SessionMapFile {
    fn default() -> Self {
        Self {
            version: 1,
            mappings: HashMap::new(),
        }
    }
}

fn load_model_catalog(path: &Path) -> Option<Vec<Value>> {
    let text = std::fs::read_to_string(path).ok()?;
    let models: Vec<Value> = serde_json::from_str(&text).ok()?;
    (!models.is_empty()).then_some(models)
}

fn load_session_map(path: &Path) -> SessionMapFile {
    let Ok(text) = std::fs::read_to_string(path) else {
        return SessionMapFile::default();
    };
    match serde_json::from_str::<SessionMapFile>(&text) {
        Ok(mut map) => {
            if map.version == 0 {
                map.version = 1;
            }
            map
        }
        Err(error) => {
            tracing::warn!(%error, path = %path.display(), "invalid DSH session map; starting empty");
            SessionMapFile::default()
        }
    }
}

/// Shared per-instance DSH state: mapping, scan cache, ACP session bookkeeping.
pub struct DshState {
    pub runtime_id: String,
    pub connector_id: String,
    pub namespace: String,
    pub home: PathBuf,
    pub map_path: PathBuf,
    stopping: AtomicBool,
    task: tokio::sync::Mutex<Option<JoinHandle<()>>>,
    idle_task: tokio::sync::Mutex<Option<JoinHandle<()>>>,
    acp_epoch: AtomicU64,
    acp_ops: AtomicUsize,
    scan_cache: Mutex<HashMap<PathBuf, CachedLog>>,
    history_markers: Mutex<HashMap<String, String>>,
    history_offsets: Mutex<HashMap<String, (String, u64, i64)>>,
    meta_markers: Mutex<HashMap<String, String>>,
    active_sessions: Mutex<HashSet<String>>,
    inflight_prompts: Mutex<HashSet<String>>,
    live_dirty: Mutex<HashSet<String>>,
    log_paths: Mutex<HashMap<String, PathBuf>>,
    model_catalog: Mutex<Option<Vec<Value>>>,
    model_catalog_path: PathBuf,
    session_map: Mutex<SessionMapFile>,
}

impl DshState {
    pub fn new(
        runtime_id: String,
        connector_id: String,
        namespace: String,
        home: PathBuf,
        map_path: PathBuf,
    ) -> Self {
        let session_map = load_session_map(&map_path);
        let model_catalog_path = map_path.with_file_name("dsh-model-catalog.json");
        let cached_models = load_model_catalog(&model_catalog_path);
        Self {
            runtime_id,
            connector_id,
            namespace,
            home,
            map_path,
            stopping: AtomicBool::new(false),
            task: tokio::sync::Mutex::new(None),
            idle_task: tokio::sync::Mutex::new(None),
            acp_epoch: AtomicU64::new(0),
            acp_ops: AtomicUsize::new(0),
            scan_cache: Mutex::new(HashMap::new()),
            history_markers: Mutex::new(HashMap::new()),
            history_offsets: Mutex::new(HashMap::new()),
            meta_markers: Mutex::new(HashMap::new()),
            active_sessions: Mutex::new(HashSet::new()),
            inflight_prompts: Mutex::new(HashSet::new()),
            live_dirty: Mutex::new(HashSet::new()),
            log_paths: Mutex::new(HashMap::new()),
            model_catalog: Mutex::new(cached_models),
            model_catalog_path,
            session_map: Mutex::new(session_map),
        }
    }

    pub fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    pub async fn set_task(&self, handle: JoinHandle<()>) {
        *self.task.lock().await = Some(handle);
    }

    pub async fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(task) = self.task.lock().await.take() {
            task.abort();
        }
        if let Some(task) = self.idle_task.lock().await.take() {
            task.abort();
        }
        self.clear_active_sessions();
    }

    pub fn next_acp_epoch(&self) -> u64 {
        self.acp_epoch.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn acp_epoch(&self) -> u64 {
        self.acp_epoch.load(Ordering::SeqCst)
    }

    pub fn acp_ops(&self) -> usize {
        self.acp_ops.load(Ordering::SeqCst)
    }

    pub fn inflight_prompt_count(&self) -> usize {
        self.inflight_prompts.lock().unwrap().len()
    }

    pub fn has_inflight_prompt(&self) -> bool {
        self.inflight_prompt_count() > 0
    }

    /// Mark the start of an ACP-backed operation so the idle reaper and
    /// concurrent operations cannot shut the child process down underneath it.
    pub fn begin_acp_op(self: &Arc<Self>) -> DshOpGuard {
        self.acp_epoch.fetch_add(1, Ordering::SeqCst);
        self.acp_ops.fetch_add(1, Ordering::SeqCst);
        DshOpGuard {
            state: self.clone(),
        }
    }

    pub async fn set_idle_task(&self, handle: JoinHandle<()>) {
        if let Some(previous) = self.idle_task.lock().await.take() {
            previous.abort();
        }
        *self.idle_task.lock().await = Some(handle);
    }

    fn persist_map_locked(&self, map: &SessionMapFile) {
        if let Some(parent) = self.map_path.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                tracing::warn!(%error, path = %parent.display(), "failed to create DSH session map directory");
                return;
            }
        }
        let Ok(text) = serde_json::to_string_pretty(map) else {
            return;
        };
        let temporary = self
            .map_path
            .with_extension(format!("tmp-{}", std::process::id()));
        if let Err(error) = std::fs::write(&temporary, format!("{text}\n")) {
            tracing::warn!(%error, path = %temporary.display(), "failed to write DSH session map");
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
        }
        if let Err(error) = std::fs::rename(&temporary, &self.map_path) {
            tracing::warn!(%error, path = %self.map_path.display(), "failed to persist DSH session map");
            let _ = std::fs::remove_file(&temporary);
        }
    }

    pub fn lookup_platform_id(&self, external_id: &str) -> String {
        let guard = self.session_map.lock().unwrap();
        guard
            .mappings
            .get(&self.namespace)
            .and_then(|namespace| namespace.get(external_id))
            .cloned()
            .unwrap_or_else(|| platform_session_id(&self.namespace, external_id))
    }

    /// Resolve platform ids for a batch of sessions, persisting new mappings.
    pub fn ensure_platform_ids(&self, external_ids: &[String]) -> HashMap<String, String> {
        let mut guard = self.session_map.lock().unwrap();
        let mut dirty = false;
        let namespace = guard.mappings.entry(self.namespace.clone()).or_default();
        let mut resolved = HashMap::new();
        for external_id in external_ids {
            let platform_id = if let Some(existing) = namespace.get(external_id) {
                existing.clone()
            } else {
                let created = platform_session_id(&self.namespace, external_id);
                namespace.insert(external_id.clone(), created.clone());
                dirty = true;
                created
            };
            resolved.insert(external_id.clone(), platform_id);
        }
        if dirty {
            self.persist_map_locked(&guard);
        }
        resolved
    }

    /// Persist the platform identity chosen when `session/new` created a
    /// session, so later scans reuse the exact id the Server already gave it.
    pub fn record_platform_id(&self, external_id: &str, platform_id: &str) {
        let mut guard = self.session_map.lock().unwrap();
        let namespace = guard.mappings.entry(self.namespace.clone()).or_default();
        if namespace.get(external_id).map(String::as_str) == Some(platform_id) {
            return;
        }
        namespace.insert(external_id.to_string(), platform_id.to_string());
        self.persist_map_locked(&guard);
    }

    pub fn mark_active(&self, external_id: &str) {
        self.active_sessions
            .lock()
            .unwrap()
            .insert(external_id.to_string());
    }

    pub fn is_active(&self, external_id: &str) -> bool {
        self.active_sessions.lock().unwrap().contains(external_id)
    }

    pub fn clear_active(&self, external_id: &str) {
        self.active_sessions.lock().unwrap().remove(external_id);
    }

    pub fn clear_active_sessions(&self) {
        self.active_sessions.lock().unwrap().clear();
    }

    pub fn begin_prompt(&self, external_id: &str) -> bool {
        self.inflight_prompts
            .lock()
            .unwrap()
            .insert(external_id.to_string())
    }

    pub fn end_prompt(&self, external_id: &str) {
        self.inflight_prompts.lock().unwrap().remove(external_id);
    }

    pub fn is_prompting(&self, external_id: &str) -> bool {
        self.inflight_prompts.lock().unwrap().contains(external_id)
    }

    /// Remember that live ACP items were written for this session; the
    /// turn-end history sync then runs a complete calibration so those
    /// transient items are replaced by the authoritative log projection.
    pub fn mark_live_items(&self, external_id: &str) {
        self.live_dirty
            .lock()
            .unwrap()
            .insert(external_id.to_string());
    }

    pub fn live_items_pending(&self, external_id: &str) -> bool {
        self.live_dirty.lock().unwrap().contains(external_id)
    }

    pub fn clear_live_items(&self, external_id: &str) {
        self.live_dirty.lock().unwrap().remove(external_id);
    }

    pub fn history_changed(&self, external_id: &str, fingerprint: &str) -> bool {
        self.history_markers
            .lock()
            .unwrap()
            .get(external_id)
            .map(String::as_str)
            != Some(fingerprint)
    }

    pub fn set_history_marker(&self, external_id: &str, fingerprint: &str) {
        self.history_markers
            .lock()
            .unwrap()
            .insert(external_id.to_string(), fingerprint.to_string());
    }

    /// Incremental history state: the log fingerprint (len:mtime) the
    /// projection last read, how many log events (plus the derived `orderSeq`)
    /// were already produced. A later append resumes from `next_event` instead
    /// of re-projecting the whole session.
    pub fn history_offset(&self, external_id: &str) -> Option<(String, u64, i64)> {
        self.history_offsets
            .lock()
            .unwrap()
            .get(external_id)
            .cloned()
    }

    /// Resume point for a log that only grew since the last projection.
    /// Rewrites (shorter log or older mtime) return `None` so the caller does
    /// a full projection.
    pub fn history_resume(
        &self,
        external_id: &str,
        len: u64,
        mtime_ns: u128,
    ) -> Option<(u64, i64)> {
        let offsets = self.history_offsets.lock().unwrap();
        let (fingerprint, next_event, order_seq) = offsets.get(external_id)?;
        let mut parts = fingerprint.split(':');
        let saved_len: u64 = parts.next()?.parse().ok()?;
        let saved_mtime: u128 = parts.next()?.parse().ok()?;
        if len > saved_len && mtime_ns >= saved_mtime {
            Some((*next_event, *order_seq))
        } else {
            None
        }
    }

    pub fn set_history_offset(
        &self,
        external_id: &str,
        fingerprint: &str,
        next_event: u64,
        order_seq: i64,
    ) {
        self.history_offsets.lock().unwrap().insert(
            external_id.to_string(),
            (fingerprint.to_string(), next_event, order_seq),
        );
    }

    /// Forget the incremental cursor for a session (for example when the log
    /// was rewritten and the incremental parse failed).
    pub fn clear_history_offset(&self, external_id: &str) {
        self.history_offsets.lock().unwrap().remove(external_id);
    }

    /// Compare visible sessions with the previous meta markers, atomically
    /// replace the cache with the current visible set, and return the external
    /// ids whose meta is new or changed. Sessions that disappeared (archived)
    /// drop out of the cache so they are reported again when unarchived.
    pub fn take_visible_meta_changes(&self, sessions: &[DshSessionSummary]) -> HashSet<String> {
        let next: HashMap<String, String> = sessions
            .iter()
            .map(|session| (session.external_id.clone(), meta_marker(session)))
            .collect();
        let mut markers = self.meta_markers.lock().unwrap();
        let changed: HashSet<String> = next
            .iter()
            .filter(|(external_id, marker)| markers.get(*external_id) != Some(*marker))
            .map(|(external_id, _)| external_id.clone())
            .collect();
        *markers = next;
        changed
    }

    /// Drop every cached visible meta marker so the next sync re-sends all
    /// visible `session.meta.upsert` notifications (used when ingest failed).
    pub fn clear_meta_markers(&self) {
        self.meta_markers.lock().unwrap().clear();
    }

    pub fn set_log_path(&self, external_id: &str, path: PathBuf) {
        self.log_paths
            .lock()
            .unwrap()
            .insert(external_id.to_string(), path);
    }

    pub fn find_log_path(&self, external_id: &str) -> Option<PathBuf> {
        if let Some(path) = self.log_paths.lock().unwrap().get(external_id).cloned() {
            return Some(path);
        }
        if let Some(path) = self
            .scan_cache
            .lock()
            .unwrap()
            .iter()
            .find(|(_, entry)| {
                entry
                    .header
                    .as_ref()
                    .is_some_and(|header| header.id == external_id)
            })
            .map(|(path, _)| path.clone())
        {
            self.set_log_path(external_id, path.clone());
            return Some(path);
        }
        let found = session_log_files(&self.home).into_iter().find(|path| {
            path.parent()
                .and_then(|parent| parent.file_name())
                .and_then(|name| name.to_str())
                == Some(external_id)
        });
        if let Some(path) = &found {
            self.set_log_path(external_id, path.clone());
        }
        found
    }

    pub fn update_config_options(&self, config_options: &Value) {
        if let Some(options) = config_options.as_array() {
            let models = models_from_config_options(options);
            if !models.is_empty() {
                *self.model_catalog.lock().unwrap() = Some(models.clone());
                let path = self.model_catalog_path.clone();
                std::thread::spawn(move || {
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    if let Ok(text) = serde_json::to_string(&models) {
                        let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
                        if std::fs::write(&temporary, text).is_ok() {
                            let _ = std::fs::rename(&temporary, &path);
                        }
                    }
                });
            }
        }
    }

    pub fn model_catalog_is_empty(&self) -> bool {
        self.model_catalog
            .lock()
            .unwrap()
            .as_ref()
            .is_none_or(|models| models.is_empty())
    }

    pub fn model_catalog_payload(&self) -> Value {
        let models = self
            .model_catalog
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_default();
        json!({
            "runtime": DSH_RUNTIME,
            "runtimeId": self.runtime_id,
            "revision": 1,
            "models": models,
        })
    }

    /// Scan local DSH session logs with a per-file mtime/size cache.
    pub fn scan(&self) -> DshScanResult {
        let archived = load_archived_ids(&self.home);
        let files = session_log_files(&self.home);
        let previous = self.scan_cache.lock().unwrap().clone();
        let mut new_cache = HashMap::with_capacity(files.len());
        let mut result = DshScanResult::default();
        for path in files {
            let Ok(metadata) = std::fs::metadata(&path) else {
                continue;
            };
            let len = metadata.len();
            let mtime_ns = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let mut entry = match previous.get(&path) {
                Some(cached) if cached.len == len && cached.mtime_ns == mtime_ns => cached.clone(),
                _ => parse_cached_log(&path, len, mtime_ns, &archived),
            };
            if let Some(header) = entry.header.clone() {
                if header.origin.as_deref() != Some("subagent")
                    && !archived.contains(&header.id)
                    && entry.summary.is_none()
                {
                    match parse_summary_from_path(&path) {
                        Some(summary) => entry.summary = Some(summary),
                        None => entry.header = None,
                    }
                }
            }
            if let Some(header) = &entry.header {
                if header.origin.as_deref() != Some("subagent") {
                    if archived.contains(&header.id) {
                        result.archived.push(DshArchivedSummary {
                            external_id: header.id.clone(),
                            cwd: header.cwd.clone(),
                            created_at_ms: header.created_at_ms,
                            last_activity_ms: entry
                                .summary
                                .as_ref()
                                .map(|summary| summary.last_activity_ms)
                                .filter(|value| *value > 0)
                                .unwrap_or(header.created_at_ms),
                        });
                    } else if let Some(summary) = &entry.summary {
                        if summary.has_user_message {
                            let last_activity_ms = if summary.last_activity_ms > 0 {
                                summary.last_activity_ms
                            } else {
                                header.created_at_ms
                            };
                            result.visible.push(DshSessionSummary {
                                external_id: header.id.clone(),
                                cwd: header.cwd.clone(),
                                title: summary.title.clone(),
                                created_at_ms: header.created_at_ms,
                                last_activity_ms,
                                origin: header.origin.clone(),
                                log_path: path.clone(),
                                fingerprint: format!("{len}:{mtime_ns}"),
                            });
                        }
                    }
                }
            }
            new_cache.insert(path, entry);
        }
        *self.scan_cache.lock().unwrap() = new_cache;
        result.visible.sort_by(|left, right| {
            right
                .created_at_ms
                .cmp(&left.created_at_ms)
                .then(left.external_id.cmp(&right.external_id))
        });
        result
            .archived
            .sort_by(|left, right| left.external_id.cmp(&right.external_id));
        result
    }
}

/// Keeps an ACP operation counted for the whole time it owns the client.
pub struct DshOpGuard {
    state: Arc<DshState>,
}

impl Drop for DshOpGuard {
    fn drop(&mut self) {
        self.state.acp_ops.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Whether the idle reaper may terminate the DSH ACP child.
pub fn idle_shutdown_allowed(
    expected_epoch: u64,
    current_epoch: u64,
    active_ops: usize,
    inflight_prompts: usize,
) -> bool {
    expected_epoch == current_epoch && active_ops == 0 && inflight_prompts == 0
}

// ---------------------------------------------------------------------------
// Local session log scanning and parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct DshSessionSummary {
    pub external_id: String,
    pub cwd: Option<String>,
    pub title: Option<String>,
    pub created_at_ms: i64,
    pub last_activity_ms: i64,
    pub origin: Option<String>,
    pub log_path: PathBuf,
    pub fingerprint: String,
}

/// Stable fingerprint of a visible session's meta payload. Deliberately
/// excludes `metadata.sync.changed`, which flips with every history resync.
pub fn meta_marker(session: &DshSessionSummary) -> String {
    format!(
        "title={:?}|cwd={:?}|orderingTime={}|lastActivityAt={}|origin={:?}|log={}",
        session.title,
        session.cwd,
        session.created_at_ms,
        session.last_activity_ms,
        session.origin,
        session.fingerprint,
    )
}

#[derive(Debug, Clone)]
pub struct DshArchivedSummary {
    pub external_id: String,
    pub cwd: Option<String>,
    pub created_at_ms: i64,
    pub last_activity_ms: i64,
}

#[derive(Debug, Default)]
pub struct DshScanResult {
    pub visible: Vec<DshSessionSummary>,
    pub archived: Vec<DshArchivedSummary>,
}

#[derive(Debug, Clone)]
struct LogHeader {
    id: String,
    cwd: Option<String>,
    created_at_ms: i64,
    origin: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct ParsedSummary {
    title: Option<String>,
    last_activity_ms: i64,
    has_user_message: bool,
}

#[derive(Debug, Clone)]
struct CachedLog {
    len: u64,
    mtime_ns: u128,
    header: Option<LogHeader>,
    summary: Option<ParsedSummary>,
}

fn is_session_log_file(name: &str) -> bool {
    name.starts_with("session.v") && name.ends_with(".jsonl.zstd")
}

fn collect_log_files(dir: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            collect_log_files(&path, depth + 1, files);
        } else if file_type.is_file()
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(is_session_log_file)
        {
            files.push(path);
        }
    }
}

pub fn session_log_files(home: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_log_files(&home.join("sessions"), 0, &mut files);
    files.sort();
    files
}

pub fn load_archived_ids(home: &Path) -> HashSet<String> {
    let mut archived = HashSet::new();
    if let Ok(text) = std::fs::read_to_string(home.join("storages/workspace.json")) {
        if let Ok(value) = serde_json::from_str::<Value>(&text) {
            if let Some(items) = value
                .pointer("/global/archivedSessionIds")
                .and_then(Value::as_array)
            {
                for item in items {
                    if let Some(id) = item.as_str().filter(|value| !value.is_empty()) {
                        archived.insert(id.to_string());
                    }
                }
            }
        }
    }
    if let Ok(entries) = std::fs::read_dir(home.join("session-archive")) {
        for entry in entries.flatten() {
            if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
                if let Some(name) = entry.file_name().to_str() {
                    archived.insert(name.to_string());
                }
            }
        }
    }
    archived
}

fn parse_header_line(header_line: &str) -> Option<LogHeader> {
    let header: Value = serde_json::from_str(header_line.trim()).ok()?;
    if header.get("type").and_then(Value::as_str) != Some("session") {
        return None;
    }
    let id = header
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())?
        .to_string();
    Some(LogHeader {
        id,
        cwd: header
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
        created_at_ms: header.get("createdAt").and_then(Value::as_i64).unwrap_or(0),
        origin: header
            .get("origin")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string),
    })
}

fn parse_summary_events(reader: &mut impl BufRead) -> Option<ParsedSummary> {
    let mut summary = ParsedSummary::default();
    let mut last_time = 0i64;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => return None,
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(event) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if let Some(time) = event.get("time").and_then(Value::as_i64) {
            if time > 0 {
                last_time = time;
            }
        }
        match event.get("type").and_then(Value::as_str).unwrap_or("") {
            "session/title" => {
                if let Some(title) = event
                    .pointer("/data/title")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                {
                    summary.title = Some(title.to_string());
                }
            }
            "user/message"
                if event.pointer("/data/source/kind").and_then(Value::as_str) == Some("user") =>
            {
                summary.has_user_message = true;
            }
            _ => {}
        }
    }
    summary.last_activity_ms = last_time;
    Some(summary)
}

fn parse_cached_log(
    path: &Path,
    len: u64,
    mtime_ns: u128,
    archived: &HashSet<String>,
) -> CachedLog {
    let invalid = CachedLog {
        len,
        mtime_ns,
        header: None,
        summary: None,
    };
    let Ok(file) = File::open(path) else {
        return invalid;
    };
    let Ok(decoder) = zstd::stream::read::Decoder::new(file) else {
        return invalid;
    };
    let mut reader = BufReader::new(decoder);
    let mut header_line = String::new();
    match reader.read_line(&mut header_line) {
        Ok(count) if count > 0 => {}
        _ => return invalid,
    }
    let Some(header) = parse_header_line(&header_line) else {
        return invalid;
    };
    if header.origin.as_deref() == Some("subagent") || archived.contains(&header.id) {
        return CachedLog {
            len,
            mtime_ns,
            header: Some(header),
            summary: None,
        };
    }
    let Some(summary) = parse_summary_events(&mut reader) else {
        return invalid;
    };
    CachedLog {
        len,
        mtime_ns,
        header: Some(header),
        summary: Some(summary),
    }
}

fn parse_summary_from_path(path: &Path) -> Option<ParsedSummary> {
    let file = File::open(path).ok()?;
    let decoder = zstd::stream::read::Decoder::new(file).ok()?;
    let mut reader = BufReader::new(decoder);
    let mut header_line = String::new();
    if reader.read_line(&mut header_line).ok()? == 0 {
        return None;
    }
    parse_header_line(&header_line)?;
    parse_summary_events(&mut reader)
}

/// Project one persisted session log into Server timeline items.
pub fn project_history(
    external_id: &str,
    platform_id: &str,
    log_path: &Path,
) -> Result<Vec<Value>, String> {
    Ok(project_history_from(external_id, platform_id, log_path, 0, 0)?.items)
}

/// Result of projecting a session log from a saved event cursor.
pub struct ProjectedHistory {
    /// Items produced by this pass (all items when `start_event` is 0).
    pub items: Vec<Value>,
    /// Number of log events consumed, including the header line.
    pub next_event: u64,
    /// Highest `orderSeq` produced so far.
    pub max_order: i64,
}

/// Project persisted log events starting at `start_event`, resuming the
/// `orderSeq` sequence at `base_order`. Reading and decompression start from
/// the beginning (the log is a single zstd frame) but the projection work
/// only touches events from `start_event` on, so a long session that gained
/// one reply does not re-hash or re-build its entire history.
pub fn project_history_from(
    external_id: &str,
    platform_id: &str,
    log_path: &Path,
    start_event: u64,
    base_order: i64,
) -> Result<ProjectedHistory, String> {
    let file = File::open(log_path).map_err(|error| error.to_string())?;
    let decoder = zstd::stream::read::Decoder::new(file).map_err(|error| error.to_string())?;
    let mut reader = BufReader::new(decoder);
    let mut header_line = String::new();
    if reader
        .read_line(&mut header_line)
        .map_err(|error| error.to_string())?
        == 0
    {
        return Err("DSH session log is empty".to_string());
    }
    let header: Value =
        serde_json::from_str(header_line.trim()).map_err(|error| error.to_string())?;
    let created_ms = header.get("createdAt").and_then(Value::as_i64).unwrap_or(0);
    let mut items: Vec<Value> = Vec::new();
    let mut next_order = base_order;
    let mut event_index: u64 = 1;
    let mut turn_start: Option<i64> = None;
    let mut step_starts: HashMap<(i64, i64), i64> = HashMap::new();
    loop {
        let mut line = String::new();
        let count = reader
            .read_line(&mut line)
            .map_err(|error| error.to_string())?;
        if count == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(event) = serde_json::from_str::<Value>(trimmed) else {
            event_index += 1;
            continue;
        };
        if event_index < start_event {
            // Only the small amount of cross-boundary state used by later
            // events is carried forward; items and hashes are skipped.
            let event_type = event.get("type").and_then(Value::as_str).unwrap_or("");
            let seq = event.get("seq").and_then(Value::as_i64).unwrap_or(-1);
            match event_type {
                "turn/start" => {
                    if seq >= 0 {
                        turn_start = Some(seq);
                    }
                }
                "step/start" => {
                    let turn = event
                        .pointer("/data/turn")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let step = event
                        .pointer("/data/step")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    if seq >= 0 {
                        step_starts.insert((turn, step), seq);
                    }
                }
                _ => {}
            }
            event_index += 1;
            continue;
        }
        let event_type = event.get("type").and_then(Value::as_str).unwrap_or("");
        let seq = event.get("seq").and_then(Value::as_i64).unwrap_or(-1);
        let time = event
            .get("time")
            .and_then(Value::as_i64)
            .unwrap_or(created_ms);
        let time_iso = millis_iso(time).or_else(|| millis_iso(created_ms));
        match event_type {
            "turn/start" => {
                if seq >= 0 {
                    turn_start = Some(seq);
                }
            }
            "step/start" => {
                let turn = event
                    .pointer("/data/turn")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let step = event
                    .pointer("/data/step")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                if seq >= 0 {
                    step_starts.insert((turn, step), seq);
                }
            }
            "user/message" => {
                if event.pointer("/data/source/kind").and_then(Value::as_str) != Some("user") {
                    event_index += 1;
                    continue;
                }
                let message_id = event
                    .pointer("/data/id")
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("seq{seq}"));
                let message_source = event
                    .pointer("/data/source")
                    .cloned()
                    .unwrap_or(Value::Null);
                let Some(blocks) = event.pointer("/data/content").and_then(Value::as_array) else {
                    event_index += 1;
                    continue;
                };
                for (index, block) in blocks.iter().enumerate() {
                    if block.get("type").and_then(Value::as_str) != Some("text") {
                        continue;
                    }
                    let Some(text) = block.get("text").and_then(Value::as_str) else {
                        continue;
                    };
                    if text.is_empty() {
                        continue;
                    }
                    let key = format!("{message_id}:{index}");
                    next_order += 1;
                    let source = json!({
                        "runtime": DSH_RUNTIME,
                        "sessionId": external_id,
                        "itemId": key,
                        "itemType": "user/message",
                        "seq": seq,
                        "lastSeq": seq,
                        "time": time,
                        "messageSource": message_source,
                    });
                    items.push(build_item(
                        external_id,
                        platform_id,
                        &key,
                        "message",
                        "done",
                        Some("user"),
                        json!({"kind": "markdown", "format": "markdown", "text": text}),
                        source,
                        next_order,
                        seq + 1,
                        time_iso.as_deref(),
                    ));
                }
            }
            "assistant/message" => {
                let turn = event
                    .pointer("/data/turn")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let step = event
                    .pointer("/data/step")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                let step_key = step_starts
                    .get(&(turn, step))
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| format!("{turn}:{step}"));
                let base = format!("{}:{step_key}", turn_start.unwrap_or(0));
                let interrupted =
                    event.pointer("/data/interrupted").and_then(Value::as_bool) == Some(true);
                let status = if interrupted { "interrupted" } else { "done" };
                let message_id = event
                    .pointer("/data/message/id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let provider = event
                    .pointer("/data/message/source/provider")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let model = event
                    .pointer("/data/message/source/model")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let Some(blocks) = event
                    .pointer("/data/message/content")
                    .and_then(Value::as_array)
                else {
                    event_index += 1;
                    continue;
                };
                for (index, block) in blocks.iter().enumerate() {
                    if block.get("type").and_then(Value::as_str) != Some("text") {
                        continue;
                    }
                    let Some(text) = block.get("text").and_then(Value::as_str) else {
                        continue;
                    };
                    if text.is_empty() {
                        continue;
                    }
                    let key = format!("{base}:{index}");
                    next_order += 1;
                    let source = json!({
                        "runtime": DSH_RUNTIME,
                        "sessionId": external_id,
                        "itemId": key,
                        "itemType": "assistant/message",
                        "seq": seq,
                        "lastSeq": seq,
                        "time": time,
                        "messageId": message_id,
                        "provider": provider,
                        "model": model,
                    });
                    items.push(build_item(
                        external_id,
                        platform_id,
                        &key,
                        "message",
                        status,
                        Some("assistant"),
                        json!({"kind": "markdown", "format": "markdown", "text": text}),
                        source,
                        next_order,
                        seq + 1,
                        time_iso.as_deref(),
                    ));
                }
            }
            _ => {}
        }
        event_index += 1;
    }
    Ok(ProjectedHistory {
        items,
        next_event: event_index,
        max_order: next_order,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_item(
    external_id: &str,
    platform_id: &str,
    business_id: &str,
    item_type: &str,
    status: &str,
    role: Option<&str>,
    content: Value,
    source: Value,
    order_seq: i64,
    revision: i64,
    time_iso: Option<&str>,
) -> Value {
    let hash = content_hash(item_type, status, role, &content);
    let mut item = json!({
        "id": item_id(external_id, "message", business_id),
        "sessionId": platform_id,
        "type": item_type,
        "status": status,
        "role": role,
        "content": content,
        "source": source,
        "orderSeq": order_seq,
        "revision": revision,
        "contentHash": hash,
    });
    if let Some(time) = time_iso {
        item["createdAt"] = json!(time);
        item["updatedAt"] = json!(time);
    }
    item
}

// ---------------------------------------------------------------------------
// ACP configOptions -> model catalog
// ---------------------------------------------------------------------------

fn option_choices(option: &Value) -> Vec<(Option<String>, Option<String>, &Value)> {
    let mut out = Vec::new();
    let Some(entries) = option.get("options").and_then(Value::as_array) else {
        return out;
    };
    for entry in entries {
        if let Some(grouped) = entry.get("options").and_then(Value::as_array) {
            let group_id = entry
                .get("group")
                .and_then(Value::as_str)
                .or_else(|| entry.get("id").and_then(Value::as_str))
                .map(str::to_string);
            let group_name = entry
                .get("name")
                .and_then(Value::as_str)
                .or(group_id.as_deref())
                .map(str::to_string);
            for choice in grouped {
                out.push((group_id.clone(), group_name.clone(), choice));
            }
        } else {
            out.push((None, None, entry));
        }
    }
    out
}

fn choice_value(choice: &Value) -> Option<&str> {
    choice.get("value").and_then(Value::as_str)
}

fn choice_name<'a>(choice: &'a Value, value: &'a str) -> &'a str {
    choice
        .get("name")
        .or_else(|| choice.get("displayName"))
        .and_then(Value::as_str)
        .filter(|name| !name.is_empty())
        .unwrap_or(value)
}

pub fn models_from_config_options(options: &[Value]) -> Vec<Value> {
    let Some(model_option) = options.iter().find(|option| {
        option.get("id").and_then(Value::as_str) == Some("model")
            || option.get("category").and_then(Value::as_str) == Some("model")
    }) else {
        return Vec::new();
    };
    let current_model = model_option
        .get("currentValue")
        .and_then(Value::as_str)
        .unwrap_or("");
    let reasoning_items: Vec<Value> = options
        .iter()
        .find(|option| {
            option.get("id").and_then(Value::as_str) == Some("reasoning_effort")
                || option.get("category").and_then(Value::as_str) == Some("thought_level")
        })
        .map(|option| {
            let current = option
                .get("currentValue")
                .and_then(Value::as_str)
                .unwrap_or("");
            option_choices(option)
                .into_iter()
                .filter_map(|(_, _, choice)| {
                    let value = choice_value(choice)?;
                    Some(json!({
                        "id": value,
                        "displayName": choice_name(choice, value),
                        "selectionId": value,
                        "description": choice.get("description").cloned().unwrap_or(Value::Null),
                        "default": value == current,
                        "metadata": {"enabled": true, "source": "dsh.acp.configOptions"},
                    }))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut models = Vec::new();
    for (group_id, group_name, choice) in option_choices(model_option) {
        let Some(value) = choice_value(choice).filter(|value| !value.is_empty()) else {
            continue;
        };
        let group = match (&group_id, &group_name) {
            (Some(id), Some(name)) => json!({"id": id, "displayName": name}),
            _ => Value::Null,
        };
        models.push(json!({
            "id": value,
            "displayName": choice_name(choice, value),
            "selectionId": value,
            "description": choice.get("description").cloned().unwrap_or(Value::Null),
            "default": value == current_model,
            "reasoningItems": reasoning_items,
            "group": group,
            "metadata": {"enabled": true, "source": "dsh.acp.configOptions"},
        }));
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write_log(home: &Path, workspace: &str, directory: &str, lines: &[Value]) {
        let dir = home.join("sessions").join(workspace).join(directory);
        std::fs::create_dir_all(&dir).unwrap();
        let mut text = String::new();
        for line in lines {
            text.push_str(&serde_json::to_string(line).unwrap());
            text.push('\n');
        }
        let compressed = zstd::stream::encode_all(text.as_bytes(), 0).unwrap();
        std::fs::write(dir.join("session.v4.jsonl.zstd"), compressed).unwrap();
    }

    fn visible_fixture(home: &Path) {
        write_log(
            home,
            "ws",
            "session-visible",
            &[
                json!({"type": "session", "version": 4, "id": "session-visible", "cwd": "/work/project", "createdAt": 1_000}),
                json!({"type": "turn/start", "seq": 5, "time": 1_100, "data": {"turn": 1}}),
                json!({"type": "user/message", "seq": 8, "time": 1_200, "data": {"id": "msg-1", "content": [{"type": "text", "text": "你好"}], "source": {"kind": "user"}}}),
                json!({"type": "user/message", "seq": 9, "time": 1_201, "data": {"id": "msg-note", "content": [{"type": "text", "text": "system note"}], "source": {"kind": "plugin:fast-mode"}}}),
                json!({"type": "session/title", "seq": 12, "time": 1_300, "data": {"title": "你好"}}),
                json!({"type": "step/start", "seq": 13, "time": 1_310, "data": {"turn": 1, "step": 1}}),
                json!({"type": "assistant/message", "seq": 20, "time": 1_400, "data": {"turn": 1, "step": 1, "message": {"id": "assistant-1", "role": "assistant", "content": [{"type": "reasoning", "text": "think"}, {"type": "text", "text": "收到"}, {"type": "text", "text": "第二段"}], "source": {"provider": "deepseek", "model": "v4"}}}}),
                json!({"type": "turn/end", "seq": 22, "time": 1_500, "data": {"turn": 1, "reason": {"kind": "completed"}}}),
            ],
        );
    }

    #[test]
    fn platform_session_id_matches_legacy_rule() {
        assert_eq!(
            session_namespace("conn_1", "dsh", Path::new("/tmp/home")),
            "conn_1"
        );
        assert_eq!(
            platform_session_id("conn_1", "session-abc"),
            "sess_dsh_43acee4941a17270efecdb4f"
        );
        assert_eq!(
            platform_session_id(
                "conn_-hxrAnWXxP_t9w",
                "session-608cda82-47a3-437b-8124-d283e6a97186"
            ),
            "sess_dsh_b33e58427427c9362c666b72"
        );
        let prefixed = format!("aa_{}_platform-1", &sha256_hex("conn_1")[..16]);
        assert_eq!(platform_session_id("conn_1", &prefixed), "platform-1");
    }

    #[test]
    fn dsh_home_and_launch_probe() {
        let home = dsh_home(&json!({"dshHome": "~/custom-dsh"}));
        assert!(home.ends_with("custom-dsh"));
        assert_eq!(session_namespace("conn-x", "dsh", &home), "conn-x");

        let directory = tempfile::tempdir().unwrap();
        let executable = directory.path().join("dsh");
        std::fs::write(&executable, "#!/bin/sh\n").unwrap();
        let launch = resolve_launch(&json!({
            "cliPath": executable.to_string_lossy(),
            "cliJsPath": "~/dsh/bin.js",
            "environment": {"EXTRA": "1"}
        }))
        .unwrap();
        assert_eq!(launch.program, executable);
        assert_eq!(launch.args[1..], ["--profile", "acp"]);
        assert!(launch.args[0].ends_with("dsh/bin.js"));
        assert_eq!(
            launch.env.get("ELECTRON_RUN_AS_NODE").map(String::as_str),
            Some("1")
        );
        assert_eq!(launch.env.get("EXTRA").map(String::as_str), Some("1"));
        assert!(launch.env.contains_key("DSH_HOME"));

        let launch = resolve_launch(&json!({"cliPath": executable.to_string_lossy()})).unwrap();
        assert_eq!(launch.args, vec!["--profile", "acp"]);
        assert!(!launch.env.contains_key("ELECTRON_RUN_AS_NODE"));

        let missing = resolve_launch(&json!({"cliPath": "/nonexistent/dsh"})).unwrap_err();
        assert!(missing.contains("not found"));
    }

    #[test]
    fn scan_lists_visible_sessions_and_filters_archived_subagent_and_empty() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path();
        visible_fixture(home);
        write_log(
            home,
            "ws",
            "session-archived",
            &[
                json!({"type": "session", "version": 4, "id": "session-archived", "cwd": "/work", "createdAt": 2_000}),
                json!({"type": "user/message", "seq": 1, "time": 2_100, "data": {"id": "m1", "content": [{"type": "text", "text": "hi"}], "source": {"kind": "user"}}}),
            ],
        );
        write_log(
            home,
            "ws",
            "session-subagent",
            &[
                json!({"type": "session", "version": 4, "id": "session-subagent", "cwd": "/work", "createdAt": 3_000, "origin": "subagent"}),
                json!({"type": "user/message", "seq": 1, "time": 3_100, "data": {"id": "m2", "content": [{"type": "text", "text": "hi"}], "source": {"kind": "user"}}}),
            ],
        );
        write_log(
            home,
            "ws",
            "session-empty",
            &[
                json!({"type": "session", "version": 4, "id": "session-empty", "cwd": "/work", "createdAt": 4_000}),
                json!({"type": "user/message", "seq": 1, "time": 4_100, "data": {"id": "m3", "content": [{"type": "text", "text": "note"}], "source": {"kind": "plugin:fast-mode"}}}),
            ],
        );
        write_log(
            home,
            "ws",
            "session-in-dir-archive",
            &[
                json!({"type": "session", "version": 4, "id": "session-in-dir-archive", "cwd": "/work", "createdAt": 5_000}),
                json!({"type": "user/message", "seq": 1, "time": 5_100, "data": {"id": "m4", "content": [{"type": "text", "text": "hi"}], "source": {"kind": "user"}}}),
            ],
        );
        std::fs::create_dir_all(home.join("session-archive/session-in-dir-archive")).unwrap();
        std::fs::create_dir_all(home.join("storages")).unwrap();
        std::fs::write(
            home.join("storages/workspace.json"),
            serde_json::to_string(&json!({"global": {"archivedSessionIds": ["session-archived"]}}))
                .unwrap(),
        )
        .unwrap();
        // Bad log files must be skipped without failing the scan.
        let bad_dir = home.join("sessions/ws/session-bad");
        std::fs::create_dir_all(&bad_dir).unwrap();
        std::fs::write(bad_dir.join("session.v4.jsonl.zstd"), b"not zstd").unwrap();
        let empty_dir = home.join("sessions/ws/session-empty-file");
        std::fs::create_dir_all(&empty_dir).unwrap();
        std::fs::write(empty_dir.join("session.v4.jsonl.zstd"), b"").unwrap();

        let map_path = home.join("connector/dsh-session-map.json");
        let state = DshState::new(
            "dsh".to_string(),
            "conn_1".to_string(),
            "conn_1".to_string(),
            home.to_path_buf(),
            map_path,
        );
        let scanned = state.scan();
        let visible: Vec<&str> = scanned
            .visible
            .iter()
            .map(|session| session.external_id.as_str())
            .collect();
        assert_eq!(visible, vec!["session-visible"]);
        let archived: Vec<&str> = scanned
            .archived
            .iter()
            .map(|session| session.external_id.as_str())
            .collect();
        assert!(archived.contains(&"session-archived"));
        assert!(archived.contains(&"session-in-dir-archive"));
        assert!(!archived.contains(&"session-subagent"));
        let visible_session = &scanned.visible[0];
        assert_eq!(visible_session.title.as_deref(), Some("你好"));
        assert_eq!(visible_session.cwd.as_deref(), Some("/work/project"));
        assert_eq!(visible_session.last_activity_ms, 1_500);

        // Unarchiving makes the session visible on the next scan.
        std::fs::write(
            home.join("storages/workspace.json"),
            serde_json::to_string(&json!({"global": {"archivedSessionIds": []}})).unwrap(),
        )
        .unwrap();
        std::fs::remove_dir_all(home.join("session-archive/session-in-dir-archive")).unwrap();
        let rescanned = state.scan();
        let visible: Vec<&str> = rescanned
            .visible
            .iter()
            .map(|session| session.external_id.as_str())
            .collect();
        assert!(visible.contains(&"session-archived"));
        assert!(visible.contains(&"session-in-dir-archive"));
    }

    #[test]
    fn visible_meta_markers_dedupe_changes_and_clear_archived_sessions() {
        let directory = tempfile::tempdir().unwrap();
        let state = DshState::new(
            "dsh".to_string(),
            "conn_1".to_string(),
            "conn_1".to_string(),
            directory.path().to_path_buf(),
            directory.path().join("map.json"),
        );
        let session = |id: &str, title: &str, activity: i64| DshSessionSummary {
            external_id: id.to_string(),
            cwd: Some("/work".to_string()),
            title: Some(title.to_string()),
            created_at_ms: 1_000,
            last_activity_ms: activity,
            origin: None,
            log_path: PathBuf::from("/tmp/log"),
            fingerprint: "10:100".to_string(),
        };

        let first =
            state.take_visible_meta_changes(&[session("s1", "a", 100), session("s2", "b", 200)]);
        assert_eq!(first, HashSet::from(["s1".to_string(), "s2".to_string()]));
        let unchanged =
            state.take_visible_meta_changes(&[session("s1", "a", 100), session("s2", "b", 200)]);
        assert!(unchanged.is_empty());

        let changed =
            state.take_visible_meta_changes(&[session("s1", "a", 100), session("s2", "b", 300)]);
        assert_eq!(changed, HashSet::from(["s2".to_string()]));

        // Archived sessions drop out of the cache and are reported again when
        // they become visible once more.
        let archived = state.take_visible_meta_changes(&[session("s1", "a", 100)]);
        assert!(archived.is_empty());
        let restored =
            state.take_visible_meta_changes(&[session("s1", "a", 100), session("s2", "b", 300)]);
        assert_eq!(restored, HashSet::from(["s2".to_string()]));
    }

    #[test]
    fn project_history_is_deterministic_and_only_projects_human_messages() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path();
        visible_fixture(home);
        let path = home.join("sessions/ws/session-visible/session.v4.jsonl.zstd");
        let platform = platform_session_id("conn_1", "session-visible");
        let first = project_history("session-visible", &platform, &path).unwrap();
        let second = project_history("session-visible", &platform, &path).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.len(), 3);

        let user = &first[0];
        assert_eq!(user["role"], json!("user"));
        assert_eq!(user["type"], json!("message"));
        assert_eq!(user["status"], json!("done"));
        assert_eq!(user["content"]["text"], json!("你好"));
        assert_eq!(user["orderSeq"], json!(1));
        assert_eq!(
            user["id"],
            json!(item_id("session-visible", "message", "msg-1:0"))
        );
        assert_eq!(
            user["id"],
            json!("dsh_10a352991e6a71f0519790f79cdfc0d8f2fa6f302e470403586be29ee39fc6be")
        );
        assert!(user["contentHash"].as_str().unwrap().starts_with("sha256:"));
        assert_eq!(user["createdAt"], json!("1970-01-01T00:00:01.200Z"));

        let assistant = &first[1];
        assert_eq!(assistant["role"], json!("assistant"));
        assert_eq!(assistant["content"]["text"], json!("收到"));
        assert_eq!(assistant["orderSeq"], json!(2));
        assert_eq!(assistant["source"]["itemId"], json!("5:13:1"));
        let assistant2 = &first[2];
        assert_eq!(assistant2["content"]["text"], json!("第二段"));
        assert_eq!(assistant2["source"]["itemId"], json!("5:13:2"));
        assert!(first
            .iter()
            .all(|item| item["content"]["text"] != json!("system note")));
        assert!(first
            .iter()
            .all(|item| item["content"]["text"] != json!("think")));

        // Incremental projection from a saved cursor yields exactly the
        // suffix of items a full projection would produce.
        let full = project_history_from("session-visible", &platform, &path, 0, 0).unwrap();
        assert_eq!(full.items, first);
        assert_eq!(full.next_event, 8);
        let tail = project_history_from("session-visible", &platform, &path, 6, 1).unwrap();
        assert_eq!(tail.next_event, 8);
        assert_eq!(tail.items.len(), 2);
        assert_eq!(tail.items[0]["orderSeq"], json!(2));
        assert_eq!(tail.items[0]["content"]["text"], json!("收到"));
        assert_eq!(tail.items[1]["orderSeq"], json!(3));
        assert_eq!(tail.max_order, 3);
        // Cursor past the end produces no new items.
        let beyond = project_history_from("session-visible", &platform, &path, 99, 3).unwrap();
        assert!(beyond.items.is_empty());
        assert_eq!(beyond.max_order, 3);
    }

    #[test]
    fn session_map_persists_and_falls_back_to_legacy_hash() {
        let directory = tempfile::tempdir().unwrap();
        let map_path = directory.path().join("connector/dsh-session-map.json");
        let state = DshState::new(
            "dsh".to_string(),
            "conn_1".to_string(),
            "conn_1".to_string(),
            directory.path().to_path_buf(),
            map_path.clone(),
        );
        assert_eq!(
            state.lookup_platform_id("session-abc"),
            "sess_dsh_43acee4941a17270efecdb4f"
        );
        state.record_platform_id("session-new", "custom-platform-id");
        assert_eq!(
            state.lookup_platform_id("session-new"),
            "custom-platform-id"
        );
        let resolved =
            state.ensure_platform_ids(&["session-abc".to_string(), "session-new".to_string()]);
        assert_eq!(resolved["session-abc"], "sess_dsh_43acee4941a17270efecdb4f");
        assert_eq!(resolved["session-new"], "custom-platform-id");

        let reloaded = DshState::new(
            "dsh".to_string(),
            "conn_1".to_string(),
            "conn_1".to_string(),
            directory.path().to_path_buf(),
            map_path,
        );
        assert_eq!(
            reloaded.lookup_platform_id("session-new"),
            "custom-platform-id"
        );
        assert_eq!(
            reloaded.lookup_platform_id("session-abc"),
            "sess_dsh_43acee4941a17270efecdb4f"
        );
    }

    #[test]
    fn model_catalog_maps_acp_config_options() {
        let options = vec![
            json!({
                "id": "model",
                "name": "Model",
                "category": "model",
                "type": "select",
                "currentValue": "p2/m2",
                "options": [
                    {"group": "p1", "name": "Provider 1", "options": [{"value": "p1/m1", "name": "Model 1"}]},
                    {"group": "p2", "name": "Provider 2", "options": [{"value": "p2/m2", "name": "Model 2"}]}
                ]
            }),
            json!({
                "id": "reasoning_effort",
                "name": "Reasoning effort",
                "category": "thought_level",
                "type": "select",
                "currentValue": "high",
                "options": [
                    {"value": "", "name": "Provider default"},
                    {"value": "high", "name": "High"}
                ]
            }),
        ];
        let models = models_from_config_options(&options);
        assert_eq!(models.len(), 2);
        assert_eq!(models[1]["id"], json!("p2/m2"));
        assert_eq!(models[1]["displayName"], json!("Model 2"));
        assert_eq!(models[1]["default"], json!(true));
        assert_eq!(
            models[1]["group"],
            json!({"id": "p2", "displayName": "Provider 2"})
        );
        assert_eq!(models[1]["reasoningItems"].as_array().unwrap().len(), 2);
        assert_eq!(models[1]["reasoningItems"][1]["default"], json!(true));
        assert!(models_from_config_options(&[]).is_empty());
        assert!(models_from_config_options(&[json!({"id": "other"})]).is_empty());
    }

    #[test]
    fn model_catalog_cache_handles_unknown_state() {
        let directory = tempfile::tempdir().unwrap();
        let state = DshState::new(
            "dsh".to_string(),
            "conn_1".to_string(),
            "conn_1".to_string(),
            directory.path().to_path_buf(),
            directory.path().join("map.json"),
        );
        assert_eq!(state.model_catalog_payload()["models"], json!([]));
        state.update_config_options(&json!([]));
        assert_eq!(state.model_catalog_payload()["models"], json!([]));
    }

    #[test]
    fn idle_shutdown_requires_same_epoch_and_zero_activity() {
        assert!(idle_shutdown_allowed(2, 2, 0, 0));
        assert!(!idle_shutdown_allowed(1, 2, 0, 0));
        assert!(!idle_shutdown_allowed(2, 2, 1, 0));
        assert!(!idle_shutdown_allowed(2, 2, 0, 1));

        let directory = tempfile::tempdir().unwrap();
        let state = std::sync::Arc::new(DshState::new(
            "dsh".to_string(),
            "conn_1".to_string(),
            "conn_1".to_string(),
            directory.path().to_path_buf(),
            directory.path().join("map.json"),
        ));
        let epoch = state.acp_epoch();
        let guard = state.begin_acp_op();
        assert!(state.acp_epoch() > epoch);
        assert_eq!(state.acp_ops(), 1);
        drop(guard);
        assert_eq!(state.acp_ops(), 0);
    }

    #[test]
    fn zstd_fixture_helper_roundtrips() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("log.zstd");
        let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 0).unwrap();
        encoder.write_all(b"{}\n").unwrap();
        let bytes = encoder.finish().unwrap();
        std::fs::write(&path, bytes).unwrap();
        assert!(!std::fs::read(&path).unwrap().is_empty());
    }
}
