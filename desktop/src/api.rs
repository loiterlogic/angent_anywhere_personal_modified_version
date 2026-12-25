use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE};
use reqwest::{Client, Method, Response};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const API_NAMESPACE: &str = "/api/v2";
pub const OAUTH_CLIENT_ID: &str = "agentary-desktop-app";

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ApiError {
    pub status: u16,
    pub code: String,
    pub message: String,
}

impl ApiError {
    pub fn new(status: u16, code: &str, message: impl Into<String>) -> Self {
        Self {
            status,
            code: code.to_string(),
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

pub fn iso_now() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = now.as_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::gmtime_r(&seconds, &mut tm);
    }
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

pub fn client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(format!("AgentaryDesktop/{}", crate::state::VERSION))
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

fn network_error(error: reqwest::Error) -> ApiError {
    let message = if error.is_timeout() {
        "连接服务器超时，请检查地址和网络后重试。"
    } else {
        "无法连接服务器，请检查地址和网络后重试。"
    };
    ApiError::new(0, "network", message)
}

fn url(base: &str, path: &str) -> String {
    format!("{}{}{}", base.trim_end_matches('/'), API_NAMESPACE, path)
}

fn bearer(token: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&format!("Bearer {token}")) {
        headers.insert(AUTHORIZATION, value);
    }
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    headers
}

async fn send(request: reqwest::RequestBuilder) -> Result<Response, ApiError> {
    request.send().await.map_err(network_error)
}

async fn error_from(response: Response) -> ApiError {
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let mut code = String::new();
    let mut message = String::new();
    if let Some(text) = value.get("message").and_then(Value::as_str) {
        message = text.to_string();
    }
    match value.get("error") {
        Some(Value::String(text)) if message.is_empty() => message = text.clone(),
        Some(error) if error.is_object() => {
            if let Some(value) = error.get("code").and_then(Value::as_str) {
                code = value.to_string();
            }
            if message.is_empty() {
                if let Some(value) = error.get("message").and_then(Value::as_str) {
                    message = value.to_string();
                }
            }
        }
        _ => {}
    }
    match value.get("detail") {
        Some(Value::String(text)) if message.is_empty() => message = text.clone(),
        Some(detail) if detail.is_object() => {
            if code.is_empty() {
                if let Some(value) = detail.get("code").and_then(Value::as_str) {
                    code = value.to_string();
                }
            }
            if message.is_empty() {
                if let Some(value) = detail.get("message").and_then(Value::as_str) {
                    message = value.to_string();
                }
            }
        }
        _ => {}
    }
    if status == 401 {
        return ApiError::new(401, "unauthorized", "登录已失效，请重新登录。");
    }
    if message.is_empty() {
        message = format!("服务请求失败（HTTP {status}），请重试。");
    }
    if code.is_empty() {
        code = format!("http_{status}");
    }
    ApiError::new(status, &code, message)
}

async fn json_response<T: serde::de::DeserializeOwned>(
    response: Response,
    timeout_message: &str,
) -> Result<T, ApiError> {
    let status = response.status();
    if !status.is_success() {
        return Err(error_from(response).await);
    }
    let text = response.text().await.map_err(network_error)?;
    serde_json::from_str(&text).map_err(|_| {
        let _ = timeout_message;
        ApiError::new(
            status.as_u16(),
            "invalid_response",
            "服务响应格式无效，请重试。",
        )
    })
}

/// Check the selected backend before replacing any active account or connection.
pub async fn check_server(base: &str) -> Result<(), ApiError> {
    let request = client()
        .get(url(base, "/health"))
        .header(ACCEPT, "application/json")
        .timeout(Duration::from_secs(10));
    let response = match send(request).await {
        Ok(response) => response,
        Err(error) => {
            return Err(ApiError::new(
                0,
                "network",
                if error.message.contains("超时") {
                    "连接服务器超时，请检查地址和网络后重试。"
                } else {
                    "无法连接服务器，请检查地址和网络后重试。"
                },
            ))
        }
    };
    if !response.status().is_success() {
        return Err(ApiError::new(
            response.status().as_u16(),
            "server_unavailable",
            "无法连接服务器，请检查地址和网络后重试。",
        ));
    }
    let payload: Value = response.json().await.unwrap_or(Value::Null);
    if payload.get("status").and_then(Value::as_str) != Some("ok") {
        return Err(ApiError::new(
            0,
            "invalid_server",
            "该地址未返回正常的 Agentary 服务，请检查后端地址。",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub last_seen_at: Option<String>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: f64,
}

pub async fn exchange_code(
    base: &str,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<(String, u64), ApiError> {
    let form = [
        ("grant_type", "authorization_code"),
        ("client_id", OAUTH_CLIENT_ID),
        ("code", code),
        ("code_verifier", verifier),
        ("redirect_uri", redirect_uri),
    ];
    let request = client()
        .post(url(base, "/oauth/token"))
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(ACCEPT, "application/json")
        .form(&form)
        .timeout(Duration::from_secs(20));
    let response = send(request).await?;
    let token: TokenResponse = json_response(response, "授权服务响应超时。").await?;
    if token.access_token.is_empty() || !token.expires_in.is_finite() || token.expires_in <= 0.0 {
        return Err(ApiError::new(
            0,
            "invalid_token",
            "授权服务没有返回有效凭据。",
        ));
    }
    Ok((token.access_token, token.expires_in as u64))
}

pub async fn auth_me(base: &str, token: &str) -> Result<Value, ApiError> {
    let request = client()
        .get(url(base, "/auth/me"))
        .headers(bearer(token))
        .timeout(Duration::from_secs(20));
    let response = send(request).await?;
    let value: Value = json_response(response, "获取账号信息超时。").await?;
    if value
        .get("userId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .is_empty()
    {
        return Err(ApiError::new(0, "invalid_profile", "无法确认当前账号。"));
    }
    Ok(value)
}

pub async fn usage_report(
    base: &str,
    token: &str,
    period: &str,
    time_zone: &str,
    tools: &[String],
    models: &[String],
) -> Result<Value, ApiError> {
    let mut query = format!(
        "period={}&timeZone={}&compact=true",
        encode(period),
        encode(time_zone)
    );
    for (key, values) in [("tool", tools), ("model", models)] {
        for value in values {
            query.push_str(&format!("&{key}={}", encode(value)));
        }
    }
    let request = client()
        .get(url(base, &format!("/usage/report?{query}")))
        .headers(bearer(token))
        .timeout(Duration::from_secs(30));
    let response = send(request).await?;
    json_response(response, "加载用量统计超时。").await
}

pub async fn usage_settings(base: &str, token: &str) -> Result<Value, ApiError> {
    let request = client()
        .get(url(base, "/usage/settings"))
        .headers(bearer(token))
        .timeout(Duration::from_secs(20));
    let response = send(request).await?;
    json_response(response, "加载模型定价设置超时。").await
}

pub async fn save_usage_price(
    base: &str,
    token: &str,
    model: &str,
    rates: Value,
    peak: Value,
) -> Result<Value, ApiError> {
    let mut headers = bearer(token);
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let request = client()
        .request(Method::PUT, url(base, "/usage/price"))
        .headers(headers)
        .json(&json!({
            "model": model,
            "rates": rates,
            "peak": peak,
        }))
        .timeout(Duration::from_secs(120));
    let response = send(request).await?;
    json_response(response, "保存模型定价超时。").await
}

pub async fn list_connectors(base: &str, token: &str) -> Result<Vec<Device>, ApiError> {
    let request = client()
        .get(url(base, "/connectors"))
        .headers(bearer(token))
        .timeout(Duration::from_secs(20));
    let response = send(request).await?;
    let value: Value = json_response(response, "").await?;
    let items = value
        .get("connectors")
        .and_then(Value::as_array)
        .cloned()
        .ok_or_else(|| ApiError::new(0, "invalid_response", "设备列表响应无效，请重试。"))?;
    items
        .into_iter()
        .map(|item| {
            serde_json::from_value(item)
                .map_err(|_| ApiError::new(0, "invalid_response", "设备列表响应无效，请重试。"))
        })
        .collect()
}

pub async fn get_connector(base: &str, token: &str, id: &str) -> Result<Device, ApiError> {
    let request = client()
        .get(url(base, &format!("/connectors/{}", encode(id))))
        .headers(bearer(token))
        .timeout(Duration::from_secs(20));
    let response = send(request).await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(ApiError::new(404, "not_found", "设备不存在。"));
    }
    let value: Value = json_response(response, "").await?;
    let device: Device = value
        .get("connector")
        .cloned()
        .ok_or_else(|| ApiError::new(0, "invalid_response", "设备响应无效。"))
        .and_then(|item| {
            serde_json::from_value(item)
                .map_err(|_| ApiError::new(0, "invalid_response", "设备响应无效。"))
        })?;
    if device.id != id {
        return Err(ApiError::new(0, "invalid_response", "设备响应无效。"));
    }
    Ok(device)
}

pub async fn verify_connector(base: &str, id: &str, token: &str) -> Result<bool, ApiError> {
    let mut headers = HeaderMap::new();
    if let Ok(value) = HeaderValue::from_str(&format!("Connector {id}:{token}")) {
        headers.insert(AUTHORIZATION, value);
    }
    let request = client()
        .post(url(base, "/connector/auth"))
        .headers(headers)
        .timeout(Duration::from_secs(20));
    let response = send(request).await?;
    if response.status().is_success() {
        Ok(true)
    } else if response.status() == reqwest::StatusCode::UNAUTHORIZED {
        Ok(false)
    } else {
        Err(error_from(response).await)
    }
}

pub async fn renew_connector(base: &str, token: &str, id: &str) -> Result<String, ApiError> {
    let request = client()
        .post(url(base, &format!("/connectors/{}/revoke", encode(id))))
        .headers(bearer(token))
        .timeout(Duration::from_secs(20));
    let response = send(request).await?;
    let value: Value = json_response(response, "").await?;
    let returned_id = value
        .get("connector")
        .and_then(|c| c.get("id"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let connector_token = value
        .get("connectorToken")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if returned_id != id || connector_token.is_empty() {
        return Err(ApiError::new(0, "invalid_response", "无法恢复设备凭据。"));
    }
    Ok(connector_token)
}

pub async fn register_connector(
    base: &str,
    token: &str,
    name: &str,
    installation_id: &str,
) -> Result<(Device, String), ApiError> {
    let mut headers = bearer(token);
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let request = client()
        .post(url(base, "/connectors"))
        .headers(headers)
        .json(&json!({
            "name": name,
            "connectorKind": "cli",
            "installationId": installation_id,
        }))
        .timeout(Duration::from_secs(20));
    let response = send(request).await?;
    let value: Value = json_response(response, "").await?;
    let device: Device = value
        .get("connector")
        .cloned()
        .ok_or_else(|| ApiError::new(0, "invalid_response", "设备注册没有返回有效凭据。"))
        .and_then(|item| {
            serde_json::from_value(item)
                .map_err(|_| ApiError::new(0, "invalid_response", "设备注册没有返回有效凭据。"))
        })?;
    let connector_token = value
        .get("connectorToken")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if device.id.is_empty() || connector_token.is_empty() {
        return Err(ApiError::new(
            0,
            "invalid_response",
            "设备注册没有返回有效凭据。",
        ));
    }
    Ok((device, connector_token))
}

pub async fn list_runtimes(base: &str, token: &str, connector_id: &str) -> Result<Value, ApiError> {
    let request = client()
        .get(url(
            base,
            &format!("/connectors/{}/runtimes", encode(connector_id)),
        ))
        .headers(bearer(token))
        .timeout(Duration::from_secs(25));
    let response = send(request).await?;
    json_response(response, "").await
}

pub async fn discover_runtimes(
    base: &str,
    token: &str,
    connector_id: &str,
) -> Result<Value, ApiError> {
    let request = client()
        .post(url(
            base,
            &format!("/connectors/{}/runtimes/discover", encode(connector_id)),
        ))
        .headers(bearer(token))
        .timeout(Duration::from_secs(120));
    let response = send(request).await?;
    json_response(response, "").await
}

pub async fn put_runtime_config(
    base: &str,
    token: &str,
    connector_id: &str,
    runtime_id: &str,
    config: Value,
) -> Result<Value, ApiError> {
    let mut headers = bearer(token);
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let request = client()
        .request(
            Method::PUT,
            url(
                base,
                &format!(
                    "/connectors/{}/runtimes/{}/config",
                    encode(connector_id),
                    encode(runtime_id)
                ),
            ),
        )
        .headers(headers)
        .json(&json!({ "config": config }))
        .timeout(Duration::from_secs(120));
    let response = send(request).await?;
    json_response(response, "").await
}

pub fn encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// `GET /api/v2/sessions` — one page of non-archived, non-subagent sessions.
pub async fn list_sessions(base: &str, token: &str, limit: i64) -> Result<Value, ApiError> {
    let request = client()
        .get(url(
            base,
            &format!("/sessions?limit={}", limit.clamp(1, 100)),
        ))
        .headers(bearer(token))
        .timeout(Duration::from_secs(20));
    let response = send(request).await?;
    json_response(response, "").await
}

/// `GET /api/v2/sessions/{id}/runtime/usage` — `{sessionId, usage|null, updatedAt, serverTime}`.
pub async fn session_runtime_usage(
    base: &str,
    token: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    let request = client()
        .get(url(
            base,
            &format!("/sessions/{}/runtime/usage", encode(session_id)),
        ))
        .headers(bearer(token))
        .timeout(Duration::from_secs(8));
    let response = send(request).await?;
    json_response(response, "").await
}

/// `GET /api/v2/sessions/{id}/runtime/notices` — `{notices:[...], serverTime}`.
pub async fn session_runtime_notices(
    base: &str,
    token: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    let request = client()
        .get(url(
            base,
            &format!("/sessions/{}/runtime/notices", encode(session_id)),
        ))
        .headers(bearer(token))
        .timeout(Duration::from_secs(8));
    let response = send(request).await?;
    json_response(response, "").await
}

/// Per-session live status for the desktop StatusPage (read-only list).
///
/// Sessions come from `GET /sessions` (the endpoint already excludes
/// archived and `kind=subagent` rows and is scoped to the logged-in user).
/// We keep every active (`running`/`waiting_approval`) session plus the most
/// recent 50; usage and notices are fetched concurrently with short timeouts
/// and a per-session failure only leaves that row's fields empty.
pub async fn session_runtime_status(
    base: &str,
    token: &str,
    connector_id: &str,
) -> Result<Value, ApiError> {
    let listing = list_sessions(base, token, 100).await?;
    let all = listing
        .get("sessions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut selected: Vec<Value> = Vec::new();
    for session in all {
        let archived = session
            .get("archived")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let kind = session
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("chat");
        if archived || kind == "subagent" {
            continue;
        }
        // Only the currently bound connector's sessions (the list endpoint is
        // user-scoped, not connector-scoped).
        if !connector_id.is_empty()
            && session
                .get("connectorId")
                .and_then(Value::as_str)
                .is_some_and(|id| id != connector_id)
        {
            continue;
        }
        let status = session
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("idle");
        let active = matches!(status, "running" | "waiting_approval" | "starting");
        if active || selected.len() < 50 {
            selected.push(session);
        }
    }
    let mut tasks = Vec::with_capacity(selected.len());
    for session in selected {
        let base = base.to_string();
        let token = token.to_string();
        tasks.push(tokio::spawn(async move {
            let session_id = session
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let (usage, notices) = tokio::join!(
                session_runtime_usage(&base, &token, &session_id),
                session_runtime_notices(&base, &token, &session_id),
            );
            (session, usage.ok(), notices.ok())
        }));
    }
    let mut rows: Vec<Value> = Vec::new();
    for task in tasks {
        let Ok((session, usage_res, notices_res)) = task.await else {
            continue;
        };
        let usage = usage_res
            .as_ref()
            .and_then(|value| value.get("usage"))
            .filter(|value| value.is_object())
            .cloned();
        let updated_at = usage_res
            .as_ref()
            .and_then(|value| value.get("updatedAt"))
            .cloned()
            .unwrap_or(Value::Null);
        let notices = notices_res
            .as_ref()
            .and_then(|value| value.get("notices"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let open: Vec<Value> = notices
            .iter()
            .filter(|notice| notice.get("status").and_then(Value::as_str) == Some("open"))
            .cloned()
            .collect();
        rows.push(json!({
            "sessionId": session.get("id").cloned().unwrap_or(Value::Null),
            "title": session.get("title").cloned().unwrap_or(Value::Null),
            "runtime": session.get("runtimeType")
                .or_else(|| session.get("runtime"))
                .cloned()
                .unwrap_or(Value::Null),
            "runtimeName": session.get("runtimeName").cloned().unwrap_or(Value::Null),
            "status": session.get("status").cloned().unwrap_or(Value::Null),
            "connectorOnline": session.get("connectorStatus").and_then(Value::as_str) == Some("online"),
            "lastActivityAt": session.get("lastActivityAt").cloned().unwrap_or(Value::Null),
            "usage": usage,
            "usageUpdatedAt": updated_at,
            "notices": open,
            "usageError": usage_res.is_none(),
            "noticesError": notices_res.is_none(),
        }));
    }
    Ok(json!({
        "sessions": rows,
        "serverTime": listing.get("serverTime").cloned().unwrap_or(Value::Null),
        "fetchedAt": iso_now(),
    }))
}
