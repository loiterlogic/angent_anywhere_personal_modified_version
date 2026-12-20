use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth::LoginState;
use crate::binding::{read_bound_device, Binding};
use crate::connector::{self, ConnectorSpec};

pub const VERSION: &str = "3.1.0";
pub const DEFAULT_API_BASE_URL: &str = "https://34-180-83-53.sslip.io";
const SERVER_HINT: &str = "请输入有效的 HTTP 或 HTTPS 服务器地址，不要包含账号、密码或页面路径。";

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn set_mode(path: &Path, mode: u32) {
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode));
}

/// Mark inherited fds above stderr close-on-exec in a child `pre_exec` hook.
/// Prevents AppImage FUSE mount fds from leaking into spawned daemon/GUI/Connector processes.
pub fn mark_inherited_cloexec() {
    const CLOSE_RANGE_CLOEXEC: libc::c_uint = 4;
    unsafe {
        libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, CLOSE_RANGE_CLOEXEC);
    }
}

pub fn create_dir_mode(path: &Path, mode: u32) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| format!("创建目录失败 {}：{e}", path.display()))?;
    set_mode(path, mode);
    Ok(())
}

pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        create_dir_mode(parent, 0o700)?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let tmp = path.with_file_name(format!(
        ".{}.tmp-{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("state"),
        std::process::id()
    ));
    fs::write(&tmp, format!("{text}\n"))
        .map_err(|e| format!("写入失败 {}：{e}", path.display()))?;
    set_mode(&tmp, 0o600);
    fs::rename(&tmp, path).map_err(|e| format!("写入失败 {}：{e}", path.display()))?;
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub api_base_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub user_id: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    pub api_base_url: String,
    pub access_token: String,
    pub expires_at: u64,
}

impl Account {
    pub fn display_name(&self) -> String {
        self.display_name
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| self.user_id.clone())
    }

    pub fn expired(&self) -> bool {
        self.expires_at <= now_ms() + 30_000
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorSettings {
    #[serde(default)]
    pub connector_proxy: String,
    #[serde(default = "default_sync_interval")]
    pub sync_interval_seconds: i64,
}

fn default_sync_interval() -> i64 {
    30
}

impl Default for ConnectorSettings {
    fn default() -> Self {
        Self {
            connector_proxy: String::new(),
            sync_interval_seconds: 30,
        }
    }
}

pub fn validate_connector_settings(
    proxy: &str,
    sync_interval_seconds: i64,
) -> Result<ConnectorSettings, String> {
    let proxy = proxy.trim().to_string();
    if !proxy.is_empty() && proxy != "direct" {
        let lower = proxy.to_ascii_lowercase();
        let has_scheme = ["http://", "https://", "socks5://", "socks5h://"]
            .iter()
            .any(|prefix| lower.starts_with(prefix));
        let rest = proxy.split_once("://").map(|x| x.1).unwrap_or("");
        if !has_scheme
            || rest.is_empty()
            || rest.starts_with('/')
            || rest.chars().any(char::is_whitespace)
        {
            return Err("代理地址无效，请填写完整地址，例如 http://127.0.0.1:7890。".into());
        }
    }
    if !(1..=3600).contains(&sync_interval_seconds) {
        return Err("同步间隔必须是 1–3600 之间的整数。".into());
    }
    Ok(ConnectorSettings {
        connector_proxy: proxy,
        sync_interval_seconds,
    })
}

/// Match the old plugin's origin-only server input, including bare hosts and /api/v2.
pub fn normalize_server_origin(value: &str) -> Result<String, String> {
    let input = value.trim();
    if input.is_empty() {
        return Err(SERVER_HINT.into());
    }
    let raw = if input.contains("://") {
        input.to_string()
    } else {
        format!("https://{input}")
    };
    let url = url::Url::parse(&raw).map_err(|_| SERVER_HINT.to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(SERVER_HINT.into());
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(SERVER_HINT.into());
    }
    let path = url.path().trim_end_matches('/');
    if !path.is_empty() && path != "/api/v2" {
        return Err(SERVER_HINT.into());
    }
    let origin = url.origin().ascii_serialization();
    if origin == "null" {
        return Err(SERVER_HINT.into());
    }
    Ok(origin)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    #[serde(default)]
    pub autostart: Option<bool>,
}

pub struct Inner {
    pub settings: Settings,
    pub account: Option<Account>,
    pub binding: Option<Binding>,
    pub connector_settings: ConnectorSettings,
    pub preferences: Preferences,
}

pub struct AppCore {
    pub root: PathBuf,
    pub inner: Mutex<Inner>,
    pub login: Mutex<LoginState>,
    pub login_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

/// Paths remembered for the daemon so it can open the GUI again from the tray.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopPaths {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_image_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gui_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daemon_path: Option<String>,
}

pub fn desktop_paths(root: &Path) -> DesktopPaths {
    read_json(&root.join("desktop.json")).unwrap_or_default()
}

pub fn record_desktop_paths(
    root: &Path,
    app_image: Option<&str>,
    gui: Option<&str>,
    daemon: Option<&str>,
) {
    let mut paths = desktop_paths(root);
    if let Some(value) = app_image.filter(|value| !value.is_empty()) {
        paths.app_image_path = Some(value.to_string());
    }
    if let Some(value) = gui.filter(|value| !value.is_empty()) {
        paths.gui_path = Some(value.to_string());
    }
    if let Some(value) = daemon.filter(|value| !value.is_empty()) {
        paths.daemon_path = Some(value.to_string());
    }
    let _ = write_json(&root.join("desktop.json"), &paths);
}

pub fn log_line(root: &Path, file_name: &str, line: &str) {
    let path = root.join("logs").join(file_name);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) {
        use std::io::Write;
        let _ = writeln!(file, "[{}] {}", crate::api::iso_now(), line);
    }
}

pub fn default_root() -> PathBuf {
    home_dir().join(".agentary").join("desktop")
}

pub fn default_old_root() -> PathBuf {
    home_dir().join(".agentary").join("dsh-bridge-next")
}

/// Idempotent directory setup + one-time migration; safe for both GUI and daemon startup.
pub fn initialize_state(root: &Path, old_root: &Path) -> Result<(), String> {
    create_dir_mode(root, 0o700)?;
    create_dir_mode(&root.join("logs"), 0o700)?;
    migrate_if_needed(root, old_root)?;
    let settings_path = root.join("settings.json");
    if !settings_path.exists() {
        let settings = Settings {
            api_base_url: DEFAULT_API_BASE_URL.to_string(),
        };
        write_json(&settings_path, &settings)?;
    }
    let settings_file = root.join("connector-settings.json");
    if !settings_file.exists() {
        write_json(&settings_file, &ConnectorSettings::default())?;
    }
    Ok(())
}

pub fn load_settings(root: &Path) -> Settings {
    let mut settings = read_json::<Settings>(&root.join("settings.json")).unwrap_or(Settings {
        api_base_url: DEFAULT_API_BASE_URL.to_string(),
    });
    settings.api_base_url = normalize_server_origin(&settings.api_base_url)
        .unwrap_or_else(|_| DEFAULT_API_BASE_URL.to_string());
    settings
}

pub fn load_connector_settings(root: &Path) -> ConnectorSettings {
    read_json::<ConnectorSettings>(&root.join("connector-settings.json"))
        .and_then(|saved| {
            validate_connector_settings(&saved.connector_proxy, saved.sync_interval_seconds).ok()
        })
        .unwrap_or_default()
}

fn copy_missing(src: &Path, dst: &Path, old_root: &Path, new_root: &Path) -> Result<(), String> {
    let meta =
        fs::symlink_metadata(src).map_err(|e| format!("读取迁移源失败 {}：{e}", src.display()))?;
    if meta.is_dir() {
        create_dir_mode(dst, 0o700)?;
        let entries =
            fs::read_dir(src).map_err(|e| format!("读取目录失败 {}：{e}", src.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            copy_missing(
                &entry.path(),
                &dst.join(entry.file_name()),
                old_root,
                new_root,
            )?;
        }
        return Ok(());
    }
    if !meta.is_file() || dst.exists() {
        return Ok(());
    }
    let relative = src.strip_prefix(old_root).unwrap_or(src);
    if relative == Path::new("connector/connector.json") {
        if let Some(mut value) = read_json::<Value>(src) {
            if let Some(object) = value.as_object_mut() {
                let connector_id = object
                    .get("connectorId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let mut state_path = object
                    .get("statePath")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if let Some(current) = state_path.as_deref() {
                    if let Ok(rel) = Path::new(current).strip_prefix(old_root) {
                        state_path = Some(new_root.join(rel).display().to_string());
                    }
                }
                if state_path.is_none() {
                    if let Some(id) = connector_id.as_deref() {
                        state_path = Some(
                            new_root
                                .join("connector")
                                .join(format!("{id}.sqlite3"))
                                .display()
                                .to_string(),
                        );
                    }
                }
                if let Some(path) = state_path {
                    object.insert("statePath".into(), Value::String(path));
                }
                if let Some(Value::String(current)) = object.get("attachmentsRoot").cloned() {
                    if let Ok(rel) = Path::new(&current).strip_prefix(old_root) {
                        object.insert(
                            "attachmentsRoot".into(),
                            Value::String(new_root.join(rel).display().to_string()),
                        );
                    }
                }
            }
            return write_json(dst, &value);
        }
    }
    if let Some(parent) = dst.parent() {
        create_dir_mode(parent, 0o700)?;
    }
    fs::copy(src, dst).map_err(|e| format!("复制失败 {}：{e}", src.display()))?;
    set_mode(dst, 0o600);
    Ok(())
}

/// Copy legacy DSH plugin state once; the old directory is only ever read.
pub fn migrate_if_needed(root: &Path, old_root: &Path) -> Result<(), String> {
    let receipt = root.join("migration.json");
    if receipt.exists() {
        return Ok(());
    }
    if old_root.is_dir() {
        for name in [
            "settings.json",
            "account.json",
            "bindings",
            "connector-settings.json",
            "connector",
            "usage",
        ] {
            let source = old_root.join(name);
            if source.exists() {
                copy_missing(&source, &root.join(name), old_root, root)?;
            }
        }
    }
    write_json(
        &receipt,
        &json!({
            "version": 1,
            "source": old_root.display().to_string(),
            "migratedAt": now_ms(),
        }),
    )
}

impl AppCore {
    pub fn new() -> Result<std::sync::Arc<Self>, String> {
        let root = default_root();
        let old_root = default_old_root();
        initialize_state(&root, &old_root)?;
        let settings = load_settings(&root);

        let mut account = read_json::<Account>(&root.join("account.json"));
        if let Some(current) = &account {
            if current.api_base_url != settings.api_base_url {
                account = None;
            }
        }
        let binding = account
            .as_ref()
            .and_then(|current| read_bound_device(&root, current));
        let connector_settings = load_connector_settings(&root);
        let preferences: Preferences =
            read_json(&root.join("preferences.json")).unwrap_or_default();

        let core = std::sync::Arc::new(Self {
            root,
            inner: Mutex::new(Inner {
                settings,
                account,
                binding,
                connector_settings,
                preferences,
            }),
            login: Mutex::new(LoginState::default()),
            login_task: Mutex::new(None),
        });
        Ok(core)
    }

    pub fn snapshot(&self) -> Value {
        let (settings, account, binding, connector_settings) = {
            let inner = self.inner.lock().unwrap();
            let account = inner.account.as_ref().map(|a| {
                json!({
                    "userId": a.user_id,
                    "displayName": a.display_name(),
                    "email": a.email,
                    "apiBaseUrl": a.api_base_url,
                    "expiresAt": a.expires_at,
                    "expired": a.expired(),
                })
            });
            let binding = inner.binding.as_ref().map(|b| {
                json!({
                    "connectorId": b.connector_id,
                    "name": b.name,
                    "installationId": b.installation_id,
                    "replacesConnectorId": b.replaces_connector_id,
                    "bound": b.is_bound(),
                })
            });
            (
                inner.settings.api_base_url.clone(),
                account,
                binding,
                inner.connector_settings.clone(),
            )
        };
        let login = self.login.lock().unwrap().clone();
        let (connector_status, daemon_running) = crate::ipc::status_with_fallback(&self.root);
        json!({
            "version": VERSION,
            "root": self.root.display().to_string(),
            "apiBaseUrl": settings,
            "account": account,
            "binding": binding,
            "connectorSettings": connector_settings,
            "connector": connector_status,
            "daemonRunning": daemon_running,
            "login": login,
            "autostart": crate::autostart::is_enabled(),
        })
    }

    pub fn write_settings(&self, base: &str) -> Result<(), String> {
        let settings = Settings {
            api_base_url: base.to_string(),
        };
        write_json(&self.root.join("settings.json"), &settings)?;
        self.inner.lock().unwrap().settings = settings;
        Ok(())
    }

    pub fn write_connector_settings(&self, settings: ConnectorSettings) -> Result<(), String> {
        write_json(&self.root.join("connector-settings.json"), &settings)?;
        self.inner.lock().unwrap().connector_settings = settings;
        Ok(())
    }

    pub fn save_account(&self, account: Account) -> Result<(), String> {
        write_json(&self.root.join("account.json"), &account)?;
        self.inner.lock().unwrap().account = Some(account);
        Ok(())
    }

    pub fn clear_account(&self) -> Result<(), String> {
        let path = self.root.join("account.json");
        if path.exists() {
            fs::remove_file(&path).map_err(|e| format!("删除账号状态失败：{e}"))?;
        }
        let mut inner = self.inner.lock().unwrap();
        inner.account = None;
        inner.binding = None;
        Ok(())
    }

    pub fn save_preferences(&self) -> Result<(), String> {
        let preferences = self.inner.lock().unwrap().preferences.clone();
        write_json(&self.root.join("preferences.json"), &preferences)
    }

    pub fn log(&self, line: &str) {
        log_line(&self.root, "desktop.log", line);
    }
}

fn write_connector_config(
    root: &Path,
    api_base_url: &str,
    binding: &Binding,
    settings: &ConnectorSettings,
) -> Result<(String, PathBuf, PathBuf, PathBuf, Option<String>), String> {
    let connector_id = binding
        .connector_id
        .clone()
        .ok_or_else(|| "本机设备缺少 Connector ID。".to_string())?;
    let connector_token = binding
        .connector_token
        .clone()
        .ok_or_else(|| "本机设备缺少 Connector 令牌。".to_string())?;
    let connector_dir = root.join("connector");
    create_dir_mode(&connector_dir, 0o700)?;
    let logs_dir = root.join("logs");
    create_dir_mode(&logs_dir, 0o700)?;
    let state_path = connector_dir.join(format!("{connector_id}.sqlite3"));
    let proxy = if settings.connector_proxy.is_empty() || settings.connector_proxy == "direct" {
        None
    } else {
        Some(settings.connector_proxy.clone())
    };
    let mut config = json!({
        "serverUrl": api_base_url,
        "connectorId": connector_id,
        "connectorToken": connector_token,
        "statePath": state_path.display().to_string(),
        "heartbeatSeconds": 20,
        "reconnectSeconds": 3,
        "syncIntervalSeconds": settings.sync_interval_seconds,
        "syncExistingOnConnect": true,
    });
    if let Some(proxy) = &proxy {
        config["proxy"] = Value::String(proxy.clone());
    }
    let config_path = connector_dir.join("connector.json");
    write_json(&config_path, &config)?;
    Ok((connector_id, config_path, connector_dir, logs_dir, proxy))
}

fn connector_inputs_from_disk(root: &Path) -> Option<(String, Binding, ConnectorSettings)> {
    let settings = load_settings(root);
    let account: Option<Account> = read_json(&root.join("account.json"));
    let account = account?;
    if account.api_base_url != settings.api_base_url {
        return None;
    }
    let binding = read_bound_device(root, &account)?;
    let connector_settings = load_connector_settings(root);
    Some((settings.api_base_url, binding, connector_settings))
}

/// Write `connector/connector.json` from the on-disk credentials without touching the binary.
pub fn write_connector_config_from_disk(root: &Path) -> Result<Option<PathBuf>, String> {
    let Some((api_base_url, binding, settings)) = connector_inputs_from_disk(root) else {
        return Ok(None);
    };
    let (_, config_path, _, _, _) =
        write_connector_config(root, &api_base_url, &binding, &settings)?;
    Ok(Some(config_path))
}

/// Read on-disk state, write connector.json, materialize the binary and build a supervisor spec.
pub fn prepare_connector_from_disk(root: &Path) -> Result<Option<ConnectorSpec>, String> {
    let Some((api_base_url, binding, settings)) = connector_inputs_from_disk(root) else {
        return Ok(None);
    };
    let (connector_id, config_path, connector_dir, logs_dir, proxy) =
        write_connector_config(root, &api_base_url, &binding, &settings)?;
    let bin_path = connector::ensure_binary(root)?;
    Ok(Some(ConnectorSpec {
        connector_id,
        bin_path,
        config_path,
        connector_dir,
        logs_dir,
        proxy,
    }))
}

pub fn prepare_connector_spec(
    root: &Path,
    api_base_url: &str,
    binding: &Binding,
    settings: &ConnectorSettings,
) -> Result<ConnectorSpec, String> {
    let (connector_id, config_path, connector_dir, logs_dir, proxy) =
        write_connector_config(root, api_base_url, binding, settings)?;
    let bin_path = connector::ensure_binary(root)?;
    Ok(ConnectorSpec {
        connector_id,
        bin_path,
        config_path,
        connector_dir,
        logs_dir,
        proxy,
    })
}
