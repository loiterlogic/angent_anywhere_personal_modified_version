//! Raccoon (商汤小浣熊) web login.
//!
//! Mirrors the desktop client's loopback web-login flow (the client itself
//! falls back to it when the `office-raccoon://` deep link is not registered):
//! 1. bind an ephemeral `127.0.0.1:<port>` HTTP receiver on `/auth/callback`
//! 2. open `{site}/authorize?login_source=desktop&appname=…&desktop_callback=loopback&redirect=http://127.0.0.1:<port>/auth/callback&state=<state>&lang=zh`
//! 3. the browser finishes the login on the site and is redirected back with `?code=…&state=…`
//! 4. `POST {site}/api/web/auth/v1/login_with_authorization_code` with `{"authorization_code": code}`
//!    → `{code: 0, data: {access_token, refresh_token?, office_identity, office_org_name, office_org_role}}`
//!
//! IAM access tokens are JWTs (`iss: "xiaohuanxiong.com/iam"`); the desktop
//! client does not treat a refresh token as mandatory for them. The gateway's
//! raccoon provider refreshes through `POST /api/web/auth/v1/refresh` with the
//! returned `refresh_token`.

use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::common::jwt_exp_ms;

const SITE_BASE: &str = "https://xiaohuanxiong.com";
const AUTH_PREFIX: &str = "/api/web/auth/v1";
const AUTHORIZE_PATH: &str = "/authorize";
const CALLBACK_PATH: &str = "/auth/callback";
const APP_NAME: &str = "办公小浣熊客户端";
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(600);
const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_REQUEST_BYTES: usize = 16 * 1024;

/// Auth-API origin for the raccoon channel. Kept as a function so tests can
/// point it at a mock server.
pub fn auth_base() -> String {
    SITE_BASE.to_string()
}

/// Build the authorize URL for a loopback callback receiver.
pub fn authorize_url(redirect: &str, state: &str) -> String {
    let query = [
        ("login_source", "desktop".to_string()),
        ("appname", APP_NAME.to_string()),
        ("desktop_callback", "loopback".to_string()),
        ("redirect", redirect.to_string()),
        ("state", state.to_string()),
        ("lang", "zh".to_string()),
    ]
    .iter()
    .map(|(k, v)| format!("{k}={}", percent_encode(v)))
    .collect::<Vec<_>>()
    .join("&");
    format!("{SITE_BASE}{AUTHORIZE_PATH}?{query}")
}

fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        let keep = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~');
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// 32 random bytes as 64 lowercase hex chars (the site requires exactly this shape).
fn random_state() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Extract `code` from a callback target (`/auth/callback?code=…&state=…`).
/// Returns `None` when the path, the state, or the query shape is wrong.
pub fn parse_callback(target: &str, expected_state: &str) -> Option<String> {
    let query = target.strip_prefix(CALLBACK_PATH)?.strip_prefix('?')?;
    let mut code: Option<String> = None;
    let mut state: Option<String> = None;
    for pair in query.split('&') {
        let (key, value) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => continue,
        };
        let decoded = percent_decode(value);
        match key {
            "code" if code.is_none() => code = Some(decoded),
            "state" if state.is_none() => state = Some(decoded),
            _ => {}
        }
    }
    let code = code?;
    let state = state?;
    if state != expected_state || code.is_empty() || code.len() > 4096 {
        return None;
    }
    if code.chars().any(|c| c.is_control()) {
        return None;
    }
    Some(code)
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                if let Ok(byte) = u8::from_str_radix(&value[i + 1..i + 3], 16) {
                    out.push(byte);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn callback_page(ok: bool) -> &'static str {
    if ok {
        "<!doctype html><html lang=\"zh\"><meta charset=\"utf-8\"><title>小浣熊</title><h1>登录成功</h1><p>可以关闭此页面，返回 Agentary。</p></html>"
    } else {
        "<!doctype html><html lang=\"zh\"><meta charset=\"utf-8\"><title>小浣熊</title><h1>登录回调无效</h1><p>请从 Agentary 重新发起网页登录。</p></html>"
    }
}

/// Read one HTTP request head from the connection and return its target.
async fn read_request_target(stream: &mut tokio::net::TcpStream) -> Option<String> {
    let mut buffer = Vec::with_capacity(1024);
    loop {
        let mut chunk = [0u8; 1024];
        let read = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut chunk))
            .await
            .ok()?
            .ok()?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.windows(4).any(|w| w == b"\r\n\r\n") || buffer.len() > MAX_REQUEST_BYTES {
            break;
        }
    }
    let text = String::from_utf8_lossy(&buffer);
    let mut lines = text.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?;
    let target = parts.next()?;
    if !method.eq_ignore_ascii_case("GET") {
        return None;
    }
    Some(target.to_string())
}

async fn respond(stream: &mut tokio::net::TcpStream, status: u16, body: &str) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        409 => "Conflict",
        _ => "Error",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// Start a web login: bind the loopback receiver, return the authorize URL
/// and a task that resolves to the gateway's raccoon credential blob
/// (`access_token`, `refresh_token`, `expires_at`, `uid`, `nickname`,
/// `office_identity`, `office_org_name`, `office_org_role`).
pub async fn start_web_login(
) -> Result<(tokio::task::JoinHandle<Result<Value, String>>, String), String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("小浣熊登录回调端口绑定失败：{e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("小浣熊登录回调端口读取失败：{e}"))?
        .port();
    let state = random_state();
    let redirect = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");
    let url = authorize_url(&redirect, &state);
    let state_for_task = state.clone();
    let handle = tokio::spawn(async move { wait_and_exchange(listener, &state_for_task).await });
    Ok((handle, url))
}

async fn wait_and_exchange(listener: TcpListener, state: &str) -> Result<Value, String> {
    let deadline = tokio::time::Instant::now() + CALLBACK_TIMEOUT;
    loop {
        let accepted = tokio::time::timeout_at(deadline, listener.accept()).await;
        let Ok(Ok((mut stream, peer))) = accepted else {
            return Err("登录超时，请重新发起网页登录".into());
        };
        if !peer.ip().is_loopback() {
            continue;
        }
        let target = match read_request_target(&mut stream).await {
            Some(target) => target,
            None => {
                respond(&mut stream, 400, callback_page(false)).await;
                continue;
            }
        };
        let Some(code) = parse_callback(&target, state) else {
            respond(&mut stream, 400, callback_page(false)).await;
            continue;
        };
        match exchange_code(&code).await {
            Ok(credential) => {
                respond(&mut stream, 200, callback_page(true)).await;
                return Ok(credential);
            }
            Err(message) => {
                respond(&mut stream, 200, callback_page(false)).await;
                return Err(message);
            }
        }
    }
}

/// Exchange the one-time authorization code for tokens and profile fields.
async fn exchange_code(code: &str) -> Result<Value, String> {
    let client = reqwest::Client::builder()
        .timeout(EXCHANGE_TIMEOUT)
        .build()
        .map_err(|e| format!("小浣熊登录客户端初始化失败：{e}"))?;
    let base = auth_base();
    let url = format!("{base}{AUTH_PREFIX}/login_with_authorization_code");
    let response = client
        .post(&url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .json(&json!({"authorization_code": code}))
        .send()
        .await
        .map_err(|e| format!("兑换授权码请求失败：{e}"))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    let document: Value = serde_json::from_str(&text)
        .map_err(|e| format!("兑换授权码响应解析失败（HTTP {status}）：{e}"))?;
    let code_value = document.get("code").and_then(Value::as_i64).unwrap_or(-1);
    if code_value == 200035 {
        return Err("授权码已失效，请重新发起网页登录".into());
    }
    if !status.is_success() || code_value != 0 {
        let message = document
            .get("message")
            .or_else(|| document.get("msg"))
            .and_then(Value::as_str)
            .unwrap_or("未知错误");
        return Err(format!(
            "兑换授权码失败（HTTP {status} / {code_value}）：{message}"
        ));
    }
    let data = document.get("data").cloned().unwrap_or(Value::Null);
    build_credential(&data)
}

/// `GET /api/web/auth/v1/user_info`: returns name / phone for display. Best
/// effort; failures leave the credential unchanged.
pub async fn fetch_user_info(access_token: &str) -> Option<Value> {
    let client = reqwest::Client::builder()
        .timeout(EXCHANGE_TIMEOUT)
        .build()
        .ok()?;
    let response = client
        .get(format!("{}{AUTH_PREFIX}/user_info", auth_base()))
        .header("Authorization", format!("Bearer {access_token}"))
        .header("Accept", "application/json")
        .header("X-Raccoon-Language", "zh")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let document: Value = response.json().await.ok()?;
    if document.get("code").and_then(Value::as_i64) != Some(0) {
        return None;
    }
    document.get("data").cloned()
}

/// Shape the exchange `data` into the gateway's flat raccoon credential. The
/// uid is pulled out of the IAM access token (`sub`); a missing token is an
/// error.
pub fn build_credential(data: &Value) -> Result<Value, String> {
    let access_token = text_field(data, "access_token");
    if access_token.is_empty() {
        return Err("登录响应缺少 access_token".into());
    }
    let refresh_token = text_field(data, "refresh_token");
    let claims = jwt_claims(&access_token);
    let uid = {
        let sub = text_field(&claims, "sub");
        if sub.is_empty() {
            text_field(data, "user_id")
        } else {
            sub
        }
    };
    let expires_at = jwt_exp_ms(&access_token).unwrap_or(0);
    let mut credential = json!({
        "access_token": access_token,
        "refresh_token": refresh_token,
        "expires_at": expires_at,
        "uid": uid,
        "user_id": uid,
    });
    let nickname = text_field(data, "nickname");
    if !nickname.is_empty() {
        credential["nickname"] = Value::String(nickname);
    }
    for (source, target) in [
        ("office_identity", "office_identity"),
        ("office_org_name", "office_org_name"),
        ("office_org_role", "office_org_role"),
    ] {
        let value = text_field(data, source);
        if !value.is_empty() {
            credential[target] = Value::String(value);
        }
    }
    if uid.is_empty() {
        return Err("无法识别账号：访问令牌里没有 sub".into());
    }
    Ok(credential)
}

fn text_field(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.trim().to_string(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

/// Best-effort JWT payload decode (`sub`, `exp`, `iss`).
fn jwt_claims(token: &str) -> Value {
    use base64::Engine;
    let Some(payload) = token.split('.').nth(1) else {
        return Value::Null;
    };
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(payload));
    decoded
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    #[test]
    fn authorize_url_carries_loopback_contract() {
        let state = "ab".repeat(32);
        let redirect = "http://127.0.0.1:45999/auth/callback";
        let url = authorize_url(redirect, &state);
        assert!(url.starts_with("https://xiaohuanxiong.com/authorize?"));
        assert!(url.contains("login_source=desktop"));
        assert!(url.contains("desktop_callback=loopback"));
        assert!(url.contains("redirect=http%3A%2F%2F127.0.0.1%3A45999%2Fauth%2Fcallback"));
        assert!(url.contains(&format!("state={state}")));
        assert!(url.contains("lang=zh"));
        assert!(url.contains("appname=%E5%8A%9E"));
    }

    #[test]
    fn callback_requires_matching_state_and_path() {
        let state = "ab".repeat(32);
        assert_eq!(
            parse_callback(&format!("/auth/callback?code=abc123&state={state}"), &state).as_deref(),
            Some("abc123")
        );
        assert_eq!(
            parse_callback(&format!("/auth/callback?state={state}&code=a%2Fb"), &state).as_deref(),
            Some("a/b")
        );
        // wrong state / path / missing code
        assert!(parse_callback("/auth/callback?code=abc&state=zz", &state).is_none());
        assert!(parse_callback(&format!("/other?code=abc&state={state}"), &state).is_none());
        assert!(parse_callback(&format!("/auth/callback?state={state}"), &state).is_none());
    }

    #[test]
    fn random_state_is_64_hex() {
        let state = random_state();
        assert_eq!(state.len(), 64);
        assert!(state.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn build_credential_reads_iam_sub_and_org_fields() {
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(br#"{"sub":"pu-123","iss":"xiaohuanxiong.com/iam","exp":1800594644}"#);
        let token = format!("h.{payload}.s");
        let data = json!({
            "access_token": token,
            "refresh_token": "rt-1",
            "office_identity": "personal",
            "office_org_name": "",
            "office_org_role": "",
        });
        let credential = build_credential(&data).unwrap();
        assert_eq!(credential["uid"], "pu-123");
        assert_eq!(credential["user_id"], "pu-123");
        assert_eq!(credential["refresh_token"], "rt-1");
        assert_eq!(credential["expires_at"], 1800594644000i64);
        assert_eq!(credential["office_identity"], "personal");
        assert!(build_credential(&json!({})).is_err());
    }
}
