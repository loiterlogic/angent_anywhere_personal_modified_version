//! TRAE SOLO channel adapter.
//!
//! The wire contract mirrors the `trae` implementation in the
//! `dsh-our-free-model` channel pack (MIT, Copyright (c) 2026 Ebony-Vinyl):
//! `POST https://trae-api-cn.mchost.guru/api/agent/v3/llm_utils_chat` with a
//! stream-only SOLO body, `event: output/token_usage/done/error` SSE frames,
//! and the same 15-digit chat device id derivation.

use std::collections::HashMap;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::{GatewayError, GatewayResult};
use crate::model::{ChatResponse, ContentPart, Role, StreamEvent, ToolCall, Usage};
use crate::providers::common::{error_text, jwt_exp_ms, now_ms, number_field, string_field};
use crate::providers::http::send_upstream;
use crate::providers::Provider;

pub const CHANNEL: &str = "trae";
const AGENT_HOST: &str = "https://trae-api-cn.mchost.guru";
const OAUTH_HOST: &str = "https://api.trae.com.cn";
const CLIENT_ID: &str = "en1oxy7wnw8j9n";
const EXCHANGE_PATH: &str = "/cloudide/api/v3/trae/oauth/ExchangeToken";
const APP_ID: &str = "6eefa01c-1036-4c7e-9ca5-d891f63bfcd8";
const IDE_VERSION: &str = "0.1.52";
const IDE_VERSION_CODE: &str = "20260811";
const OS_VERSION: &str = "macOS 15.7.4";
const DEVICE_BRAND: &str = "Apple";
const USER_AGENT: &str = "Trae/0.1.52";
// SOLO 模式（solo_*）调用频繁会被上游限流；默认走普通对话通道 chat_v3，
// 同一模型在多个 function 分组里出现时也只从这些非 SOLO 通道里取。
const DEFAULT_FUNCTION: &str = "chat_v3";
const CHAT_FUNCTIONS: [&str; 4] = ["chat_v3", "chat", "builder_v3", "git_ai"];
const BATCH_MODELS_PATH: &str = "/api/ide/v1/batch_get_detail_param";

const CHANNEL_PRIORITY: [&str; 14] = [
    "solo_agent",
    "solo_work_lite",
    "solo_agent_remote",
    "solo_work_remote",
    "solo_agent_lite",
    "chat_v3",
    "builder_v3",
    "solo_coder",
    "solo_design_lite",
    "solo_design_remote",
    "git_ai",
    "code_reviewer",
    "code_review_summary",
    "multimodal",
];

pub struct TraeProvider;

impl TraeProvider {
    fn credential_expired(credential: &Value) -> bool {
        if let Some(expires_at) = credential
            .get("expires_at")
            .and_then(crate::providers::common::expiry_to_ms)
        {
            return now_ms() >= expires_at;
        }
        credential
            .get("access_token")
            .and_then(Value::as_str)
            .and_then(jwt_exp_ms)
            .map(|ms| now_ms() >= ms)
            .unwrap_or(false)
    }

    fn device_id(credential: &Value) -> String {
        let raw = string_field(credential, "device_id");
        if raw.len() == 15 && raw.chars().all(|c| c.is_ascii_digit()) {
            return raw;
        }
        let uid = string_field(credential, "uid");
        let seed = if !uid.trim().is_empty() {
            uid
        } else {
            format!(
                "[\"{}\",\"{}\"]",
                string_field(credential, "machine_id"),
                raw
            )
        };
        seeded_digits(15, &seed, "devid")
    }

    fn machine_id(credential: &Value) -> String {
        let raw = string_field(credential, "machine_id").trim().to_lowercase();
        if raw.len() == 64 && raw.chars().all(|c| c.is_ascii_hexdigit()) {
            return raw;
        }
        let uid = string_field(credential, "uid");
        let seed = if !uid.trim().is_empty() {
            uid
        } else {
            format!(
                "[\"{}\",\"{}\"]",
                string_field(credential, "machine_id"),
                string_field(credential, "device_id")
            )
        };
        hex_sha256(&format!("trae-chat-machine:{seed}"))
    }

    fn headers(credential: &Value, stream: bool) -> Value {
        let token = string_field(credential, "access_token");
        json!({
            "Content-Type": "application/json",
            "Accept": if stream { "text/event-stream" } else { "application/json" },
            "User-Agent": USER_AGENT,
            "Authorization": format!("Cloud-IDE-JWT {token}"),
            "X-Cloudide-Token": token,
            "X-Ide-Token": token,
            "X-Uid": string_field(credential, "uid"),
            "X-App-Id": APP_ID,
            "X-App-Version": "default",
            "X-Ide-Version": IDE_VERSION,
            "X-Ide-Version-Code": IDE_VERSION_CODE,
            "X-App-Version-Code": IDE_VERSION_CODE,
            "X-Ide-Version-Type": "stable",
            "X-Device-Type": "macos",
            "X-OS-Version": OS_VERSION,
            "X-Device-Brand": DEVICE_BRAND,
            "Request-Traffic-Type": "prod",
            "X-Machine-Id": Self::machine_id(credential),
            "X-Device-Id": Self::device_id(credential),
        })
    }

    fn headers_map(credential: &Value, stream: bool) -> GatewayResult<reqwest::header::HeaderMap> {
        let value = Self::headers(credential, stream);
        let mut pairs: Vec<(String, String)> = Vec::new();
        if let Value::Object(map) = value {
            for (key, item) in map {
                if let Some(text) = item.as_str() {
                    pairs.push((key, text.to_string()));
                }
            }
        }
        let refs: Vec<(&str, String)> =
            pairs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        crate::providers::common::to_header_map(&refs)
    }
}

impl Provider for TraeProvider {
    fn channel(&self) -> &'static str {
        CHANNEL
    }

    fn refreshable(&self, credential: &Value) -> bool {
        !string_field(credential, "refresh_token").is_empty()
    }

    fn expired(&self, credential: &Value) -> bool {
        Self::credential_expired(credential)
    }

    fn display_name(&self, credential: &Value, fallback: &str) -> String {
        let phone = string_field(credential, "phone");
        if !phone.trim().is_empty() {
            return phone;
        }
        let email = string_field(credential, "email");
        if !email.trim().is_empty() {
            return email;
        }
        let nickname = string_field(credential, "nickname");
        if !nickname.trim().is_empty() {
            return nickname;
        }
        let uid = string_field(credential, "uid");
        if !uid.trim().is_empty() {
            return uid;
        }
        fallback.to_string()
    }

    fn refresh(
        &self,
        client: &reqwest::Client,
        credential: &Value,
    ) -> futures_util::future::BoxFuture<'static, GatewayResult<Value>> {
        let client = client.clone();
        let credential = credential.clone();
        Box::pin(async move {
            let refresh_token = string_field(&credential, "refresh_token");
            if refresh_token.is_empty() {
                return Err(GatewayError::AuthRequired(
                    "trae refresh_token 缺失，需要重新登录".into(),
                ));
            }
            let url = format!("{OAUTH_HOST}{EXCHANGE_PATH}");
            let body = json!({
                "ClientID": CLIENT_ID,
                "RefreshToken": refresh_token,
                "ClientSecret": "-",
                "UserID": ""
            });
            let response = client
                .post(&url)
                .header("Content-Type", "application/json")
                .header("User-Agent", USER_AGENT)
                .json(&body)
                .send()
                .await
                .map_err(|e| GatewayError::Upstream(format!("trae refresh transport: {e}")))?;
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(GatewayError::AuthRequired(format!(
                    "trae 刷新失败（HTTP {status}）：{}",
                    error_text(&text)
                )));
            }
            let value: Value = serde_json::from_str(&text)
                .map_err(|e| GatewayError::Upstream(format!("trae refresh body: {e}")))?;
            let result = value
                .get("Result")
                .or_else(|| value.get("result"))
                .cloned()
                .unwrap_or(Value::Null);
            let access = string_field(&result, "Token");
            if access.is_empty() {
                return Err(GatewayError::AuthRequired(format!(
                    "trae 刷新响应缺少 Token：{}",
                    error_text(&text)
                )));
            }
            let mut next = credential.clone();
            if let Some(obj) = next.as_object_mut() {
                obj.insert("access_token".into(), Value::String(access));
                let refresh = string_field(&result, "RefreshToken");
                if !refresh.is_empty() {
                    obj.insert("refresh_token".into(), Value::String(refresh));
                }
                let expire_at = number_field(&result, "TokenExpireAt");
                if let Some(secs) = expire_at {
                    let ms = if secs > 1e12 { secs } else { secs * 1000.0 };
                    obj.insert("expires_at".into(), Value::String(format!("{}", ms as i64)));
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
        request: &'a crate::model::ChatRequest,
        options: Option<&'a crate::providers::ChannelOptions>,
    ) -> futures_util::future::BoxFuture<'a, GatewayResult<ChatResponse>> {
        let request = request.clone();
        let model = model.to_string();
        let credential = credential.clone();
        let channel = options.and_then(|o| o.function.clone());
        Box::pin(async move {
            let device = TraeProvider::device_id(&credential);
            let machine = TraeProvider::machine_id(&credential);
            // The official client no longer uses `llm_utils_chat`; its main
            // conversation goes through the encrypted agent-v3 task endpoint.
            // Fall back to the legacy helper only when that route itself errors
            // out (e.g. unexpected upstream failure), not on auth/throttle.
            let agent_v3 = crate::providers::trae_agent_v3::chat(
                client,
                &model,
                &credential,
                &request,
                &device,
                &machine,
            )
            .await;
            match agent_v3 {
                Ok(r) => return Ok(r),
                Err(GatewayError::Upstream(reason)) => {
                    tracing::warn!(model = %model, "trae agent-v3 失败，回退 llm_utils_chat：{reason}");
                }
                Err(err) => return Err(err),
            }
            let body = build_body(&model, &request, channel.as_deref());
            let headers = TraeProvider::headers_map(&credential, true)?;
            let url = format!("{AGENT_HOST}/api/agent/v3/llm_utils_chat");
            let response = send_upstream(client, "POST", &url, headers, Some(body)).await?;
            let status = response.status();
            if !status.is_success() {
                let text = response.text().await.unwrap_or_default();
                return Err(classify_error(status.as_u16(), &text));
            }
            let mut decoder = crate::providers::common::SseDecoder::new();
            let response_id = format!("trae-{}", uuid::Uuid::new_v4());
            let mut content = String::new();
            let mut reasoning = String::new();
            let mut tool_calls: Vec<ToolCall> = Vec::new();
            let mut finish = "stop".to_string();
            let mut usage = Usage::default();
            let mut bytes = response;
            let mut pending: Vec<(String, String)> = Vec::new();
            while let Some(chunk) = bytes
                .chunk()
                .await
                .map_err(|e| GatewayError::Upstream(format!("trae stream transport: {e}")))?
            {
                pending.extend(decoder.push(&chunk));
                for (event, data) in pending.drain(..) {
                    apply_sse_event(
                        &event,
                        &data,
                        &mut content,
                        &mut reasoning,
                        &mut tool_calls,
                        &mut finish,
                        &mut usage,
                    )?;
                }
            }
            for (event, data) in decoder.finish() {
                apply_sse_event(
                    &event,
                    &data,
                    &mut content,
                    &mut reasoning,
                    &mut tool_calls,
                    &mut finish,
                    &mut usage,
                )?;
            }
            let parts = collect_parts(&content, &reasoning);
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
        request: &'a crate::model::ChatRequest,
        options: Option<&'a crate::providers::ChannelOptions>,
    ) -> futures_util::future::BoxFuture<
        'a,
        GatewayResult<futures_util::stream::BoxStream<'static, GatewayResult<StreamEvent>>>,
    > {
        let request = request.clone();
        let model = model.to_string();
        let credential = credential.clone();
        let channel = options.and_then(|o| o.function.clone());
        Box::pin(async move {
            let device = TraeProvider::device_id(&credential);
            let machine = TraeProvider::machine_id(&credential);
            match crate::providers::trae_agent_v3::chat_stream(
                client,
                &model,
                &credential,
                &request,
                &device,
                &machine,
            )
            .await
            {
                Ok(stream) => return Ok(stream),
                Err(GatewayError::Upstream(reason)) => {
                    tracing::warn!(model = %model, "trae agent-v3 流式失败，回退 llm_utils_chat：{reason}");
                }
                Err(err) => return Err(err),
            }
            let body = build_body(&model, &request, channel.as_deref());
            let headers = TraeProvider::headers_map(&credential, true)?;
            let url = format!("{AGENT_HOST}/api/agent/v3/llm_utils_chat");
            let response = send_upstream(client, "POST", &url, headers, Some(body)).await?;
            let status = response.status();
            if !status.is_success() {
                let text = response.text().await.unwrap_or_default();
                return Err(classify_error(status.as_u16(), &text));
            }
            let (tx, rx) = tokio::sync::mpsc::channel::<GatewayResult<StreamEvent>>(64);
            let response_id = format!("trae-{}", uuid::Uuid::new_v4());
            tokio::spawn(async move {
                let mut decoder = crate::providers::common::SseDecoder::new();
                let mut state = StreamState {
                    id: response_id,
                    model,
                    usage: Usage::default(),
                    finish: "stop".to_string(),
                    content: String::new(),
                    reasoning: String::new(),
                    tool_calls: Vec::new(),
                    started: false,
                };
                let mut response = response;
                loop {
                    match response.chunk().await {
                        Ok(Some(chunk)) => {
                            for (event, data) in decoder.push(&chunk) {
                                if state.handle(&event, &data, &tx).await.is_err() {
                                    return;
                                }
                            }
                        }
                        Ok(None) => break,
                        Err(error) => {
                            let _ = tx
                                .send(Err(GatewayError::Upstream(format!(
                                    "trae stream transport: {error}"
                                ))))
                                .await;
                            return;
                        }
                    }
                }
                for (event, data) in decoder.finish() {
                    if state.handle(&event, &data, &tx).await.is_err() {
                        return;
                    }
                }
                let _ = tx
                    .send(Ok(StreamEvent::Usage {
                        usage: state.usage.clone(),
                    }))
                    .await;
                let _ = tx
                    .send(Ok(StreamEvent::Done {
                        finish_reason: state.finish,
                    }))
                    .await;
            });
            let stream = tokio_stream::wrappers::ReceiverStream::new(rx);
            use futures_util::StreamExt;
            Ok(stream.boxed())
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
            let body = json!({
                "functions": [
                    "ui_builder_v2", "solo_coder", "chat_v3", "solo_builder", "builder_v3",
                    "builder", "chat", "inline_chat", "git_ai", "custom_agent_generation",
                    "utils", "code_reviewer", "code_review_summary", "solo_agent",
                    "solo_agent_remote", "solo_work_remote", "solo_agent_lite",
                    "solo_work_lite", "solo_design_lite", "solo_design_remote",
                    "multimodal", "system_diagnosis"
                ],
                "agent_type": "",
                "current_config_info": {"config_name": "", "is_custom_model": false},
                "mode_type": 0,
                "access_type": 0,
                "ab_force_vids": "",
                "ab_autotest_advanced_mode": 0,
                "show_custom_model": true
            });
            let headers = TraeProvider::headers_map(&credential, false)?;
            let url = format!("{AGENT_HOST}{BATCH_MODELS_PATH}");
            let response = send_upstream(&client, "POST", &url, headers, Some(body)).await?;
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(classify_error(status.as_u16(), &text));
            }
            let value: Value = serde_json::from_str(&text)
                .map_err(|e| GatewayError::Upstream(format!("trae catalog body: {e}")))?;
            Ok(parse_catalog(&value))
        })
    }
}

/// Extract `(id, name, arguments)` from a tool-call object, tolerating both the
/// OpenAI shape (`function.name` / `function.arguments`) and flatter variants
/// some TRAE responses use (`name` / `arguments`, or `function_call.*`).
fn parse_tool_call(call: &Value) -> (String, String, String) {
    let id = string_field(call, "id");
    let mut name = String::new();
    let mut args = String::new();
    if let Some(function) = call.get("function") {
        name = string_field(function, "name");
        if let Some(a) = function.get("arguments") {
            args = match a {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
        }
    }
    if let Some(function_call) = call.get("function_call") {
        if name.is_empty() {
            name = string_field(function_call, "name");
        }
        if args.is_empty() {
            if let Some(a) = function_call.get("arguments") {
                args = match a {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
            }
        }
    }
    if name.is_empty() {
        name = string_field(call, "name");
    }
    if args.is_empty() {
        if let Some(a) = call.get("arguments") {
            args = match a {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
        }
    }
    (id, name, args)
}

struct StreamState {
    id: String,
    model: String,
    usage: Usage,
    finish: String,
    content: String,
    reasoning: String,
    tool_calls: Vec<ToolCall>,
    started: bool,
}

impl StreamState {
    async fn handle(
        &mut self,
        event: &str,
        data: &str,
        tx: &tokio::sync::mpsc::Sender<GatewayResult<StreamEvent>>,
    ) -> Result<(), ()> {
        if data.is_empty() {
            return Ok(());
        }
        let Ok(value) = serde_json::from_str::<Value>(data) else {
            return Ok(());
        };
        match event {
            "output" => {
                if !self.started {
                    self.started = true;
                    tx.send(Ok(StreamEvent::Start {
                        id: self.id.clone(),
                        model: self.model.clone(),
                    }))
                    .await
                    .map_err(|_| ())?;
                }
                if let Some(text) = value.get("response").and_then(Value::as_str) {
                    if !text.is_empty() {
                        self.content.push_str(text);
                        tx.send(Ok(StreamEvent::TextDelta {
                            text: text.to_string(),
                        }))
                        .await
                        .map_err(|_| ())?;
                    }
                }
                if let Some(text) = value.get("reasoning_content").and_then(Value::as_str) {
                    if !text.is_empty() {
                        self.reasoning.push_str(text);
                        tx.send(Ok(StreamEvent::ThinkingDelta {
                            text: text.to_string(),
                        }))
                        .await
                        .map_err(|_| ())?;
                    }
                }
                if let Some(calls) = value.get("tool_calls").and_then(Value::as_array) {
                    for (index, call) in calls.iter().enumerate() {
                        let (raw_id, name, args) = parse_tool_call(call);
                        let id = if raw_id.is_empty() {
                            format!("call_{}", self.tool_calls.len() + index)
                        } else {
                            raw_id
                        };
                        if self.tool_calls.len() <= index {
                            self.tool_calls.push(ToolCall {
                                id: id.clone(),
                                name: name.clone(),
                                arguments: args.clone(),
                            });
                            tx.send(Ok(StreamEvent::ToolCallStart { index, id, name }))
                                .await
                                .map_err(|_| ())?;
                        } else {
                            self.tool_calls[index].arguments.push_str(&args);
                        }
                        tx.send(Ok(StreamEvent::ToolCallDelta {
                            index,
                            arguments: args,
                        }))
                        .await
                        .map_err(|_| ())?;
                        tx.send(Ok(StreamEvent::ToolCallEnd { index }))
                            .await
                            .map_err(|_| ())?;
                    }
                }
            }
            "token_usage" => {
                self.usage = usage_from(&value);
                let _ = tx
                    .send(Ok(StreamEvent::Usage {
                        usage: self.usage.clone(),
                    }))
                    .await;
            }
            "done" => {
                if let Some(reason) = value.get("finish_reason").and_then(Value::as_str) {
                    self.finish = reason.to_string();
                }
            }
            "error" => {
                let message = string_field(&value, "message");
                return Err(tx
                    .send(Err(classify_error(429, &message)))
                    .await
                    .map_err(|_| ())?);
            }
            _ => {}
        }
        Ok(())
    }
}

fn apply_sse_event(
    event: &str,
    data: &str,
    content: &mut String,
    reasoning: &mut String,
    tool_calls: &mut Vec<ToolCall>,
    finish: &mut String,
    usage: &mut Usage,
) -> GatewayResult<()> {
    if data.is_empty() {
        return Ok(());
    }
    let Ok(value) = serde_json::from_str::<Value>(data) else {
        return Ok(());
    };
    match event {
        "output" => {
            if let Some(text) = value.get("response").and_then(Value::as_str) {
                content.push_str(text);
            }
            if let Some(text) = value.get("reasoning_content").and_then(Value::as_str) {
                reasoning.push_str(text);
            }
            if let Some(calls) = value.get("tool_calls").and_then(Value::as_array) {
                for (index, call) in calls.iter().enumerate() {
                    let (raw_id, name, args) = parse_tool_call(call);
                    if tool_calls.len() <= index {
                        tool_calls.push(ToolCall {
                            id: if raw_id.is_empty() {
                                format!("call_{}", tool_calls.len() + index)
                            } else {
                                raw_id
                            },
                            name,
                            arguments: args,
                        });
                    } else {
                        tool_calls[index].arguments.push_str(&args);
                    }
                }
            }
        }
        "token_usage" => {
            *usage = usage_from(&value);
        }
        "done" => {
            if let Some(reason) = value.get("finish_reason").and_then(Value::as_str) {
                *finish = reason.to_string();
            }
        }
        "error" => {
            let message = string_field(&value, "message");
            return Err(classify_error(429, &message));
        }
        _ => {}
    }
    Ok(())
}

fn collect_parts(content: &str, reasoning: &str) -> Vec<ContentPart> {
    let mut parts = Vec::new();
    if !reasoning.is_empty() {
        parts.push(ContentPart::Thinking {
            text: reasoning.to_string(),
        });
    }
    if !content.is_empty() {
        parts.push(ContentPart::text(content));
    }
    parts
}

fn usage_from(value: &Value) -> Usage {
    Usage {
        input_tokens: number_field(value, "prompt_tokens").unwrap_or(0.0) as u32,
        output_tokens: number_field(value, "completion_tokens").unwrap_or(0.0) as u32,
        cache_read_tokens: number_field(value, "prompt_cache_hit_tokens").unwrap_or(0.0) as u32,
        cache_write_tokens: 0,
        reasoning_tokens: number_field(value, "reasoning_tokens").unwrap_or(0.0) as u32,
    }
}

fn build_body(model: &str, request: &crate::model::ChatRequest, channel: Option<&str>) -> Value {
    let messages = request
        .messages
        .iter()
        .map(message_to_wire)
        .collect::<Vec<_>>();
    let mut body = json!({
        "model": model,
        "messages": messages,
        "stream": true,
        "config_name": model,
        "function": channel.unwrap_or(DEFAULT_FUNCTION),
    });
    if !request.tools.is_empty() {
        let tools = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "function": {
                        "name": tool.name,
                        "description": tool.description.clone().unwrap_or_default(),
                        "parameters": serde_json::to_string(&tool.parameters).unwrap_or_else(|_| "{}".into()),
                    }
                })
            })
            .collect::<Vec<_>>();
        body["tools"] = Value::Array(tools);
    }
    if let Some(max) = request.max_tokens {
        body["max_tokens"] = json!(max);
    }
    if let Some(temp) = request.temperature {
        body["temperature"] = json!(temp);
    }
    if !request.stop.is_empty() {
        body["stop"] = json!(request.stop);
    }
    if let Some(effort) = &request.reasoning.effort {
        body["reasoning_effort"] = json!(effort);
    }
    if let Some(choice) = &request.tool_choice {
        body["tool_choice"] = choice.clone();
    }
    body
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
                images.push(json!({"type": "image_url", "image_url": {"url": url}}));
            }
        }
    }
    // TRAE's SOLO endpoint requires messages.content to be an array of
    // content blocks for every role (a plain string is rejected with
    // `cannot unmarshal string into ... messages.content of type []*...`).
    // Tool results keep the plain string form the upstream accepts.
    if message.role == Role::Tool {
        out["content"] = Value::String(text);
    } else {
        let mut parts: Vec<Value> = Vec::new();
        if !text.is_empty() || images.is_empty() {
            parts.push(json!({"type": "text", "text": text}));
        }
        parts.extend(images);
        out["content"] = Value::Array(parts);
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
    if message.role == Role::Tool {
        if let Some(id) = &message.tool_call_id {
            out["tool_call_id"] = json!(id);
        }
    }
    out
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::Developer => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

fn parse_catalog(value: &Value) -> Vec<crate::config::CatalogModel> {
    let mut out: HashMap<String, crate::config::CatalogModel> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let channel_rank = |name: &str| CHANNEL_PRIORITY.iter().position(|c| *c == name);
    let groups = value
        .get("function_configs")
        .or_else(|| value.get("FunctionConfigs"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for group in groups {
        let channel = string_field(&group, "function");
        let Some(rank) = channel_rank(&channel) else {
            continue;
        };
        let chat_rank = CHAT_FUNCTIONS.iter().position(|c| *c == channel);
        let list = group
            .get("config_info_list")
            .or_else(|| group.get("ConfigInfoList"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for item in list {
            let id = string_field(&item, "config_name");
            if id.is_empty() {
                continue;
            }
            let usage = string_field(&item, "usage");
            if !usage.is_empty() && usage != "chat_completion" {
                continue;
            }
            if !crate::providers::common::bool_field(&item, "config_switch").unwrap_or(false)
                && item.get("config_switch").is_some()
            {
                continue;
            }
            if crate::providers::common::bool_field(&item, "is_invisible_to_user").unwrap_or(false)
            {
                continue;
            }
            let display = item.get("display_config").cloned().unwrap_or(Value::Null);
            let name = {
                let raw = string_field(&display, "display_name");
                if raw.is_empty() {
                    id.clone()
                } else {
                    raw
                }
            };
            let multimodal =
                crate::providers::common::bool_field(&display, "multimodal").unwrap_or(false);
            let reasoning = item
                .get("reasoning_effort_config")
                .map(|c| {
                    let opts = c
                        .get("options")
                        .and_then(Value::as_array)
                        .map(|o| !o.is_empty())
                        .unwrap_or(false);
                    opts && crate::providers::common::bool_field(c, "support_thinking")
                        .unwrap_or(true)
                })
                .unwrap_or(false);
            let context = item
                .get("context_window_tokens")
                .and_then(|v| v.get("dev").or_else(|| v.get("max")))
                .and_then(Value::as_f64)
                .map(|v| v as u64);
            let model = crate::config::CatalogModel {
                id: id.clone(),
                name,
                // 非 SOLO 通道记录真实通道名，其余记为默认 chat_v3（目录里会有
                // 重名模型，来自 SOLO 分组的那条不应把渠道带成 solo_*）。
                input: if multimodal {
                    vec!["text".into(), "image".into()]
                } else {
                    vec!["text".into()]
                },
                reasoning,
                context_window: context,
                max_tokens: None,
                channel: Some(
                    chat_rank
                        .map(|i| CHAT_FUNCTIONS[i].to_string())
                        .unwrap_or_else(|| DEFAULT_FUNCTION.to_string()),
                ),
            };
            // 优先保留带非 SOLO 通道（chat_v3 等）的条目；其余按推理能力取舍。
            if let Some(existing) = out.get(&id) {
                let is_chat = |c: &Option<String>| {
                    c.as_deref()
                        .map(|name| CHAT_FUNCTIONS.contains(&name))
                        .unwrap_or(false)
                };
                let existing_chat = is_chat(&existing.channel);
                let new_chat = is_chat(&model.channel);
                let existing_is_better = match (existing_chat, new_chat) {
                    (true, false) => true,
                    (false, true) => false,
                    _ => existing.reasoning >= model.reasoning,
                };
                if existing_is_better {
                    continue;
                }
            }
            if !out.contains_key(&id) {
                let _ = rank;
                order.push(id.clone());
            }
            out.insert(id, model);
        }
    }
    order.into_iter().filter_map(|id| out.remove(&id)).collect()
}

fn classify_error(status: u16, body: &str) -> GatewayError {
    let lower = body.to_ascii_lowercase();
    // 限流先于登录态判断：有些限流响应体里也带 "session" 字样，先判 AuthRequired
    // 会把账号判死（整池摘除），而限流只需要换下一个账号。
    if status == 429
        || lower.contains("rate_limit")
        || lower.contains("too_many_requests")
        || lower.contains("rate limit")
        || lower.contains("too many requests")
    {
        return GatewayError::RateLimited(format!("trae: {}", error_text(body)));
    }
    // 4011（ABNORMAL_ACCOUNT_LIMIT / access_rejected [U002]）是上游限流/风控，
    // 常见 HTTP 403 外壳；必须在 401/403 判登录态之前拦下，否则整池账号被判死。
    if status == 429
        || lower.contains("4011")
        || lower.contains("u002")
        || lower.contains("quota")
        || lower.contains("exceeded")
    {
        return GatewayError::RateLimited(format!("trae: {}", error_text(body)));
    }
    if status == 401 || status == 403 || lower.contains("session") {
        return GatewayError::AuthRequired(format!("trae: {}", error_text(body)));
    }
    GatewayError::Upstream(format!("trae: {}", error_text(body)))
}

pub fn hex_sha256(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn seeded_stream(seed: &str, salt: &str, bytes: usize) -> Vec<u8> {
    let prefix = format!("{salt}:{seed}");
    let mut out = Vec::with_capacity(bytes);
    let mut counter: u32 = 0;
    while out.len() < bytes {
        let mut hasher = Sha256::new();
        hasher.update(prefix.as_bytes());
        hasher.update(counter.to_be_bytes());
        for byte in hasher.finalize() {
            if out.len() >= bytes {
                break;
            }
            out.push(byte);
        }
        counter += 1;
    }
    out
}

pub fn seeded_digits(len: usize, seed: &str, salt: &str) -> String {
    seeded_stream(seed, salt, len)
        .iter()
        .map(|byte| char::from(b'0' + (byte % 10)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_id_is_fifteen_digits() {
        let credential = json!({"uid": "278590464212476"});
        let id = TraeProvider::device_id(&credential);
        assert_eq!(id.len(), 15);
        assert!(id.chars().all(|c| c.is_ascii_digit()));
    }

    #[test]
    fn catalog_drops_hidden_and_disabled() {
        let value = json!({
            "function_configs": [{
                "function": "solo_work_lite",
                "config_info_list": [
                    {"config_name": "hidden-model", "is_invisible_to_user": true},
                    {"config_name": "off-model", "config_switch": false},
                    {"config_name": "good-model", "display_config": {"display_name": "Good Model", "multimodal": true}}
                ]
            }]
        });
        let models = parse_catalog(&value);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "good-model");
        assert_eq!(models[0].name, "Good Model");
        assert_eq!(models[0].input, vec!["text", "image"]);
    }
}
