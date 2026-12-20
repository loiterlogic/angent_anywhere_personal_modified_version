//! ChatGPT usage API, on-demand OAuth token refresh and shared usage cache.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use reqwest::header::{
    HeaderMap, HeaderName, HeaderValue, ACCEPT, ACCEPT_LANGUAGE, AUTHORIZATION, CONTENT_TYPE,
    ORIGIN, REFERER, USER_AGENT,
};
use reqwest::{Client, Response, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use super::{
    auth_dot_json_for_account, load_store, lock_accounts, parse_chatgpt_id_token_claims,
    read_auth_json, save_store, usage_cache_path, write_auth_json, write_secure_atomic,
    AccountsStore, AuthData, StoredAccount, OPENAI_CLIENT_ID, OPENAI_ISSUER,
};
use crate::state::{load_connector_settings, now_ms, ConnectorSettings};

const USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
const CHATGPT_ORIGIN: &str = "https://chatgpt.com";
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) \
     AppleWebKit/537.36 (KHTML, like Gecko) \
     Chrome/136.0.0.0 Safari/537.36";
const SESSION_WINDOW_SECONDS: i32 = 5 * 60 * 60;
const WEEKLY_WINDOW_SECONDS: i32 = 7 * 24 * 60 * 60;
const EXPIRY_SKEW_SECONDS: i64 = 60;
const USAGE_REQUEST_TIMEOUT_SECS: u64 = 20;
const REFRESH_TIMEOUT_SECS: u64 = 10;
const REFRESH_ATTEMPTS: u8 = 3;
const REFRESH_CONCURRENCY: usize = 4;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UsageCacheEntry {
    #[serde(default)]
    pub plan_type: Option<String>,
    #[serde(default)]
    pub primary_used_percent: Option<f64>,
    #[serde(default)]
    pub primary_resets_at: Option<i64>,
    #[serde(default)]
    pub primary_window_minutes: Option<i64>,
    #[serde(default)]
    pub secondary_used_percent: Option<f64>,
    #[serde(default)]
    pub secondary_resets_at: Option<i64>,
    #[serde(default)]
    pub secondary_window_minutes: Option<i64>,
    #[serde(default)]
    pub fetched_at: u64,
    #[serde(default)]
    pub error: Option<String>,
}

impl UsageCacheEntry {
    fn from_usage_info(info: &UsageInfo) -> Self {
        Self {
            plan_type: info.plan_type.clone(),
            primary_used_percent: info.primary_used_percent,
            primary_resets_at: info.primary_resets_at,
            primary_window_minutes: info.primary_window_minutes,
            secondary_used_percent: info.secondary_used_percent,
            secondary_resets_at: info.secondary_resets_at,
            secondary_window_minutes: info.secondary_window_minutes,
            fetched_at: info.fetched_at.unwrap_or_else(now_ms),
            error: info.error.clone(),
        }
    }

    pub fn to_usage_info(&self, account_id: &str) -> UsageInfo {
        UsageInfo {
            account_id: account_id.to_string(),
            plan_type: self.plan_type.clone(),
            primary_used_percent: self.primary_used_percent,
            primary_resets_at: self.primary_resets_at,
            primary_window_minutes: self.primary_window_minutes,
            secondary_used_percent: self.secondary_used_percent,
            secondary_resets_at: self.secondary_resets_at,
            secondary_window_minutes: self.secondary_window_minutes,
            fetched_at: Some(self.fetched_at),
            error: self.error.clone(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UsageInfo {
    pub account_id: String,
    #[serde(default)]
    pub plan_type: Option<String>,
    #[serde(default)]
    pub primary_used_percent: Option<f64>,
    #[serde(default)]
    pub primary_resets_at: Option<i64>,
    #[serde(default)]
    pub primary_window_minutes: Option<i64>,
    #[serde(default)]
    pub secondary_used_percent: Option<f64>,
    #[serde(default)]
    pub secondary_resets_at: Option<i64>,
    #[serde(default)]
    pub secondary_window_minutes: Option<i64>,
    #[serde(default)]
    pub fetched_at: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
}

impl UsageInfo {
    pub fn error(account_id: impl Into<String>, error: impl Into<String>) -> Self {
        Self {
            account_id: account_id.into(),
            error: Some(error.into()),
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UsageCache {
    #[serde(default)]
    pub entries: BTreeMap<String, UsageCacheEntry>,
}

impl UsageCache {
    pub fn get(&self, account_id: &str) -> Option<&UsageCacheEntry> {
        self.entries.get(account_id)
    }
}

pub fn load_usage_cache(root: &Path) -> Result<UsageCache, String> {
    let _lock = lock_accounts(root)?;
    load_usage_cache_locked(root)
}

fn load_usage_cache_locked(root: &Path) -> Result<UsageCache, String> {
    let path = usage_cache_path(root);
    if !path.exists() {
        return Ok(UsageCache::default());
    }
    let content = fs::read_to_string(&path)
        .map_err(|e| format!("读取额度缓存失败 {}：{e}", path.display()))?;
    serde_json::from_str(&content)
        .map_err(|e| format!("额度缓存文件损坏或格式无效 {}：{e}", path.display()))
}

fn save_usage_cache_locked(root: &Path, cache: &UsageCache) -> Result<(), String> {
    let text =
        serde_json::to_string_pretty(cache).map_err(|e| format!("序列化额度缓存失败：{e}"))?;
    write_secure_atomic(&usage_cache_path(root), &format!("{text}\n"))
}

/// Merge one account entry into the shared cache under the cross-process lock.
pub fn merge_usage_cache_entry(
    root: &Path,
    account_id: &str,
    entry: &UsageCacheEntry,
) -> Result<UsageCache, String> {
    let _lock = lock_accounts(root)?;
    let mut cache = load_usage_cache_locked(root)?;
    cache.entries.insert(account_id.to_string(), entry.clone());
    save_usage_cache_locked(root, &cache)?;
    Ok(cache)
}

pub fn cached_usage_info(root: &Path, account_id: &str) -> Option<UsageInfo> {
    let cache = load_usage_cache(root).ok()?;
    cache
        .entries
        .get(account_id)
        .map(|entry| entry.to_usage_info(account_id))
}

pub fn resolve_proxy_url(settings: &ConnectorSettings) -> Option<String> {
    let proxy = settings.connector_proxy.trim();
    if proxy.is_empty() || proxy.eq_ignore_ascii_case("direct") {
        None
    } else {
        Some(proxy.to_string())
    }
}

pub fn build_http_client(root: &Path) -> Result<Client, String> {
    let settings = load_connector_settings(root);
    let proxy = resolve_proxy_url(&settings);
    build_http_client_for_proxy(proxy.as_deref())
}

pub fn build_http_client_for_proxy(proxy: Option<&str>) -> Result<Client, String> {
    let mut builder = Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(USAGE_REQUEST_TIMEOUT_SECS));
    if let Some(proxy) = proxy {
        let configured =
            reqwest::Proxy::all(proxy).map_err(|e| format!("代理地址无效（{proxy}）：{e}"))?;
        builder = builder.proxy(configured);
    }
    builder
        .build()
        .map_err(|e| format!("初始化网络客户端失败：{e}"))
}

#[derive(Debug, Clone, Deserialize)]
pub struct RateLimitStatusPayload {
    #[serde(default)]
    pub plan_type: Option<String>,
    #[serde(default)]
    pub rate_limit: Option<RateLimitDetails>,
    #[serde(default)]
    pub credits: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RateLimitDetails {
    #[serde(default)]
    pub primary_window: Option<RateLimitWindow>,
    #[serde(default)]
    pub secondary_window: Option<RateLimitWindow>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct RateLimitWindow {
    pub used_percent: f64,
    #[serde(default)]
    pub limit_window_seconds: Option<i32>,
    #[serde(default)]
    pub reset_at: Option<i64>,
}

pub fn remaining_percent(used_percent: f64) -> f64 {
    (100.0 - used_percent).clamp(0.0, 100.0)
}

pub fn extract_rate_limits(
    rate_limit: Option<RateLimitDetails>,
) -> (Option<RateLimitWindow>, Option<RateLimitWindow>) {
    let Some(details) = rate_limit else {
        return (None, None);
    };
    match (details.primary_window, details.secondary_window) {
        // The backend can temporarily omit the 5-hour window and promote the
        // weekly window into primary_window.
        (Some(primary), None) if is_weekly_window(&primary) => (None, Some(primary)),
        (None, Some(secondary)) if is_session_window(&secondary) => (Some(secondary), None),
        (Some(primary), Some(secondary))
            if is_weekly_window(&primary) && is_session_window(&secondary) =>
        {
            (Some(secondary), Some(primary))
        }
        (primary, secondary) => (primary, secondary),
    }
}

fn is_session_window(window: &RateLimitWindow) -> bool {
    window.limit_window_seconds == Some(SESSION_WINDOW_SECONDS)
}

fn is_weekly_window(window: &RateLimitWindow) -> bool {
    window.limit_window_seconds == Some(WEEKLY_WINDOW_SECONDS)
}

pub fn parse_usage_payload(account_id: &str, payload: &RateLimitStatusPayload) -> UsageInfo {
    let (primary, secondary) = extract_rate_limits(payload.rate_limit.clone());
    UsageInfo {
        account_id: account_id.to_string(),
        plan_type: payload.plan_type.clone(),
        primary_used_percent: primary.as_ref().map(|window| window.used_percent),
        primary_window_minutes: primary
            .as_ref()
            .and_then(|window| window.limit_window_seconds)
            .map(|seconds| (i64::from(seconds) + 59) / 60),
        primary_resets_at: primary.as_ref().and_then(|window| window.reset_at),
        secondary_used_percent: secondary.as_ref().map(|window| window.used_percent),
        secondary_window_minutes: secondary
            .as_ref()
            .and_then(|window| window.limit_window_seconds)
            .map(|seconds| (i64::from(seconds) + 59) / 60),
        secondary_resets_at: secondary.as_ref().and_then(|window| window.reset_at),
        fetched_at: Some(now_ms()),
        error: None,
    }
}

fn parse_jwt_exp(token: &str) -> Option<i64> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(parts[1])
        .ok()?;
    let json: serde_json::Value = serde_json::from_slice(&payload).ok()?;
    json.get("exp").and_then(|value| value.as_i64())
}

pub fn access_token_needs_refresh(access_token: &str, now: i64) -> bool {
    match parse_jwt_exp(access_token) {
        Some(expiry) => expiry <= now + EXPIRY_SKEW_SECONDS,
        None => false,
    }
}

fn id_token_invalid_or_expired(id_token: &str, now: i64) -> bool {
    match parse_jwt_exp(id_token) {
        Some(expiry) => expiry <= now + EXPIRY_SKEW_SECONDS,
        None => true,
    }
}

#[derive(Debug, Clone, Deserialize)]
struct RefreshTokenResponse {
    #[serde(default)]
    id_token: Option<String>,
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MergedRefresh {
    id_token: String,
    access_token: String,
    refresh_token: String,
    id_token_error: Option<String>,
}

fn merge_refresh_response(
    current_id_token: String,
    current_refresh_token: String,
    refreshed: RefreshTokenResponse,
    now: i64,
) -> MergedRefresh {
    let (id_token, id_token_error) = match refreshed.id_token {
        Some(id_token) if id_token_invalid_or_expired(&id_token, now) => (
            current_id_token,
            Some("刷新返回的 id_token 无效或已过期。".to_string()),
        ),
        Some(id_token) => (id_token, None),
        None => (current_id_token, None),
    };
    MergedRefresh {
        id_token,
        access_token: refreshed.access_token,
        refresh_token: refreshed.refresh_token.unwrap_or(current_refresh_token),
        id_token_error,
    }
}

fn build_chatgpt_headers(
    access_token: &str,
    chatgpt_account_id: Option<&str>,
) -> Result<HeaderMap, String> {
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static(BROWSER_USER_AGENT));
    let auth = HeaderValue::from_str(&format!("Bearer {access_token}"))
        .map_err(|e| format!("访问令牌格式无效：{e}"))?;
    headers.insert(AUTHORIZATION, auth);
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/json, text/plain, */*"),
    );
    headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("en-US,en;q=0.9"));
    headers.insert(ORIGIN, HeaderValue::from_static(CHATGPT_ORIGIN));
    headers.insert(REFERER, HeaderValue::from_static(CHATGPT_ORIGIN));
    headers.insert(
        HeaderName::from_static("sec-fetch-dest"),
        HeaderValue::from_static("empty"),
    );
    headers.insert(
        HeaderName::from_static("sec-fetch-mode"),
        HeaderValue::from_static("cors"),
    );
    headers.insert(
        HeaderName::from_static("sec-fetch-site"),
        HeaderValue::from_static("same-origin"),
    );
    if let Some(account_id) = chatgpt_account_id {
        if let Ok(value) = HeaderValue::from_str(account_id) {
            headers.insert(HeaderName::from_static("chatgpt-account-id"), value);
        }
    }
    Ok(headers)
}

async fn send_usage_request(
    client: &Client,
    access_token: &str,
    chatgpt_account_id: Option<&str>,
) -> Result<Response, String> {
    let headers = build_chatgpt_headers(access_token, chatgpt_account_id)?;
    client
        .get(USAGE_URL)
        .headers(headers)
        .timeout(Duration::from_secs(USAGE_REQUEST_TIMEOUT_SECS))
        .send()
        .await
        .map_err(|e| format!("额度接口请求失败：{e}"))
}

fn extract_chatgpt_auth(account: &StoredAccount) -> Result<(String, Option<String>), String> {
    match &account.auth_data {
        AuthData::ChatGPT {
            id_token,
            access_token,
            account_id,
            ..
        } => Ok((
            access_token.clone(),
            account_id
                .clone()
                .or_else(|| parse_chatgpt_id_token_claims(id_token).account_id),
        )),
        AuthData::ApiKey { .. } => Err("账号未使用 ChatGPT OAuth，无法查询额度。".into()),
    }
}

/// Detect running `codex` / `codex app-server` processes (excluding the desktop app itself).
pub fn codex_process_running() -> bool {
    let Ok(output) = Command::new("ps").args(["-eo", "pid,command"]).output() else {
        return false;
    };
    detect_codex_in_process_list(&String::from_utf8_lossy(&output.stdout), std::process::id())
}

fn detect_codex_in_process_list(output: &str, self_pid: u32) -> bool {
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((pid_str, command)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let Ok(pid) = pid_str.trim().parse::<u32>() else {
            continue;
        };
        if pid == self_pid {
            continue;
        }
        let command = command.trim();
        if command.is_empty() {
            continue;
        }
        let lower = command.to_ascii_lowercase();
        if lower.contains("codex-switcher") || lower.contains("agentary") {
            continue;
        }
        let argv0 = command
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches('"');
        let basename = argv0.rsplit('/').next().unwrap_or(argv0);
        let basename = basename.to_ascii_lowercase();
        let is_codex =
            basename == "codex" || basename == "codex.exe" || basename.starts_with("codex-");
        if is_codex || lower.contains("codex app-server") {
            return true;
        }
    }
    false
}

fn sync_active_tokens_from_auth(
    store: &mut AccountsStore,
    codex_home: &Path,
    account_id: &str,
) -> bool {
    let Some(auth) = read_auth_json(codex_home).ok().flatten() else {
        return false;
    };
    let Some(tokens) = auth.tokens.as_ref() else {
        return false;
    };
    let Some(index) = store
        .accounts
        .iter()
        .position(|account| account.id == account_id)
    else {
        return false;
    };
    let existing_email = store.accounts[index].email.clone();
    let mut new_stored_id = None;
    let sync = match &store.accounts[index].auth_data {
        AuthData::ChatGPT {
            id_token,
            account_id: stored_account_id,
            ..
        } => {
            let stored_claims = parse_chatgpt_id_token_claims(id_token);
            let live_claims = parse_chatgpt_id_token_claims(&tokens.id_token);
            let stored_id = stored_claims
                .account_id
                .as_deref()
                .or(stored_account_id.as_deref());
            let live_id = live_claims
                .account_id
                .as_deref()
                .or(tokens.account_id.as_deref());
            let stored_email = stored_claims.email.as_deref().or(existing_email.as_deref());
            let email_ok = match (stored_email, live_claims.email.as_deref()) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                _ => true,
            };
            if stored_id.is_some() && stored_id == live_id && email_ok {
                new_stored_id = live_id.map(str::to_string);
                true
            } else {
                false
            }
        }
        AuthData::ApiKey { .. } => false,
    };
    if !sync {
        return false;
    }
    let mut changed = false;
    if let AuthData::ChatGPT {
        id_token,
        access_token,
        refresh_token,
        account_id: stored_account_id,
    } = &mut store.accounts[index].auth_data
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
        if let Some(id) = new_stored_id {
            if stored_account_id.as_deref() != Some(id.as_str()) {
                *stored_account_id = Some(id);
                changed = true;
            }
        }
    }
    changed
}

fn load_account_for_usage(
    root: &Path,
    codex_home: &Path,
    account_id: &str,
) -> Result<(StoredAccount, bool), String> {
    let _lock = lock_accounts(root)?;
    let mut store = load_store(root)?;
    let is_active = store.active_account_id.as_deref() == Some(account_id);
    let mut changed = false;
    if is_active {
        changed = sync_active_tokens_from_auth(&mut store, codex_home, account_id);
    }
    if changed {
        save_store(root, &store)?;
    }
    let account = store
        .accounts
        .iter()
        .find(|account| account.id == account_id)
        .cloned()
        .ok_or_else(|| format!("账号不存在：{account_id}"))?;
    Ok((account, is_active))
}

fn cached_or_empty(root: &Path, account_id: &str) -> UsageInfo {
    cached_usage_info(root, account_id).unwrap_or_else(|| UsageInfo {
        account_id: account_id.to_string(),
        ..UsageInfo::default()
    })
}

fn record_usage_error(root: &Path, account_id: &str, message: &str) {
    let _ = (|| -> Result<(), String> {
        let _lock = lock_accounts(root)?;
        let mut cache = load_usage_cache_locked(root)?;
        let entry = cache
            .entries
            .entry(account_id.to_string())
            .or_insert_with(|| UsageCacheEntry {
                fetched_at: now_ms(),
                ..UsageCacheEntry::default()
            });
        entry.error = Some(message.to_string());
        if entry.fetched_at == 0 {
            entry.fetched_at = now_ms();
        }
        save_usage_cache_locked(root, &cache)
    })();
}

fn update_account_plan_type(root: &Path, account_id: &str, plan_type: &str) {
    let _ = (|| -> Result<(), String> {
        let _lock = lock_accounts(root)?;
        let mut store = load_store(root)?;
        let Some(account) = store
            .accounts
            .iter_mut()
            .find(|account| account.id == account_id)
        else {
            return Ok(());
        };
        if account.plan_type.as_deref() == Some(plan_type) {
            return Ok(());
        }
        account.plan_type = Some(plan_type.to_string());
        save_store(root, &store)
    })();
}

async fn request_token_refresh(
    client: &Client,
    refresh_token: &str,
) -> Result<RefreshTokenResponse, String> {
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("client_id", OPENAI_CLIENT_ID),
    ];
    let mut last_error = None;
    let mut response = None;
    for attempt in 1..=REFRESH_ATTEMPTS {
        match client
            .post(format!(
                "{}/oauth/token",
                OPENAI_ISSUER.trim_end_matches('/')
            ))
            .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(ACCEPT, "application/json")
            .form(&form)
            .timeout(Duration::from_secs(REFRESH_TIMEOUT_SECS))
            .send()
            .await
        {
            Ok(resp) => {
                response = Some(resp);
                break;
            }
            Err(err) => {
                last_error = Some(err);
                if attempt < REFRESH_ATTEMPTS {
                    tokio::time::sleep(Duration::from_millis(250 * u64::from(attempt))).await;
                }
            }
        }
    }
    let Some(response) = response else {
        let error = last_error
            .map(|err| err.to_string())
            .unwrap_or_else(|| "未知错误".to_string());
        return Err(format!("刷新令牌请求失败：{error}"));
    };
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let preview: String = body.chars().take(300).collect();
        return Err(format!("刷新令牌失败（HTTP {status}）：{preview}"));
    }
    response
        .json::<RefreshTokenResponse>()
        .await
        .map_err(|e| format!("解析刷新令牌响应失败：{e}"))
}

async fn refresh_account_tokens(
    root: &Path,
    codex_home: &Path,
    account_id: &str,
    is_active: bool,
    skip_if_running: bool,
) -> Result<StoredAccount, String> {
    let _lock = lock_accounts(root)?;
    let mut store = load_store(root)?;
    let is_active_now = store.active_account_id.as_deref() == Some(account_id);
    let active = is_active || is_active_now;
    let mut changed = false;
    if is_active_now {
        changed = sync_active_tokens_from_auth(&mut store, codex_home, account_id);
    }
    let index = store
        .accounts
        .iter()
        .position(|account| account.id == account_id)
        .ok_or_else(|| format!("账号不存在：{account_id}"))?;
    if skip_if_running && active && codex_process_running() {
        if changed {
            save_store(root, &store)?;
        }
        return Ok(store.accounts[index].clone());
    }
    let (current_id_token, current_refresh_token, current_account_id) =
        match &store.accounts[index].auth_data {
            AuthData::ChatGPT {
                id_token,
                refresh_token,
                account_id,
                ..
            } => (id_token.clone(), refresh_token.clone(), account_id.clone()),
            AuthData::ApiKey { .. } => return Ok(store.accounts[index].clone()),
        };
    if current_refresh_token.trim().is_empty() {
        return Err("账号缺少 refresh_token，无法刷新登录。".into());
    }

    let client = build_http_client(root)?;
    let refreshed = request_token_refresh(&client, &current_refresh_token).await?;
    let now = chrono::Utc::now().timestamp();
    let merged = merge_refresh_response(current_id_token, current_refresh_token, refreshed, now);
    let claims = parse_chatgpt_id_token_claims(&merged.id_token);
    let next_account_id = claims.account_id.or(current_account_id);

    let updated = {
        let account = &mut store.accounts[index];
        if let AuthData::ChatGPT {
            id_token,
            access_token,
            refresh_token,
            account_id,
        } = &mut account.auth_data
        {
            *id_token = merged.id_token.clone();
            *access_token = merged.access_token.clone();
            *refresh_token = merged.refresh_token.clone();
            if next_account_id.is_some() {
                *account_id = next_account_id;
            }
        }
        if let Some(email) = claims.email {
            account.email = Some(email);
        }
        if let Some(plan_type) = claims.plan_type {
            account.plan_type = Some(plan_type);
        }
        if let Some(expires) = claims.subscription_expires_at {
            account.subscription_expires_at = Some(expires);
        }
        account.clone()
    };
    save_store(root, &store)?;

    // If the refreshed account is still active, keep ~/.codex/auth.json in sync.
    if store.active_account_id.as_deref() == Some(account_id) {
        let auth = auth_dot_json_for_account(&updated)?;
        write_auth_json(codex_home, &auth)?;
    }
    if let Some(error) = merged.id_token_error {
        return Err(error);
    }
    Ok(updated)
}

/// Fetch usage for one account, refreshing tokens on demand and updating the shared cache.
pub async fn fetch_usage_for_account(
    root: &Path,
    codex_home: &Path,
    account_id: &str,
) -> Result<UsageInfo, String> {
    let (account, is_active) = load_account_for_usage(root, codex_home, account_id)?;
    if !account.is_chatgpt() {
        return Err("API Key 账号不支持额度查询。".into());
    }
    if is_active && codex_process_running() {
        return Ok(cached_or_empty(root, account_id));
    }

    let mut current = account;
    if let AuthData::ChatGPT { access_token, .. } = &current.auth_data {
        if access_token_needs_refresh(access_token, chrono::Utc::now().timestamp()) {
            current = refresh_account_tokens(root, codex_home, account_id, is_active, true).await?;
        }
    }
    let (access_token, chatgpt_account_id) = extract_chatgpt_auth(&current)?;
    let client = build_http_client(root)?;
    let response =
        match send_usage_request(&client, &access_token, chatgpt_account_id.as_deref()).await {
            Ok(response) => response,
            Err(message) => {
                record_usage_error(root, account_id, &message);
                return Err(message);
            }
        };
    let response = if response.status() == StatusCode::UNAUTHORIZED {
        if is_active && codex_process_running() {
            return Ok(cached_or_empty(root, account_id));
        }
        let refreshed =
            match refresh_account_tokens(root, codex_home, account_id, is_active, true).await {
                Ok(account) => account,
                Err(message) => {
                    record_usage_error(root, account_id, &message);
                    return Err(message);
                }
            };
        let (access_token, chatgpt_account_id) = extract_chatgpt_auth(&refreshed)?;
        match send_usage_request(&client, &access_token, chatgpt_account_id.as_deref()).await {
            Ok(response) => response,
            Err(message) => {
                record_usage_error(root, account_id, &message);
                return Err(message);
            }
        }
    } else {
        response
    };

    let status = response.status();
    if status == StatusCode::FORBIDDEN {
        let message = "额度接口返回 403（可能被 Cloudflare 拦截），请稍后重试。".to_string();
        record_usage_error(root, account_id, &message);
        return Err(message);
    }
    if !status.is_success() {
        let message = format!("额度接口请求失败（HTTP {status}）。");
        record_usage_error(root, account_id, &message);
        return Err(message);
    }
    let body_text = match response.text().await {
        Ok(text) => text,
        Err(error) => {
            let message = format!("读取额度响应失败：{error}");
            record_usage_error(root, account_id, &message);
            return Err(message);
        }
    };
    let payload: RateLimitStatusPayload = match serde_json::from_str(&body_text) {
        Ok(payload) => payload,
        Err(error) => {
            let message = format!("解析额度响应失败：{error}");
            record_usage_error(root, account_id, &message);
            return Err(message);
        }
    };
    let info = parse_usage_payload(account_id, &payload);
    if let Some(plan_type) = info.plan_type.as_deref() {
        update_account_plan_type(root, account_id, plan_type);
    }
    let entry = UsageCacheEntry::from_usage_info(&info);
    merge_usage_cache_entry(root, account_id, &entry)?;
    Ok(info)
}

/// Refresh usage for all ChatGPT accounts with bounded concurrency.
pub async fn refresh_usage_all(root: &Path, codex_home: &Path) -> Result<Vec<UsageInfo>, String> {
    let store = load_store(root)?;
    let accounts: Vec<StoredAccount> = store
        .accounts
        .into_iter()
        .filter(|account| account.is_chatgpt())
        .collect();
    let semaphore = Arc::new(Semaphore::new(REFRESH_CONCURRENCY));
    let mut set = JoinSet::new();
    let mut order = Vec::with_capacity(accounts.len());
    for account in accounts {
        order.push(account.id.clone());
        let root = root.to_path_buf();
        let codex_home = codex_home.to_path_buf();
        let permits = semaphore.clone();
        set.spawn(async move {
            let _permit = permits.acquire_owned().await.ok();
            let account_id = account.id.clone();
            let result = fetch_usage_for_account(&root, &codex_home, &account_id).await;
            (account_id, result)
        });
    }
    let mut results_map: HashMap<String, UsageInfo> = HashMap::new();
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok((account_id, Ok(info))) => {
                results_map.insert(account_id, info);
            }
            Ok((account_id, Err(message))) => {
                let mut info = cached_usage_info(root, &account_id)
                    .unwrap_or_else(|| UsageInfo::error(&account_id, &message));
                if info.error.is_none() {
                    info.error = Some(message);
                }
                results_map.insert(account_id, info);
            }
            Err(_) => {}
        }
    }
    let mut results = Vec::with_capacity(order.len());
    for account_id in order {
        if let Some(info) = results_map.remove(&account_id) {
            results.push(info);
        } else {
            results.push(UsageInfo::error(&account_id, "额度刷新任务异常结束。"));
        }
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex_accounts::accounts_path;
    use crate::state::{write_json, ConnectorSettings};
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use serde_json::json;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new() -> Self {
            let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "agentary-codex-usage-test-{}-{id}",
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

    fn jwt_with_exp(exp: i64) -> String {
        let payload = URL_SAFE_NO_PAD.encode(format!(r#"{{"exp":{exp}}}"#));
        format!("header.{payload}.signature")
    }

    fn window(used_percent: f64, seconds: i32, reset_at: i64) -> RateLimitWindow {
        RateLimitWindow {
            used_percent,
            limit_window_seconds: Some(seconds),
            reset_at: Some(reset_at),
        }
    }

    #[test]
    fn keeps_legacy_session_and_weekly_windows_in_place() {
        let (session, weekly) = extract_rate_limits(Some(RateLimitDetails {
            primary_window: Some(window(27.0, SESSION_WINDOW_SECONDS, 1_800_000_000)),
            secondary_window: Some(window(82.0, WEEKLY_WINDOW_SECONDS, 1_800_500_000)),
        }));
        assert_eq!(
            session.and_then(|w| w.limit_window_seconds),
            Some(SESSION_WINDOW_SECONDS)
        );
        assert_eq!(
            weekly.and_then(|w| w.limit_window_seconds),
            Some(WEEKLY_WINDOW_SECONDS)
        );
    }

    #[test]
    fn moves_weekly_only_primary_window_to_weekly_slot() {
        let (session, weekly) = extract_rate_limits(Some(RateLimitDetails {
            primary_window: Some(window(35.0, WEEKLY_WINDOW_SECONDS, 1)),
            secondary_window: None,
        }));
        assert!(session.is_none());
        assert_eq!(weekly.map(|w| w.used_percent), Some(35.0));
    }

    #[test]
    fn moves_session_only_secondary_window_to_primary_slot() {
        let (session, weekly) = extract_rate_limits(Some(RateLimitDetails {
            primary_window: None,
            secondary_window: Some(window(12.0, SESSION_WINDOW_SECONDS, 2)),
        }));
        assert_eq!(session.map(|w| w.used_percent), Some(12.0));
        assert!(weekly.is_none());
    }

    #[test]
    fn restores_semantic_order_if_backend_reverses_windows() {
        let (session, weekly) = extract_rate_limits(Some(RateLimitDetails {
            primary_window: Some(window(82.0, WEEKLY_WINDOW_SECONDS, 3)),
            secondary_window: Some(window(27.0, SESSION_WINDOW_SECONDS, 4)),
        }));
        assert_eq!(session.map(|w| w.used_percent), Some(27.0));
        assert_eq!(weekly.map(|w| w.used_percent), Some(82.0));
    }

    #[test]
    fn preserves_unknown_windows_by_backend_position() {
        let (primary, secondary) = extract_rate_limits(Some(RateLimitDetails {
            primary_window: Some(window(11.0, 60 * 60, 5)),
            secondary_window: Some(window(22.0, 30 * 24 * 60 * 60, 6)),
        }));
        assert_eq!(primary.map(|w| w.used_percent), Some(11.0));
        assert_eq!(secondary.map(|w| w.used_percent), Some(22.0));
    }

    #[test]
    fn parses_usage_payload_with_resets_minutes_and_remaining_percent() {
        let payload: RateLimitStatusPayload = serde_json::from_str(
            r#"{
                "plan_type": "plus",
                "rate_limit": {
                    "primary_window": {"used_percent": 27.0, "limit_window_seconds": 18000, "reset_at": 1800000000},
                    "secondary_window": {"used_percent": 82.0, "limit_window_seconds": 604800, "reset_at": 1800500000}
                },
                "credits": {"has_credits": false, "unlimited": false}
            }"#,
        )
        .unwrap();
        let info = parse_usage_payload("local-id", &payload);
        assert_eq!(info.account_id, "local-id");
        assert_eq!(info.plan_type.as_deref(), Some("plus"));
        assert_eq!(info.primary_used_percent, Some(27.0));
        assert_eq!(info.primary_window_minutes, Some(300));
        assert_eq!(info.primary_resets_at, Some(1_800_000_000));
        assert_eq!(info.secondary_used_percent, Some(82.0));
        assert_eq!(info.secondary_window_minutes, Some(10080));
        assert_eq!(info.secondary_resets_at, Some(1_800_500_000));
        assert_eq!(remaining_percent(27.0), 73.0);
        assert_eq!(remaining_percent(82.0), 18.0);
        assert_eq!(remaining_percent(120.0), 0.0);
        assert_eq!(remaining_percent(-5.0), 100.0);
    }

    #[test]
    fn parses_reversed_weekly_and_session_windows_from_json() {
        let payload: RateLimitStatusPayload = serde_json::from_str(
            r#"{
                "plan_type": "pro",
                "rate_limit": {
                    "primary_window": {"used_percent": 50.0, "limit_window_seconds": 604800, "reset_at": 20},
                    "secondary_window": {"used_percent": 10.0, "limit_window_seconds": 18000, "reset_at": 10}
                }
            }"#,
        )
        .unwrap();
        let info = parse_usage_payload("id", &payload);
        assert_eq!(info.primary_used_percent, Some(10.0));
        assert_eq!(info.primary_resets_at, Some(10));
        assert_eq!(info.primary_window_minutes, Some(300));
        assert_eq!(info.secondary_used_percent, Some(50.0));
        assert_eq!(info.secondary_resets_at, Some(20));
        assert_eq!(info.secondary_window_minutes, Some(10080));
    }

    #[test]
    fn jwt_expiry_detection_and_refresh_merge_preserve_defaults() {
        let now = 1_800_000_000;
        assert!(!access_token_needs_refresh(&jwt_with_exp(now + 3_600), now));
        assert!(access_token_needs_refresh(&jwt_with_exp(now - 3_600), now));
        assert!(access_token_needs_refresh(&jwt_with_exp(now + 30), now));
        assert!(!access_token_needs_refresh("opaque-access-token", now));

        let current_id = jwt_with_exp(now + 3_600);
        let merged = merge_refresh_response(
            current_id.clone(),
            "old-refresh".into(),
            RefreshTokenResponse {
                id_token: None,
                access_token: "new-access".into(),
                refresh_token: None,
            },
            now,
        );
        assert_eq!(merged.id_token, current_id);
        assert_eq!(merged.access_token, "new-access");
        assert_eq!(merged.refresh_token, "old-refresh");
        assert!(merged.id_token_error.is_none());

        let new_id = jwt_with_exp(now + 7_200);
        let merged = merge_refresh_response(
            current_id.clone(),
            "old-refresh".into(),
            RefreshTokenResponse {
                id_token: Some(new_id.clone()),
                access_token: "new-access".into(),
                refresh_token: Some("rotated-refresh".into()),
            },
            now,
        );
        assert_eq!(merged.id_token, new_id);
        assert_eq!(merged.refresh_token, "rotated-refresh");
        assert!(merged.id_token_error.is_none());

        let merged = merge_refresh_response(
            current_id.clone(),
            "old-refresh".into(),
            RefreshTokenResponse {
                id_token: Some(jwt_with_exp(now - 10)),
                access_token: "new-access".into(),
                refresh_token: Some("rotated-refresh".into()),
            },
            now,
        );
        assert_eq!(merged.id_token, current_id);
        assert_eq!(merged.access_token, "new-access");
        assert_eq!(merged.refresh_token, "rotated-refresh");
        assert!(merged.id_token_error.is_some());

        let merged = merge_refresh_response(
            current_id.clone(),
            "old-refresh".into(),
            RefreshTokenResponse {
                id_token: Some("not-a-jwt".into()),
                access_token: "new-access".into(),
                refresh_token: None,
            },
            now,
        );
        assert_eq!(merged.id_token, current_id);
        assert!(merged.id_token_error.is_some());
    }

    #[test]
    fn cache_merge_preserves_other_accounts_and_error_update_keeps_fields() {
        let dir = TestDir::new();
        let entry_a = UsageCacheEntry {
            plan_type: Some("plus".into()),
            primary_used_percent: Some(27.0),
            primary_resets_at: Some(1_800_000_000),
            primary_window_minutes: Some(300),
            secondary_used_percent: Some(82.0),
            secondary_resets_at: Some(1_800_500_000),
            secondary_window_minutes: Some(10080),
            fetched_at: 1_700_000_000_000,
            error: None,
        };
        let entry_b = UsageCacheEntry {
            plan_type: Some("pro".into()),
            primary_used_percent: Some(5.0),
            fetched_at: 1_700_000_001_000,
            ..UsageCacheEntry::default()
        };
        merge_usage_cache_entry(&dir.path, "a", &entry_a).unwrap();
        merge_usage_cache_entry(&dir.path, "b", &entry_b).unwrap();
        let cache = load_usage_cache(&dir.path).unwrap();
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(cache.get("a").unwrap().primary_used_percent, Some(27.0));
        assert_eq!(cache.get("b").unwrap().plan_type.as_deref(), Some("pro"));

        record_usage_error(&dir.path, "a", "网络失败");
        let cache = load_usage_cache(&dir.path).unwrap();
        let a = cache.get("a").unwrap();
        assert_eq!(a.primary_used_percent, Some(27.0));
        assert_eq!(a.plan_type.as_deref(), Some("plus"));
        assert_eq!(a.error.as_deref(), Some("网络失败"));
        assert_eq!(a.fetched_at, 1_700_000_000_000);
        assert_eq!(cache.get("b").unwrap().primary_used_percent, Some(5.0));

        let info = cached_usage_info(&dir.path, "a").unwrap();
        assert_eq!(info.primary_used_percent, Some(27.0));
        assert_eq!(info.error.as_deref(), Some("网络失败"));
        let mode = fs::metadata(usage_cache_path(&dir.path))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn proxy_resolution_and_client_building_cover_settings_branches() {
        let dir = TestDir::new();
        let direct = ConnectorSettings {
            connector_proxy: String::new(),
            sync_interval_seconds: 30,
        };
        assert!(resolve_proxy_url(&direct).is_none());
        let explicit_direct = ConnectorSettings {
            connector_proxy: "direct".into(),
            sync_interval_seconds: 30,
        };
        assert!(resolve_proxy_url(&explicit_direct).is_none());
        let socks = ConnectorSettings {
            connector_proxy: "socks5://127.0.0.1:1080".into(),
            sync_interval_seconds: 30,
        };
        assert_eq!(
            resolve_proxy_url(&socks).as_deref(),
            Some("socks5://127.0.0.1:1080")
        );

        write_json(&dir.path.join("connector-settings.json"), &socks).unwrap();
        assert!(build_http_client(&dir.path).is_ok());
        assert!(build_http_client_for_proxy(Some("socks5://127.0.0.1:1080")).is_ok());
        assert!(build_http_client_for_proxy(None).is_ok());
        assert!(build_http_client_for_proxy(Some("not a proxy")).is_err());

        write_json(&dir.path.join("connector-settings.json"), &direct).unwrap();
        assert!(build_http_client(&dir.path).is_ok());
    }

    #[test]
    fn detects_codex_processes_and_ignores_desktop_self() {
        let sample = "\
PID COMMAND
1 /sbin/init
100 /usr/local/bin/codex
101 codex app-server
102 /usr/bin/agentary
103 /usr/bin/agentary-daemon
104 /opt/codex-switcher/codex-switcher
105 /usr/bin/node server.js
106 grep codex
";
        assert!(detect_codex_in_process_list(sample, 999));
        let only_self = "PID COMMAND\n100 /usr/local/bin/codex\n";
        assert!(!detect_codex_in_process_list(only_self, 100));
        let desktop = "PID COMMAND\n200 /opt/agentary/agentary\n201 /opt/codex-switcher/codex-switcher\n";
        assert!(!detect_codex_in_process_list(desktop, 999));
        let app_server = "PID COMMAND\n300 /usr/local/bin/codex app-server\n";
        assert!(detect_codex_in_process_list(app_server, 999));
    }

    #[test]
    fn store_fixture_can_be_loaded_by_usage_module() {
        let dir = TestDir::new();
        assert!(!accounts_path(&dir.path).exists());
        assert!(load_store(&dir.path).unwrap().accounts.is_empty());
        let _ = json!({});
    }
}
