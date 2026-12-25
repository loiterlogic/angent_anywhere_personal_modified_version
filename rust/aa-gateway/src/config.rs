//! Shared gateway configuration and credential storage.
//!
//! `~/.agentary/desktop/gateway.json` is the single source of truth shared by
//! the desktop UI, the Android read-only view (through the server) and the
//! gateway itself. Credentials live in `gateway-credentials.json`, readable
//! only by the owning user (0600).

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{GatewayError, GatewayResult};

pub const CHANNELS: [&str; 4] = ["trae", "raccoon", "workbuddy", "workbuddy-global"];
pub const DEFAULT_PORT: u16 = 18832;

pub fn channel_display_name(channel: &str) -> &'static str {
    match channel {
        "trae" => "TRAE",
        "raccoon" => "商汤小浣熊",
        "workbuddy" => "WorkBuddy",
        "workbuddy-global" => "WorkBuddy 国际版",
        _ => "未知渠道",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayPaths {
    pub dir: PathBuf,
    pub config: PathBuf,
    pub credentials: PathBuf,
    pub runtime: PathBuf,
}

impl GatewayPaths {
    pub fn default_paths() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let dir = home.join(".agentary").join("desktop");
        Self {
            config: dir.join("gateway.json"),
            credentials: dir.join("gateway-credentials.json"),
            runtime: dir.join("gateway-runtime.json"),
            dir,
        }
    }

    pub fn ensure_dir(&self) -> GatewayResult<()> {
        fs::create_dir_all(&self.dir)?;
        let _ = fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700));
        Ok(())
    }
}

fn default_version() -> u32 {
    1
}
fn default_port() -> u16 {
    DEFAULT_PORT
}
fn default_max_concurrent() -> u32 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayConfig {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default, alias = "apiKey", rename = "apiKey")]
    pub api_key: String,
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderConfig>,
    #[serde(default)]
    pub limits: Limits,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        let mut providers = BTreeMap::new();
        for channel in CHANNELS {
            providers.insert(channel.to_string(), ProviderConfig::default());
        }
        Self {
            version: default_version(),
            port: default_port(),
            api_key: generate_api_key(),
            providers,
            limits: Limits::default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Limits {
    #[serde(
        default = "default_max_concurrent",
        alias = "maxConcurrentPerAccount",
        rename = "maxConcurrentPerAccount"
    )]
    pub max_concurrent_per_account: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_concurrent_per_account: default_max_concurrent(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProviderConfig {
    #[serde(default, alias = "enabledModels", rename = "enabledModels")]
    pub enabled_models: Vec<String>,
    #[serde(default)]
    pub accounts: Vec<AccountEntry>,
    #[serde(default)]
    pub catalog: Catalog,
}

impl ProviderConfig {
    pub fn has_model(&self, id: &str) -> bool {
        self.enabled_models.iter().any(|item| item == id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Catalog {
    #[serde(default, alias = "fetchedAt", rename = "fetchedAt")]
    pub fetched_at: Option<i64>,
    #[serde(default)]
    pub models: Vec<CatalogModel>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CatalogModel {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub input: Vec<String>,
    #[serde(default)]
    pub reasoning: bool,
    #[serde(default, alias = "contextWindow", rename = "contextWindow")]
    pub context_window: Option<u64>,
    #[serde(default, alias = "maxTokens", rename = "maxTokens")]
    pub max_tokens: Option<u32>,
    /// 该模型所属的上游通道（TRAE 的 `function` 字段）；空则用 provider 默认值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccountEntry {
    pub id: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default, alias = "coolUntil", rename = "coolUntil")]
    pub cool_until: Option<i64>,
    #[serde(default, alias = "coolReason", rename = "coolReason")]
    pub cool_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CredentialStore {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub accounts: Vec<AccountCredential>,
}

impl Default for CredentialStore {
    fn default() -> Self {
        Self {
            version: default_version(),
            accounts: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountCredential {
    pub id: String,
    pub channel: String,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub nickname: String,
    #[serde(default, alias = "expiresAt", rename = "expiresAt")]
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub refreshable: bool,
    /// Provider-native credential blob (TRAE token JSON, WorkBuddy vault JSON,
    /// Raccoon account JSON).
    #[serde(default)]
    pub credential: Value,
}

fn generate_api_key() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut bytes);
    format!("aa-gw-{}", hex::encode(bytes))
}

pub fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> GatewayResult<Option<T>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(serde_json::from_str(&text)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(GatewayError::Io(error.to_string())),
    }
}

pub fn atomic_write_json<T: Serialize>(path: &Path, value: &T, mode: u32) -> GatewayResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(value)?;
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    {
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(mode)
            .open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
    }
    fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
    fs::rename(&tmp, path)?;
    Ok(())
}

impl GatewayConfig {
    pub fn load(paths: &GatewayPaths) -> GatewayResult<Self> {
        let mut config = read_json::<GatewayConfig>(&paths.config)?.unwrap_or_default();
        config.normalize();
        Ok(config)
    }

    pub fn normalize(&mut self) {
        if self.port == 0 {
            self.port = DEFAULT_PORT;
        }
        if self.api_key.trim().is_empty() {
            self.api_key = generate_api_key();
        }
        if self.limits.max_concurrent_per_account == 0 {
            self.limits.max_concurrent_per_account = 2;
        }
        for channel in CHANNELS {
            self.providers.entry(channel.to_string()).or_default();
        }
    }

    pub fn save(&self, paths: &GatewayPaths) -> GatewayResult<()> {
        paths.ensure_dir()?;
        atomic_write_json(&paths.config, self, 0o600)
    }

    pub fn provider(&self, channel: &str) -> Option<&ProviderConfig> {
        self.providers.get(channel)
    }

    /// Whether `channel/model` is enabled (whitelisted). Model ids use the
    /// `channel/model` form required by the P4 plan.
    pub fn is_allowed(&self, full_model: &str) -> bool {
        let Some((channel, model)) = full_model.split_once('/') else {
            return false;
        };
        self.providers
            .get(channel)
            .map(|provider| provider.has_model(model))
            .unwrap_or(false)
    }

    /// `GET /v1/models` view: only whitelisted models, in configured order,
    /// with the display name stripped of any multiplier suffix.
    pub fn visible_models(&self) -> Vec<crate::model::ModelEntry> {
        let mut out = Vec::new();
        for channel in CHANNELS {
            let Some(provider) = self.providers.get(channel) else {
                continue;
            };
            for model_id in &provider.enabled_models {
                let catalog_model = provider.catalog.models.iter().find(|m| m.id == *model_id);
                let (name, input, reasoning) = match catalog_model {
                    Some(m) => (
                        display_name(&m.name, model_id),
                        if m.input.is_empty() {
                            vec!["text".to_string()]
                        } else {
                            m.input.clone()
                        },
                        m.reasoning,
                    ),
                    None => (
                        display_name(model_id, model_id),
                        vec!["text".to_string()],
                        false,
                    ),
                };
                out.push(crate::model::ModelEntry::new(
                    format!("{channel}/{model_id}"),
                    channel,
                    name,
                    input,
                    reasoning,
                ));
            }
        }
        out
    }
}

/// Strip a trailing `· x0.11` style multiplier from a catalog display name.
pub fn display_name(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    let base = if trimmed.is_empty() {
        fallback
    } else {
        trimmed
    };
    let mut out = base.to_string();
    for marker in [" · x", " · 免费", "· x", "·免费"] {
        if let Some(index) = out.find(marker) {
            out = out[..index].trim().to_string();
        }
    }
    if out.is_empty() {
        fallback.to_string()
    } else {
        out
    }
}

impl CredentialStore {
    pub fn load(paths: &GatewayPaths) -> GatewayResult<Self> {
        Ok(read_json::<CredentialStore>(&paths.credentials)?.unwrap_or_default())
    }

    pub fn save(&self, paths: &GatewayPaths) -> GatewayResult<()> {
        paths.ensure_dir()?;
        atomic_write_json(&paths.credentials, self, 0o600)
    }

    pub fn find(&self, id: &str) -> Option<&AccountCredential> {
        self.accounts.iter().find(|a| a.id == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut AccountCredential> {
        self.accounts.iter_mut().find(|a| a.id == id)
    }

    pub fn upsert(&mut self, account: AccountCredential) {
        if let Some(existing) = self.accounts.iter_mut().find(|a| a.id == account.id) {
            *existing = account;
        } else {
            self.accounts.push(account);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_strips_multiplier() {
        assert_eq!(
            display_name("DeepSeek V4.1 · x0.11", "fallback"),
            "DeepSeek V4.1"
        );
        assert_eq!(display_name("Kimi K3 · 免费", "fallback"), "Kimi K3");
        assert_eq!(display_name("", "model-id"), "model-id");
    }

    #[test]
    fn visible_models_only_lists_whitelisted() {
        let mut config = GatewayConfig::default();
        let provider = config.providers.get_mut("trae").unwrap();
        provider.enabled_models = vec!["m1".into()];
        provider.catalog.models.push(CatalogModel {
            id: "m1".into(),
            name: "Model One · x0.5".into(),
            input: vec!["text".into(), "image".into()],
            reasoning: true,
            ..Default::default()
        });
        assert!(config.is_allowed("trae/m1"));
        assert!(!config.is_allowed("trae/m2"));
        assert!(!config.is_allowed("m1"));
        let models = config.visible_models();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "trae/m1");
        assert_eq!(models[0].name, "Model One");
        assert_eq!(models[0].input, vec!["text", "image"]);
        assert!(models[0].reasoning);
    }
}
