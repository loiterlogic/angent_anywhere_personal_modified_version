//! Raccoon (商汤小浣熊) channel adapter.
//!
//! Mirrors the `raccoon` implementation in the EcoViny/dsh-our-free-model
//! channel pack (MIT): OpenAI-compatible SSE chat at
//! `https://xiaohuanxiong.com/api/web/llm/v2/chat/completions`, with the
//! desktop client headers (`X-RACCOON-*`, `X-Client-*`) and the
//! `/api/web/auth/v1/refresh` token refresh contract.

use serde_json::{json, Value};

use crate::error::{GatewayError, GatewayResult};
use crate::model::{ChatRequest, ChatResponse, ContentPart, StreamEvent, ToolCall, Usage};
use crate::providers::common::{
    error_text, jwt_exp_ms, now_ms, number_field, string_field, SseDecoder,
};
use crate::providers::http::send_upstream;
use crate::providers::Provider;

pub const CHANNEL: &str = "raccoon";
const API_BASE: &str = "https://xiaohuanxiong.com";
const LLM_PREFIX: &str = "/api/web/llm/v2";
const LLM_API_PREFIX: &str = "/api/web/llm/v2";
const AUTH_PREFIX: &str = "/api/web/auth/v1";
const CLIENT_PLATFORM: &str = "desktop-windows";
const CLIENT_VERSION: &str = "v1.1.5";

const FALLBACK_MODELS: [(&str, &str, bool, bool); 6] = [
    ("sn-sensenova-6-8-flash", "SenseNova-6.8-Flash", true, false),
    (
        "sn-sensenova-6-8-flash-lite",
        "SenseNova-6.8-Flash-Lite",
        true,
        false,
    ),
    ("sn-glm-5-3", "GLM-5-3", true, true),
    ("sn-kimi-k3", "Kimi-K3", true, true),
    ("sn-glm-5-3-flash", "GLM-5-3-Flash", false, true),
    ("sn-deepseek-v4-1-flash", "DeepSeek-V4.1-Flash", false, true),
];

const IMAGE_OVERRIDES: [&str; 2] = ["sn-deepseek-v4-1-flash", "sn-glm-5-3-flash"];

/// 小浣熊一次登录会话的身份（`sid` 在 JWT 里，`iat` 是该会话的签发时间）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaccoonSession {
    pub sid: String,
    pub issued_at: Option<i64>,
}

/// 读 JWT payload 里的字符串 claim（不验签，只用来识别账号/会话）。
pub fn jwt_claim(token: &str, key: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?;
    use base64::Engine;
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(payload))
        .ok()?;
    let value: Value = serde_json::from_slice(&decoded).ok()?;
    match value.get(key)? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

pub struct RaccoonProvider;

impl RaccoonProvider {
    fn access_token(credential: &Value) -> String {
        string_field(credential, "access_token")
    }

    /// 账号唯一键（IAM `sub`）。桌面/DSH 导入的旧凭据只带 `user_id` 或
    /// 什么都没有，统一从 JWT 里取，避免同一账号被存成两条。
    pub fn uid(credential: &Value) -> String {
        Self::account_uid(credential)
    }

    fn expired(credential: &Value) -> bool {
        if let Some(expires_at) = credential
            .get("expires_at")
            .and_then(crate::providers::common::expiry_to_ms)
        {
            return now_ms() >= expires_at;
        }
        let token = Self::access_token(credential);
        jwt_exp_ms(&token).map(|ms| now_ms() >= ms).unwrap_or(false)
    }

    /// 把 IAM 的 `sub`（用户 id）当作 `uid`。网关自己的网页登录会写 `uid`，
    /// 但导入的或旧版 DSH 插件导出的凭据只有 `user_id` / 什么都没有；没有稳定
    /// 的账号键就没法在重新登录时认出是同一个号，会把重复账号堆进池子。
    pub fn account_uid(credential: &Value) -> String {
        for key in ["uid", "user_id", "userId"] {
            let value = string_field(credential, key);
            if !value.is_empty() {
                return value;
            }
        }
        jwt_claim(&Self::access_token(credential), "sub").unwrap_or_default()
    }

    /// `sid`（会话 id）落在 access/refresh token 的 JWT 里，也落在用户身份
    /// 里；`iat` 是该会话首次签发的时间。小浣熊在**同一用户**再次登录时会
    /// 换掉旧会话，旧会话的 access 与 refresh 一起 401。所以别人（官方客户端、
    /// 旧插件）手里还攥着的 token 一旦再被拿去刷新，就会把我们这份也顶掉。
    /// 用 JWT 里 IAM 的 `sub` 生成稳定账号 id（`raccoon-<sha256(sub)[:12]>`）。
    /// 与桌面端 `import_credential` 对「纯 token 凭据」算出来的 id 一致：
    /// 导入时 credential 里若只带 token，哈希输入就是 token 串；这里改为
    /// 直接对 `sub` 算，两种来源得到的 id 相同，同一账号不会出现两条。
    pub fn stable_account_id(credential: &Value) -> Option<String> {
        let uid = Self::account_uid(credential);
        if uid.is_empty() {
            return None;
        }
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(uid.as_bytes());
        Some(format!("raccoon-{}", hex::encode(&digest[..6])))
    }

    pub fn session_identity(credential: &Value) -> Option<RaccoonSession> {
        let access = Self::access_token(credential);
        let refresh = string_field(credential, "refresh_token");
        let sid = jwt_claim(&access, "sid")
            .or_else(|| jwt_claim(&refresh, "sid"))
            .or_else(|| {
                let s = string_field(credential, "session_id");
                if s.is_empty() {
                    None
                } else {
                    Some(s)
                }
            })?;
        let issued_at = jwt_claim(&access, "iat")
            .and_then(|v| v.parse::<i64>().ok())
            .or_else(|| jwt_claim(&refresh, "iat").and_then(|v| v.parse::<i64>().ok()))
            .map(|secs| secs * 1000);
        Some(RaccoonSession { sid, issued_at })
    }

    fn headers(
        credential: &Value,
        messages: &[crate::model::Message],
        account_key: &str,
    ) -> GatewayResult<reqwest::header::HeaderMap> {
        let mut pairs: Vec<(&str, String)> = vec![
            ("Accept", "text/event-stream".into()),
            ("Content-Type", "application/json".into()),
            (
                "Authorization",
                format!("Bearer {}", Self::access_token(credential)),
            ),
            ("User-Agent", "AsyncOpenAI/Python 2.8.0".into()),
            ("X-Stainless-Lang", "python".into()),
            ("X-Stainless-Package-Version", "2.8.0".into()),
            ("X-Stainless-OS", "Windows".into()),
            ("X-Stainless-Arch", "other:amd64".into()),
            ("X-Stainless-Runtime", "CPython".into()),
            ("X-Stainless-Runtime-Version", "3.12.13".into()),
            ("X-Stainless-Async", "async:asyncio".into()),
            ("X-Stainless-Retry-Count", "0".into()),
            ("X-Stainless-Read-Timeout", "600.0".into()),
            ("X-Client-Name", "@raccoon/office-desktop".into()),
            ("X-Client-Platform", CLIENT_PLATFORM.into()),
            ("X-Client-Version", CLIENT_VERSION.into()),
            ("X-Client-Channel", "official".into()),
            ("X-Client-OS-Version", "10.0.26100".into()),
            ("X-RACCOON-Session-ID", session_id(account_key, messages)),
            ("X-RACCOON-Turn-ID", uuid::Uuid::new_v4().to_string()),
            ("X-RACCOON-Call-Kind", "main".into()),
        ];
        if let Some(org) = org_code(credential) {
            pairs.push(("X-Org-Code", org));
        }
        let device = string_field(credential, "device_id");
        if !device.trim().is_empty() {
            pairs.push(("X-Client-Device-ID", device));
        }
        crate::providers::common::to_header_map(&pairs)
    }

    fn build_body(model: &str, request: &ChatRequest) -> Value {
        let messages = request
            .messages
            .iter()
            .map(message_to_wire)
            .collect::<Vec<_>>();
        let mut body = json!({
            "model": model,
            "messages": messages,
            "stream": true,
        });
        if let Some(max) = request.max_tokens {
            body["max_tokens"] = json!(max);
        }
        if let Some(temp) = request.temperature {
            body["temperature"] = json!(temp);
        }
        if !request.stop.is_empty() {
            body["stop"] = json!(request.stop);
        }
        if !request.tools.is_empty() {
            let tools = request
                .tools
                .iter()
                .map(|tool| {
                    let mut function = json!({
                        "name": tool.name,
                        "parameters": tool.parameters,
                    });
                    if let Some(desc) = &tool.description {
                        if !desc.is_empty() {
                            function["description"] = json!(desc);
                        }
                    }
                    json!({"type": "function", "function": function})
                })
                .collect::<Vec<_>>();
            body["tools"] = Value::Array(tools);
        }
        if let Some(effort) = &request.reasoning.effort {
            if !effort.is_empty() {
                let kind = if effort == "off" {
                    "disabled"
                } else {
                    "enabled"
                };
                body["extra_body"] = json!({"thinking": {"type": kind}});
            }
        }
        body
    }
}

impl Provider for RaccoonProvider {
    fn channel(&self) -> &'static str {
        CHANNEL
    }

    fn refreshable(&self, credential: &Value) -> bool {
        // IAM 的 access token 本身就是 30 天有效、refresh_token 与它同值
        // （桌面端对 IAM token 直接丢掉 refresh_token）。能不能续期看
        // refresh_token；没有它并不等于不可用，只是过期后得重新登录。
        !string_field(credential, "refresh_token").is_empty()
    }

    fn expired(&self, credential: &Value) -> bool {
        Self::expired(credential)
    }

    fn display_name(&self, credential: &Value, fallback: &str) -> String {
        let nickname = string_field(credential, "nickname");
        if !nickname.is_empty() {
            return nickname;
        }
        let phone = string_field(credential, "phone");
        if !phone.is_empty() {
            return phone;
        }
        let user_id = string_field(credential, "user_id");
        if !user_id.is_empty() {
            return user_id;
        }
        fallback.to_string()
    }

    fn refresh<'a>(
        &'a self,
        client: &'a reqwest::Client,
        credential: &'a Value,
    ) -> futures_util::future::BoxFuture<'a, GatewayResult<Value>> {
        let client = client.clone();
        let credential = credential.clone();
        Box::pin(async move {
            let refresh_token = string_field(&credential, "refresh_token");
            if refresh_token.is_empty() {
                return Err(GatewayError::AuthRequired(
                    "raccoon refresh_token 缺失，需要重新登录".into(),
                ));
            }
            let url = format!("{API_BASE}{AUTH_PREFIX}/refresh");
            let headers = crate::providers::common::to_header_map(&[(
                "Content-Type",
                "application/json".to_string(),
            )])?;
            let response = send_upstream(
                &client,
                "POST",
                &url,
                headers,
                Some(json!({"refresh_token": refresh_token})),
            )
            .await?;
            let status = response.status();
            let value: Value = response
                .json()
                .await
                .map_err(|e| GatewayError::Upstream(format!("raccoon refresh body: {e}")))?;
            let code = value.get("code").and_then(Value::as_i64).unwrap_or(0);
            // 200003：整段会话被吊销（同账号在新登录时连旧 session 一起作废）。
            // 200822：refresh token 已被别人用掉（轮转单次有效），说明还有
            // 第二个持票方在刷同一份凭据。两者都只能重新登录，但成因不同，
            // 分开报出来便于判断是谁在抢。
            if status.as_u16() == 401 || code == 200003 {
                return Err(GatewayError::AuthRequired(
                    "raccoon: 登录态已失效（被新登录顶掉或已吊销），请重新登录".into(),
                ));
            }
            if code == 200822 {
                return Err(GatewayError::AuthRequired(
                    "raccoon: refresh token 已被其他客户端用掉（同一账号有第二个持票方），请重新登录".into(),
                ));
            }
            if !status.is_success() || code != 0 {
                // 非 401/200003/200822 的拒绝（例如限流 limiter_request_error）
                // 不代表登录态已死：不判 AuthRequired 让账号被永久摘出轮询，
                // 让调用方稍后重试。
                return Err(GatewayError::Upstream(format!(
                    "raccoon 刷新失败：{}",
                    error_text(&value.to_string())
                )));
            }
            let data = value.get("data").cloned().unwrap_or(Value::Null);
            let access = string_field(&data, "access_token");
            if access.is_empty() {
                return Err(GatewayError::AuthRequired(
                    "raccoon 刷新响应缺少 access_token".into(),
                ));
            }
            let mut next = credential.clone();
            if let Some(obj) = next.as_object_mut() {
                obj.insert("access_token".into(), Value::String(access.clone()));
                let refresh = string_field(&data, "refresh_token");
                if !refresh.is_empty() {
                    obj.insert("refresh_token".into(), Value::String(refresh));
                }
                if let Some(ms) = jwt_exp_ms(&access) {
                    obj.insert("expires_at".into(), Value::String(ms.to_string()));
                }
            }
            Ok(next)
        })
    }

    fn chat<'a>(
        &'a self,
        client: &'a reqwest::Client,
        model: &'a str,
        credential: &'a Value,
        request: &'a ChatRequest,
        options: Option<&'a crate::providers::ChannelOptions>,
    ) -> futures_util::future::BoxFuture<'a, GatewayResult<ChatResponse>> {
        let _ = options;
        let request = request.clone();
        let model = model.to_string();
        let credential = credential.clone();
        Box::pin(async move {
            let body = RaccoonProvider::build_body(&model, &request);
            let account_key = string_field(&credential, "id");
            let headers = RaccoonProvider::headers(&credential, &request.messages, &account_key)?;
            let url = format!("{API_BASE}{LLM_PREFIX}/chat/completions");
            let response = send_upstream(client, "POST", &url, headers, Some(body)).await?;
            let status = response.status();
            if !status.is_success() {
                let text = response.text().await.unwrap_or_default();
                return Err(classify_error(status.as_u16(), &text));
            }
            let mut decoder = SseDecoder::new();
            let mut response_id = format!("raccoon-{}", uuid::Uuid::new_v4());
            let mut content = String::new();
            let mut reasoning = String::new();
            let mut tool_calls: Vec<ToolCall> = Vec::new();
            let mut finish = "stop".to_string();
            let mut usage = Usage::default();
            let mut response = response;
            let mut pending = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|e| GatewayError::Upstream(format!("raccoon stream transport: {e}")))?
            {
                pending.extend(decoder.push(&chunk));
                for (event, data) in pending.drain(..) {
                    apply_openai_sse(
                        &event,
                        &data,
                        &mut response_id,
                        &mut content,
                        &mut reasoning,
                        &mut tool_calls,
                        &mut finish,
                        &mut usage,
                    )?;
                }
            }
            for (event, data) in decoder.finish() {
                apply_openai_sse(
                    &event,
                    &data,
                    &mut response_id,
                    &mut content,
                    &mut reasoning,
                    &mut tool_calls,
                    &mut finish,
                    &mut usage,
                )?;
            }
            let mut parts = Vec::new();
            if !reasoning.is_empty() {
                parts.push(ContentPart::Thinking { text: reasoning });
            }
            if !content.is_empty() {
                parts.push(ContentPart::text(content));
            }
            Ok(ChatResponse {
                id: response_id,
                model,
                content: parts,
                tool_calls,
                finish_reason: finish,
                usage,
            })
        })
    }

    fn chat_stream<'a>(
        &'a self,
        client: &'a reqwest::Client,
        model: &'a str,
        credential: &'a Value,
        request: &'a ChatRequest,
        options: Option<&'a crate::providers::ChannelOptions>,
    ) -> futures_util::future::BoxFuture<
        'a,
        GatewayResult<futures_util::stream::BoxStream<'static, GatewayResult<StreamEvent>>>,
    > {
        let _ = options;
        let request = request.clone();
        let model = model.to_string();
        let credential = credential.clone();
        Box::pin(async move {
            let body = RaccoonProvider::build_body(&model, &request);
            let account_key = string_field(&credential, "id");
            let headers = RaccoonProvider::headers(&credential, &request.messages, &account_key)?;
            let url = format!("{API_BASE}{LLM_PREFIX}/chat/completions");
            let response = send_upstream(client, "POST", &url, headers, Some(body)).await?;
            let status = response.status();
            if !status.is_success() {
                let text = response.text().await.unwrap_or_default();
                return Err(classify_error(status.as_u16(), &text));
            }
            Ok(spawn_openai_stream(
                response,
                format!("raccoon-{}", uuid::Uuid::new_v4()),
                model,
            ))
        })
    }

    fn list_models<'a>(
        &'a self,
        client: &'a reqwest::Client,
        credential: &'a Value,
    ) -> futures_util::future::BoxFuture<'a, GatewayResult<Vec<crate::config::CatalogModel>>> {
        let client = client.clone();
        let credential = credential.clone();
        Box::pin(async move {
            let url = format!("{API_BASE}{LLM_API_PREFIX}/model_catalog");
            let mut pairs = vec![
                (
                    "Authorization",
                    format!("Bearer {}", RaccoonProvider::access_token(&credential)),
                ),
                ("Accept", "application/json".into()),
                ("X-Raccoon-Language", "zh".into()),
            ];
            if let Some(org) = org_code(&credential) {
                pairs.push(("X-Org-Code", org));
            }
            let headers = crate::providers::common::to_header_map(&pairs)?;
            let response = send_upstream(&client, "GET", &url, headers, None).await?;
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(classify_error(status.as_u16(), &text));
            }
            let value: Value = serde_json::from_str(&text)
                .map_err(|e| GatewayError::Upstream(format!("raccoon catalog body: {e}")))?;
            Ok(parse_catalog(&value))
        })
    }
}

fn parse_catalog(value: &Value) -> Vec<crate::config::CatalogModel> {
    let mut out = Vec::new();
    let categories = value
        .get("data")
        .and_then(|d| d.get("categories"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for category in categories {
        if string_field(&category, "type") != "chat" {
            continue;
        }
        let models = category
            .get("models")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for item in models {
            if !crate::providers::common::bool_field(&item, "visible").unwrap_or(true) {
                continue;
            }
            let id = string_field(&item, "name");
            if id.is_empty() {
                continue;
            }
            let raw_name = {
                let description = string_field(&item, "description");
                if description.is_empty() {
                    id.clone()
                } else {
                    description
                }
            };
            let tags = item
                .get("tags")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(|s| s.to_ascii_lowercase())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            let image = IMAGE_OVERRIDES.contains(&id.as_str())
                || tags
                    .iter()
                    .any(|t| t == "vision" || t == "image" || t == "image-understanding");
            let params = item.get("params").cloned().unwrap_or(Value::Null);
            let context = number_field(&params, "context_window")
                .or_else(|| number_field(&item, "context_window"))
                .map(|v| v as u64);
            let max_tokens = number_field(&params, "max_tokens").map(|v| v as u32);
            if out.iter().any(|m: &crate::config::CatalogModel| m.id == id) {
                continue;
            }
            out.push(crate::config::CatalogModel {
                id,
                name: crate::config::display_name(&raw_name, ""),
                input: if image {
                    vec!["text".into(), "image".into()]
                } else {
                    vec!["text".into()]
                },
                reasoning: true,
                context_window: context,
                max_tokens: None,
                channel: None,
            });
        }
    }
    if out.is_empty() {
        for (id, name, image, reasoning) in FALLBACK_MODELS {
            out.push(crate::config::CatalogModel {
                id: id.to_string(),
                name: name.to_string(),
                input: if image {
                    vec!["text".into(), "image".into()]
                } else {
                    vec!["text".into()]
                },
                reasoning,
                context_window: None,
                max_tokens: None,
                channel: None,
            });
        }
    }
    out
}

/// The account's org code, when the upstream actually accepts one. Personal
/// accounts carry `office_identity: "personal"`, which is not an org code and
/// makes `/llm/v2/chat/completions` fail with `200022 org_not_found`; omitting
/// the header is what the official desktop client does for those accounts.
fn org_code(credential: &Value) -> Option<String> {
    let org = string_field(credential, "office_identity");
    let org = org.trim();
    if org.is_empty() || org.eq_ignore_ascii_case("personal") {
        None
    } else {
        Some(org.to_string())
    }
}

fn classify_error(status: u16, body: &str) -> GatewayError {
    let message = error_text(body);
    let lower = body.to_ascii_lowercase();
    // 200114（HTTP 403 当前请求无权访问模型服务）是上游侧的整体拒绝，
    // 官方桌面端同样复现，不是账号登录态失效；必须在 401/403 判登录态之前拦下。
    if lower.contains("200114") || message.contains("无权访问模型服务") {
        return GatewayError::RateLimited(format!("raccoon: {message}"));
    }
    match status {
        401 | 403 => GatewayError::AuthRequired(format!("raccoon: {message}")),
        429 => GatewayError::RateLimited(format!("raccoon: {message}")),
        _ if lower.contains("200109") || lower.contains("200108") => {
            GatewayError::RateLimited(format!("raccoon: {message}"))
        }
        // 1000007: out of points. Cool the account and let the pool try the next one.
        _ if lower.contains("1000007")
            || lower.contains("积分不足")
            || lower.contains("积分余额不足")
            || lower.contains("insufficient") =>
        {
            GatewayError::RateLimited(format!("raccoon: {message}"))
        }
        _ => GatewayError::Upstream(format!("raccoon: HTTP {status}: {message}")),
    }
}

fn session_id(account_key: &str, messages: &[crate::model::Message]) -> String {
    let first_user = messages
        .iter()
        .find(|m| m.role == crate::model::Role::User)
        .map(|m| serde_json::to_string(&m.content).unwrap_or_default())
        .unwrap_or_default();
    let seed = format!("{account_key}|{first_user}");
    let bytes = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, seed.as_bytes());
    format!("sess-0-{}", &bytes.simple().to_string()[..8])
}

fn message_to_wire(message: &crate::model::Message) -> Value {
    let mut out = json!({"role": role_name(message.role)});
    let mut text = String::new();
    let mut images = Vec::new();
    for part in &message.content {
        match part {
            ContentPart::Text { text: value } => text.push_str(value),
            ContentPart::Thinking { .. } => {}
            ContentPart::Image { url, .. } => {
                images.push(json!({"type": "image_url", "image_url": {"url": url}}))
            }
        }
    }
    if !images.is_empty() {
        let mut parts = vec![json!({"type": "text", "text": text})];
        parts.extend(images);
        out["content"] = Value::Array(parts);
    } else if !text.is_empty()
        || message.role != crate::model::Role::Assistant
        || message.tool_calls.is_empty()
    {
        out["content"] = Value::String(text);
    }
    if !message.tool_calls.is_empty() {
        let calls = message
            .tool_calls
            .iter()
            .map(|call| {
                json!({
                    "id": call.id,
                    "type": "function",
                    "function": {"name": call.name, "arguments": call.arguments}
                })
            })
            .collect::<Vec<_>>();
        out["tool_calls"] = Value::Array(calls);
        if out["content"]
            .as_str()
            .map(|s| s.is_empty())
            .unwrap_or(false)
        {
            out["content"] = Value::Null;
        }
    }
    if message.role == crate::model::Role::Tool {
        if let Some(id) = &message.tool_call_id {
            out["tool_call_id"] = json!(id);
        }
    }
    out
}

fn role_name(role: crate::model::Role) -> &'static str {
    use crate::model::Role;
    match role {
        Role::System | Role::Developer => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

fn usage_from(value: &Value) -> Usage {
    Usage {
        input_tokens: number_field(value, "prompt_tokens").unwrap_or(0.0) as u32,
        output_tokens: number_field(value, "completion_tokens").unwrap_or(0.0) as u32,
        cache_read_tokens: value
            .get("prompt_tokens_details")
            .and_then(|d| d.get("cached_tokens"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as u32,
        cache_write_tokens: 0,
        reasoning_tokens: value
            .get("completion_tokens_details")
            .and_then(|d| d.get("reasoning_tokens"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as u32,
    }
}

/// Consume OpenAI-style `chat.completion.chunk` SSE frames and return the
/// accumulated response (non-streaming path).
#[allow(clippy::too_many_arguments)]
fn apply_openai_sse(
    _event: &str,
    data: &str,
    response_id: &mut String,
    content: &mut String,
    reasoning: &mut String,
    tool_calls: &mut Vec<ToolCall>,
    finish: &mut String,
    usage: &mut Usage,
) -> GatewayResult<()> {
    if data.trim() == "[DONE]" || data.is_empty() {
        return Ok(());
    }
    let Ok(value) = serde_json::from_str::<Value>(data) else {
        return Ok(());
    };
    if let Some(id) = value.get("id").and_then(Value::as_str) {
        if !id.is_empty() {
            *response_id = id.to_string();
        }
    }
    if let Some(u) = value.get("usage") {
        if !u.is_null() {
            *usage = usage_from(u);
        }
    }
    let Some(choice) = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
    else {
        return Ok(());
    };
    if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
        if !reason.is_empty() {
            *finish = reason.to_string();
        }
    }
    let Some(delta) = choice.get("delta") else {
        return Ok(());
    };
    if let Some(text) = delta.get("content").and_then(Value::as_str) {
        content.push_str(text);
    }
    if let Some(text) = delta
        .get("reasoning_content")
        .or_else(|| delta.get("reasoning"))
        .and_then(Value::as_str)
    {
        reasoning.push_str(text);
    }
    if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
        for call in calls {
            let index = call.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
            while tool_calls.len() <= index {
                tool_calls.push(ToolCall::default());
            }
            if let Some(id) = call.get("id").and_then(Value::as_str) {
                if !id.is_empty() {
                    tool_calls[index].id = id.to_string();
                }
            }
            if let Some(function) = call.get("function") {
                if let Some(name) = function.get("name").and_then(Value::as_str) {
                    if !name.is_empty() {
                        tool_calls[index].name = name.to_string();
                    }
                }
                if let Some(args) = function.get("arguments").and_then(Value::as_str) {
                    tool_calls[index].arguments.push_str(args);
                }
            }
        }
    }
    Ok(())
}

/// Convert an OpenAI-style ASCII SSE response body into our unified events.
pub fn spawn_openai_stream(
    response: reqwest::Response,
    response_id: String,
    model: String,
) -> futures_util::stream::BoxStream<'static, GatewayResult<StreamEvent>> {
    use futures_util::StreamExt;
    let (tx, rx) = tokio::sync::mpsc::channel::<GatewayResult<StreamEvent>>(64);
    tokio::spawn(async move {
        let mut decoder = SseDecoder::new();
        let mut tool_streams: Vec<ToolCall> = Vec::new();
        let mut finish = "stop".to_string();
        let mut usage = Usage::default();
        let mut started = false;
        let mut response = response;
        macro_rules! ensure_started {
            ($tx:expr) => {
                if !started {
                    if $tx
                        .send(Ok(StreamEvent::Start {
                            id: response_id.clone(),
                            model: model.clone(),
                        }))
                        .await
                        .is_err()
                    {
                        return;
                    }
                    started = true;
                }
                let _ = started;
            };
        }
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    for (_event, data) in decoder.push(&chunk) {
                        if data.trim() == "[DONE]" || data.is_empty() {
                            continue;
                        }
                        let Ok(value) = serde_json::from_str::<Value>(&data) else {
                            continue;
                        };
                        if let Some(u) = value.get("usage") {
                            if !u.is_null() {
                                usage = usage_from(u);
                            }
                        }
                        let Some(choice) = value
                            .get("choices")
                            .and_then(Value::as_array)
                            .and_then(|a| a.first())
                        else {
                            continue;
                        };
                        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                            if !reason.is_empty() {
                                finish = reason.to_string();
                            }
                        }
                        let Some(delta) = choice.get("delta") else {
                            continue;
                        };
                        ensure_started!(tx);
                        if let Some(text) = delta.get("content").and_then(Value::as_str) {
                            if !text.is_empty()
                                && tx
                                    .send(Ok(StreamEvent::TextDelta {
                                        text: text.to_string(),
                                    }))
                                    .await
                                    .is_err()
                            {
                                return;
                            }
                        }
                        if let Some(text) = delta
                            .get("reasoning_content")
                            .or_else(|| delta.get("reasoning"))
                            .and_then(Value::as_str)
                        {
                            if !text.is_empty()
                                && tx
                                    .send(Ok(StreamEvent::ThinkingDelta {
                                        text: text.to_string(),
                                    }))
                                    .await
                                    .is_err()
                            {
                                return;
                            }
                        }
                        if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                            for call in calls {
                                let index =
                                    call.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
                                while tool_streams.len() <= index {
                                    tool_streams.push(ToolCall::default());
                                }
                                let new_id = call
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let function = call.get("function").cloned().unwrap_or(Value::Null);
                                let name = function
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let args = function
                                    .get("arguments")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                if tool_streams[index].id.is_empty() && !new_id.is_empty() {
                                    tool_streams[index].id = new_id.clone();
                                    tool_streams[index].name = name.clone();
                                    let id = if new_id.is_empty() {
                                        format!("call_{index}")
                                    } else {
                                        new_id
                                    };
                                    if tx
                                        .send(Ok(StreamEvent::ToolCallStart { index, id, name }))
                                        .await
                                        .is_err()
                                    {
                                        return;
                                    }
                                }
                                if !args.is_empty() {
                                    tool_streams[index].arguments.push_str(&args);
                                    if tx
                                        .send(Ok(StreamEvent::ToolCallDelta {
                                            index,
                                            arguments: args,
                                        }))
                                        .await
                                        .is_err()
                                    {
                                        return;
                                    }
                                }
                            }
                        }
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    let _ = tx
                        .send(Err(GatewayError::Upstream(format!(
                            "raccoon stream transport: {error}"
                        ))))
                        .await;
                    return;
                }
            }
        }
        if !started {
            let _ = started;
            ensure_started!(tx);
        }
        for index in 0..tool_streams.len() {
            let _ = tx.send(Ok(StreamEvent::ToolCallEnd { index })).await;
        }
        let _ = tx.send(Ok(StreamEvent::Usage { usage })).await;
        let _ = tx
            .send(Ok(StreamEvent::Done {
                finish_reason: finish,
            }))
            .await;
    });
    tokio_stream::wrappers::ReceiverStream::new(rx).boxed()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_catalog_present() {
        let models = parse_catalog(&json!({}));
        assert_eq!(models.len(), 6);
        assert!(models.iter().any(|m| m.id == "sn-deepseek-v4-1-flash"));
    }

    #[test]
    fn session_id_is_stable_for_same_prompt() {
        let messages = vec![crate::model::Message {
            role: crate::model::Role::User,
            content: vec![ContentPart::text("hello")],
            tool_calls: vec![],
            tool_call_id: None,
            name: None,
        }];
        let first = session_id("acct", &messages);
        let second = session_id("acct", &messages);
        assert_eq!(first, second);
    }
}

#[cfg(test)]
mod session_tests {
    use super::*;

    fn b64(v: &Value) -> String {
        use base64::Engine;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
    }

    fn token(claims: Value) -> String {
        format!("h.{}.s", b64(&claims))
    }

    #[test]
    fn uid_falls_back_to_jwt_sub_and_matches_import_hash() {
        use sha2::{Digest, Sha256};
        let sub = "pu-01a26328-6642-71c0-b7ef-e2846d3738aa";
        let cred = json!({"access_token": token(json!({"sub": sub, "sid": "s1", "iat": 10}))});
        assert_eq!(RaccoonProvider::uid(&cred), sub);
        let expected = format!(
            "raccoon-{}",
            hex::encode(&Sha256::digest(sub.as_bytes())[..6])
        );
        assert_eq!(
            RaccoonProvider::stable_account_id(&cred).as_deref(),
            Some(expected.as_str())
        );
    }

    #[test]
    fn explicit_uid_wins_over_jwt() {
        let cred = json!({"access_token": token(json!({"sub": "from-jwt"})), "uid": "explicit"});
        assert_eq!(RaccoonProvider::uid(&cred), "explicit");
    }

    #[test]
    fn session_identity_reads_sid_and_iat_from_access_token() {
        let cred = json!({"access_token": token(json!({"sid": "ses-1", "iat": 100}))});
        let s = RaccoonProvider::session_identity(&cred).unwrap();
        assert_eq!(s.sid, "ses-1");
        assert_eq!(s.issued_at, Some(100_000));
    }

    #[test]
    fn session_identity_falls_back_to_refresh_token_and_session_id() {
        let cred = json!({
            "access_token": "opaque",
            "refresh_token": token(json!({"sid": "ses-2", "iat": 55})),
        });
        let s = RaccoonProvider::session_identity(&cred).unwrap();
        assert_eq!(s.sid, "ses-2");
        assert_eq!(s.issued_at, Some(55_000));
        let cred = json!({"access_token": "opaque", "session_id": "ses-3"});
        assert_eq!(
            RaccoonProvider::session_identity(&cred).unwrap().sid,
            "ses-3"
        );
    }
}
