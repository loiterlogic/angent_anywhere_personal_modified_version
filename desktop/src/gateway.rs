//! Local model-gateway management for `aa-gateway`.
//!
//! The gateway is a standalone Rust binary (embedded like `aa-connector` and
//! materialized under `~/.agentary/desktop/gateway-bin/<version>/`). Its one
//! owner is the `aa-gateway.service` systemd user unit: the desktop app writes
//! the unit, enables it and drives start/stop/restart through `systemctl`.
//! The unit survives the GUI closing and restarts the process on failure.

use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::gateway_service;
use crate::state::{create_dir_mode, set_mode, VERSION};

const GATEWAY_BIN_EMBED: &[u8] = include_bytes!(env!("AA_GATEWAY_BIN_EMBED_PATH"));
const GATEWAY_BIN_SHA256: &str = env!("AA_GATEWAY_BIN_SHA256");
const GATEWAY_DIR_NAME: &str = "gateway-bin";
const GATEWAY_BIN_NAME: &str = "aa-gateway";
const GATEWAY_LOG: &str = "gateway.log";

fn file_sha256(path: &Path) -> std::io::Result<String> {
    use sha2::{Digest, Sha256};
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Materialize the bundled gateway binary, mirroring `connector::ensure_binary`.
pub fn ensure_binary(root: &Path) -> Result<PathBuf, String> {
    let dir = root.join(GATEWAY_DIR_NAME).join(VERSION);
    create_dir_mode(&dir, 0o700)?;
    let path = dir.join(GATEWAY_BIN_NAME);
    let up_to_date = fs::metadata(&path)
        .map(|meta| meta.len() == GATEWAY_BIN_EMBED.len() as u64)
        .unwrap_or(false)
        && file_sha256(&path)
            .map(|hash| hash == GATEWAY_BIN_SHA256)
            .unwrap_or(false);
    if !up_to_date {
        let tmp = dir.join(format!(".{GATEWAY_BIN_NAME}.tmp-{}", std::process::id()));
        fs::write(&tmp, GATEWAY_BIN_EMBED).map_err(|e| format!("物化 gateway 二进制失败：{e}"))?;
        set_mode(&tmp, 0o755);
        fs::rename(&tmp, &path).map_err(|e| format!("物化 gateway 二进制失败：{e}"))?;
        set_mode(&path, 0o755);
    }
    Ok(path)
}

pub fn config_path(root: &Path) -> PathBuf {
    root.join("gateway.json")
}

pub fn credentials_path(root: &Path) -> PathBuf {
    root.join("gateway-credentials.json")
}

pub fn log_path(root: &Path) -> PathBuf {
    root.join("logs").join(GATEWAY_LOG)
}

pub fn append_log(root: &Path, line: &str) {
    let path = log_path(root);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "[{}] {}", crate::api::iso_now(), line);
    }
}

pub fn read_log_tail(root: &Path, max_lines: usize) -> String {
    let path = log_path(root);
    let Ok(mut file) = fs::File::open(&path) else {
        return String::new();
    };
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    let max_bytes: u64 = 128 * 1024;
    let start = len.saturating_sub(max_bytes);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut buffer = Vec::new();
    if file.read_to_end(&mut buffer).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&buffer);
    let lines: Vec<&str> = text.lines().collect();
    let from = lines.len().saturating_sub(max_lines);
    lines[from..].join("\n")
}

fn read_json_file(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_json_file(path: &Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    fs::write(&tmp, text).map_err(|e| e.to_string())?;
    set_mode(&tmp, 0o600);
    fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct GatewayConfigView {
    pub port: u16,
    pub api_key: String,
}

pub fn load_config(root: &Path) -> Option<GatewayConfigView> {
    let value = read_json_file(&config_path(root))?;
    Some(GatewayConfigView {
        port: value.get("port").and_then(Value::as_u64).unwrap_or(18832) as u16,
        api_key: value
            .get("apiKey")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

pub fn save_config(root: &Path, value: &Value) -> Result<(), String> {
    write_json_file(&config_path(root), value)
}

/// HTTP `GET` against the gateway control surface with the API key.
pub fn http_get(port: u16, api_key: &str, path: &str) -> Result<Value, String> {
    let url = format!("http://127.0.0.1:{port}{path}");
    let request = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(5))
        .build()
        .get(&url)
        .set("Authorization", &format!("Bearer {api_key}"));
    let response = request.call().map_err(|e| e.to_string())?;
    let text = response
        .into_string()
        .map_err(|e| format!("读取网关响应失败：{e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("解析网关响应失败：{e}"))
}

pub fn http_post(port: u16, api_key: &str, path: &str, body: &Value) -> Result<Value, String> {
    let url = format!("http://127.0.0.1:{port}{path}");
    let request = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(120))
        .build()
        .post(&url)
        .set("Authorization", &format!("Bearer {api_key}"))
        .set("Content-Type", "application/json");
    let response = request.send_json(body.clone()).map_err(|e| e.to_string())?;
    let text = response
        .into_string()
        .map_err(|e| format!("读取网关响应失败：{e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("解析网关响应失败：{e}"))
}

pub fn health(port: u16) -> bool {
    let url = format!("http://127.0.0.1:{port}/healthz");
    ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(800))
        .build()
        .get(&url)
        .call()
        .is_ok()
}

#[derive(Clone)]
pub struct GatewaySupervisor {
    root: PathBuf,
}

impl GatewaySupervisor {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn port(&self) -> u16 {
        load_config(&self.root).map(|c| c.port).unwrap_or(18832)
    }

    /// Running means the systemd unit is active and the HTTP surface answers.
    /// The unit is the single owner, so status stays truthful even when the
    /// process was started by systemd and not by this app.
    fn is_running(&self) -> bool {
        gateway_service::is_active() && health(self.port())
    }

    pub fn status(&self) -> Value {
        let active = gateway_service::is_active();
        let port = self.port();
        let readable = active && health(port);
        let state = if active && readable {
            "running"
        } else if active {
            "starting"
        } else {
            "stopped"
        };
        json!({
            "state": state,
            "running": active && readable,
            "pid": if active { gateway_service::main_pid() } else { None },
            "port": port,
            "readable": readable,
            "managedBy": "systemd",
            "unit": gateway_service::UNIT_NAME,
            "logPath": log_path(&self.root).display().to_string(),
        })
    }

    /// Make sure the unit file matches the bundled binary, then start the
    /// unit unless it is already running.
    pub fn ensure_started(&self) -> Result<Value, String> {
        let binary = ensure_binary(&self.root)?;
        let unit_stale = !gateway_service::unit_points_at(&binary);
        if unit_stale {
            gateway_service::install_unit(&binary, &self.root)?;
            gateway_service::daemon_reload()?;
            gateway_service::enable()?;
        }
        if self.is_running() {
            return Ok(self.status());
        }
        gateway_service::start()?;
        let port = self.port();
        for _ in 0..50 {
            if health(port) {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(self.status())
    }

    pub fn start(&self) -> Result<Value, String> {
        self.ensure_started()
    }

    pub fn stop(&self) {
        if gateway_service::is_active() {
            let _ = gateway_service::stop();
        }
        append_log(&self.root, "gateway stopped via systemd");
    }

    pub fn restart(&self) -> Result<Value, String> {
        let binary = ensure_binary(&self.root)?;
        if !gateway_service::unit_points_at(&binary) {
            gateway_service::install_unit(&binary, &self.root)?;
            gateway_service::daemon_reload()?;
            gateway_service::enable()?;
        }
        gateway_service::restart()?;
        let port = self.port();
        for _ in 0..50 {
            if health(port) {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        Ok(self.status())
    }
}

/// JSON view of `gateway.json` for the desktop page. Provider credentials are
/// never included; the API key is surfaced only to the local desktop UI so
/// the DSH/Claude connection snippet can show it.
pub fn config_view(root: &Path) -> Value {
    let config = read_json_file(&config_path(root)).unwrap_or_else(|| json!({}));
    let credentials = read_json_file(&credentials_path(root)).unwrap_or_else(|| json!({}));
    let credential_accounts = credentials
        .get("accounts")
        .and_then(Value::as_array)
        .map(|list| list.len())
        .unwrap_or(0);
    json!({
        "config": config,
        "credentialAccounts": credential_accounts,
        "configPath": config_path(root).display().to_string(),
        "credentialsPath": credentials_path(root).display().to_string(),
    })
}

/// Merge UI-driven edits (whitelist, account order, per-account flags) back
/// into the shared config. Only fields the UI owns are accepted; the API key,
/// port, catalog and credentials are preserved.
pub fn apply_ui_edit(root: &Path, edit: &Value) -> Result<Value, String> {
    let mut config = read_json_file(&config_path(root))
        .ok_or_else(|| "gateway.json 不存在，请先启动网关或运行迁移".to_string())?;
    if let Some(providers) = edit.get("providers").and_then(Value::as_object) {
        let target = config
            .as_object_mut()
            .ok_or_else(|| "gateway.json 格式错误".to_string())?
            .entry("providers".to_string())
            .or_insert_with(|| json!({}));
        if let Some(target_providers) = target.as_object_mut() {
            for (channel, incoming) in providers {
                let provider = target_providers
                    .entry(channel.clone())
                    .or_insert_with(|| json!({"enabledModels": [], "accounts": [], "catalog": {}}));
                if let Some(enabled) = incoming.get("enabledModels").and_then(Value::as_array) {
                    provider["enabledModels"] = Value::Array(
                        enabled
                            .iter()
                            .filter_map(Value::as_str)
                            .map(|s| json!(s))
                            .collect(),
                    );
                }
                if let Some(accounts) = incoming.get("accounts").and_then(Value::as_array) {
                    let existing = provider
                        .get("accounts")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let mut ordered = Vec::new();
                    for account in accounts {
                        let id = account.get("id").and_then(Value::as_str).unwrap_or("");
                        if id.is_empty() {
                            continue;
                        }
                        let mut merged = existing
                            .iter()
                            .find(|a| a.get("id").and_then(Value::as_str) == Some(id))
                            .cloned()
                            .unwrap_or_else(|| json!({"id": id, "nickname": ""}));
                        for key in ["disabled", "coolUntil", "coolReason", "nickname", "region"] {
                            if let Some(value) = account.get(key) {
                                merged[key] = value.clone();
                            }
                        }
                        ordered.push(merged);
                    }
                    provider["accounts"] = Value::Array(ordered);
                }
            }
        }
    }
    save_config(root, &config)?;
    Ok(config_view(root))
}

/// Switch a single model on/off in the shared whitelist.
pub fn set_model_enabled(root: &Path, channel: &str, model: &str, enabled: bool) -> Result<Value, String> {
    let mut config = read_json_file(&config_path(root)).ok_or_else(|| "gateway.json 不存在".to_string())?;
    let providers = config
        .get_mut("providers")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| "gateway.json 缺少 providers".to_string())?;
    let provider = providers
        .entry(channel.to_string())
        .or_insert_with(|| json!({"enabledModels": [], "accounts": [], "catalog": {}}));
    let mut list: Vec<String> = provider
        .get("enabledModels")
        .and_then(Value::as_array)
        .map(|items| items.iter().filter_map(Value::as_str).map(|s| s.to_string()).collect())
        .unwrap_or_default();
    if enabled {
        if !list.iter().any(|m| m == model) {
            list.push(model.to_string());
        }
    } else {
        list.retain(|m| m != model);
    }
    provider["enabledModels"] = Value::Array(list.into_iter().map(Value::String).collect());
    save_config(root, &config)?;
    Ok(config_view(root))
}

/// Reorder accounts for a channel (drag-to-reorder = fallback order).
pub fn reorder_accounts(root: &Path, channel: &str, order: &[String]) -> Result<Value, String> {
    let mut config = read_json_file(&config_path(root)).ok_or_else(|| "gateway.json 不存在".to_string())?;
    let provider = config
        .get_mut("providers")
        .and_then(|p| p.get_mut(channel))
        .ok_or_else(|| format!("未知渠道：{channel}"))?;
    let existing = provider
        .get("accounts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut ordered = Vec::new();
    for id in order {
        if let Some(account) = existing
            .iter()
            .find(|a| a.get("id").and_then(Value::as_str) == Some(id.as_str()))
        {
            ordered.push(account.clone());
        }
    }
    for account in &existing {
        let id = account.get("id").and_then(Value::as_str).unwrap_or("");
        if !order.iter().any(|x| x == id) {
            ordered.push(account.clone());
        }
    }
    provider["accounts"] = Value::Array(ordered);
    save_config(root, &config)?;
    Ok(config_view(root))
}

/// Import a provider-native credential JSON (same export format as the DSH
/// plugins) as a new account for `channel`.
pub fn import_credential(root: &Path, channel: &str, json_text: &str, nickname: Option<&str>) -> Result<Value, String> {
    if !auth_channels().contains(&channel) {
        return Err(format!("未知渠道：{channel}"));
    }
    let raw: Value = serde_json::from_str(json_text).map_err(|e| format!("JSON 解析失败：{e}"))?;
    // 导出的账号文件大多是单元素数组 `[{...}]`（插件/抓包工具导出的格式），
    // 也有直接根对象的。数组这里取第一个对象。
    let value: &Value = match &raw {
        Value::Array(items) => items
            .iter()
            .find(|v| v.is_object())
            .ok_or_else(|| "JSON 里没有账号对象".to_string())?,
        _ => &raw,
    };
    let credential = normalize_imported_credential(channel, value)?;
    let mut store = read_json_file(&credentials_path(root))
        .unwrap_or_else(|| json!({"version": 1, "accounts": []}));
    let id = match channel {
        // 与登录流程（aa-gateway server.rs LoginFlow::WorkBuddy）保持同一套
        // id 派生：`workbuddy-cn-<sha256(uid)[:12]>`，重新登录/再次导入会命中
        // 同一条目而不是再建一个重复账号。
        "workbuddy" | "workbuddy-global" => {
            let prefix = if channel == "workbuddy-global" {
                "workbuddy-global"
            } else {
                "workbuddy-cn"
            };
            let uid = credential.get("uid").and_then(Value::as_str).unwrap_or("");
            let seed = if uid.is_empty() {
                credential.to_string()
            } else {
                uid.to_string()
            };
            format!("{prefix}-{}", &short_hash(&seed)[..12])
        }
        _ => format!(
            "{channel}-{}",
            &short_hash(&format!("{channel}{}", credential))[..12]
        ),
    };
    let display = nickname
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default_imported_name(channel, &credential).unwrap_or_else(|| id.clone()));
    let region = match channel {
        "workbuddy" => json!("cn"),
        "workbuddy-global" => json!("global"),
        _ => json!(null),
    };
    let expires_at = credential.get("expiresAt").cloned().unwrap_or(json!(null));
    let entry = json!({
        "id": id,
        "channel": channel,
        "region": region,
        "nickname": display,
        "expiresAt": expires_at,
        "refreshable": channel_refreshable(channel, &credential),
        "credential": credential,
    });
    let accounts = store
        .get_mut("accounts")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "gateway-credentials.json 格式错误".to_string())?;
    if let Some(existing) = accounts
        .iter_mut()
        .find(|a| a.get("id").and_then(Value::as_str) == Some(id.as_str()))
    {
        *existing = entry;
    } else {
        accounts.push(entry);
    }
    write_json_file(&credentials_path(root), &store)?;
    let mut config = read_json_file(&config_path(root))
        .unwrap_or_else(|| json!({"version": 1, "port": 18832, "providers": {}}));
    let providers = config
        .as_object_mut()
        .ok_or_else(|| "gateway.json 格式错误".to_string())?
        .entry("providers".to_string())
        .or_insert_with(|| json!({}));
    let provider = providers
        .as_object_mut()
        .ok_or_else(|| "gateway.json 格式错误".to_string())?
        .entry(channel.to_string())
        .or_insert_with(|| json!({"enabledModels": [], "accounts": [], "catalog": {}}));
    let accounts = provider
        .as_object_mut()
        .ok_or_else(|| "gateway.json 格式错误".to_string())?
        .entry("accounts".to_string())
        .or_insert_with(|| json!([]));
    if let Some(list) = accounts.as_array_mut() {
        if !list.iter().any(|a| a.get("id").and_then(Value::as_str) == Some(id.as_str())) {
            list.push(json!({"id": id, "nickname": display, "region": region, "disabled": false}));
        }
    }
    save_config(root, &config)?;
    Ok(config_view(root))
}

/// Remove one account from a channel: both the gateway.json account entry and
/// the gateway-credentials.json credential blob.
pub fn remove_account(root: &Path, channel: &str, account_id: &str) -> Result<Value, String> {
    if !auth_channels().contains(&channel) {
        return Err(format!("未知渠道：{channel}"));
    }
    let mut config = read_json_file(&config_path(root))
        .ok_or_else(|| "gateway.json 不存在".to_string())?;
    let provider = config
        .get_mut("providers")
        .and_then(|p| p.get_mut(channel))
        .ok_or_else(|| format!("未知渠道：{channel}"))?;
    let accounts = provider
        .get_mut("accounts")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "gateway.json 缺少 accounts".to_string())?;
    let before = accounts.len();
    accounts.retain(|a| a.get("id").and_then(Value::as_str) != Some(account_id));
    if accounts.len() == before {
        return Err(format!("账号不存在：{account_id}"));
    }
    save_config(root, &config)?;
    let mut store = read_json_file(&credentials_path(root))
        .unwrap_or_else(|| json!({"version": 1, "accounts": []}));
    if let Some(list) = store.get_mut("accounts").and_then(Value::as_array_mut) {
        list.retain(|a| a.get("id").and_then(Value::as_str) != Some(account_id));
    }
    write_json_file(&credentials_path(root), &store)?;
    Ok(config_view(root))
}

fn auth_channels() -> Vec<&'static str> {
    vec![
        "trae",
        "raccoon",
        "workbuddy",
        "workbuddy-global",
        "minimax",
    ]
}

fn short_hash(text: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(text.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn default_imported_name(channel: &str, credential: &Value) -> Option<String> {
    let keys: &[&str] = match channel {
        "trae" => &["nickname", "phone", "email", "uid"],
        "raccoon" => &["nickname", "phone", "user_id"],
        "workbuddy" | "workbuddy-global" => &["nickname", "displayName", "uin"],
        "minimax" => &["nickname", "uid"],
        _ => &[],
    };
    for key in keys {
        if let Some(value) = credential.get(key).and_then(Value::as_str) {
            if !value.trim().is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn channel_refreshable(channel: &str, credential: &Value) -> bool {
    match channel {
        "trae" => credential
            .get("refresh_token")
            .and_then(Value::as_str)
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        "raccoon" => credential
            .get("refresh_token")
            .and_then(Value::as_str)
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        "workbuddy" | "workbuddy-global" => {
            let auth = credential.get("auth").unwrap_or(credential);
            auth.get("refreshToken")
                .and_then(Value::as_str)
                .map(|s| !s.is_empty())
                .unwrap_or(false)
        }
        "minimax" => credential
            .get("refresh_token")
            .and_then(Value::as_str)
            .map(|s| !s.is_empty())
            .unwrap_or(false),
        _ => false,
    }
}

/// Read a string claim out of a JWT payload (no signature check — only used
/// to backfill metadata like `uid`/`nickname`/expiry when the export omitted it).
fn jwt_claim_str(token: &str, key: &str) -> Option<String> {
    use base64::Engine;
    let payload = token.split('.').nth(1)?;
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(payload))
        .ok()?;
    let value: Value = serde_json::from_slice(&decoded).ok()?;
    match value.get(key)? {
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn jwt_claim_exp_ms(token: &str) -> Option<i64> {
    use base64::Engine;
    let payload = token.split('.').nth(1)?;
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(payload))
        .ok()?;
    let value: Value = serde_json::from_slice(&decoded).ok()?;
    value.get("exp").and_then(Value::as_f64).map(|secs| (secs * 1000.0) as i64)
}

fn imported_str(value: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        match value.get(*key) {
            Some(Value::String(s)) if !s.trim().is_empty() => return Some(s.trim().to_string()),
            Some(Value::Number(n)) => return Some(n.to_string()),
            _ => {}
        }
    }
    None
}

/// Accept both the plugin's own export shapes and a bare credential object.
///
/// WorkBuddy exports show up in several shapes:
/// - `{ "auth": { "accessToken": ... }, "account": { "uid": ... } }` (plugin export)
/// - a flat camelCase object (`accessToken` / `refreshToken` / `expiresAt`)
/// - a flat snake_case object (`access_token` / `refresh_token` / `expires_in`)
///   as produced by the CLI/token dumps; `domain` may be empty and the uid is
///   only present as the JWT `sub` claim.
/// All of them are normalized to the flat camelCase shape the provider reads.
fn normalize_imported_credential(channel: &str, value: &Value) -> Result<Value, String> {
    match channel {
        "workbuddy" | "workbuddy-global" => {
            let mut out = serde_json::Map::new();
            let (token_src, account_src): (&Value, Option<&Value>) = if let Some(auth) = value.get("auth") {
                (auth, value.get("account"))
            } else {
                (value, None)
            };
            // accessToken / refreshToken / expiresAt
            let access = imported_str(token_src, &["accessToken", "access_token", "token"])
                .ok_or_else(|| "WorkBuddy 凭据缺少 accessToken".to_string())?;
            out.insert("accessToken".into(), Value::String(access.clone()));
            if let Some(refresh) = imported_str(token_src, &["refreshToken", "refresh_token"]) {
                out.insert("refreshToken".into(), Value::String(refresh));
            }
            let mut expires_at = token_src
                .get("expiresAt")
                .or_else(|| token_src.get("expires_at"))
                .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
            if expires_at.is_none() {
                // Prefer the access token's own `exp` claim (authoritative);
                // the export's `expires_in` is often the refresh-token TTL.
                expires_at = jwt_claim_exp_ms(&access);
            }
            if expires_at.is_none() {
                // `expires_in` is a TTL, not an absolute time: convert using now.
                let ttl = token_src
                    .get("expiresIn")
                    .or_else(|| token_src.get("expires_in"))
                    .and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
                if let Some(secs) = ttl.filter(|s| *s > 0) {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    expires_at = Some(now + secs * 1000);
                }
            }
            if let Some(ms) = expires_at {
                // `expires_in` is seconds; `expires_at` may be seconds or ms.
                let ms = if ms < 1_000_000_000_000 { ms * 1000 } else { ms };
                out.insert("expiresAt".into(), json!(ms));
            }
            // domain: empty in CLI dumps → derive from channel (CN default).
            let domain = imported_str(token_src, &["domain"]).unwrap_or_default();
            let domain = if domain.is_empty() {
                if channel == "workbuddy-global" {
                    "www.workbuddy.ai".to_string()
                } else {
                    "www.codebuddy.cn".to_string()
                }
            } else {
                domain
            };
            out.insert("domain".into(), Value::String(domain));
            // identity fields: top-level, account sub-object, then JWT claims.
            let uid = imported_str(token_src, &["uid", "userId", "user_id"])
                .or_else(|| account_src.and_then(|a| imported_str(a, &["uid", "userId", "user_id"])))
                .or_else(|| out.get("accessToken").and_then(Value::as_str).and_then(|t| jwt_claim_str(t, "sub")));
            if let Some(u) = uid {
                out.insert("uid".into(), Value::String(u));
            }
            if let Some(enterprise) = imported_str(token_src, &["enterpriseId", "enterprise_id"])
                .or_else(|| account_src.and_then(|a| imported_str(a, &["enterpriseId", "enterprise_id"])))
            {
                out.insert("enterpriseId".into(), Value::String(enterprise));
            }
            if let Some(uin) = imported_str(token_src, &["uin"])
                .or_else(|| account_src.and_then(|a| imported_str(a, &["uin"])))
                .or_else(|| out.get("accessToken").and_then(Value::as_str).and_then(|t| jwt_claim_str(t, "uin")))
            {
                out.insert("uin".into(), Value::String(uin));
            }
            // nickname: explicit nickname wins, unless it's just the uid (some
            // CLI dumps copy uid into nickname); phone/preferred_username next.
            let uid_now = out.get("uid").and_then(Value::as_str).unwrap_or("").to_string();
            let explicit_nick = imported_str(token_src, &["nickname", "displayName", "nickName"])
                .or_else(|| account_src.and_then(|a| imported_str(a, &["nickname", "displayName", "nickName"])));
            let phone = imported_str(token_src, &["phone", "phoneNumber", "mobile"])
                .or_else(|| account_src.and_then(|a| imported_str(a, &["phone", "phoneNumber", "mobile"])))
                .or_else(|| out.get("accessToken").and_then(Value::as_str).and_then(|t| jwt_claim_str(t, "preferred_username")));
            let nickname = explicit_nick
                .filter(|n| !n.is_empty() && n != &uid_now)
                .or(phone);
            if let Some(n) = nickname {
                out.insert("nickname".into(), Value::String(n));
            }
            Ok(Value::Object(out))
        }
        "trae" => {
            if value.get("access_token").is_none() {
                return Err("TRAE 凭据缺少 access_token".into());
            }
            Ok(value.clone())
        }
        "raccoon" => {
            if value.get("access_token").is_none() {
                return Err("小浣熊凭据缺少 access_token".into());
            }
            Ok(value.clone())
        }
        "minimax" => {
            if value.get("access_token").is_none() {
                return Err("MiniMax 凭据缺少 access_token".into());
            }
            Ok(value.clone())
        }
        _ => Err(format!("未知渠道：{channel}")),
    }
}

/// Path to the Raccoon (商汤小浣熊) desktop client's plaintext auth file.
/// Mirrors the path the app itself uses on Linux.
fn raccoon_auth_path() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "无法确定 HOME 目录".to_string())?;
    Ok(home
        .join(".config")
        .join("office-raccoon")
        .join("agent")
        .join("config")
        .join("auth.json"))
}

fn raccoon_app_binary() -> Option<PathBuf> {
    // 1) Desktop entry Exec (installed via deb/rpm).
    for entry in [
        "/usr/share/applications/raccoon-ai.desktop",
        "/usr/share/applications/raccoon-work.desktop",
    ] {
        if let Ok(text) = fs::read_to_string(entry) {
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("Exec=") {
                    let mut parts = rest.split_whitespace();
                    if let Some(bin) = parts.next() {
                        let bin = bin.trim_matches('"');
                        let path = PathBuf::from(bin);
                        if path.exists() {
                            return Some(path);
                        }
                    }
                }
            }
        }
    }
    // 2) Known install locations.
    for candidate in [
        "/opt/商汤小浣熊/raccoon-ai",
        "/opt/Raccoon/raccoon-ai",
        "/usr/bin/raccoon-ai",
    ] {
        let path = PathBuf::from(candidate);
        if path.exists() {
            return Some(path);
        }
    }
    None
}

fn raccoon_process_names() -> Vec<&'static str> {
    vec!["raccoon-ai"]
}

fn kill_raccoon() {
    for name in raccoon_process_names() {
        let _ = Command::new("pkill")
            .arg("-f")
            .arg(name)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    thread::sleep(Duration::from_millis(800));
}

/// Switch the Raccoon desktop client to one gateway account: rewrite its
/// plaintext `auth.json` with the account's token set (backing up the old
/// one) and relaunch the app. No SMS re-login is needed because the IAM token
/// is long-lived (~29 days).
///
/// `refresh_token` is written alongside on purpose. The official client's
/// login code drops it for IAM tokens, but an older client build / a stale
/// renderer still calls `/api/web/auth/v1/refresh` with whatever is in the
/// file — that single-use refresh invalidates the whole session (the gateway's
/// copy included). Writing the same pair the gateway holds means that even if
/// the client refreshes, both sides rotate together instead of one side
/// silently killing the other.
pub fn raccoon_switch_account(root: &Path, account_id: &str) -> Result<Value, String> {
    let store = read_json_file(&credentials_path(root))
        .ok_or_else(|| "gateway-credentials.json 不存在".to_string())?;
    let accounts = store
        .get("accounts")
        .and_then(Value::as_array)
        .ok_or_else(|| "gateway-credentials.json 格式错误".to_string())?;
    let entry = accounts
        .iter()
        .find(|a| {
            a.get("channel").and_then(Value::as_str) == Some("raccoon")
                && a.get("id").and_then(Value::as_str) == Some(account_id)
        })
        .ok_or_else(|| format!("小浣熊账号不存在：{account_id}"))?;
    let token = entry
        .pointer("/credential/access_token")
        .and_then(Value::as_str)
        .unwrap_or("");
    if token.is_empty() {
        return Err("该账号缺少 access_token，无法切换".to_string());
    }
    let refresh_token = entry
        .pointer("/credential/refresh_token")
        .and_then(Value::as_str)
        .unwrap_or("");
    let nickname = entry
        .get("nickname")
        .and_then(Value::as_str)
        .unwrap_or(account_id)
        .to_string();
    let auth_path = raccoon_auth_path()?;
    if let Some(parent) = auth_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建小浣熊配置目录失败：{e}"))?;
    }
    if auth_path.exists() {
        let backup = auth_path.with_extension("json.bak-before-switch");
        let _ = fs::copy(&auth_path, &backup);
    }
    let mut payload = json!({
        "access_token": token,
        "office_identity": entry
            .pointer("/credential/office_identity")
            .and_then(Value::as_str)
            .unwrap_or("personal"),
    });
    if !refresh_token.is_empty() {
        payload["refresh_token"] = json!(refresh_token);
    }
    let tmp = auth_path.with_extension(format!("json.tmp-{}", std::process::id()));
    {
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| format!("写入小浣熊登录状态失败：{e}"))?;
        file.write_all(serde_json::to_string_pretty(&payload).unwrap().as_bytes())
            .map_err(|e| format!("写入小浣熊登录状态失败：{e}"))?;
    }
    fs::rename(&tmp, &auth_path).map_err(|e| format!("写入小浣熊登录状态失败：{e}"))?;
    let Some(binary) = raccoon_app_binary() else {
        return Err("找不到小浣熊客户端（raccoon-ai），请确认已安装".to_string());
    };
    kill_raccoon();
    Command::new(&binary)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("启动小浣熊客户端失败：{e}"))?;
    Ok(json!({
        "ok": true,
        "accountId": account_id,
        "nickname": nickname,
        "authPath": auth_path.display().to_string(),
    }))
}

/// Begin a browser/OAuth login for `minimax` through the
/// running gateway. Returns the URL to open; the gateway polls upstream and
/// saves the account on success.
pub fn channel_login_start(root: &Path, channel: &str) -> Result<Value, String> {
    let supervisor = GatewaySupervisor::new(root.to_path_buf());
    supervisor.ensure_started()?;
    let config =
        load_config(root).ok_or_else(|| "网关尚未初始化（gateway.json 不存在）".to_string())?;
    http_post(
        config.port,
        &config.api_key,
        "/control/login/start",
        &json!({ "channel": channel }),
    )
}

pub fn channel_login_status(root: &Path, channel: &str) -> Result<Value, String> {
    let config =
        load_config(root).ok_or_else(|| "网关尚未初始化（gateway.json 不存在）".to_string())?;
    http_get(
        config.port,
        &config.api_key,
        &format!("/control/login/status?channel={channel}"),
    )
}

/// Channels whose browser login goes through the gateway's `/control/login/*`
/// flow: the gateway fetches an OAuth state from upstream, opens the issued
/// authorize URL, polls until the user finishes, and saves the account into
/// the pool. (`workbuddy` / `workbuddy-global` were previously a bare site
/// URL that only opened the product page.)
pub fn is_oauth_login_channel(channel: &str) -> bool {
    matches!(channel, "minimax" | "workbuddy" | "workbuddy-global" | "raccoon")
}

/// Sign-in pages for the browser-login shortcut. The full OAuth callback flow
/// lives in the channel providers; this opens the provider's sign-in page so
/// the user can obtain the credential to paste as JSON.
pub fn login_url(channel: &str) -> Option<&'static str> {
    match channel {
        "trae" => Some("https://www.trae.cn/authorization"),
        "raccoon" => Some("https://xiaohuanxiong.com/login"),
        "minimax" => Some("https://agent.minimax.cn"),
        _ => None,
    }
}

/// Spawn a small browser-open command for a web login URL (best effort).
pub fn open_in_browser(url: &str) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打开浏览器失败：{e}"))
}

/// Refresh a channel's model catalog via the gateway control endpoint.
pub fn refresh_models(root: &Path, channel: &str) -> Result<Value, String> {
    let config =
        load_config(root).ok_or_else(|| "网关尚未初始化（gateway.json 不存在）".to_string())?;
    http_post(
        config.port,
        &config.api_key,
        "/control/refresh-models",
        &json!({ "channel": channel }),
    )
}

/// Live per-account usage from the running gateway (`/control/status`):
/// `inUse` (requests in flight) and `lastUsedAt` (ms). Returns an empty map
/// when the gateway is not answering; callers treat that as "nothing active".
pub fn fetch_live_accounts(root: &Path) -> Value {
    let Some(config) = load_config(root) else {
        return json!({});
    };
    if !health(config.port) {
        return json!({});
    }
    http_get(config.port, &config.api_key, "/control/status")
        .map(|v| v.get("providers").cloned().unwrap_or_else(|| json!({})))
        .unwrap_or_else(|_| json!({}))
}

/// Query remaining credit balances of every gateway account through the
/// running gateway. Starts the gateway first so the refresh path is available.
pub fn fetch_credits(root: &Path) -> Result<Value, String> {
    let supervisor = GatewaySupervisor::new(root.to_path_buf());
    supervisor.ensure_started()?;
    let config =
        load_config(root).ok_or_else(|| "网关尚未初始化（gateway.json 不存在）".to_string())?;
    http_post(
        config.port,
        &config.api_key,
        "/control/credits",
        &json!({}),
    )
}

/// One-click daily check-in for every gateway account through the running gateway.
pub fn run_checkin(root: &Path, channel: Option<&str>) -> Result<Value, String> {
    let supervisor = GatewaySupervisor::new(root.to_path_buf());
    supervisor.ensure_started()?;
    let config =
        load_config(root).ok_or_else(|| "网关尚未初始化（gateway.json 不存在）".to_string())?;
    let body = match channel {
        Some(channel) if !channel.is_empty() => json!({ "channel": channel }),
        _ => json!({}),
    };
    http_post(config.port, &config.api_key, "/control/checkin", &body)
}

/// Probe one account's live availability through the running gateway.
pub fn test_account(root: &Path, channel: &str, account_id: &str) -> Result<Value, String> {
    let supervisor = GatewaySupervisor::new(root.to_path_buf());
    supervisor.ensure_started()?;
    let config =
        load_config(root).ok_or_else(|| "网关尚未初始化（gateway.json 不存在）".to_string())?;
    http_post(
        config.port,
        &config.api_key,
        "/control/test-account",
        &json!({ "channel": channel, "accountId": account_id }),
    )
}

/// Probe every account of one channel through the running gateway.
pub fn test_accounts(root: &Path, channel: &str) -> Result<Value, String> {
    let supervisor = GatewaySupervisor::new(root.to_path_buf());
    supervisor.ensure_started()?;
    let config =
        load_config(root).ok_or_else(|| "网关尚未初始化（gateway.json 不存在）".to_string())?;
    http_post(
        config.port,
        &config.api_key,
        "/control/test-accounts",
        &json!({ "channel": channel }),
    )
}

/// Claude Desktop bridge directory (`~/.local/share/claude-desktop-local-api`).
fn claude_bridge_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".local/share/claude-desktop-local-api"))
}

/// Sync Claude Desktop's model list with the gateway's checked models by
/// running the bridge's `sync-models.mjs`, then restart the bridge unit so the
/// new MODELS block takes effect.
pub fn sync_claude_models(root: &Path) -> Result<Value, String> {
    let supervisor = GatewaySupervisor::new(root.to_path_buf());
    supervisor.ensure_started()?;
    let dir = claude_bridge_dir().ok_or_else(|| "无法定位 HOME".to_string())?;
    let script = dir.join("sync-models.mjs");
    if !script.is_file() {
        return Err(format!("未找到 Claude 同步脚本：{}", script.display()));
    }
    let output = Command::new("node")
        .arg(&script)
        .current_dir(&dir)
        .output()
        .map_err(|e| format!("运行 Claude 同步脚本失败：{e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        return Err(format!(
            "Claude 模型同步失败（{}）：{}",
            output.status,
            if stderr.is_empty() { stdout } else { stderr }
        ));
    }
    let result: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("解析同步结果失败：{e}"))?;
    let restart = Command::new("systemctl")
        .args(["--user", "restart", "claude-desktop-local-api.service"])
        .status();
    let restarted = restart.map(|s| s.success()).unwrap_or(false);
    let mut out = result;
    out["restarted"] = json!(restarted);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_edits_preserve_other_fields() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let config = json!({
            "version": 1,
            "port": 19001,
            "apiKey": "key",
            "providers": {
                "trae": {
                    "enabledModels": ["old"],
                    "accounts": [
                        {"id": "a", "nickname": "A"},
                        {"id": "b", "nickname": "B"}
                    ],
                    "catalog": {"fetchedAt": 1, "models": [{"id": "old"}]}
                }
            }
        });
        save_config(root, &config).unwrap();
        set_model_enabled(root, "trae", "new", true).unwrap();
        set_model_enabled(root, "trae", "old", false).unwrap();
        reorder_accounts(root, "trae", &["b".to_string(), "a".to_string()]).unwrap();
        let after = read_json_file(&config_path(root)).unwrap();
        assert_eq!(after["apiKey"], "key");
        assert_eq!(after["port"], 19001);
        assert_eq!(after["providers"]["trae"]["catalog"]["fetchedAt"], 1);
        assert_eq!(
            after["providers"]["trae"]["enabledModels"],
            json!(["new"])
        );
        assert_eq!(after["providers"]["trae"]["accounts"][0]["id"], "b");
    }

    #[test]
    fn remove_account_drops_config_entry_and_credential() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let config = json!({
            "version": 1,
            "port": 19001,
            "apiKey": "key",
            "providers": {
                "trae": {
                    "enabledModels": [],
                    "accounts": [
                        {"id": "a", "nickname": "A"},
                        {"id": "b", "nickname": "B"}
                    ],
                    "catalog": {"models": []}
                }
            }
        });
        save_config(root, &config).unwrap();
        let credentials = json!({
            "version": 1,
            "accounts": [
                {"id": "a", "channel": "trae", "credential": {"access_token": "ta"}},
                {"id": "b", "channel": "trae", "credential": {"access_token": "tb"}}
            ]
        });
        write_json_file(&credentials_path(root), &credentials).unwrap();
        remove_account(root, "trae", "a").unwrap();
        let after = read_json_file(&config_path(root)).unwrap();
        let ids: Vec<&str> = after["providers"]["trae"]["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec!["b"]);
        let creds = read_json_file(&credentials_path(root)).unwrap();
        let cred_ids: Vec<&str> = creds["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap())
            .collect();
        assert_eq!(cred_ids, vec!["b"]);
        assert!(remove_account(root, "trae", "missing").is_err());
    }

    #[test]
    fn imported_workbuddy_credential_unwraps_auth() {
        let value = json!({
            "auth": {"accessToken": "t", "refreshToken": "r", "expiresAt": 1, "domain": "www.codebuddy.cn"},
            "account": {"uid": "u", "nickname": "N"}
        });
        let normalized = normalize_imported_credential("workbuddy", &value).unwrap();
        assert_eq!(normalized["accessToken"], "t");
        assert_eq!(normalized["uid"], "u");
        assert_eq!(normalized["nickname"], "N");
    }

    fn fake_jwt(claims: Value) -> String {
        use base64::Engine;
        let enc = |v: Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
        format!("{}.{}.sig", enc(json!({"alg": "RS256"})), enc(claims))
    }

    #[test]
    fn import_accepts_array_with_snake_case_and_jwt_identity() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let token = fake_jwt(json!({"sub": "uid-123", "exp": 1_800_000_000i64, "preferred_username": "13450286409"}));
        let refresh = fake_jwt(json!({"sub": "uid-123", "exp": 1_900_000_000i64}));
        let text = json!([{
            "uid": "uid-123",
            "access_token": token,
            "refresh_token": refresh,
            "expires_in": 2419200,
            "domain": "",
            "phone": "13450286409",
            "credits": 2000
        }])
        .to_string();
        import_credential(root, "workbuddy", &text, None).unwrap();
        let store = read_json_file(&credentials_path(root)).unwrap();
        let acct = &store["accounts"][0];
        assert_eq!(acct["channel"], "workbuddy");
        assert_eq!(acct["region"], "cn");
        assert_eq!(acct["nickname"], "13450286409");
        assert_eq!(acct["credential"]["accessToken"], token);
        assert_eq!(acct["credential"]["refreshToken"], refresh);
        assert_eq!(acct["credential"]["domain"], "www.codebuddy.cn");
        assert_eq!(acct["credential"]["uid"], "uid-123");
        // exp claim wins over the export's refresh TTL
        assert_eq!(acct["expiresAt"], json!(1_800_000_000_000i64));
        let cfg = read_json_file(&config_path(root)).unwrap();
        assert_eq!(cfg["providers"]["workbuddy"]["accounts"][0]["region"], "cn");
        let id = acct["id"].as_str().unwrap();
        assert!(id.starts_with("workbuddy-cn-"));
    }
}
