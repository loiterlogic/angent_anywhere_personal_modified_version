//! Shared Codex account management (GUI + daemon).
//!
//! Account store layout is compatible with Codex Switcher `accounts.json`.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::binding::random_uuid;
use crate::state::home_dir;

pub mod oauth;
pub mod usage;

pub use oauth::{
    build_authorize_url, cancel_login, generate_pkce, generate_state, login_manager, login_state,
    save_login_account, start_login, LoginManager, LoginStatus, OAuthTokens, PkceCodes,
};
pub use usage::{
    access_token_needs_refresh, build_http_client, cached_usage_info, codex_process_running,
    fetch_usage_for_account, load_usage_cache, merge_usage_cache_entry, refresh_usage_all,
    remaining_percent, resolve_proxy_url, UsageCache, UsageCacheEntry, UsageInfo,
};

pub const ACCOUNTS_FILE: &str = "codex-accounts.json";
pub const LOCK_FILE: &str = "codex-accounts.lock";
pub const USAGE_CACHE_FILE: &str = "codex-usage-cache.json";
pub const OPENAI_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
pub const OPENAI_ISSUER: &str = "https://auth.openai.com";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountsStore {
    pub version: u32,
    pub accounts: Vec<StoredAccount>,
    pub active_account_id: Option<String>,
    #[serde(default)]
    pub masked_account_ids: Vec<String>,
}

impl Default for AccountsStore {
    fn default() -> Self {
        Self {
            version: 1,
            accounts: Vec::new(),
            active_account_id: None,
            masked_account_ids: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredAccount {
    pub id: String,
    pub name: String,
    pub email: Option<String>,
    pub plan_type: Option<String>,
    #[serde(default)]
    pub subscription_expires_at: Option<DateTime<Utc>>,
    pub auth_mode: AuthMode,
    pub auth_data: AuthData,
    pub created_at: DateTime<Utc>,
    pub last_used_at: Option<DateTime<Utc>>,
}

impl StoredAccount {
    fn resolved_name(
        name: String,
        email: Option<&String>,
        account_id: Option<&String>,
        kind: &str,
    ) -> String {
        if !name.trim().is_empty() {
            return name;
        }
        if let Some(email) = email.filter(|email| !email.trim().is_empty()) {
            return email.clone();
        }
        if let Some(account_id) = account_id.filter(|id| !id.trim().is_empty()) {
            let suffix: String = account_id
                .chars()
                .rev()
                .take(8)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            return format!("{kind} account ({suffix})");
        }
        format!("{kind} account")
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new_chatgpt(
        name: String,
        email: Option<String>,
        plan_type: Option<String>,
        subscription_expires_at: Option<DateTime<Utc>>,
        id_token: String,
        access_token: String,
        refresh_token: String,
        account_id: Option<String>,
    ) -> Self {
        let name = Self::resolved_name(name, email.as_ref(), account_id.as_ref(), "ChatGPT");
        Self {
            id: random_uuid(),
            name,
            email,
            plan_type,
            subscription_expires_at,
            auth_mode: AuthMode::ChatGPT,
            auth_data: AuthData::ChatGPT {
                id_token,
                access_token,
                refresh_token,
                account_id,
            },
            created_at: Utc::now(),
            last_used_at: None,
        }
    }

    pub fn is_chatgpt(&self) -> bool {
        matches!(self.auth_data, AuthData::ChatGPT { .. })
    }

    /// Effective ChatGPT account identity: ID token claims first, then stored field.
    pub fn chatgpt_account_id(&self) -> Option<String> {
        match &self.auth_data {
            AuthData::ChatGPT {
                id_token,
                account_id,
                ..
            } => parse_chatgpt_id_token_claims(id_token)
                .account_id
                .or_else(|| account_id.clone()),
            AuthData::ApiKey { .. } => None,
        }
    }

    pub fn chatgpt_email(&self) -> Option<String> {
        match &self.auth_data {
            AuthData::ChatGPT { id_token, .. } => parse_chatgpt_id_token_claims(id_token)
                .email
                .or_else(|| self.email.clone()),
            AuthData::ApiKey { .. } => self.email.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    ApiKey,
    #[serde(alias = "chat_gpt", alias = "chatgpt", alias = "chat_g_pt")]
    ChatGPT,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthData {
    ApiKey {
        key: String,
    },
    #[serde(alias = "chat_gpt", alias = "chatgpt", alias = "chat_g_pt")]
    ChatGPT {
        id_token: String,
        access_token: String,
        refresh_token: String,
        #[serde(default)]
        account_id: Option<String>,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AuthDotJson {
    #[serde(
        rename = "OPENAI_API_KEY",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub openai_api_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub tokens: Option<TokenData>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub last_refresh: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenData {
    pub id_token: String,
    pub access_token: String,
    pub refresh_token: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub account_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatGptIdTokenClaims {
    pub email: Option<String>,
    pub plan_type: Option<String>,
    pub account_id: Option<String>,
    pub subscription_expires_at: Option<DateTime<Utc>>,
}

pub fn parse_chatgpt_id_token_claims(id_token: &str) -> ChatGptIdTokenClaims {
    let parts: Vec<&str> = id_token.split('.').collect();
    if parts.len() != 3 {
        return ChatGptIdTokenClaims::default();
    }
    let payload = match base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(parts[1]) {
        Ok(bytes) => bytes,
        Err(_) => return ChatGptIdTokenClaims::default(),
    };
    let json: serde_json::Value = match serde_json::from_slice(&payload) {
        Ok(value) => value,
        Err(_) => return ChatGptIdTokenClaims::default(),
    };
    let auth_claims = json.get("https://api.openai.com/auth");
    ChatGptIdTokenClaims {
        email: json.get("email").and_then(|v| v.as_str()).map(String::from),
        plan_type: auth_claims
            .and_then(|auth| auth.get("chatgpt_plan_type"))
            .and_then(|v| v.as_str())
            .map(String::from),
        account_id: auth_claims
            .and_then(|auth| auth.get("chatgpt_account_id"))
            .and_then(|v| v.as_str())
            .map(String::from),
        subscription_expires_at: auth_claims
            .and_then(|auth| auth.get("chatgpt_subscription_active_until"))
            .and_then(|v| v.as_str())
            .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
            .map(|value| value.with_timezone(&Utc)),
    }
}

pub fn accounts_path(root: &Path) -> PathBuf {
    root.join(ACCOUNTS_FILE)
}

pub fn lock_path(root: &Path) -> PathBuf {
    root.join(LOCK_FILE)
}

pub fn usage_cache_path(root: &Path) -> PathBuf {
    root.join(USAGE_CACHE_FILE)
}

pub fn default_codex_home() -> PathBuf {
    if let Ok(value) = std::env::var("CODEX_HOME") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    home_dir().join(".codex")
}

pub fn auth_json_path(codex_home: &Path) -> PathBuf {
    codex_home.join("auth.json")
}

pub fn default_legacy_accounts_path() -> PathBuf {
    home_dir().join(".codex-switcher").join("accounts.json")
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Atomically replace `path` with `content`, creating the parent directory if needed.
/// Files are always written with 0600 permissions via a temporary file + rename.
pub(crate) fn write_secure_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("创建目录失败 {}：{e}", parent.display()))?;
            let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
        }
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{file_name}.tmp-{}-{counter}", std::process::id()));
    let result = (|| -> Result<(), String> {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| format!("写入失败 {}：{e}", path.display()))?;
        file.write_all(content.as_bytes())
            .map_err(|e| format!("写入失败 {}：{e}", path.display()))?;
        let _ = file.sync_all();
        drop(file);
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        fs::rename(&tmp, path).map_err(|e| format!("写入失败 {}：{e}", path.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Cross-process exclusive lock for the account store and Codex auth.json.
pub struct AccountsLock {
    file: File,
}

impl Drop for AccountsLock {
    fn drop(&mut self) {
        unsafe {
            libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

pub fn lock_accounts(root: &Path) -> Result<AccountsLock, String> {
    if !root.exists() {
        fs::create_dir_all(root)
            .map_err(|e| format!("创建账号目录失败 {}：{e}", root.display()))?;
        let _ = fs::set_permissions(root, fs::Permissions::from_mode(0o700));
    }
    let path = lock_path(root);
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .map_err(|e| format!("打开账号库锁文件失败 {}：{e}", path.display()))?;
    loop {
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
        if rc == 0 {
            break;
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(format!("锁定账号库失败：{error}"));
        }
    }
    Ok(AccountsLock { file })
}

pub fn load_store(root: &Path) -> Result<AccountsStore, String> {
    load_store_at(&accounts_path(root))
}

fn load_store_at(path: &Path) -> Result<AccountsStore, String> {
    if !path.exists() {
        return Ok(AccountsStore::default());
    }
    let content = fs::read_to_string(path)
        .map_err(|e| format!("读取 Codex 账号库失败 {}：{e}", path.display()))?;
    serde_json::from_str(&content)
        .map_err(|e| format!("Codex 账号库文件损坏或格式无效 {}：{e}", path.display()))
}

pub fn save_store(root: &Path, store: &AccountsStore) -> Result<(), String> {
    let text =
        serde_json::to_string_pretty(store).map_err(|e| format!("序列化 Codex 账号库失败：{e}"))?;
    write_secure_atomic(&accounts_path(root), &format!("{text}\n"))
}

pub fn read_auth_json(codex_home: &Path) -> Result<Option<AuthDotJson>, String> {
    let path = auth_json_path(codex_home);
    if !path.exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(&path)
        .map_err(|e| format!("读取 Codex auth.json 失败 {}：{e}", path.display()))?;
    serde_json::from_str(&content)
        .map(Some)
        .map_err(|e| format!("Codex auth.json 格式无效 {}：{e}", path.display()))
}

fn read_auth_json_lossy(codex_home: &Path) -> Option<AuthDotJson> {
    read_auth_json(codex_home).ok().flatten()
}

pub fn write_auth_json(codex_home: &Path, auth: &AuthDotJson) -> Result<(), String> {
    let text = serde_json::to_string_pretty(auth)
        .map_err(|e| format!("序列化 Codex auth.json 失败：{e}"))?;
    write_secure_atomic(&auth_json_path(codex_home), &format!("{text}\n"))
}

pub fn auth_dot_json_for_account(account: &StoredAccount) -> Result<AuthDotJson, String> {
    match &account.auth_data {
        AuthData::ApiKey { key } => Ok(AuthDotJson {
            openai_api_key: Some(key.clone()),
            tokens: None,
            last_refresh: None,
        }),
        AuthData::ChatGPT {
            id_token,
            access_token,
            refresh_token,
            account_id,
        } => {
            let derived_id = parse_chatgpt_id_token_claims(id_token).account_id;
            Ok(AuthDotJson {
                openai_api_key: None,
                tokens: Some(TokenData {
                    id_token: id_token.clone(),
                    access_token: access_token.clone(),
                    refresh_token: refresh_token.clone(),
                    account_id: account_id.clone().or(derived_id),
                }),
                last_refresh: Some(Utc::now()),
            })
        }
    }
}

/// One-time migration from `~/.codex-switcher/accounts.json`.
/// Returns `true` when a new store was written.
pub fn migrate_if_needed(root: &Path) -> Result<bool, String> {
    migrate_if_needed_from(root, &default_legacy_accounts_path())
}

pub fn migrate_if_needed_from(root: &Path, legacy_path: &Path) -> Result<bool, String> {
    let _lock = lock_accounts(root)?;
    let own = accounts_path(root);
    if own.exists() {
        return Ok(false);
    }
    if !legacy_path.exists() {
        return Ok(false);
    }
    let content = fs::read_to_string(legacy_path).map_err(|e| {
        format!(
            "读取旧 Codex Switcher 账号文件失败 {}：{e}",
            legacy_path.display()
        )
    })?;
    let legacy: AccountsStore = serde_json::from_str(&content).map_err(|e| {
        format!(
            "旧 Codex Switcher 账号文件格式无效 {}：{e}",
            legacy_path.display()
        )
    })?;
    let accounts: Vec<StoredAccount> = legacy
        .accounts
        .into_iter()
        .filter(|account| account.is_chatgpt())
        .collect();
    let kept_ids: HashSet<String> = accounts.iter().map(|account| account.id.clone()).collect();
    let active_account_id = legacy.active_account_id.filter(|id| kept_ids.contains(id));
    let masked_account_ids = legacy
        .masked_account_ids
        .into_iter()
        .filter(|id| kept_ids.contains(id))
        .collect();
    let store = AccountsStore {
        version: legacy.version.max(1),
        accounts,
        active_account_id,
        masked_account_ids,
    };
    save_store(root, &store)?;
    Ok(true)
}

/// Reconcile the stored active account with `codex_home/auth.json`.
/// Never modifies `auth.json`.
pub fn reconcile_with_auth_json(root: &Path, codex_home: &Path) -> Result<AccountsStore, String> {
    let _lock = lock_accounts(root)?;
    reconcile_locked(root, codex_home)
}

fn reconcile_locked(root: &Path, codex_home: &Path) -> Result<AccountsStore, String> {
    let mut store = load_store(root)?;
    if reconcile_store_with_auth(&mut store, codex_home) {
        save_store(root, &store)?;
    }
    Ok(store)
}

fn clear_active(store: &mut AccountsStore) -> bool {
    store.active_account_id.take().is_some()
}

fn reconcile_store_with_auth(store: &mut AccountsStore, codex_home: &Path) -> bool {
    let Some(auth) = read_auth_json_lossy(codex_home) else {
        return clear_active(store);
    };
    let Some(tokens) = auth.tokens.as_ref() else {
        // API key login or no tokens: clear active, never create or touch auth.json.
        return clear_active(store);
    };
    let claims = parse_chatgpt_id_token_claims(&tokens.id_token);
    let Some(current_account_id) = claims
        .account_id
        .clone()
        .or_else(|| tokens.account_id.clone())
    else {
        return clear_active(store);
    };
    let current_email = claims.email.clone();

    let matched = store.accounts.iter().position(|account| {
        let AuthData::ChatGPT {
            id_token,
            account_id,
            ..
        } = &account.auth_data
        else {
            return false;
        };
        let stored_claims = parse_chatgpt_id_token_claims(id_token);
        let stored_id = stored_claims
            .account_id
            .as_deref()
            .or(account_id.as_deref());
        if stored_id != Some(current_account_id.as_str()) {
            return false;
        }
        let stored_email = stored_claims.email.as_deref().or(account.email.as_deref());
        match (stored_email, current_email.as_deref()) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            _ => true,
        }
    });

    if let Some(index) = matched {
        let mut changed = false;
        let account = &mut store.accounts[index];
        if store.active_account_id.as_deref() != Some(account.id.as_str()) {
            store.active_account_id = Some(account.id.clone());
            changed = true;
        }
        if let AuthData::ChatGPT {
            id_token,
            access_token,
            refresh_token,
            account_id,
        } = &mut account.auth_data
        {
            if *id_token != tokens.id_token {
                *id_token = tokens.id_token.clone();
                changed = true;
            }
            if *access_token != tokens.access_token {
                *access_token = tokens.access_token.clone();
                changed = true;
            }
            if *refresh_token != tokens.refresh_token {
                *refresh_token = tokens.refresh_token.clone();
                changed = true;
            }
            if account_id.as_deref() != Some(current_account_id.as_str()) {
                *account_id = Some(current_account_id);
                changed = true;
            }
        }
        if let Some(email) = current_email {
            if account.email.as_deref() != Some(email.as_str()) {
                account.email = Some(email);
                changed = true;
            }
        }
        if let Some(plan_type) = claims.plan_type {
            if account.plan_type.as_deref() != Some(plan_type.as_str()) {
                account.plan_type = Some(plan_type);
                changed = true;
            }
        }
        if let Some(expires) = claims.subscription_expires_at {
            if account.subscription_expires_at != Some(expires) {
                account.subscription_expires_at = Some(expires);
                changed = true;
            }
        }
        return changed;
    }

    let account = StoredAccount::new_chatgpt(
        String::new(),
        claims.email,
        claims.plan_type,
        claims.subscription_expires_at,
        tokens.id_token.clone(),
        tokens.access_token.clone(),
        tokens.refresh_token.clone(),
        Some(current_account_id),
    );
    let id = account.id.clone();
    store.accounts.push(account);
    store.active_account_id = Some(id);
    true
}

fn live_auth_matches_account(account: &StoredAccount, live: &AuthDotJson) -> bool {
    match &account.auth_data {
        AuthData::ApiKey { key } => {
            live.tokens.is_none() && live.openai_api_key.as_deref() == Some(key.as_str())
        }
        AuthData::ChatGPT {
            id_token,
            account_id,
            ..
        } => {
            let Some(tokens) = live.tokens.as_ref() else {
                return false;
            };
            if live.openai_api_key.is_some() {
                return false;
            }
            let stored = parse_chatgpt_id_token_claims(id_token);
            let current = parse_chatgpt_id_token_claims(&tokens.id_token);
            let stored_id = stored.account_id.as_deref().or(account_id.as_deref());
            let current_id = current
                .account_id
                .as_deref()
                .or(tokens.account_id.as_deref());
            if stored_id.is_none() || stored_id != current_id {
                return false;
            }
            let stored_email = stored.email.as_deref().or(account.email.as_deref());
            let current_email = current.email.as_deref();
            match (stored_email, current_email) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                _ => id_token == &tokens.id_token,
            }
        }
    }
}

/// Switch the active Codex account by atomically writing `codex_home/auth.json`.
pub fn switch_account(root: &Path, codex_home: &Path, account_id: &str) -> Result<(), String> {
    let _lock = lock_accounts(root)?;
    let mut store = reconcile_locked(root, codex_home)?;
    let index = store
        .accounts
        .iter()
        .position(|account| account.id == account_id)
        .ok_or_else(|| format!("账号不存在：{account_id}"))?;

    let already_active = store.active_account_id.as_deref() == Some(account_id);
    if already_active {
        if let Some(auth) = read_auth_json_lossy(codex_home) {
            if live_auth_matches_account(&store.accounts[index], &auth) {
                // Reconcile already persisted the latest tokens; stay idempotent.
                return Ok(());
            }
        }
    }

    let target = store.accounts[index].clone();
    let auth = auth_dot_json_for_account(&target)?;
    write_auth_json(codex_home, &auth)?;
    store.active_account_id = Some(account_id.to_string());
    if let Some(account) = store.accounts.get_mut(index) {
        account.last_used_at = Some(Utc::now());
    }
    save_store(root, &store)
}

pub fn delete_account(root: &Path, codex_home: &Path, account_id: &str) -> Result<(), String> {
    let _lock = lock_accounts(root)?;
    let mut store = load_store(root)?;
    let index = store
        .accounts
        .iter()
        .position(|account| account.id == account_id)
        .ok_or_else(|| format!("账号不存在：{account_id}"))?;
    let was_active = store.active_account_id.as_deref() == Some(account_id);
    store.accounts.remove(index);
    store.masked_account_ids.retain(|id| id != account_id);
    if was_active {
        if let Some(first) = store.accounts.first().cloned() {
            let auth = auth_dot_json_for_account(&first)?;
            write_auth_json(codex_home, &auth)?;
            let first_id = first.id.clone();
            store.active_account_id = Some(first_id);
            if let Some(account) = store.accounts.first_mut() {
                account.last_used_at = Some(Utc::now());
            }
        } else {
            store.active_account_id = None;
        }
    }
    save_store(root, &store)
}

pub fn rename_account(root: &Path, account_id: &str, new_name: &str) -> Result<(), String> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err("账号名称不能为空。".into());
    }
    let _lock = lock_accounts(root)?;
    let mut store = load_store(root)?;
    let account = store
        .accounts
        .iter_mut()
        .find(|account| account.id == account_id)
        .ok_or_else(|| format!("账号不存在：{account_id}"))?;
    account.name = trimmed.to_string();
    save_store(root, &store)
}

pub fn sorted_accounts(store: &AccountsStore) -> Vec<StoredAccount> {
    let active = store.active_account_id.as_deref();
    let mut accounts = store.accounts.clone();
    if let Some(position) = accounts
        .iter()
        .position(|account| Some(account.id.as_str()) == active)
    {
        let account = accounts.remove(position);
        accounts.insert(0, account);
    }
    accounts
}

/// Reconcile with `auth.json` and return accounts with the active one first.
pub fn list_accounts(root: &Path, codex_home: &Path) -> Result<Vec<StoredAccount>, String> {
    let store = reconcile_with_auth_json(root, codex_home)?;
    Ok(sorted_accounts(&store))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportSummary {
    pub added: usize,
    pub skipped: usize,
}

/// Export the whole store as plaintext JSON, keeping only ChatGPT accounts.
pub fn export_accounts(root: &Path) -> Result<String, String> {
    let _lock = lock_accounts(root)?;
    let AccountsStore {
        version,
        accounts,
        active_account_id,
        masked_account_ids,
    } = load_store(root)?;
    let accounts: Vec<StoredAccount> = accounts
        .into_iter()
        .filter(|account| account.is_chatgpt())
        .collect();
    let kept_ids: HashSet<String> = accounts.iter().map(|account| account.id.clone()).collect();
    let active_account_id = active_account_id.filter(|id| kept_ids.contains(id));
    let masked_account_ids = masked_account_ids
        .into_iter()
        .filter(|id| kept_ids.contains(id))
        .collect();
    let store = AccountsStore {
        version: version.max(1),
        accounts,
        active_account_id,
        masked_account_ids,
    };
    serde_json::to_string_pretty(&store).map_err(|e| format!("序列化导出账号库失败：{e}"))
}

pub fn export_accounts_to_file(root: &Path, path: &Path) -> Result<(), String> {
    let text = export_accounts(root)?;
    write_secure_atomic(path, &format!("{text}\n"))
}

/// Merge an exported store into the local store, skipping API key accounts and duplicates.
pub fn import_accounts(root: &Path, json: &str) -> Result<ImportSummary, String> {
    let imported: AccountsStore =
        serde_json::from_str(json).map_err(|e| format!("导入文件格式无效：{e}"))?;
    for account in &imported.accounts {
        if account.id.trim().is_empty() {
            return Err("导入文件包含无效账号（缺少 id）。".into());
        }
    }
    let _lock = lock_accounts(root)?;
    let mut current = load_store(root)?;
    let mut existing_ids: HashSet<String> = current
        .accounts
        .iter()
        .map(|account| account.id.clone())
        .collect();
    let mut existing_chatgpt_ids: HashSet<String> = current
        .accounts
        .iter()
        .filter_map(|account| account.chatgpt_account_id())
        .filter(|id| !id.is_empty())
        .collect();
    let mut added = 0usize;
    let mut skipped = 0usize;
    for account in imported.accounts {
        if !account.is_chatgpt() {
            skipped += 1;
            continue;
        }
        let account_id = account.chatgpt_account_id();
        if existing_ids.contains(&account.id)
            || account_id
                .as_ref()
                .is_some_and(|id| existing_chatgpt_ids.contains(id))
        {
            skipped += 1;
            continue;
        }
        existing_ids.insert(account.id.clone());
        if let Some(id) = account_id.filter(|id| !id.is_empty()) {
            existing_chatgpt_ids.insert(id);
        }
        current.accounts.push(account);
        added += 1;
    }
    current.version = current.version.max(imported.version).max(1);
    if added > 0 {
        save_store(root, &current)?;
    }
    Ok(ImportSummary { added, skipped })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use serde_json::json;
    use std::sync::atomic::AtomicU64;

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new() -> Self {
            let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "agentary-codex-test-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            Self { path }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn jwt(payload: serde_json::Value) -> String {
        let encoded = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).unwrap());
        format!("header.{encoded}.signature")
    }

    fn chatgpt_account(
        name: &str,
        email: Option<&str>,
        account_id: &str,
        token_suffix: &str,
    ) -> StoredAccount {
        let payload = json!({
            "email": email,
            "https://api.openai.com/auth": {
                "chatgpt_plan_type": "plus",
                "chatgpt_account_id": account_id,
                "chatgpt_subscription_active_until": "2026-04-23T05:03:38+00:00"
            }
        });
        StoredAccount::new_chatgpt(
            name.into(),
            email.map(str::to_string),
            Some("plus".into()),
            None,
            jwt(payload),
            format!("access-{token_suffix}"),
            format!("refresh-{token_suffix}"),
            Some(account_id.into()),
        )
    }

    fn write_auth(codex_home: &Path, tokens: TokenData) {
        fs::create_dir_all(codex_home).unwrap();
        write_auth_json(
            codex_home,
            &AuthDotJson {
                openai_api_key: None,
                tokens: Some(tokens),
                last_refresh: None,
            },
        )
        .unwrap();
    }

    #[test]
    fn compatible_store_round_trips_and_accepts_legacy_auth_mode_aliases() {
        let dir = TestDir::new();
        let fixture = r#"{
            "version": 1,
            "accounts": [
                {
                    "id": "acc-1",
                    "name": "Alice",
                    "email": "alice@example.com",
                    "plan_type": "plus",
                    "subscription_expires_at": "2026-04-23T05:03:38Z",
                    "auth_mode": "chat_g_p_t",
                    "auth_data": {
                        "type": "chat_g_p_t",
                        "id_token": "id-token",
                        "access_token": "access-token",
                        "refresh_token": "refresh-token",
                        "account_id": "acct-1"
                    },
                    "created_at": "2026-01-01T00:00:00Z",
                    "last_used_at": "2026-01-02T00:00:00Z"
                }
            ],
            "active_account_id": "acc-1",
            "masked_account_ids": []
        }"#;
        fs::write(accounts_path(&dir.path), fixture).unwrap();
        let store = load_store(&dir.path).unwrap();
        assert_eq!(store.accounts.len(), 1);
        assert_eq!(store.active_account_id.as_deref(), Some("acc-1"));
        assert!(store.masked_account_ids.is_empty());
        assert_eq!(store.accounts[0].auth_mode, AuthMode::ChatGPT);
        assert_eq!(
            store.accounts[0]
                .subscription_expires_at
                .unwrap()
                .to_rfc3339(),
            "2026-04-23T05:03:38+00:00"
        );

        save_store(&dir.path, &store).unwrap();
        let saved = fs::read_to_string(accounts_path(&dir.path)).unwrap();
        assert!(saved.contains("\"chat_g_p_t\""));
        let reloaded = load_store(&dir.path).unwrap();
        assert_eq!(
            serde_json::to_value(&reloaded).unwrap(),
            serde_json::to_value(&store).unwrap()
        );
        let mode = fs::metadata(accounts_path(&dir.path))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);

        for spelling in ["chat_g_p_t", "chat_g_pt", "chat_gpt", "chatgpt"] {
            let mode: AuthMode = serde_json::from_str(&format!("\"{spelling}\"")).unwrap();
            assert_eq!(mode, AuthMode::ChatGPT);
            let data: AuthData = serde_json::from_str(&format!(
                r#"{{"type":"{spelling}","id_token":"id","access_token":"a","refresh_token":"r","account_id":null}}"#
            ))
            .unwrap();
            assert!(matches!(data, AuthData::ChatGPT { .. }));
        }
    }

    #[test]
    fn migration_keeps_only_chatgpt_accounts_and_does_not_touch_auth_json() {
        let dir = TestDir::new();
        let legacy_path = dir.path.join("legacy-accounts.json");
        let codex_home = dir.path.join("codex-home");
        let auth_before = r#"{"OPENAI_API_KEY":"sk-live","unrelated":true}"#;
        fs::create_dir_all(&codex_home).unwrap();
        fs::write(auth_json_path(&codex_home), auth_before).unwrap();

        let api_key = StoredAccount {
            id: "api-1".into(),
            name: "API".into(),
            email: None,
            plan_type: None,
            subscription_expires_at: None,
            auth_mode: AuthMode::ApiKey,
            auth_data: AuthData::ApiKey {
                key: "sk-old".into(),
            },
            created_at: Utc::now(),
            last_used_at: None,
        };
        let chatgpt = chatgpt_account("Alice", Some("alice@example.com"), "acct-a", "a");
        let legacy_store = AccountsStore {
            version: 1,
            accounts: vec![api_key.clone(), chatgpt.clone()],
            active_account_id: Some(api_key.id.clone()),
            masked_account_ids: vec![api_key.id.clone(), chatgpt.id.clone()],
        };
        let legacy_text = serde_json::to_string_pretty(&legacy_store).unwrap();
        fs::write(&legacy_path, &legacy_text).unwrap();

        let migrated = migrate_if_needed_from(&dir.path, &legacy_path).unwrap();
        assert!(migrated);
        let store = load_store(&dir.path).unwrap();
        assert_eq!(store.accounts.len(), 1);
        assert_eq!(store.accounts[0].id, chatgpt.id);
        assert!(store.active_account_id.is_none());
        assert_eq!(store.masked_account_ids, vec![chatgpt.id.clone()]);
        assert_eq!(fs::read_to_string(&legacy_path).unwrap(), legacy_text);
        assert_eq!(
            fs::read_to_string(auth_json_path(&codex_home)).unwrap(),
            auth_before
        );

        // Existing own file means migration is skipped.
        let second = migrate_if_needed_from(&dir.path, &legacy_path).unwrap();
        assert!(!second);
    }

    #[test]
    fn migration_preserves_active_when_it_points_to_chatgpt_account() {
        let dir = TestDir::new();
        let legacy_path = dir.path.join("legacy.json");
        let account = chatgpt_account("Alice", Some("alice@example.com"), "acct-a", "a");
        let store = AccountsStore {
            version: 1,
            accounts: vec![account.clone()],
            active_account_id: Some(account.id.clone()),
            masked_account_ids: vec![],
        };
        fs::write(&legacy_path, serde_json::to_string(&store).unwrap()).unwrap();
        assert!(migrate_if_needed_from(&dir.path, &legacy_path).unwrap());
        let migrated = load_store(&dir.path).unwrap();
        assert_eq!(migrated.active_account_id, Some(account.id));
    }

    #[test]
    fn migration_is_skipped_when_legacy_missing_and_corrupt_store_errors_without_overwrite() {
        let dir = TestDir::new();
        let missing = dir.path.join("missing.json");
        assert!(!migrate_if_needed_from(&dir.path, &missing).unwrap());
        assert!(!accounts_path(&dir.path).exists());

        let corrupt = "{ this is not json";
        fs::write(accounts_path(&dir.path), corrupt).unwrap();
        let error = load_store(&dir.path).unwrap_err();
        assert!(error.contains("损坏") || error.contains("无效"));
        assert_eq!(
            fs::read_to_string(accounts_path(&dir.path)).unwrap(),
            corrupt
        );
    }

    #[test]
    fn reconcile_backfills_tokens_and_active_account() {
        let dir = TestDir::new();
        let codex_home = dir.path.join("codex");
        let stored = chatgpt_account("Alice", Some("alice@example.com"), "acct-a", "old");
        let stored_id = stored.id.clone();
        save_store(
            &dir.path,
            &AccountsStore {
                version: 1,
                accounts: vec![stored],
                active_account_id: None,
                masked_account_ids: vec![],
            },
        )
        .unwrap();
        let live_token = jwt(json!({
            "email": "ALICE@example.com",
            "https://api.openai.com/auth": {
                "chatgpt_plan_type": "pro",
                "chatgpt_account_id": "acct-a"
            }
        }));
        write_auth(
            &codex_home,
            TokenData {
                id_token: live_token.clone(),
                access_token: "access-new".into(),
                refresh_token: "refresh-new".into(),
                account_id: Some("acct-a".into()),
            },
        );

        let store = reconcile_with_auth_json(&dir.path, &codex_home).unwrap();
        assert_eq!(store.active_account_id.as_deref(), Some(stored_id.as_str()));
        let account = &store.accounts[0];
        assert_eq!(account.plan_type.as_deref(), Some("pro"));
        match &account.auth_data {
            AuthData::ChatGPT {
                id_token,
                access_token,
                refresh_token,
                account_id,
            } => {
                assert_eq!(id_token, &live_token);
                assert_eq!(access_token, "access-new");
                assert_eq!(refresh_token, "refresh-new");
                assert_eq!(account_id.as_deref(), Some("acct-a"));
            }
            _ => panic!("expected chatgpt account"),
        }
    }

    #[test]
    fn reconcile_auto_saves_unknown_external_login() {
        let dir = TestDir::new();
        let codex_home = dir.path.join("codex");
        save_store(&dir.path, &AccountsStore::default()).unwrap();
        let live_token = jwt(json!({
            "email": "new@example.com",
            "https://api.openai.com/auth": {
                "chatgpt_plan_type": "plus",
                "chatgpt_account_id": "acct-new-12345678"
            }
        }));
        write_auth(
            &codex_home,
            TokenData {
                id_token: live_token.clone(),
                access_token: "access-new".into(),
                refresh_token: "refresh-new".into(),
                account_id: Some("acct-new-12345678".into()),
            },
        );

        let store = reconcile_with_auth_json(&dir.path, &codex_home).unwrap();
        assert_eq!(store.accounts.len(), 1);
        let account = &store.accounts[0];
        assert_eq!(account.name, "new@example.com");
        assert_eq!(
            store.active_account_id.as_deref(),
            Some(account.id.as_str())
        );

        // Missing email falls back to the account id suffix.
        let codex_home_2 = dir.path.join("codex2");
        let opaque_token = jwt(json!({
            "https://api.openai.com/auth": { "chatgpt_account_id": "acct-87654321" }
        }));
        write_auth(
            &codex_home_2,
            TokenData {
                id_token: opaque_token,
                access_token: "a".into(),
                refresh_token: "r".into(),
                account_id: None,
            },
        );
        let store2 = reconcile_with_auth_json(&dir.path, &codex_home_2).unwrap();
        assert_eq!(store2.accounts.len(), 2);
        assert_eq!(store2.accounts[1].name, "ChatGPT account (87654321)");
    }

    #[test]
    fn reconcile_does_not_match_different_user_in_shared_workspace() {
        let dir = TestDir::new();
        let codex_home = dir.path.join("codex");
        let stored = chatgpt_account("Alice", Some("alice@example.com"), "shared-team", "a");
        let stored_id = stored.id.clone();
        save_store(
            &dir.path,
            &AccountsStore {
                version: 1,
                accounts: vec![stored],
                active_account_id: Some(stored_id.clone()),
                masked_account_ids: vec![],
            },
        )
        .unwrap();
        let bob_token = jwt(json!({
            "email": "bob@example.com",
            "https://api.openai.com/auth": { "chatgpt_account_id": "shared-team" }
        }));
        write_auth(
            &codex_home,
            TokenData {
                id_token: bob_token,
                access_token: "access-bob".into(),
                refresh_token: "refresh-bob".into(),
                account_id: Some("shared-team".into()),
            },
        );
        let store = reconcile_with_auth_json(&dir.path, &codex_home).unwrap();
        assert_eq!(store.accounts.len(), 2);
        assert_eq!(store.accounts[0].id, stored_id);
        assert_ne!(store.active_account_id.as_deref(), Some(stored_id.as_str()));
    }

    #[test]
    fn reconcile_clears_active_for_api_key_or_missing_auth() {
        let dir = TestDir::new();
        let codex_home = dir.path.join("codex");
        let account = chatgpt_account("Alice", Some("alice@example.com"), "acct-a", "a");
        let account_id = account.id.clone();
        save_store(
            &dir.path,
            &AccountsStore {
                version: 1,
                accounts: vec![account.clone()],
                active_account_id: Some(account_id),
                masked_account_ids: vec![],
            },
        )
        .unwrap();

        let api_key_auth = r#"{"OPENAI_API_KEY":"sk-only"}"#;
        fs::create_dir_all(&codex_home).unwrap();
        fs::write(auth_json_path(&codex_home), api_key_auth).unwrap();
        let store = reconcile_with_auth_json(&dir.path, &codex_home).unwrap();
        assert!(store.active_account_id.is_none());
        assert_eq!(store.accounts.len(), 1);
        assert_eq!(
            fs::read_to_string(auth_json_path(&codex_home)).unwrap(),
            api_key_auth
        );

        // Re-activate and then remove auth.json entirely.
        save_store(
            &dir.path,
            &AccountsStore {
                version: 1,
                accounts: vec![account],
                active_account_id: Some(store.accounts[0].id.clone()),
                masked_account_ids: vec![],
            },
        )
        .unwrap();
        fs::remove_file(auth_json_path(&codex_home)).unwrap();
        let store = reconcile_with_auth_json(&dir.path, &codex_home).unwrap();
        assert!(store.active_account_id.is_none());
        assert!(!auth_json_path(&codex_home).exists());

        // Corrupt auth.json also clears active without creating accounts.
        fs::write(auth_json_path(&codex_home), "{bad").unwrap();
        let store = reconcile_with_auth_json(&dir.path, &codex_home).unwrap();
        assert!(store.active_account_id.is_none());
        assert_eq!(store.accounts.len(), 1);
        assert_eq!(
            fs::read_to_string(auth_json_path(&codex_home)).unwrap(),
            "{bad"
        );
    }

    #[test]
    fn switch_writes_auth_json_and_is_idempotent_when_already_active() {
        let dir = TestDir::new();
        let codex_home = dir.path.join("codex");
        let a = chatgpt_account("Alice", Some("alice@example.com"), "acct-a", "a");
        let b = chatgpt_account("Bob", Some("bob@example.com"), "acct-b", "b");
        let a_id = a.id.clone();
        let b_id = b.id.clone();
        save_store(
            &dir.path,
            &AccountsStore {
                version: 1,
                accounts: vec![a.clone(), b.clone()],
                active_account_id: None,
                masked_account_ids: vec![],
            },
        )
        .unwrap();

        switch_account(&dir.path, &codex_home, &b_id).unwrap();
        let auth = read_auth_json(&codex_home).unwrap().unwrap();
        let tokens = auth.tokens.unwrap();
        assert_eq!(tokens.access_token, "access-b");
        assert_eq!(tokens.refresh_token, "refresh-b");
        assert_eq!(tokens.account_id.as_deref(), Some("acct-b"));
        assert!(auth.last_refresh.is_some());
        let mode = fs::metadata(auth_json_path(&codex_home))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        let store = load_store(&dir.path).unwrap();
        assert_eq!(store.active_account_id.as_deref(), Some(b_id.as_str()));
        assert!(store.accounts[1].last_used_at.is_some());
        let auth_after_switch = fs::read_to_string(auth_json_path(&codex_home)).unwrap();
        let last_used = store.accounts[1].last_used_at;

        // Switching to the already-active, matching account is idempotent.
        switch_account(&dir.path, &codex_home, &b_id).unwrap();
        assert_eq!(
            fs::read_to_string(auth_json_path(&codex_home)).unwrap(),
            auth_after_switch
        );
        let store = load_store(&dir.path).unwrap();
        assert_eq!(store.accounts[1].last_used_at, last_used);

        // Switching back restores account A.
        switch_account(&dir.path, &codex_home, &a_id).unwrap();
        let store = load_store(&dir.path).unwrap();
        assert_eq!(store.active_account_id.as_deref(), Some(a_id.as_str()));
        let tokens = read_auth_json(&codex_home)
            .unwrap()
            .unwrap()
            .tokens
            .unwrap();
        assert_eq!(tokens.access_token, "access-a");
    }

    #[test]
    fn switch_auto_saves_external_login_before_switching_target() {
        let dir = TestDir::new();
        let codex_home = dir.path.join("codex");
        let a = chatgpt_account("Alice", Some("alice@example.com"), "acct-a", "a");
        let a_id = a.id.clone();
        save_store(
            &dir.path,
            &AccountsStore {
                version: 1,
                accounts: vec![a],
                active_account_id: Some(a_id.clone()),
                masked_account_ids: vec![],
            },
        )
        .unwrap();
        let external = jwt(json!({
            "email": "ext@example.com",
            "https://api.openai.com/auth": { "chatgpt_account_id": "acct-ext" }
        }));
        write_auth(
            &codex_home,
            TokenData {
                id_token: external.clone(),
                access_token: "access-ext".into(),
                refresh_token: "refresh-ext".into(),
                account_id: Some("acct-ext".into()),
            },
        );
        switch_account(&dir.path, &codex_home, &a_id).unwrap();
        let store = load_store(&dir.path).unwrap();
        assert_eq!(store.accounts.len(), 2);
        let external_account = store
            .accounts
            .iter()
            .find(|account| account.name == "ext@example.com")
            .expect("external login saved");
        match &external_account.auth_data {
            AuthData::ChatGPT {
                access_token,
                refresh_token,
                ..
            } => {
                assert_eq!(access_token, "access-ext");
                assert_eq!(refresh_token, "refresh-ext");
            }
            _ => panic!("expected chatgpt account"),
        }
        assert_eq!(store.active_account_id.as_deref(), Some(a_id.as_str()));
        let tokens = read_auth_json(&codex_home)
            .unwrap()
            .unwrap()
            .tokens
            .unwrap();
        assert_eq!(tokens.access_token, "access-a");
    }

    #[test]
    fn delete_active_switches_to_first_remaining_and_delete_last_keeps_auth() {
        let dir = TestDir::new();
        let codex_home = dir.path.join("codex");
        let a = chatgpt_account("Alice", Some("alice@example.com"), "acct-a", "a");
        let b = chatgpt_account("Bob", Some("bob@example.com"), "acct-b", "b");
        let a_id = a.id.clone();
        let b_id = b.id.clone();
        save_store(
            &dir.path,
            &AccountsStore {
                version: 1,
                accounts: vec![a, b],
                active_account_id: Some(b_id.clone()),
                masked_account_ids: vec![],
            },
        )
        .unwrap();

        // Deleting a non-active account keeps the active one and auth.json untouched.
        delete_account(&dir.path, &codex_home, &a_id).unwrap();
        assert!(!auth_json_path(&codex_home).exists());
        let store = load_store(&dir.path).unwrap();
        assert_eq!(store.active_account_id.as_deref(), Some(b_id.as_str()));
        assert_eq!(store.accounts.len(), 1);

        // Delete the active last account: active cleared, auth.json untouched.
        let auth_before = r#"{"OPENAI_API_KEY":"sk-keep"}"#;
        fs::create_dir_all(&codex_home).unwrap();
        fs::write(auth_json_path(&codex_home), auth_before).unwrap();
        delete_account(&dir.path, &codex_home, &b_id).unwrap();
        let store = load_store(&dir.path).unwrap();
        assert!(store.accounts.is_empty());
        assert!(store.active_account_id.is_none());
        assert_eq!(
            fs::read_to_string(auth_json_path(&codex_home)).unwrap(),
            auth_before
        );

        // Delete active with remaining accounts: switch to first remaining.
        let a = chatgpt_account("Alice", Some("alice@example.com"), "acct-a", "a2");
        let b = chatgpt_account("Bob", Some("bob@example.com"), "acct-b", "b2");
        let a_id = a.id.clone();
        let b_id = b.id.clone();
        save_store(
            &dir.path,
            &AccountsStore {
                version: 1,
                accounts: vec![a, b],
                active_account_id: Some(a_id.clone()),
                masked_account_ids: vec![],
            },
        )
        .unwrap();
        delete_account(&dir.path, &codex_home, &a_id).unwrap();
        let store = load_store(&dir.path).unwrap();
        assert_eq!(store.accounts.len(), 1);
        assert_eq!(store.active_account_id.as_deref(), Some(b_id.as_str()));
        let tokens = read_auth_json(&codex_home)
            .unwrap()
            .unwrap()
            .tokens
            .unwrap();
        assert_eq!(tokens.access_token, "access-b2");
    }

    #[test]
    fn rename_trims_and_rejects_empty() {
        let dir = TestDir::new();
        let account = chatgpt_account("Alice", Some("alice@example.com"), "acct-a", "a");
        let id = account.id.clone();
        save_store(
            &dir.path,
            &AccountsStore {
                version: 1,
                accounts: vec![account],
                active_account_id: None,
                masked_account_ids: vec![],
            },
        )
        .unwrap();
        rename_account(&dir.path, &id, "  New Name  ").unwrap();
        assert_eq!(load_store(&dir.path).unwrap().accounts[0].name, "New Name");
        assert!(rename_account(&dir.path, &id, "   ").is_err());
        assert!(rename_account(&dir.path, "missing", "X").is_err());
    }

    #[test]
    fn list_accounts_puts_active_first_and_keeps_original_order() {
        let dir = TestDir::new();
        let codex_home = dir.path.join("codex");
        let a = chatgpt_account("Alice", Some("alice@example.com"), "acct-a", "a");
        let b = chatgpt_account("Bob", Some("bob@example.com"), "acct-b", "b");
        let c = chatgpt_account("Carol", Some("carol@example.com"), "acct-c", "c");
        let b_id = b.id.clone();
        save_store(
            &dir.path,
            &AccountsStore {
                version: 1,
                accounts: vec![a.clone(), b.clone(), c.clone()],
                active_account_id: Some(b_id.clone()),
                masked_account_ids: vec![],
            },
        )
        .unwrap();
        let b_token = match &b.auth_data {
            AuthData::ChatGPT { id_token, .. } => id_token.clone(),
            _ => unreachable!(),
        };
        write_auth(
            &codex_home,
            TokenData {
                id_token: b_token,
                access_token: "access-b".into(),
                refresh_token: "refresh-b".into(),
                account_id: Some("acct-b".into()),
            },
        );
        let listed = list_accounts(&dir.path, &codex_home).unwrap();
        let ids: Vec<&str> = listed.iter().map(|account| account.id.as_str()).collect();
        assert_eq!(ids, vec![b_id.as_str(), a.id.as_str(), c.id.as_str()]);
    }

    #[test]
    fn export_keeps_only_chatgpt_accounts_and_import_dedups_by_id_and_account_id() {
        let dir = TestDir::new();
        let a = chatgpt_account("Alice", Some("alice@example.com"), "acct-a", "a");
        let b = chatgpt_account("Bob", Some("bob@example.com"), "acct-b", "b");
        let api_key = StoredAccount {
            id: "api-1".into(),
            name: "API".into(),
            email: None,
            plan_type: None,
            subscription_expires_at: None,
            auth_mode: AuthMode::ApiKey,
            auth_data: AuthData::ApiKey { key: "sk".into() },
            created_at: Utc::now(),
            last_used_at: None,
        };
        let a_id = a.id.clone();
        save_store(
            &dir.path,
            &AccountsStore {
                version: 1,
                accounts: vec![a.clone(), api_key],
                active_account_id: Some(a_id.clone()),
                masked_account_ids: vec![],
            },
        )
        .unwrap();

        let exported = export_accounts(&dir.path).unwrap();
        let exported_store: AccountsStore = serde_json::from_str(&exported).unwrap();
        assert_eq!(exported_store.accounts.len(), 1);
        assert_eq!(exported_store.accounts[0].id, a_id);
        assert_eq!(
            exported_store.active_account_id.as_deref(),
            Some(a_id.as_str())
        );

        // Same id but different account_id, plus duplicate account_id under a new id.
        let mut same_id_new_account = b.clone();
        same_id_new_account.id = a_id.clone();
        same_id_new_account.name = "Same Id".into();
        let mut duplicate_account_id = a.clone();
        duplicate_account_id.id = "acc-new-id".into();
        duplicate_account_id.name = "Duplicate Account Id".into();
        let fresh = chatgpt_account("Carol", Some("carol@example.com"), "acct-c", "c");
        let fresh_id = fresh.id.clone();
        let payload = AccountsStore {
            version: 1,
            accounts: vec![
                same_id_new_account,
                duplicate_account_id,
                fresh,
                api_key_from_store(&dir.path),
            ],
            active_account_id: Some("ignored".into()),
            masked_account_ids: vec![],
        };
        let summary =
            import_accounts(&dir.path, &serde_json::to_string(&payload).unwrap()).unwrap();
        assert_eq!(summary.added, 1);
        assert_eq!(summary.skipped, 3);
        let store = load_store(&dir.path).unwrap();
        assert_eq!(store.accounts.len(), 3);
        assert_eq!(store.accounts.last().unwrap().id, fresh_id);
        assert_eq!(store.active_account_id.as_deref(), Some(a_id.as_str()));
    }

    fn api_key_from_store(root: &Path) -> StoredAccount {
        let _ = root;
        StoredAccount {
            id: "api-2".into(),
            name: "API 2".into(),
            email: None,
            plan_type: None,
            subscription_expires_at: None,
            auth_mode: AuthMode::ApiKey,
            auth_data: AuthData::ApiKey { key: "sk-2".into() },
            created_at: Utc::now(),
            last_used_at: None,
        }
    }

    #[test]
    fn import_rejects_malformed_store_structure() {
        let dir = TestDir::new();
        assert!(import_accounts(&dir.path, "{}").is_err());
        assert!(import_accounts(&dir.path, "not json").is_err());
        let bad = r#"{"version":1,"accounts":[{"id":"","name":"x","auth_mode":"chat_g_p_t","auth_data":{"type":"chat_g_p_t","id_token":"i","access_token":"a","refresh_token":"r"},"created_at":"2026-01-01T00:00:00Z"}],"active_account_id":null}"#;
        assert!(import_accounts(&dir.path, bad).is_err());
    }

    #[test]
    fn claims_parse_email_plan_account_and_subscription() {
        let token = jwt(json!({
            "email": "user@example.com",
            "https://api.openai.com/auth": {
                "chatgpt_plan_type": "plus",
                "chatgpt_account_id": "acc_123",
                "chatgpt_subscription_active_until": "2026-04-23T05:03:38+00:00"
            }
        }));
        let claims = parse_chatgpt_id_token_claims(&token);
        assert_eq!(claims.email.as_deref(), Some("user@example.com"));
        assert_eq!(claims.plan_type.as_deref(), Some("plus"));
        assert_eq!(claims.account_id.as_deref(), Some("acc_123"));
        assert_eq!(
            claims
                .subscription_expires_at
                .map(|value| value.to_rfc3339()),
            Some("2026-04-23T05:03:38+00:00".to_string())
        );
        assert_eq!(
            parse_chatgpt_id_token_claims("opaque"),
            ChatGptIdTokenClaims::default()
        );
    }
}
