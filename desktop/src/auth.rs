use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::api::{self, OAUTH_CLIENT_ID};
use crate::binding::{self, BindingError};
use crate::ipc;
use crate::state::{self, now_ms, Account, AppCore};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginState {
    pub status: String,
    pub message: String,
    pub flow_id: Option<String>,
    pub url: Option<String>,
}

impl Default for LoginState {
    fn default() -> Self {
        Self {
            status: "idle".into(),
            message: "登录后，将为这台电脑建立连接。".into(),
            flow_id: None,
            url: None,
        }
    }
}

fn set_login(
    core: &AppCore,
    status: &str,
    message: &str,
    flow_id: Option<String>,
    url: Option<String>,
) {
    let mut guard = core.login.lock().unwrap();
    *guard = LoginState {
        status: status.to_string(),
        message: message.to_string(),
        flow_id,
        url,
    };
}

pub fn reset_login(core: &AppCore, message: &str) {
    set_login(core, "idle", message, None, None);
}

pub fn cancel_login_task(core: &AppCore) {
    if let Some(handle) = core.login_task.lock().unwrap().take() {
        handle.abort();
    }
    let current = core.login.lock().unwrap().clone();
    if current.status == "authorizing"
        || current.status == "pairing"
        || current.status == "starting"
    {
        set_login(core, "idle", "已取消登录。", None, None);
    }
}

fn random_token(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buffer);
    URL_SAFE_NO_PAD.encode(buffer)
}

fn code_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

pub async fn start_login(core: Arc<AppCore>) -> Result<Value, String> {
    cancel_login_task(&core);
    let base = core.inner.lock().unwrap().settings.api_base_url.clone();
    api::check_server(&base).await.map_err(|e| e.to_string())?;

    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| format!("无法启动本地登录回调服务：{e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("无法启动本地登录回调服务：{e}"))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/oauth/callback");
    let state = random_token(32);
    let verifier = random_token(48);
    let challenge = code_challenge(&verifier);
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("response_type", "code")
        .append_pair("client_id", OAUTH_CLIENT_ID)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("code_challenge", &challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("scope", "profile")
        .append_pair("state", &state)
        .finish();
    let auth_url = format!("{base}/#/plugin-oauth?{query}");
    let flow_id = binding::random_uuid();
    set_login(
        &core,
        "authorizing",
        "请在浏览器中登录并授权。",
        Some(flow_id.clone()),
        Some(auth_url.clone()),
    );
    core.log(&format!("login started flow={flow_id} base={base}"));

    let task_core = core.clone();
    let task_state = state.clone();
    let task_redirect = redirect_uri.clone();
    let task_url = auth_url.clone();
    let handle = tokio::spawn(async move {
        run_login_flow(
            task_core,
            listener,
            task_state,
            verifier,
            task_redirect,
            base,
            flow_id,
            task_url,
        )
        .await;
    });
    *core.login_task.lock().unwrap() = Some(handle);

    let _ = Command::new("xdg-open")
        .arg(&auth_url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    Ok(json!({ "url": auth_url }))
}

enum Callback {
    Code { code: String, stream: TcpStream },
    Denied,
}

#[allow(clippy::too_many_arguments)]
async fn run_login_flow(
    core: Arc<AppCore>,
    listener: TcpListener,
    expected_state: String,
    verifier: String,
    redirect_uri: String,
    base: String,
    flow_id: String,
    url: String,
) {
    let callback = tokio::time::timeout(
        Duration::from_secs(600),
        wait_callback(&listener, &expected_state),
    )
    .await;
    match callback {
        Err(_) => {
            set_login(
                &core,
                "error",
                "本次登录已超时，请重试。",
                Some(flow_id),
                Some(url),
            );
        }
        Ok(Err(message)) => {
            set_login(&core, "error", &message, Some(flow_id), Some(url));
        }
        Ok(Ok(Callback::Denied)) => {
            set_login(
                &core,
                "error",
                "你已取消授权，可以重新开始登录。",
                Some(flow_id),
                Some(url),
            );
        }
        Ok(Ok(Callback::Code { code, mut stream })) => {
            let result = complete_login(&core, &base, &code, &verifier, &redirect_uri).await;
            match result {
                Ok(message) => {
                    set_login(&core, "ready", &message, None, None);
                    respond_html(
                        &mut stream,
                        "200 OK",
                        "授权完成 · Agentary",
                        "授权完成，设备连接已启动，可以关闭此页面并回到桌面应用。",
                    )
                    .await;
                }
                Err(message) => {
                    set_login(&core, "error", &message, Some(flow_id), Some(url));
                    let page = format!(
                        "授权未能完成：{}。请回到桌面应用查看详情并重试。",
                        escape_html(&message)
                    );
                    respond_html(&mut stream, "200 OK", "授权未完成 · Agentary", &page)
                        .await;
                }
            }
        }
    }
}

async fn wait_callback(listener: &TcpListener, expected_state: &str) -> Result<Callback, String> {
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
        if parsed.path() != "/oauth/callback" {
            respond_html(&mut stream, "404 Not Found", "Not Found", "页面不存在。").await;
            continue;
        }
        let params: std::collections::HashMap<String, String> =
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
        if params.contains_key("error") {
            respond_html(
                &mut stream,
                "200 OK",
                "已取消授权 · Agentary",
                "你已取消授权，可以关闭此页面。",
            )
            .await;
            return Ok(Callback::Denied);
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
        return Ok(Callback::Code { code, stream });
    }
}

async fn complete_login(
    core: &AppCore,
    base: &str,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<String, String> {
    set_login(core, "pairing", "登录成功，正在绑定本机设备…", None, None);
    let (access_token, expires_in) = api::exchange_code(base, code, verifier, redirect_uri)
        .await
        .map_err(|e| e.to_string())?;
    let profile = api::auth_me(base, &access_token)
        .await
        .map_err(|e| e.to_string())?;
    let user_id = profile
        .get("userId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if user_id.is_empty() {
        return Err("无法确认当前账号。".into());
    }
    let display_name = profile
        .get("displayName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    let email = profile
        .get("email")
        .and_then(Value::as_str)
        .map(str::to_string);
    let avatar = profile
        .get("avatar")
        .and_then(Value::as_str)
        .filter(|v| {
            v.len() <= 256 * 1024
                && (v.starts_with("data:image/png;base64,")
                    || v.starts_with("data:image/jpeg;base64,")
                    || v.starts_with("data:image/jpg;base64,")
                    || v.starts_with("data:image/webp;base64,")
                    || v.starts_with("data:image/gif;base64,"))
        })
        .map(str::to_string);
    let account = Account {
        user_id,
        display_name,
        email,
        avatar,
        api_base_url: base.to_string(),
        access_token,
        expires_at: now_ms() + expires_in * 1000,
    };
    core.save_account(account.clone())?;
    core.log(&format!(
        "login authorized user={} base={base}",
        account.user_id
    ));

    set_login(core, "pairing", "登录成功，正在绑定本机设备…", None, None);
    let binding = match binding::ensure_binding(&core.root, &account, true).await {
        Ok(binding) => binding,
        Err(error) => {
            core.inner.lock().unwrap().binding = binding::read_bound_device(&core.root, &account);
            return Err(format_binding_error(&error));
        }
    };
    {
        let mut inner = core.inner.lock().unwrap();
        inner.binding = Some(binding);
    }
    set_login(core, "starting", "正在启动本机连接…", None, None);
    state::write_connector_config_from_disk(&core.root)?;
    ipc::ensure_and_call(&core.root, &json!({ "cmd": "reload" }))
        .map_err(|error| format!("设备已登录，但启动 Connector 失败：{error}"))?;
    Ok("设备已登录，连接已就绪。".into())
}

pub fn format_binding_error(error: &BindingError) -> String {
    match error {
        BindingError::Recovery { reason, .. } => {
            if *reason == "deleted" {
                "本机设备已被删除，请在设置中执行“重建并注册设备”。".into()
            } else {
                "本机设备已断开连接，请在设置中执行“重新连接”。".into()
            }
        }
        other => other.to_string(),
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
