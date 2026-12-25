//! WorkBuddy (TechBuddy / CodeBuddy, CN + global) channel adapter.
//!
//! Mirrors the `dsh-connect-workbuddy` plugin wire contract (MIT, Copyright
//! (c) 2026 LaoDing): `POST {base}/v2/chat/completions` with the official
//! CLI/app headers (conversation-id triple, `X-Product`/`X-IDE-*`, UA),
//! `developer → system` rewrite, a leading system message, and model
//! catalog reads from `/v3/config` (CN falls back to the legacy personal
//! model list).

use serde_json::{json, Value};

use crate::error::{GatewayError, GatewayResult};
use crate::model::{ChatRequest, ChatResponse, ContentPart, StreamEvent, ToolCall, Usage};
use crate::providers::common::{
    error_text, expiry_to_ms, jwt_exp_ms, now_ms, string_field, SseDecoder,
};
use crate::providers::http::send_upstream;
use crate::providers::raccoon::spawn_openai_stream;
use crate::providers::Provider;

pub const CHANNEL: &str = "workbuddy";
const CN_BASE: &str = "https://copilot.tencent.com";
const CN_BILLING_BASE: &str = "https://www.codebuddy.cn";
const GLOBAL_BASE: &str = "https://www.workbuddy.ai";
const GLOBAL_CONFIG_PATH: &str = "/v3/config";
const LEGACY_MODELS_PATH: &str = "/v2/enterprises/personal/models";
const CLIENT_UA: &str = "CLI/2.63.2 CodeBuddy/2.63.2";
const PRODUCT_UA: &str = "WorkBuddy/5.8.3 WorkBuddy/5.8.3 CLI/2.161.0";
const APP_CHANNEL_UA: &str = "WorkBuddy/5.8.3";
const CATALOG_CLI_UA: &str = "CLI/2.63.2 CodeBuddy/2.63.2";
const FALLBACK_SYSTEM_PROMPT: &str = "You are a helpful assistant.";
const FALLBACK_MODELS: [(&str, &str); 5] = [
    ("fast-model", "快速"),
    ("balanced-model", "均衡"),
    ("primary-model", "主力"),
    ("deepseek-v4.1-flash", "DeepSeek V4.1 Flash"),
    ("glm-5.2", "GLM 5.2"),
];
const UNAPPROVED_OPENINGS: [&str; 4] = [
    "you are an ai agent powered by deepseek harness",
    "you are claude code, anthropic's official cli for claude",
    // Claude Code 2.1.3xx 的 CLI system 开头改成了 Claude Agent SDK 的措辞。
    "you are a claude agent, built on anthropic's claude agent sdk",
    "you are claude code",
];

pub struct WorkBuddyProvider;

struct Region {
    base: String,
    billing: String,
    domain: String,
    global: bool,
}

fn region(credential: &Value) -> Region {
    let domain = string_field(credential, "domain");
    let global = is_global_domain(&domain);
    if global {
        let base = match domain.to_ascii_lowercase().as_str() {
            "workbuddy.ai" | "www.workbuddy.ai" => GLOBAL_BASE.to_string(),
            "codebuddy.ai" | "www.codebuddy.ai" => "https://www.codebuddy.ai".to_string(),
            other if other.contains("workbuddy.ai") => GLOBAL_BASE.to_string(),
            other if other.contains("codebuddy.ai") => "https://www.codebuddy.ai".to_string(),
            _ => GLOBAL_BASE.to_string(),
        };
        Region {
            billing: base.clone(),
            base,
            domain,
            global: true,
        }
    } else {
        Region {
            base: CN_BASE.to_string(),
            billing: CN_BILLING_BASE.to_string(),
            domain,
            global: false,
        }
    }
}

fn is_global_domain(domain: &str) -> bool {
    let lower = domain.to_ascii_lowercase();
    lower.contains("workbuddy.ai") || lower.contains("codebuddy.ai") || lower == "global"
}

impl WorkBuddyProvider {
    fn access_token(credential: &Value) -> String {
        string_field(credential, "accessToken")
    }

    fn expired(credential: &Value) -> bool {
        if let Some(ms) = credential.get("expiresAt").and_then(expiry_to_ms) {
            if ms > 0 && now_ms() >= ms {
                return true;
            }
        }
        let token = Self::access_token(credential);
        jwt_exp_ms(&token).map(|ms| now_ms() >= ms).unwrap_or(false)
    }

    fn chat_headers(
        credential: &Value,
        messages: &[Value],
        stable_conversation: &str,
    ) -> GatewayResult<reqwest::header::HeaderMap> {
        let region = region(credential);
        let uid = string_field(credential, "uid");
        let enterprise = string_field(credential, "enterpriseId");
        let mut pairs: Vec<(String, String)> = vec![
            ("Content-Type".into(), "application/json".into()),
            ("Accept".into(), "application/json, text/plain, */*".into()),
            ("X-Requested-With".into(), "XMLHttpRequest".into()),
            ("Origin".into(), region.billing.clone()),
            ("Referer".into(), format!("{}/", region.billing)),
            ("User-Agent".into(), CLIENT_UA.into()),
            (
                "Authorization".into(),
                format!("Bearer {}", Self::access_token(credential)),
            ),
            ("X-CodeBuddy-Request".into(), "1".into()),
            ("Accept-Language".into(), "zh-CN,zh;q=0.9".into()),
            ("X-Product".into(), "WorkBuddy".into()),
            ("X-Product-Code".into(), "workbuddy".into()),
            ("X-IDE-Name".into(), "WorkBuddy".into()),
            ("X-IDE-Type".into(), "WorkBuddy".into()),
            ("X-IDE-Version".into(), "5.8.3".into()),
            ("X-Agent-Purpose".into(), "conversation".into()),
            ("X-Conversation-ID".into(), stable_conversation.to_string()),
            (
                "X-Conversation-Request-ID".into(),
                uuid::Uuid::new_v4().to_string(),
            ),
            ("X-Root-Request-ID".into(), uuid::Uuid::new_v4().to_string()),
            (
                "X-Conversation-Message-ID".into(),
                uuid::Uuid::new_v4().to_string(),
            ),
        ];
        if uid.is_empty() {
            pairs.push(("X-No-User-Id".into(), "1".into()));
        } else {
            pairs.push(("X-User-Id".into(), uid));
        }
        if enterprise.is_empty() {
            pairs.push(("X-No-Enterprise-Id".into(), "1".into()));
        } else {
            pairs.push(("X-Enterprise-Id".into(), enterprise));
        }
        if region.domain.is_empty() {
            pairs.push(("X-No-Department-Info".into(), "1".into()));
        } else {
            pairs.push(("X-Domain".into(), region.domain.clone()));
        }
        let _ = messages;
        let refs: Vec<(&str, String)> =
            pairs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        crate::providers::common::to_header_map(&refs)
    }

    fn refresh_headers(credential: &Value) -> GatewayResult<reqwest::header::HeaderMap> {
        let region = region(credential);
        let refresh_token = string_field(credential, "refreshToken");
        let mut pairs: Vec<(&str, String)> = vec![
            ("Content-Type", "application/json".into()),
            ("Accept", "application/json, text/plain, */*".into()),
            ("X-Requested-With", "XMLHttpRequest".into()),
            ("Origin", region.billing.clone()),
            ("Referer", format!("{}/", region.billing)),
            ("User-Agent", CLIENT_UA.into()),
            ("X-Refresh-Token", refresh_token),
            ("X-Auth-Refresh-Source", "workbuddy".into()),
        ];
        let enterprise = string_field(credential, "enterpriseId");
        if !enterprise.is_empty() {
            pairs.push(("X-Enterprise-Id", enterprise));
        }
        crate::providers::common::to_header_map(&pairs)
    }

    fn prepare_body(model: &str, request: &ChatRequest, _stable_conversation: &str) -> Value {
        let mut messages: Vec<Value> = request
            .messages
            .iter()
            .map(|m| {
                let mut wire = message_to_wire(m);
                if wire.get("role").and_then(Value::as_str) == Some("developer") {
                    wire["role"] = json!("system");
                }
                wire
            })
            .collect();
        ensure_system_head(&mut messages);
        neutralize_openings(&mut messages);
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
        if let Some(top_p) = request.top_p {
            body["top_p"] = json!(top_p);
        }
        if !request.stop.is_empty() {
            body["stop"] = json!(request.stop);
        }
        if !request.tools.is_empty() {
            let tools = request
                .tools
                .iter()
                .map(|tool| {
                    let parameters = normalize_schema(tool.parameters.clone());
                    json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": tool.description.clone().unwrap_or_default(),
                            "parameters": parameters,
                        }
                    })
                })
                .collect::<Vec<_>>();
            body["tools"] = Value::Array(tools);
        }
        if let Some(choice) = &request.tool_choice {
            body["tool_choice"] = normalize_tool_choice(choice);
        }
        if let Some(effort) = &request.reasoning.effort {
            body["reasoning_effort"] = json!(effort);
        }
        body
    }

    fn stable_conversation_id(request: &ChatRequest) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        for message in &request.messages {
            if message.role == crate::model::Role::User {
                let text: String = message
                    .content
                    .iter()
                    .filter_map(|part| match part {
                        ContentPart::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                hasher.update(text.as_bytes());
                break;
            }
        }
        let digest = hasher.finalize();
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        format!(
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
        )
    }
}

impl Provider for WorkBuddyProvider {
    fn channel(&self) -> &'static str {
        CHANNEL
    }

    fn refreshable(&self, credential: &Value) -> bool {
        !string_field(credential, "refreshToken").is_empty()
    }

    fn expired(&self, credential: &Value) -> bool {
        Self::expired(credential)
    }

    fn display_name(&self, credential: &Value, fallback: &str) -> String {
        for key in ["nickname", "displayName", "enterpriseUserName", "uin"] {
            let value = string_field(credential, key);
            if !value.is_empty() {
                return value;
            }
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
            let refresh_token = string_field(&credential, "refreshToken");
            if refresh_token.is_empty() {
                return Err(GatewayError::AuthRequired(
                    "workbuddy refreshToken 缺失，需要重新登录".into(),
                ));
            }
            let region = region(&credential);
            let url = format!("{}/v2/plugin/auth/token/refresh", region.base);
            let headers = WorkBuddyProvider::refresh_headers(&credential)?;
            let response = client
                .post(&url)
                .headers(headers)
                .json(&json!({"refreshToken": refresh_token}))
                .send()
                .await
                .map_err(|e| GatewayError::Upstream(format!("workbuddy refresh transport: {e}")))?;
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            let code = value.get("code").and_then(Value::as_i64).unwrap_or(0);
            if !status.is_success() || code != 0 {
                return Err(GatewayError::AuthRequired(format!(
                    "workbuddy 刷新失败（HTTP {status}）：{}",
                    error_text(&text)
                )));
            }
            let data = value.get("data").cloned().unwrap_or(Value::Null);
            let access = string_field(&data, "accessToken");
            if access.is_empty() {
                return Err(GatewayError::AuthRequired(
                    "workbuddy 刷新响应缺少 accessToken".into(),
                ));
            }
            let mut next = credential.clone();
            if let Some(obj) = next.as_object_mut() {
                obj.insert("accessToken".into(), Value::String(access));
                let refresh = string_field(&data, "refreshToken");
                if !refresh.is_empty() {
                    obj.insert("refreshToken".into(), Value::String(refresh));
                }
                if let Some(expires_in) = data.get("expiresIn").and_then(Value::as_f64) {
                    if expires_in > 0.0 {
                        obj.insert(
                            "expiresAt".into(),
                            json!(now_ms() + (expires_in * 1000.0) as i64),
                        );
                    }
                }
                let domain = string_field(&data, "domain");
                if !domain.is_empty() {
                    obj.insert("domain".into(), Value::String(domain));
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
        _options: Option<&'a crate::providers::ChannelOptions>,
    ) -> futures_util::future::BoxFuture<'a, GatewayResult<ChatResponse>> {
        let request = request.clone();
        let model = model.to_string();
        let credential = credential.clone();
        Box::pin(async move {
            let conversation = WorkBuddyProvider::stable_conversation_id(&request);
            let body = WorkBuddyProvider::prepare_body(&model, &request, &conversation);
            let wire_messages = body
                .get("messages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let headers =
                WorkBuddyProvider::chat_headers(&credential, &wire_messages, &conversation)?;
            let region = region(&credential);
            let url = format!("{}/v2/chat/completions", region.base);
            let response = send_upstream(client, "POST", &url, headers, Some(body)).await?;
            let status = response.status();
            if !status.is_success() {
                let text = response.text().await.unwrap_or_default();
                return Err(classify_error(status.as_u16(), &text));
            }
            collect_response(
                response,
                format!("workbuddy-{}", uuid::Uuid::new_v4()),
                model,
            )
            .await
        })
    }

    fn chat_stream<'a>(
        &'a self,
        client: &'a reqwest::Client,
        model: &'a str,
        credential: &'a Value,
        request: &'a ChatRequest,
        _options: Option<&'a crate::providers::ChannelOptions>,
    ) -> futures_util::future::BoxFuture<
        'a,
        GatewayResult<futures_util::stream::BoxStream<'static, GatewayResult<StreamEvent>>>,
    > {
        let request = request.clone();
        let model = model.to_string();
        let credential = credential.clone();
        Box::pin(async move {
            let conversation = WorkBuddyProvider::stable_conversation_id(&request);
            let body = WorkBuddyProvider::prepare_body(&model, &request, &conversation);
            let wire_messages = body
                .get("messages")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let headers =
                WorkBuddyProvider::chat_headers(&credential, &wire_messages, &conversation)?;
            let region = region(&credential);
            let url = format!("{}/v2/chat/completions", region.base);
            let response = send_upstream(client, "POST", &url, headers, Some(body)).await?;
            let status = response.status();
            if !status.is_success() {
                let text = response.text().await.unwrap_or_default();
                return Err(classify_error(status.as_u16(), &text));
            }
            Ok(spawn_openai_stream(
                response,
                format!("workbuddy-{}", uuid::Uuid::new_v4()),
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
            let region = region(&credential);
            let mut all: Vec<crate::config::CatalogModel> = Vec::new();
            if region.global {
                for user_agent in [CATALOG_CLI_UA, APP_CHANNEL_UA] {
                    match fetch_config_models(&client, &credential, &region, user_agent).await {
                        Ok(models) => merge_models(&mut all, models),
                        Err(error) => {
                            if all.is_empty() {
                                tracing::warn!("workbuddy global catalog failed: {error}");
                            }
                        }
                    }
                }
            } else {
                match fetch_config_models(&client, &credential, &region, PRODUCT_UA).await {
                    Ok(models) => merge_models(&mut all, models),
                    Err(error) => {
                        tracing::warn!("workbuddy v3/config failed: {error}");
                        match fetch_models_path(&client, &credential, &region, LEGACY_MODELS_PATH)
                            .await
                        {
                            Ok(models) => merge_models(&mut all, models),
                            Err(error) => {
                                tracing::warn!("workbuddy legacy catalog failed: {error}")
                            }
                        }
                    }
                }
            }
            if all.is_empty() {
                for (id, name) in FALLBACK_MODELS {
                    all.push(crate::config::CatalogModel {
                        id: id.to_string(),
                        name: name.to_string(),
                        input: vec!["text".into()],
                        reasoning: false,
                        context_window: None,
                        max_tokens: None,
                        channel: None,
                    });
                }
            }
            Ok(all)
        })
    }
}

async fn fetch_config_models(
    client: &reqwest::Client,
    credential: &Value,
    region: &Region,
    user_agent: &str,
) -> GatewayResult<Vec<crate::config::CatalogModel>> {
    let url = format!("{}{GLOBAL_CONFIG_PATH}", region.base);
    let headers = catalog_headers(credential, user_agent)?;
    let response = send_upstream(client, "GET", &url, headers, None).await?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(classify_error(status.as_u16(), &text));
    }
    let value: Value = serde_json::from_str(&text)
        .map_err(|e| GatewayError::Upstream(format!("workbuddy catalog body: {e}")))?;
    Ok(parse_config_models(&value))
}

async fn fetch_models_path(
    client: &reqwest::Client,
    credential: &Value,
    region: &Region,
    path: &str,
) -> GatewayResult<Vec<crate::config::CatalogModel>> {
    let url = format!("{}{path}", region.base);
    let headers = catalog_headers(credential, PRODUCT_UA)?;
    let response = send_upstream(client, "GET", &url, headers, None).await?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(classify_error(status.as_u16(), &text));
    }
    let value: Value = serde_json::from_str(&text)
        .map_err(|e| GatewayError::Upstream(format!("workbuddy catalog body: {e}")))?;
    Ok(parse_config_models(&value))
}

fn catalog_headers(
    credential: &Value,
    user_agent: &str,
) -> GatewayResult<reqwest::header::HeaderMap> {
    let region = region(credential);
    let uid = string_field(credential, "uid");
    let enterprise = string_field(credential, "enterpriseId");
    let mut pairs: Vec<(&str, String)> = vec![
        (
            "Authorization",
            format!("Bearer {}", WorkBuddyProvider::access_token(credential)),
        ),
        ("Accept", "application/json".into()),
        ("X-Requested-With", "XMLHttpRequest".into()),
        ("Connection", "close".into()),
        ("User-Agent", user_agent.into()),
        ("Origin", region.billing.clone()),
        ("Referer", format!("{}/", region.billing)),
        ("X-Product", "SaaS".into()),
    ];
    if !uid.is_empty() {
        pairs.push(("X-User-Id", uid));
        if !enterprise.is_empty() {
            pairs.push(("X-Enterprise-Id", enterprise.clone()));
            pairs.push(("X-Tenant-Id", enterprise));
        }
    }
    if !region.domain.is_empty() {
        pairs.push(("X-Domain", region.domain.clone()));
    }
    crate::providers::common::to_header_map(&pairs)
}

fn merge_models(
    all: &mut Vec<crate::config::CatalogModel>,
    models: Vec<crate::config::CatalogModel>,
) {
    for model in models {
        if all.iter().any(|m| m.id == model.id) {
            continue;
        }
        all.push(model);
    }
}

fn parse_config_models(value: &Value) -> Vec<crate::config::CatalogModel> {
    let data = value.get("data").cloned().unwrap_or(Value::Null);
    let raw_models = data
        .get("models")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let agents = data
        .get("agents")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut by_id = std::collections::BTreeMap::new();
    for raw in &raw_models {
        if let Some(model) = parse_model(raw) {
            by_id.insert(model.id.clone(), model);
        }
    }
    let mut order: Vec<String> = Vec::new();
    for agent in &agents {
        if agent.get("name").and_then(Value::as_str) == Some("cli") {
            if let Some(ids) = agent.get("models").and_then(Value::as_array) {
                for id in ids {
                    if let Some(id) = id.as_str() {
                        if by_id.contains_key(id) && !order.contains(&id.to_string()) {
                            order.push(id.to_string());
                        }
                    }
                }
            }
            break;
        }
    }
    if order.is_empty() {
        order = by_id.keys().cloned().collect();
    }
    order
        .into_iter()
        .filter(|id| !is_router_id(id))
        .filter_map(|id| by_id.remove(&id))
        .collect()
}

fn parse_model(raw: &Value) -> Option<crate::config::CatalogModel> {
    let id = raw.get("id").and_then(Value::as_str)?.to_string();
    if id.is_empty() || raw.get("disabled").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let input = raw
        .get("maxInputTokens")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let output = raw
        .get("maxOutputTokens")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    if input <= 0.0 || output <= 0.0 {
        return None;
    }
    let name = raw
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&id)
        .to_string();
    let supports_images = raw
        .get("disabledMultimodal")
        .and_then(Value::as_bool)
        .map(|d| !d)
        .unwrap_or_else(|| {
            raw.get("supportsImages")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        });
    let reasoning = raw.get("reasoning").map(|v| !v.is_null()).unwrap_or(false);
    Some(crate::config::CatalogModel {
        id,
        name,
        input: if supports_images {
            vec!["text".into(), "image".into()]
        } else {
            vec!["text".into()]
        },
        reasoning,
        context_window: Some(input as u64),
        max_tokens: Some(output as u32),
        channel: None,
    })
}

fn is_router_id(id: &str) -> bool {
    matches!(
        id,
        "auto" | "max-model" | "fast-model" | "balanced-model" | "primary-model"
    )
}

fn ensure_system_head(messages: &mut Vec<Value>) {
    let first_is_system = messages
        .first()
        .and_then(|m| m.get("role"))
        .and_then(Value::as_str)
        .map(|role| role.eq_ignore_ascii_case("system"))
        .unwrap_or(false);
    if !first_is_system {
        messages.insert(
            0,
            json!({"role": "system", "content": FALLBACK_SYSTEM_PROMPT}),
        );
    }
}

fn neutralize_openings(messages: &mut [Value]) {
    for message in messages.iter_mut() {
        if message.get("role").and_then(Value::as_str) != Some("system") {
            continue;
        }
        if let Some(content) = message.get("content").and_then(Value::as_str) {
            let lower = content.to_ascii_lowercase();
            // Claude Code 的 system 里第一块是 billing header，真正的
            // "You are Claude Code..." 往往出现在后面；只看开头会漏掉，
            // 于是整条请求被上游 11128 拒绝。命中任意位置都在最前面加一层
            // 中性开场白。
            if UNAPPROVED_OPENINGS
                .iter()
                .any(|opening| lower.contains(opening))
            {
                message["content"] = json!(format!("{FALLBACK_SYSTEM_PROMPT}\n{content}"));
            }
        }
    }
}

fn normalize_tool_choice(choice: &Value) -> Value {
    match choice {
        Value::String(s) => Value::String(s.clone()),
        Value::Object(obj) => {
            let kind = obj.get("type").and_then(Value::as_str).unwrap_or("");
            match kind {
                "auto" | "required" => Value::String(kind.into()),
                "function" => {
                    let name = obj
                        .get("function")
                        .and_then(|f| f.get("name"))
                        .and_then(Value::as_str)
                        .or_else(|| obj.get("name").and_then(Value::as_str))
                        .unwrap_or("auto");
                    Value::String(name.to_string())
                }
                _ => Value::Null,
            }
        }
        _ => Value::Null,
    }
}

fn normalize_schema(mut value: Value) -> Value {
    normalize_schema_node(&mut value, 0);
    value
}

fn normalize_schema_node(node: &mut Value, depth: usize) {
    if depth > 64 {
        return;
    }
    let Some(obj) = node.as_object_mut() else {
        return;
    };
    if let Some(Value::Array(list)) = obj.get("items").cloned() {
        obj.insert("prefixItems".into(), Value::Array(list));
        obj.insert("items".into(), json!({}));
    }
    for (bound, sibling) in [
        ("exclusiveMinimum", "minimum"),
        ("exclusiveMaximum", "maximum"),
    ] {
        if let Some(Value::Bool(flag)) = obj.get(bound).cloned() {
            if flag {
                if let Some(limit) = obj.get(sibling).cloned() {
                    obj.insert(bound.into(), limit);
                } else {
                    obj.remove(bound);
                }
            } else {
                obj.remove(bound);
            }
        }
    }
    if let Some(Value::String(required)) = obj.get("required").cloned() {
        obj.insert("required".into(), json!([required]));
    }
    if let Some(Value::Array(required)) = obj.get("required").cloned() {
        let mut seen = Vec::new();
        for item in required {
            if !seen.contains(&item) {
                seen.push(item);
            }
        }
        obj.insert("required".into(), Value::Array(seen));
    }
    let mut drop_ref = false;
    if let Some(Value::String(reference)) = obj.get("$ref") {
        if reference.starts_with("http://")
            || reference.starts_with("https://")
            || reference.starts_with("//")
        {
            drop_ref = true;
        }
    }
    if drop_ref {
        obj.remove("$ref");
    }
    for key in [
        "properties",
        "patternProperties",
        "dependentSchemas",
        "$defs",
        "definitions",
    ] {
        if let Some(Value::Object(map)) = obj.get_mut(key) {
            for child in map.values_mut() {
                normalize_schema_node(child, depth + 1);
            }
        }
    }
    for key in ["anyOf", "oneOf", "allOf", "prefixItems"] {
        if let Some(Value::Array(list)) = obj.get_mut(key) {
            for child in list {
                normalize_schema_node(child, depth + 1);
            }
        }
    }
    for key in [
        "additionalProperties",
        "items",
        "contains",
        "not",
        "if",
        "then",
        "else",
    ] {
        if let Some(child) = obj.get_mut(key) {
            normalize_schema_node(child, depth + 1);
        }
    }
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
        input_tokens: value
            .get("prompt_tokens")
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as u32,
        output_tokens: value
            .get("completion_tokens")
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as u32,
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

async fn collect_response(
    response: reqwest::Response,
    response_id: String,
    model: String,
) -> GatewayResult<ChatResponse> {
    use futures_util::StreamExt;
    let mut stream = response.bytes_stream();
    let mut decoder = SseDecoder::new();
    let mut content = String::new();
    let mut reasoning = String::new();
    let mut tool_calls: Vec<ToolCall> = Vec::new();
    let mut finish = "stop".to_string();
    let mut usage = Usage::default();
    loop {
        let chunk = match stream.next().await {
            Some(Ok(chunk)) => chunk,
            Some(Err(e)) => {
                return Err(GatewayError::Upstream(format!(
                    "workbuddy stream transport: {e}"
                )))
            }
            None => break,
        };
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
                    let function = call.get("function").cloned().unwrap_or(Value::Null);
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
}

fn classify_error(status: u16, body: &str) -> GatewayError {
    let message = error_text(body);
    let lower = body.to_ascii_lowercase();
    // 11128「Illegal API invocation from an unapproved channel」是通用拒绝码
    // （请求头不全或内容命中校验），不是登录态失效；判成 AuthRequired 会把
    // 整个账号池永久摘除。按限流处理，只换下一个账号，下次请求仍会重试。
    if lower.contains("11128") {
        return GatewayError::RateLimited(format!("workbuddy: {message}"));
    }
    // APISIX 边缘网关返回的 HTML 401/403 是在请求到达业务服务之前按路由/边缘策略
    // 拦截的（同一 token 在别的接口/别的模型上仍返回 200，已在 DSH 插件 issue #305
    // 与本机多主机实测复现）。把它当 AuthRequired 会让网关误走刷新甚至判死；这里
    // 归为普通 Upstream 错误，由号池换下一个账号/模型重试即可。
    if (status == 401 || status == 403)
        && (lower.contains("<html>") || lower.contains("openresty") || lower.contains("apisix"))
    {
        return GatewayError::Upstream(format!(
            "workbuddy: edge gateway HTTP {status} (APISIX route/gate rejection)"
        ));
    }
    if status == 401 || status == 403 || lower.contains("11133") || lower.contains("12153") {
        return GatewayError::AuthRequired(format!("workbuddy: {message}"));
    }
    if status == 429
        || lower.contains("rate limit")
        || lower.contains("quota")
        || lower.contains("credit")
        || lower.contains("11140")
    {
        return GatewayError::RateLimited(format!("workbuddy: {message}"));
    }
    GatewayError::Upstream(format!("workbuddy: HTTP {status}: {message}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepare_body_adds_system_and_rewrites_developer() {
        let request = ChatRequest {
            model: "m".into(),
            messages: vec![crate::model::Message {
                role: crate::model::Role::Developer,
                content: vec![ContentPart::text("hi")],
                tool_calls: vec![],
                tool_call_id: None,
                name: None,
            }],
            ..Default::default()
        };
        let body = WorkBuddyProvider::prepare_body("m", &request, "conv");
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0]["role"], "system");
        assert_eq!(messages[0]["content"], "hi");
    }

    #[test]
    fn apisix_html_401_is_upstream_not_auth_required() {
        let html = "<html>\r\n<head><title>401 Authorization Required</title></head>\r\n<body><center>openresty</center>Powered by Apache APISIX</body></html>";
        assert!(matches!(
            classify_error(401, html),
            GatewayError::Upstream(_)
        ));
        let biz = "{\"code\":12153,\"msg\":\"refresh token revoked\"}";
        assert!(matches!(
            classify_error(401, biz),
            GatewayError::AuthRequired(_)
        ));
        assert!(matches!(
            classify_error(401, "{\"code\":11133}"),
            GatewayError::AuthRequired(_)
        ));
    }

    #[test]
    fn global_domains_are_detected() {
        assert!(is_global_domain("www.workbuddy.ai"));
        assert!(is_global_domain("www.codebuddy.ai"));
        assert!(is_global_domain("global"));
        assert!(!is_global_domain("www.codebuddy.cn"));
        assert!(!is_global_domain(""));
    }
}
