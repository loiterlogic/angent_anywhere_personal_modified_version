//! Browser ChatGPT OAuth (PKCE S256) for the Codex account store.

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use super::{
    auth_dot_json_for_account, load_store, lock_accounts, parse_chatgpt_id_token_claims,
    save_store, write_auth_json, AuthData, StoredAccount, OPENAI_CLIENT_ID, OPENAI_ISSUER,
};
use crate::api::encode;

const DEFAULT_CALLBACK_PORT: u16 = 1455;
const CALLBACK_PATH: &str = "/auth/callback";
const LOGIN_TIMEOUT_SECS: u64 = 600;
const TOKEN_EXCHANGE_TIMEOUT_SECS: u64 = 25;
const OAUTH_SCOPE: &str = "openid profile email offline_access";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PkceCodes {
    pub code_verifier: String,
    pub code_challenge: String,
}

pub fn generate_pkce() -> PkceCodes {
    let mut bytes = [0u8; 64];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    let code_verifier = URL_SAFE_NO_PAD.encode(bytes);
    let digest = Sha256::digest(code_verifier.as_bytes());
    let code_challenge = URL_SAFE_NO_PAD.encode(digest);
    PkceCodes {
        code_verifier,
        code_challenge,
    }
}

pub fn generate_state() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn build_authorize_url(
    issuer: &str,
    client_id: &str,
    redirect_uri: &str,
    pkce: &PkceCodes,
    state: &str,
) -> String {
    let params = [
        ("response_type", "code"),
        ("client_id", client_id),
        ("redirect_uri", redirect_uri),
        ("scope", OAUTH_SCOPE),
        ("code_challenge", pkce.code_challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("id_token_add_organizations", "true"),
        ("codex_cli_simplified_flow", "true"),
        ("state", state),
        ("originator", "codex_cli_rs"),
    ];
    let query = params
        .iter()
        .map(|(key, value)| format!("{key}={}", encode(value)))
        .collect::<Vec<_>>()
        .join("&");
    format!("{}/oauth/authorize?{query}", issuer.trim_end_matches('/'))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OAuthTokens {
    pub id_token: String,
    pub access_token: String,
    pub refresh_token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LoginStatus {
    pub status: String,
    pub message: String,
    #[serde(default)]
    pub url: Option<String>,
}

impl Default for LoginStatus {
    fn default() -> Self {
        Self {
            status: "idle".into(),
            message: "点击“添加账号”开始登录。".into(),
            url: None,
        }
    }
}

struct LoginManagerInner {
    status: LoginStatus,
    generation: u64,
    task: Option<JoinHandle<()>>,
}

#[derive(Clone)]
pub struct LoginManager {
    inner: Arc<Mutex<LoginManagerInner>>,
}

impl Default for LoginManager {
    fn default() -> Self {
        Self::new()
    }
}

impl LoginManager {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(LoginManagerInner {
                status: LoginStatus::default(),
                generation: 0,
                task: None,
            })),
        }
    }

    pub fn status(&self) -> LoginStatus {
        self.inner.lock().unwrap().status.clone()
    }

    pub fn cancel(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.generation = inner.generation.wrapping_add(1);
        if let Some(handle) = inner.task.take() {
            handle.abort();
        }
        inner.status = LoginStatus {
            status: "idle".into(),
            message: "已取消登录。".into(),
            url: None,
        };
    }

    pub async fn start(&self, root: &Path, codex_home: &Path) -> Result<LoginStatus, String> {
        self.start_inner(root, codex_home, true).await
    }

    async fn start_inner(
        &self,
        root: &Path,
        codex_home: &Path,
        open_browser: bool,
    ) -> Result<LoginStatus, String> {
        let generation = {
            let mut inner = self.inner.lock().unwrap();
            inner.generation = inner.generation.wrapping_add(1);
            if let Some(handle) = inner.task.take() {
                handle.abort();
            }
            inner.generation
        };

        let listener = match TcpListener::bind(("127.0.0.1", DEFAULT_CALLBACK_PORT)).await {
            Ok(listener) => listener,
            Err(_) => TcpListener::bind(("127.0.0.1", 0))
                .await
                .map_err(|e| format!("无法启动本地登录回调服务：{e}"))?,
        };
        let port = listener
            .local_addr()
            .map_err(|e| format!("无法启动本地登录回调服务：{e}"))?
            .port();
        let redirect_uri = format!("http://localhost:{port}{CALLBACK_PATH}");
        let pkce = generate_pkce();
        let state = generate_state();
        let auth_url = build_authorize_url(
            OPENAI_ISSUER,
            OPENAI_CLIENT_ID,
            &redirect_uri,
            &pkce,
            &state,
        );

        let status = LoginStatus {
            status: "authorizing".into(),
            message: "请在浏览器中登录并授权。".into(),
            url: Some(auth_url.clone()),
        };
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.generation != generation {
                return Err("登录已取消。".into());
            }
            inner.status = status.clone();
        }

        let task_inner = self.inner.clone();
        let task_root = root.to_path_buf();
        let task_codex_home = codex_home.to_path_buf();
        let task_url = auth_url.clone();
        let handle = tokio::spawn(async move {
            let result = execute_login_flow(
                &listener,
                &state,
                &pkce,
                &redirect_uri,
                &task_root,
                &task_codex_home,
            )
            .await;
            let mut inner = task_inner.lock().unwrap();
            if inner.generation == generation {
                inner.task = None;
                inner.status = match result {
                    Ok(()) => LoginStatus {
                        status: "ready".into(),
                        message: "登录成功，账号已保存。".into(),
                        url: None,
                    },
                    Err(message) => LoginStatus {
                        status: "error".into(),
                        message,
                        url: Some(task_url),
                    },
                };
            }
        });
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.generation == generation {
                inner.task = Some(handle);
            } else {
                handle.abort();
            }
        }

        if open_browser {
            let _ = Command::new("xdg-open")
                .arg(&auth_url)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
        }
        Ok(status)
    }
}

static GLOBAL_LOGIN_MANAGER: OnceLock<LoginManager> = OnceLock::new();

pub fn login_manager() -> &'static LoginManager {
    GLOBAL_LOGIN_MANAGER.get_or_init(LoginManager::new)
}

pub async fn start_login(root: &Path, codex_home: &Path) -> Result<LoginStatus, String> {
    login_manager().start(root, codex_home).await
}

pub fn login_state() -> LoginStatus {
    login_manager().status()
}

pub fn cancel_login() {
    login_manager().cancel();
}

/// Save a completed OAuth login into the account store.
/// Existing `account_id` entries are updated in place (id + name preserved);
/// new accounts are appended without changing the active account.
pub fn save_login_account(
    root: &Path,
    codex_home: &Path,
    tokens: OAuthTokens,
) -> Result<StoredAccount, String> {
    let _lock = lock_accounts(root)?;
    let mut store = load_store(root)?;
    let claims = parse_chatgpt_id_token_claims(&tokens.id_token);
    let existing_index = claims.account_id.as_deref().and_then(|account_id| {
        store.accounts.iter().position(|account| {
            matches!(account.auth_data, AuthData::ChatGPT { .. })
                && account.chatgpt_account_id().as_deref() == Some(account_id)
        })
    });

    if let Some(index) = existing_index {
        let was_active =
            store.active_account_id.as_deref() == Some(store.accounts[index].id.as_str());
        let account = &mut store.accounts[index];
        match &mut account.auth_data {
            AuthData::ChatGPT {
                id_token,
                access_token,
                refresh_token,
                account_id,
            } => {
                *id_token = tokens.id_token;
                *access_token = tokens.access_token;
                *refresh_token = tokens.refresh_token;
                if let Some(current_id) = claims.account_id.clone() {
                    *account_id = Some(current_id);
                }
            }
            AuthData::ApiKey { .. } => return Err("无法更新 API Key 账号的 OAuth 令牌。".into()),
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
        let updated = account.clone();
        save_store(root, &store)?;
        if was_active {
            let auth = auth_dot_json_for_account(&updated)?;
            write_auth_json(codex_home, &auth)?;
        }
        return Ok(updated);
    }

    let account = StoredAccount::new_chatgpt(
        String::new(),
        claims.email,
        claims.plan_type,
        claims.subscription_expires_at,
        tokens.id_token,
        tokens.access_token,
        tokens.refresh_token,
        claims.account_id,
    );
    store.accounts.push(account.clone());
    save_store(root, &store)?;
    Ok(account)
}

async fn execute_login_flow(
    listener: &TcpListener,
    expected_state: &str,
    pkce: &PkceCodes,
    redirect_uri: &str,
    root: &Path,
    codex_home: &Path,
) -> Result<(), String> {
    let (code, mut stream) = tokio::time::timeout(
        Duration::from_secs(LOGIN_TIMEOUT_SECS),
        wait_callback(listener, expected_state),
    )
    .await
    .map_err(|_| "本次登录已超时，请重试。".to_string())??;

    let result = complete_login(root, codex_home, &code, pkce, redirect_uri).await;
    match result {
        Ok(_) => {
            respond_html(
                &mut stream,
                "200 OK",
                "登录成功 · Agentary",
                "ChatGPT 账号已保存，可以关闭此页面并回到桌面应用。",
            )
            .await;
            Ok(())
        }
        Err(message) => {
            let page = format!(
                "登录未能完成：{}。请回到桌面应用查看详情并重试。",
                escape_html(&message)
            );
            respond_html(&mut stream, "200 OK", "登录未完成 · Agentary", &page).await;
            Err(message)
        }
    }
}

async fn complete_login(
    root: &Path,
    codex_home: &Path,
    code: &str,
    pkce: &PkceCodes,
    redirect_uri: &str,
) -> Result<StoredAccount, String> {
    let tokens =
        exchange_code_for_tokens(OPENAI_ISSUER, OPENAI_CLIENT_ID, redirect_uri, pkce, code).await?;
    save_login_account(root, codex_home, tokens)
}

async fn exchange_code_for_tokens(
    issuer: &str,
    client_id: &str,
    redirect_uri: &str,
    pkce: &PkceCodes,
    code: &str,
) -> Result<OAuthTokens, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(TOKEN_EXCHANGE_TIMEOUT_SECS))
        .build()
        .map_err(|e| format!("初始化登录客户端失败：{e}"))?;
    let form = [
        ("grant_type", "authorization_code"),
        ("client_id", client_id),
        ("code", code),
        ("code_verifier", pkce.code_verifier.as_str()),
        ("redirect_uri", redirect_uri),
    ];
    let response = client
        .post(format!("{}/oauth/token", issuer.trim_end_matches('/')))
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(ACCEPT, "application/json")
        .form(&form)
        .timeout(Duration::from_secs(TOKEN_EXCHANGE_TIMEOUT_SECS))
        .send()
        .await
        .map_err(|e| format!("换取登录令牌失败：{e}"))?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let preview: String = body.chars().take(300).collect();
        return Err(format!("换取登录令牌失败（HTTP {status}）：{preview}"));
    }
    response
        .json::<OAuthTokens>()
        .await
        .map_err(|e| format!("解析登录令牌失败：{e}"))
}

async fn wait_callback(
    listener: &TcpListener,
    expected_state: &str,
) -> Result<(String, TcpStream), String> {
    loop {
        let (mut stream, _) = listener
            .accept()
            .await
            .map_err(|e| format!("本地回调服务异常：{e}"))?;
        let mut buffer = vec![0u8; 8192];
        let read =
            match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buffer)).await {
                Ok(Ok(count)) => count,
                _ => {
                    drop(stream);
                    continue;
                }
            };
        if read == 0 {
            continue;
        }
        let request = String::from_utf8_lossy(&buffer[..read]);
        let first_line = request.lines().next().unwrap_or_default();
        let mut parts = first_line.split_whitespace();
        let method = parts.next().unwrap_or_default();
        let target = parts.next().unwrap_or_default();
        if method != "GET" {
            respond_html(
                &mut stream,
                "405 Method Not Allowed",
                "请求无效",
                "仅支持 GET。",
            )
            .await;
            continue;
        }
        let parsed = url::Url::parse(&format!("http://127.0.0.1{target}")).ok();
        let Some(parsed) = parsed else {
            respond_html(&mut stream, "400 Bad Request", "请求无效", "回调地址无效。").await;
            continue;
        };
        if parsed.path() != CALLBACK_PATH {
            respond_html(&mut stream, "404 Not Found", "Not Found", "页面不存在。").await;
            continue;
        }
        let params: HashMap<String, String> =
            url::form_urlencoded::parse(parsed.query().unwrap_or_default().as_bytes())
                .into_owned()
                .collect();
        let incoming_state = params.get("state").cloned().unwrap_or_default();
        if incoming_state != expected_state {
            respond_html(
                &mut stream,
                "400 Bad Request",
                "授权校验失败",
                "OAuth state 不匹配，请回到桌面应用重新登录。",
            )
            .await;
            return Err("授权校验失败，请重试。".into());
        }
        if let Some(error) = params.get("error") {
            let description = params
                .get("error_description")
                .map(String::as_str)
                .unwrap_or("未提供详情");
            respond_html(
                &mut stream,
                "200 OK",
                "已取消授权 · Agentary",
                "你已取消授权，可以关闭此页面。",
            )
            .await;
            return Err(format!("授权未完成：{error}（{description}）。"));
        }
        let Some(code) = params.get("code").cloned().filter(|code| !code.is_empty()) else {
            respond_html(
                &mut stream,
                "400 Bad Request",
                "缺少授权码",
                "回调中没有授权码，请回到桌面应用重新登录。",
            )
            .await;
            return Err("授权回调缺少授权码，请重试。".into());
        };
        return Ok((code, stream));
    }
}

async fn respond_html(stream: &mut TcpStream, status: &str, title: &str, message: &str) {
    let body = format!(
        "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{title}</title><style>\
         :root{{color-scheme:light dark;--bg:#fff;--fg:#111;--muted:#666}}@media(prefers-color-scheme:dark){{:root{{--bg:#0c0d10;--fg:#f4f4f5;--muted:#a1a1aa}}}}\
         *{{box-sizing:border-box}}body{{margin:0;min-height:100vh;display:grid;place-items:center;background:var(--bg);color:var(--fg);font-family:system-ui,-apple-system,\"PingFang SC\",\"Microsoft YaHei\",sans-serif}}\
         main{{max-width:560px;padding:40px 28px;text-align:center}}h1{{margin:0 0 16px;font-size:24px;font-weight:600}}p{{margin:0;color:var(--muted);line-height:1.8;font-size:15px}}</style></head>\
         <body><main><h1>{title}</h1><p>{message}</p></main></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.flush().await;
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex_accounts::{read_auth_json, save_store, AccountsStore, AuthData};
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use serde_json::json;
    use std::fs;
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
                "agentary-codex-oauth-test-{}-{id}",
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

    fn id_token(account_id: &str, email: &str, plan: &str) -> String {
        jwt(json!({
            "email": email,
            "https://api.openai.com/auth": {
                "chatgpt_plan_type": plan,
                "chatgpt_account_id": account_id,
                "chatgpt_subscription_active_until": "2026-04-23T05:03:38+00:00"
            }
        }))
    }

    fn stored_account(account_id: &str, email: &str, name: &str, suffix: &str) -> StoredAccount {
        StoredAccount::new_chatgpt(
            name.into(),
            Some(email.into()),
            Some("plus".into()),
            None,
            id_token(account_id, email, "plus"),
            format!("access-{suffix}"),
            format!("refresh-{suffix}"),
            Some(account_id.into()),
        )
    }

    #[test]
    fn pkce_and_authorize_url_contain_expected_parameters() {
        let pkce = generate_pkce();
        let expected_challenge =
            URL_SAFE_NO_PAD.encode(Sha256::digest(pkce.code_verifier.as_bytes()));
        assert_eq!(pkce.code_challenge, expected_challenge);
        assert!(pkce.code_verifier.len() >= 43);
        assert_ne!(generate_state(), generate_state());

        let state = "state-123";
        let redirect = "http://localhost:1455/auth/callback";
        let url = build_authorize_url(OPENAI_ISSUER, OPENAI_CLIENT_ID, redirect, &pkce, state);
        let parsed = url::Url::parse(&url).unwrap();
        assert_eq!(
            parsed.origin().ascii_serialization(),
            "https://auth.openai.com"
        );
        assert_eq!(parsed.path(), "/oauth/authorize");
        let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
        assert_eq!(
            params.get("response_type").map(String::as_str),
            Some("code")
        );
        assert_eq!(
            params.get("client_id").map(String::as_str),
            Some("app_EMoamEEZ73f0CkXaXp7hrann")
        );
        assert_eq!(
            params.get("redirect_uri").map(String::as_str),
            Some(redirect)
        );
        assert_eq!(
            params.get("scope").map(String::as_str),
            Some("openid profile email offline_access")
        );
        assert_eq!(
            params.get("code_challenge").map(String::as_str),
            Some(pkce.code_challenge.as_str())
        );
        assert_eq!(
            params.get("code_challenge_method").map(String::as_str),
            Some("S256")
        );
        assert_eq!(
            params.get("id_token_add_organizations").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            params.get("codex_cli_simplified_flow").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            params.get("originator").map(String::as_str),
            Some("codex_cli_rs")
        );
        assert_eq!(params.get("state").map(String::as_str), Some(state));
    }

    #[test]
    fn duplicate_login_updates_existing_account_and_active_auth_json() {
        let dir = TestDir::new();
        let codex_home = dir.path.join("codex");
        let existing = stored_account("acct-a", "old@example.com", "My Name", "old");
        let existing_id = existing.id.clone();
        save_store(
            &dir.path,
            &AccountsStore {
                version: 1,
                accounts: vec![existing],
                active_account_id: Some(existing_id.clone()),
                masked_account_ids: vec![],
            },
        )
        .unwrap();

        let tokens = OAuthTokens {
            id_token: id_token("acct-a", "new@example.com", "pro"),
            access_token: "access-new".into(),
            refresh_token: "refresh-new".into(),
        };
        let saved = save_login_account(&dir.path, &codex_home, tokens.clone()).unwrap();
        assert_eq!(saved.id, existing_id);
        assert_eq!(saved.name, "My Name");
        assert_eq!(saved.email.as_deref(), Some("new@example.com"));
        assert_eq!(saved.plan_type.as_deref(), Some("pro"));

        let store = load_store(&dir.path).unwrap();
        assert_eq!(store.accounts.len(), 1);
        assert_eq!(
            store.active_account_id.as_deref(),
            Some(existing_id.as_str())
        );
        match &store.accounts[0].auth_data {
            AuthData::ChatGPT {
                id_token,
                access_token,
                refresh_token,
                ..
            } => {
                assert_eq!(id_token, &tokens.id_token);
                assert_eq!(access_token, "access-new");
                assert_eq!(refresh_token, "refresh-new");
            }
            _ => panic!("expected chatgpt account"),
        }
        let auth = read_auth_json(&codex_home).unwrap().unwrap();
        let auth_tokens = auth.tokens.unwrap();
        assert_eq!(auth_tokens.id_token, tokens.id_token);
        assert_eq!(auth_tokens.access_token, "access-new");
        assert_eq!(auth_tokens.refresh_token, "refresh-new");
        assert!(auth.last_refresh.is_some());
        let mode = fs::metadata(crate::codex_accounts::auth_json_path(&codex_home))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn login_for_inactive_account_does_not_switch_or_touch_auth_json() {
        let dir = TestDir::new();
        let codex_home = dir.path.join("codex");
        let active = stored_account("acct-active", "active@example.com", "Active", "a");
        let active_id = active.id.clone();
        let other = stored_account("acct-b", "b@example.com", "Bob", "b");
        let other_id = other.id.clone();
        save_store(
            &dir.path,
            &AccountsStore {
                version: 1,
                accounts: vec![active, other],
                active_account_id: Some(active_id.clone()),
                masked_account_ids: vec![],
            },
        )
        .unwrap();

        let saved = save_login_account(
            &dir.path,
            &codex_home,
            OAuthTokens {
                id_token: id_token("acct-b", "b@example.com", "team"),
                access_token: "access-b2".into(),
                refresh_token: "refresh-b2".into(),
            },
        )
        .unwrap();
        assert_eq!(saved.id, other_id);
        assert_eq!(saved.plan_type.as_deref(), Some("team"));
        let store = load_store(&dir.path).unwrap();
        assert_eq!(store.active_account_id.as_deref(), Some(active_id.as_str()));
        assert!(!crate::codex_accounts::auth_json_path(&codex_home).exists());
    }

    #[test]
    fn new_login_creates_account_without_activating() {
        let dir = TestDir::new();
        let codex_home = dir.path.join("codex");
        save_store(&dir.path, &AccountsStore::default()).unwrap();
        let saved = save_login_account(
            &dir.path,
            &codex_home,
            OAuthTokens {
                id_token: id_token("acct-new", "fresh@example.com", "plus"),
                access_token: "access-new".into(),
                refresh_token: "refresh-new".into(),
            },
        )
        .unwrap();
        assert_eq!(saved.name, "fresh@example.com");
        let store = load_store(&dir.path).unwrap();
        assert_eq!(store.accounts.len(), 1);
        assert!(store.active_account_id.is_none());
        assert!(!crate::codex_accounts::auth_json_path(&codex_home).exists());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn cancel_login_keeps_store_and_auth_unchanged() {
        let dir = TestDir::new();
        let codex_home = dir.path.join("codex");
        let store_path = crate::codex_accounts::accounts_path(&dir.path);
        save_store(&dir.path, &AccountsStore::default()).unwrap();
        let before = fs::read(&store_path).unwrap();

        let manager = LoginManager::new();
        let status = manager
            .start_inner(&dir.path, &codex_home, false)
            .await
            .unwrap();
        assert_eq!(status.status, "authorizing");
        assert!(status.url.is_some());
        assert_eq!(manager.status().status, "authorizing");

        manager.cancel();
        assert_eq!(manager.status().status, "idle");
        assert_eq!(fs::read(&store_path).unwrap(), before);
        assert!(!crate::codex_accounts::auth_json_path(&codex_home).exists());
    }

    #[tokio::test(flavor = "current_thread")]
    async fn state_mismatch_fails_without_writing_store() {
        let dir = TestDir::new();
        let codex_home = dir.path.join("codex");
        let store_path = crate::codex_accounts::accounts_path(&dir.path);
        save_store(&dir.path, &AccountsStore::default()).unwrap();
        let before = fs::read(&store_path).unwrap();

        let manager = LoginManager::new();
        let status = manager
            .start_inner(&dir.path, &codex_home, false)
            .await
            .unwrap();
        let auth_url = status.url.unwrap();
        let parsed = url::Url::parse(&auth_url).unwrap();
        let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
        let redirect = url::Url::parse(params.get("redirect_uri").unwrap()).unwrap();
        let port = redirect.port().unwrap();

        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream
            .write_all(
                b"GET /auth/callback?state=wrong&code=abc HTTP/1.1\r\nHost: localhost\r\n\r\n",
            )
            .await
            .unwrap();
        let mut response = Vec::new();
        let _ =
            tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut response)).await;

        let mut final_status = manager.status();
        for _ in 0..50 {
            final_status = manager.status();
            if final_status.status == "error" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(final_status.status, "error");
        assert!(final_status.message.contains("校验"));
        assert_eq!(fs::read(&store_path).unwrap(), before);
        assert!(!crate::codex_accounts::auth_json_path(&codex_home).exists());
    }
}
