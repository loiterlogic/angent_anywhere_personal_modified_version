//! Local HTTP surface (`/v1/*`) for the gateway.
//!
//! Only `127.0.0.1` is bound by the caller. Every `/v1/*` route requires the
//! API key from `gateway.json` (Bearer token or `x-api-key`, the latter used
//! by the Anthropic clients).

use std::convert::Infallible;
use std::sync::Arc;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Json;
use futures_util::StreamExt;
use serde_json::{json, Value};

use crate::config::GatewayPaths;
use crate::error::{GatewayError, GatewayResult};
use crate::model::StreamEvent;
use crate::pool::AccountPool;
use crate::protocol;

#[derive(Clone)]
pub struct AppState {
    pub pool: Arc<AccountPool>,
    pub paths: GatewayPaths,
    pub logins: Arc<std::sync::Mutex<std::collections::BTreeMap<String, LoginState>>>,
}

/// Generic browser/OAuth login state for one channel (`workbuddy`, `raccoon`).
#[derive(Default)]
pub struct LoginState {
    pub status: String,
    pub url: Option<String>,
    pub message: Option<String>,
    pub account: Option<Value>,
}

impl LoginState {
    pub fn idle() -> Self {
        Self {
            status: "idle".into(),
            url: None,
            message: None,
            account: None,
        }
    }
}

pub fn build_router(state: AppState) -> axum::Router {
    axum::Router::new()
        .route("/healthz", get(healthz))
        .route("/v1/models", get(models))
        .route("/v1/models/{id}", get(model_detail))
        .route("/v1/chat/completions", post(chat_completions))
        .route("/v1/messages", post(messages))
        .route("/v1/messages/count_tokens", post(count_tokens))
        .route("/v1/responses", post(responses))
        .route("/control/refresh-models", post(refresh_models))
        .route("/control/credits", post(credits_balances))
        .route("/control/checkin", post(checkin_all))
        .route("/control/test-account", post(test_account))
        // 仅手动触发：用当前凭据打一次上游模型清单，验证凭据是否真的失效，
        // 把被误判死的 TRAE 账号放回轮询池。
        .route("/control/trae-revalidate", post(trae_revalidate))
        .route("/control/test-accounts", post(test_accounts))
        .route("/control/claude-models", get(claude_models))
        .route("/control/login/start", post(channel_login_start))
        .route("/control/login/status", get(channel_login_status))
        .route("/control/status", get(control_status))
        .with_state(state)
}

async fn healthz() -> Json<Value> {
    Json(json!({"ok": true, "service": "aa-gateway"}))
}

fn authorize(state: &AppState, headers: &HeaderMap) -> GatewayResult<()> {
    let config = state.pool.config();
    let bearer = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let api_key = headers.get("x-api-key").and_then(|v| v.to_str().ok());
    let provided = bearer.or(api_key).unwrap_or("");
    if provided.is_empty() || !constant_time_eq(provided, &config.api_key) {
        return Err(GatewayError::Unauthorized(
            "缺少或无效的网关 API key（Authorization: Bearer 或 x-api-key）".into(),
        ));
    }
    Ok(())
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn reload(state: &AppState) {
    state.pool.reload_if_changed(&state.paths);
}

async fn models(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(error) = authorize(&state, &headers) {
        return error.into_response();
    }
    reload(&state);
    Json(protocol::models_response(&state.pool.visible_models())).into_response()
}

async fn model_detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Response {
    if let Err(error) = authorize(&state, &headers) {
        return error.into_response();
    }
    reload(&state);
    match state.pool.visible_models().into_iter().find(|m| m.id == id) {
        Some(model) => Json(json!({
            "id": model.id,
            "object": model.object,
            "created": model.created,
            "owned_by": model.owned_by,
            "name": model.name,
            "input": model.input,
            "reasoning": model.reasoning,
        }))
        .into_response(),
        None => GatewayError::ModelNotFound(format!("模型未启用：{id}")).into_response(),
    }
}

async fn chat_completions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Err(error) = authorize(&state, &headers) {
        return error.into_response();
    }
    reload(&state);
    let request = match protocol::parse_openai_chat(&body, None) {
        Ok(request) => request,
        Err(error) => return error.into_response(),
    };
    handle_chat(state, request, StreamFormat::OpenAI).await
}

async fn responses(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Err(error) = authorize(&state, &headers) {
        return error.into_response();
    }
    reload(&state);
    let request = match protocol::parse_responses(&body) {
        Ok(request) => request,
        Err(error) => return error.into_response(),
    };
    handle_chat(state, request, StreamFormat::Responses).await
}

async fn messages(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Err(error) = authorize(&state, &headers) {
        return error.into_response();
    }
    reload(&state);
    let request = match protocol::parse_anthropic_messages(&body) {
        Ok(request) => request,
        Err(error) => return error.into_response(),
    };
    handle_chat(state, request, StreamFormat::Anthropic).await
}

async fn count_tokens(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Err(error) = authorize(&state, &headers) {
        return error.into_response();
    }
    let request = match protocol::parse_anthropic_messages(&body) {
        Ok(request) => request,
        Err(error) => return error.into_response(),
    };
    Json(json!({"input_tokens": protocol::count_tokens(&request)})).into_response()
}

#[derive(Clone, Copy)]
enum StreamFormat {
    OpenAI,
    Anthropic,
    Responses,
}

async fn handle_chat(
    state: AppState,
    request: crate::model::ChatRequest,
    format: StreamFormat,
) -> Response {
    let resolved = match state.pool.resolve(&request.model) {
        Ok(resolved) => resolved,
        Err(error) => return format_error(format, &error),
    };
    if request.stream {
        match state
            .pool
            .chat_stream(&state.paths, &resolved, &request)
            .await
        {
            Ok(stream) => stream_response(stream, format, &resolved.model),
            Err(error) => format_error(format, &error),
        }
    } else {
        match state.pool.chat(&state.paths, &resolved, &request).await {
            Ok(response) => match format {
                StreamFormat::OpenAI => {
                    Json(protocol::openai_chat_response(&response)).into_response()
                }
                StreamFormat::Anthropic => {
                    Json(protocol::anthropic_message_response(&response)).into_response()
                }
                StreamFormat::Responses => {
                    Json(protocol::responses_object(&response)).into_response()
                }
            },
            Err(error) => format_error(format, &error),
        }
    }
}

fn format_error(format: StreamFormat, error: &GatewayError) -> Response {
    let status = error.status();
    let body = match format {
        StreamFormat::Anthropic => error.anthropic_body(),
        _ => error.openai_body(),
    };
    (status, Json(body)).into_response()
}

fn stream_response(
    stream: futures_util::stream::BoxStream<'static, GatewayResult<StreamEvent>>,
    format: StreamFormat,
    model: &str,
) -> Response {
    let model = model.to_string();
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Event, Infallible>>(64);
    tokio::spawn(async move {
        let mut stream = stream;
        let mut anthropic_index = 0usize;
        let mut sent_done = false;
        while let Some(item) = stream.next().await {
            match item {
                Ok(event) => {
                    if let StreamEvent::Done { .. } = &event {
                        sent_done = true;
                    }
                    match format {
                        StreamFormat::OpenAI => {
                            if let Some(frame) = protocol::openai_stream_event(&event, &model) {
                                if tx.send(Ok(frame)).await.is_err() {
                                    return;
                                }
                            }
                        }
                        StreamFormat::Anthropic => {
                            for frame in protocol::anthropic_stream_events(
                                &event,
                                &model,
                                &mut anthropic_index,
                            ) {
                                if tx.send(Ok(frame)).await.is_err() {
                                    return;
                                }
                            }
                        }
                        StreamFormat::Responses => {
                            for frame in protocol::responses_stream_events(&event, &model) {
                                if tx.send(Ok(frame)).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                }
                Err(error) => {
                    let data = match format {
                        StreamFormat::Anthropic => error.anthropic_body().to_string(),
                        _ => error.openai_body().to_string(),
                    };
                    let _ = tx.send(Ok(Event::default().data(data))).await;
                    return;
                }
            }
        }
        match format {
            StreamFormat::OpenAI => {
                if sent_done {
                    let _ = tx.send(Ok(Event::default().data("[DONE]"))).await;
                }
            }
            StreamFormat::Anthropic | StreamFormat::Responses => {
                let _ = sent_done;
            }
        }
    });
    let stream = tokio_stream::wrappers::ReceiverStream::new(rx);
    Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response()
}

async fn control_status(State(state): State<AppState>) -> Json<Value> {
    reload(&state);
    let config = state.pool.config();
    let mut providers = serde_json::Map::new();
    for channel in crate::config::CHANNELS {
        let provider = state
            .pool
            .config()
            .providers
            .get(channel)
            .cloned()
            .unwrap_or_default();
        providers.insert(
            channel.to_string(),
            json!({
                "enabledModels": provider.enabled_models,
                "accounts": state.pool.accounts_for(channel).iter().map(|a| json!({
                    "id": a.account_id,
                    "nickname": a.nickname,
                    "region": a.region,
                    "disabled": a.disabled,
                    "coolUntil": a.cool_until,
                    "cooling": a.cooling,
                    "authError": a.auth_error,
                    "inUse": a.in_use,
                    "lastUsedAt": a.last_used_at,
                })).collect::<Vec<_>>(),
                "catalogFetchedAt": provider.catalog.fetched_at,
                "catalogModels": provider.catalog.models.len(),
            }),
        );
    }
    Json(json!({
        "ok": true,
        "port": config.port,
        "providers": providers,
    }))
}

/// Remaining credit balance for every account of a channel (or all channels),
/// queried concurrently. One account failing never fails the whole response.
async fn credits_balances(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Err(error) = authorize(&state, &headers) {
        return error.into_response();
    }
    let channel = body
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let channels: Vec<&str> = if channel.is_empty() {
        crate::config::CHANNELS.to_vec()
    } else if let Some(matched) = crate::config::CHANNELS
        .iter()
        .find(|c| **c == channel.as_str())
    {
        vec![matched]
    } else {
        return GatewayError::BadRequest(format!("未知渠道：{channel}")).into_response();
    };
    let ready = match prepare_accounts(&state, &channels).await {
        Ok(ready) => ready,
        Err(error) => return error.into_response(),
    };
    let mut handles = Vec::new();
    for (channel, account_id, _nickname, blob, error) in ready {
        let pool = state.pool.clone();
        let paths = state.paths.clone();
        handles.push(tokio::spawn(async move {
            let result =
                credits_with_recovery(&pool, &paths, &channel, &account_id, &blob, error).await;
            (channel, account_id, result)
        }));
    }
    let mut accounts = serde_json::Map::new();
    for handle in handles {
        if let Ok((channel, account_id, result)) = handle.await {
            accounts.insert(format!("{channel}/{account_id}"), result);
        }
    }
    Json(json!({"ok": true, "accounts": accounts, "fetchedAt": now_ms()})).into_response()
}

/// Fetch one account's credits; an auth failure triggers a single-flight
/// refresh + one retry instead of leaving the account silently broken.
async fn credits_with_recovery(
    pool: &AccountPool,
    paths: &GatewayPaths,
    channel: &str,
    account_id: &str,
    blob: &Value,
    prepare_error: Option<String>,
) -> Value {
    if let Some(error) = prepare_error {
        return json!({"total": null, "unit": "积分", "error": error});
    }
    let mut used = blob.clone();
    let first = crate::credits::fetch_account_credits(channel, &used).await;
    let error_text = |value: &Value| {
        value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    if first.get("total").and_then(Value::as_f64).is_some()
        || !crate::checkin::is_auth_failure(&error_text(&first))
    {
        return first;
    }
    match pool
        .recover_auth_failure(paths, channel, account_id, &used)
        .await
    {
        Ok(next) => {
            used = next;
            let second = crate::credits::fetch_account_credits(channel, &used).await;
            if second.get("total").and_then(Value::as_f64).is_none()
                && crate::checkin::is_auth_failure(&error_text(&second))
            {
                pool.mark_dead_if_current(channel, account_id, &used, &error_text(&second));
            }
            second
        }
        Err(reason) => json!({"total": null, "unit": "积分", "error": reason}),
    }
}

/// Loopback helper for tests: checks whether a credential list contains an
/// expired-but-not-dead account (the condition that triggers auto-refresh).
fn needs_auto_refresh(pool: &AccountPool, channel: &str, account_id: &str, blob: &Value) -> bool {
    let expired = crate::providers::provider_for(channel)
        .map(|provider| provider.expired(blob))
        .unwrap_or(false);
    expired && pool.auth_error(channel, account_id).is_none()
}

/// Load the accounts of `channels` with expired credentials refreshed first.
async fn prepare_accounts(
    state: &AppState,
    channels: &[&str],
) -> Result<Vec<(String, String, String, Value, Option<String>)>, GatewayError> {
    let store = crate::config::CredentialStore::load(&state.paths)?;
    let mut candidates = Vec::new();
    for ch in channels {
        for account in state.pool.accounts_for(ch) {
            if let Some(credential) = store.find(&account.account_id) {
                candidates.push((
                    ch.to_string(),
                    account.account_id.clone(),
                    account.nickname.clone(),
                    credential.clone(),
                ));
            }
        }
    }
    let mut ready = Vec::with_capacity(candidates.len());
    let mut handles = Vec::new();
    for (channel, account_id, nickname, entry) in candidates {
        let blob = entry.credential;
        let expired = crate::providers::provider_for(&channel)
            .map(|provider| provider.expired(&blob))
            .unwrap_or(false);
        // 已判死（刷新被上游 200003/200822 拒绝）的凭据不再自动刷新：每点一次
        // 积分/签到/探测都拿它去打 /refresh 只会再吃一次 401，而且日志噪声很大。
        // 重新登录写入新凭据后 dead 标记会被清掉（refresh_credentials）。
        if !needs_auto_refresh(&state.pool, &channel, &account_id, &blob) {
            let reason = if expired {
                state.pool.auth_error(&channel, &account_id)
            } else {
                None
            };
            ready.push((channel, account_id, nickname, blob, reason));
            continue;
        }
        // 过期凭据的刷新走 `recover_auth_failure`：单飞合并，同一账号并发到达
        // 的积分/签到/探测只有一个打到上游 `/refresh`，其余复用新票。小浣熊的
        // refresh token 单次有效，并发自刷会让刚刷出来的票被自己人判死。
        let pool = state.pool.clone();
        let paths = state.paths.clone();
        handles.push(tokio::spawn(async move {
            match pool
                .recover_auth_failure(&paths, &channel, &account_id, &blob)
                .await
            {
                Ok(next) => (channel, account_id, nickname, next, None),
                Err(error) => (channel, account_id, nickname, blob, Some(error)),
            }
        }));
    }
    for handle in handles {
        match handle.await {
            Ok(row) => ready.push(row),
            Err(error) => {
                ready.push((
                    String::new(),
                    String::new(),
                    String::new(),
                    Value::Null,
                    Some(format!("刷新任务失败：{error}")),
                ));
            }
        }
    }
    Ok(ready)
}

/// One-click daily check-in for every account of the given channel (or all
/// channels). Always returns 200: a per-account failure is a result row.
async fn checkin_all(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Err(error) = authorize(&state, &headers) {
        return error.into_response();
    }
    let channel = body
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let channels: Vec<&str> = if channel.is_empty() {
        crate::config::CHANNELS.to_vec()
    } else if let Some(matched) = crate::config::CHANNELS
        .iter()
        .find(|c| **c == channel.as_str())
    {
        vec![matched]
    } else {
        return GatewayError::BadRequest(format!("未知渠道：{channel}")).into_response();
    };
    let ready = match prepare_accounts(&state, &channels).await {
        Ok(ready) => ready,
        Err(error) => return error.into_response(),
    };
    let mut handles = Vec::new();
    for (channel, account_id, nickname, blob, error) in ready {
        handles.push(tokio::spawn(async move {
            let result = match error {
                Some(message) => json!({"status": "failed", "points": 0, "message": message}),
                None => crate::checkin::checkin_account(&channel, &blob).await,
            };
            (channel, account_id, nickname, result)
        }));
    }
    let mut by_channel: Vec<(String, Vec<Value>)> = Vec::new();
    for ch in &channels {
        by_channel.push((ch.to_string(), Vec::new()));
    }
    let mut auth_failed: Vec<(String, String, String)> = Vec::new();
    for handle in handles {
        if let Ok((channel, account_id, nickname, result)) = handle.await {
            let message = result
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if result["status"] == "failed" && crate::checkin::is_auth_failure(&message) {
                auth_failed.push((channel.clone(), account_id.clone(), message));
            }
            if let Some((_, list)) = by_channel.iter_mut().find(|(ch, _)| ch == &channel) {
                let mut row = result;
                row["accountId"] = json!(account_id);
                row["nickname"] = json!(nickname);
                list.push(row);
            }
        }
    }
    for (channel, account_id, message) in auth_failed {
        if let Some(entry) = state.pool.credential_of(&state.paths, &account_id) {
            state
                .pool
                .mark_dead_if_current(&channel, &account_id, &entry.credential, &message);
        }
    }
    let mut summary = Vec::new();
    for (channel, accounts) in by_channel {
        let claimed = accounts.iter().filter(|a| a["status"] == "claimed").count();
        let already = accounts.iter().filter(|a| a["status"] == "already").count();
        let failed = accounts.iter().filter(|a| a["status"] == "failed").count();
        let inactive = accounts
            .iter()
            .filter(|a| a["status"] == "inactive")
            .count();
        let points: f64 = accounts
            .iter()
            .filter(|a| a["status"] == "claimed")
            .filter_map(|a| a["points"].as_f64())
            .sum();
        summary.push(json!({
            "channel": channel,
            "title": crate::config::channel_display_name(&channel),
            "total": accounts.len(),
            "claimed": claimed,
            "already": already,
            "failed": failed,
            "inactive": inactive,
            "points": points,
            "accounts": accounts,
        }));
    }
    Json(json!({"ok": true, "channels": summary, "fetchedAt": now_ms()})).into_response()
}

/// Result of a live chat probe: `Ok(message)` when the account can actually
/// answer a request through the same provider path as normal traffic;
/// `Err((message, is_auth))` otherwise.
type ProbeResult = Result<String, (String, bool)>;

fn probe_model(
    pool: &AccountPool,
    channel: &str,
) -> Result<(String, crate::providers::ChannelOptions), String> {
    let config = pool.config();
    let provider = config
        .providers
        .get(channel)
        .ok_or_else(|| format!("渠道未配置：{channel}"))?;
    let model = provider
        .enabled_models
        .first()
        .cloned()
        .or_else(|| provider.catalog.models.first().map(|m| m.id.clone()))
        .ok_or_else(|| format!("渠道没有可用模型：{channel}"))?;
    let function = provider
        .catalog
        .models
        .iter()
        .find(|m| m.id == model)
        .and_then(|m| m.channel.clone());
    Ok((model, crate::providers::ChannelOptions { function }))
}

/// Probe an account with a real minimal chat completion, using the same
/// provider, headers and error classification as normal traffic. A credits /
/// balance endpoint can be healthy while chat is rejected (11128 / 4011 /
/// 200114), which is why the old probe reported every account "可用".
async fn probe_chat(pool: &AccountPool, channel: &str, credential: &Value) -> ProbeResult {
    let provider = crate::providers::provider_for(channel)
        .ok_or_else(|| (format!("未知渠道：{channel}"), false))?;
    let (model, options) = probe_model(pool, channel).map_err(|message| (message, false))?;
    let request = crate::model::ChatRequest {
        model: format!("{channel}/{model}"),
        messages: vec![crate::model::Message {
            role: crate::model::Role::User,
            content: vec![crate::model::ContentPart::text("ping")],
            tool_calls: vec![],
            tool_call_id: None,
            name: None,
        }],
        max_tokens: Some(16),
        ..Default::default()
    };
    let started = std::time::Instant::now();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(45),
        provider.chat(pool.http(), &model, credential, &request, Some(&options)),
    )
    .await;
    match result {
        Ok(Ok(_)) => Ok(format!(
            "可用（{model} 实际调用成功，{} ms）",
            started.elapsed().as_millis()
        )),
        Ok(Err(error)) => {
            let auth = matches!(error, GatewayError::AuthRequired(_));
            Err((error.message(), auth))
        }
        Err(_) => Err((format!("探测超时（45s，模型 {model}）"), false)),
    }
}

/// Probe one account's live availability (the "可用" badge click).
async fn test_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Err(error) = authorize(&state, &headers) {
        return error.into_response();
    }
    let channel = body
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let account_id = body
        .get("accountId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !crate::config::CHANNELS.contains(&channel.as_str()) || account_id.is_empty() {
        return GatewayError::BadRequest("缺少 channel 或 accountId".into()).into_response();
    }
    let ready = match prepare_accounts(&state, &[channel.as_str()]).await {
        Ok(ready) => ready,
        Err(error) => return error.into_response(),
    };
    let Some((_, _, _, blob, error)) = ready.into_iter().find(|(_, id, _, _, _)| id == &account_id)
    else {
        return GatewayError::BadRequest(format!("账号不存在：{account_id}")).into_response();
    };
    if let Some(message) = error {
        return Json(json!({"ok": true, "available": false, "message": message})).into_response();
    }
    // 已判死的账号不再自动刷新：直接探一次把原因带回去，等重新登录。
    if state.pool.auth_error(&channel, &account_id).is_some() {
        return match probe_chat(&state.pool, &channel, &blob).await {
            Ok(message) => {
                Json(json!({"ok": true, "available": true, "message": message})).into_response()
            }
            Err((message, _)) => {
                Json(json!({"ok": true, "available": false, "message": message})).into_response()
            }
        };
    }
    let mut used = blob;
    let mut attempts = 0;
    loop {
        match probe_chat(&state.pool, &channel, &used).await {
            Ok(message) => {
                return Json(json!({"ok": true, "available": true, "message": message}))
                    .into_response()
            }
            Err((_, true)) if attempts == 0 => {
                attempts += 1;
                // 401/200003 先走单飞刷新（同一账号并发只刷一次），刷新成功就用新票
                // 重探；刷新被拒才判死。
                match state
                    .pool
                    .recover_auth_failure(&state.paths, &channel, &account_id, &used)
                    .await
                {
                    Ok(next) => {
                        used = next;
                        continue;
                    }
                    Err(reason) => {
                        return Json(json!({"ok": true, "available": false, "message": reason}))
                            .into_response()
                    }
                }
            }
            Err((message, auth)) => {
                if auth && attempts == 0 {
                    state
                        .pool
                        .mark_dead_if_current(&channel, &account_id, &used, &message);
                }
                return Json(json!({"ok": true, "available": false, "message": message}))
                    .into_response();
            }
        }
    }
}

/// Probe one account; on an auth failure refresh once (single-flight) and
/// probe again with the fresh token. Only a rejected refresh marks the account
/// dead; a refresh timeout leaves it as-is.
async fn probe_with_recovery(
    pool: &AccountPool,
    paths: &GatewayPaths,
    channel: &str,
    account_id: &str,
    blob: &Value,
) -> (bool, String) {
    let mut used = blob.clone();
    match probe_chat(pool, channel, &used).await {
        Ok(message) => return (true, message),
        Err((message, false)) => return (false, message),
        Err((_, true)) => {}
    }
    match pool
        .recover_auth_failure(paths, channel, account_id, &used)
        .await
    {
        Ok(next) => {
            used = next;
            match probe_chat(pool, channel, &used).await {
                Ok(message) => (true, message),
                Err((message, auth)) => {
                    if auth {
                        pool.mark_dead_if_current(channel, account_id, &used, &message);
                    }
                    (false, message)
                }
            }
        }
        Err(reason) => (false, reason),
    }
}

/// Probe every account of a channel concurrently. Always 200; each account
/// carries its own `{available, message}`.
async fn test_accounts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Err(error) = authorize(&state, &headers) {
        return error.into_response();
    }
    let channel = body
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !crate::config::CHANNELS.contains(&channel.as_str()) {
        return GatewayError::BadRequest(format!("未知渠道：{channel}")).into_response();
    }
    let ready = match prepare_accounts(&state, &[channel.as_str()]).await {
        Ok(ready) => ready,
        Err(error) => return error.into_response(),
    };
    let mut handles = Vec::new();
    for (_, account_id, nickname, blob, error) in ready {
        let ch = channel.clone();
        let pool = state.pool.clone();
        let paths = state.paths.clone();
        handles.push(tokio::spawn(async move {
            let (available, message) = match error {
                Some(message) => (false, message),
                // 已判死的账号不自动刷新（再刷也是同一个 401），探一次即可。
                None if pool.auth_error(&ch, &account_id).is_some() => {
                    match probe_chat(&pool, &ch, &blob).await {
                        Ok(message) => (true, message),
                        Err((message, _)) => (false, message),
                    }
                }
                None => probe_with_recovery(&pool, &paths, &ch, &account_id, &blob).await,
            };
            json!({"accountId": account_id, "nickname": nickname, "available": available, "message": message})
        }));
    }
    let mut accounts = Vec::new();
    for handle in handles {
        if let Ok(row) = handle.await {
            accounts.push(row);
        }
    }
    let ok = accounts.iter().filter(|a| a["available"] == true).count();
    let failed = accounts.len() - ok;
    Json(json!({"ok": true, "channel": channel, "accounts": accounts, "available": ok, "failed": failed, "fetchedAt": now_ms()})).into_response()
}

/// Whitelisted models of every channel, shaped for the Claude Desktop model
/// sync (`claude-<family>-<n>` ids are assigned by the desktop caller).
async fn trae_revalidate(State(state): State<AppState>) -> Json<Value> {
    let mut out = Vec::new();
    // 核对当前生效的上游模型通道（TRAE function）；目录为空时返回默认值。
    let channels: serde_json::Map<String, Value> = state
        .pool
        .config()
        .providers
        .get("trae")
        .map(|p| {
            p.catalog
                .models
                .iter()
                .map(|m| {
                    (
                        m.id.clone(),
                        json!(m.channel.clone().unwrap_or_else(|| "chat_v3".into())),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let config = state.pool.config();
    let Some(provider) = config.providers.get("trae") else {
        return Json(json!({"ok": true, "accounts": out}));
    };
    for account in &provider.accounts {
        let Some(credential) = state.pool.credential_of(&state.paths, &account.id) else {
            continue;
        };
        let result =
            <crate::providers::trae::TraeProvider as crate::providers::Provider>::list_models(
                &crate::providers::trae::TraeProvider,
                state.pool.http(),
                &credential.credential,
            )
            .await;
        let ok = result.is_ok();
        if let Err(error) = &result {
            tracing::info!("trae-revalidate {}: {}", account.id, error.message());
        }
        if ok {
            state.pool.clear_dead("trae", &account.id);
        }
        out.push(json!({"accountId": account.id, "ok": ok}));
    }
    Json(json!({"ok": true, "accounts": out, "channels": channels}))
}

async fn claude_models(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(error) = authorize(&state, &headers) {
        return error.into_response();
    }
    let config = match crate::config::GatewayConfig::load(&state.paths) {
        Ok(config) => config,
        Err(error) => return error.into_response(),
    };
    let mut out = Vec::new();
    for model in config.visible_models() {
        out.push(json!({
            "id": model.id,
            "channel": model.owned_by,
            "name": model.name,
            "display": format!("{} · {}", crate::config::channel_display_name(&model.owned_by), model.name),
        }));
    }
    Json(json!({"ok": true, "models": out})).into_response()
}

/// Refresh a channel's model catalog from its upstream. Called by the desktop
/// "刷新模型清单" button via the Tauri command (or directly for debugging).
async fn refresh_models(State(state): State<AppState>, Json(body): Json<Value>) -> Response {
    let channel = body
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !crate::config::CHANNELS.contains(&channel.as_str()) {
        return GatewayError::BadRequest(format!("未知渠道：{channel}")).into_response();
    }
    match refresh_channel(&state, &channel).await {
        Ok(count) => Json(json!({"ok": true, "channel": channel, "models": count})).into_response(),
        Err(error) => error.into_response(),
    }
}

/// Fetch the upstream catalog for `channel` using the first available account
/// and persist it into `gateway.json`.
pub async fn refresh_channel(state: &AppState, channel: &str) -> GatewayResult<usize> {
    let provider = crate::providers::provider_for(channel)
        .ok_or_else(|| GatewayError::BadRequest(format!("未知渠道：{channel}")))?;
    let accounts = state.pool.accounts_for(channel);
    let credentials = crate::config::CredentialStore::load(&state.paths)?;
    // 已判死（登录态失效）的账号不拿来刷模型清单：拿它去 list_models 只会 401。
    let candidate = accounts
        .iter()
        .find(|a| !a.disabled && !a.cooling && a.auth_error.is_none())
        .or_else(|| {
            accounts
                .iter()
                .find(|a| !a.disabled && a.auth_error.is_none())
        })
        .or_else(|| accounts.first())
        .ok_or_else(|| GatewayError::BadRequest(format!("{channel} 没有账号")))?;
    let credential = credentials
        .find(&candidate.account_id)
        .cloned()
        .ok_or_else(|| {
            GatewayError::BadRequest(format!("{channel}/{} 没有凭据", candidate.account_id))
        })?;
    if provider.expired(&credential.credential) {
        // 走单飞刷新：与并发的积分/签到/探测共用同一次 /refresh。
        let next = state
            .pool
            .recover_auth_failure(
                &state.paths,
                channel,
                &candidate.account_id,
                &credential.credential,
            )
            .await
            .map_err(GatewayError::AuthRequired)?;
        let _ = next;
    }
    let current = crate::config::CredentialStore::load(&state.paths)?
        .find(&candidate.account_id)
        .cloned()
        .ok_or_else(|| GatewayError::Internal("credential disappeared".into()))?;
    let models = provider
        .list_models(state.pool.http(), &current.credential)
        .await?;
    let mut config = crate::config::GatewayConfig::load(&state.paths)?;
    if let Some(provider_config) = config.providers.get_mut(channel) {
        provider_config.catalog.models = models.clone();
        provider_config.catalog.fetched_at = Some(now_ms());
    }
    config.save(&state.paths)?;
    state.pool.reload_if_changed(&state.paths);
    Ok(models.len())
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[allow(dead_code)]
fn _ensure_status() -> StatusCode {
    StatusCode::OK
}

// --------------------------------------------------- generic channel login

/// Save a browser/OAuth login result for `channel` into gateway.json +
/// gateway-credentials.json, then reload the pool.
fn save_channel_account(
    state: &AppState,
    channel: &str,
    account_id: &str,
    nickname: &str,
    expires_at: Option<i64>,
    blob: &Value,
) -> GatewayResult<Value> {
    let mut config = crate::config::GatewayConfig::load(&state.paths)?;
    config.normalize();
    let mut store = crate::config::CredentialStore::load(&state.paths)?;
    let provider = config
        .providers
        .get_mut(channel)
        .ok_or_else(|| GatewayError::Internal(format!("{channel} provider 未配置")))?;
    let region = if channel.starts_with("workbuddy") {
        Some(if channel == "workbuddy-global" {
            "global".to_string()
        } else {
            "cn".to_string()
        })
    } else {
        None
    };
    if let Some(existing) = provider.accounts.iter_mut().find(|a| a.id == account_id) {
        existing.nickname = nickname.to_string();
        existing.disabled = false;
        existing.cool_reason = None;
        existing.cool_until = None;
        if existing.region.is_none() {
            existing.region = region.clone();
        }
    } else {
        provider.accounts.push(crate::config::AccountEntry {
            id: account_id.to_string(),
            nickname: nickname.to_string(),
            region,
            disabled: false,
            cool_until: None,
            cool_reason: None,
        });
    }
    let refreshable = crate::providers::provider_for(channel)
        .map(|provider| provider.refreshable(blob))
        .unwrap_or(false);
    store.upsert(crate::config::AccountCredential {
        id: account_id.to_string(),
        channel: channel.to_string(),
        region: None,
        nickname: nickname.to_string(),
        expires_at,
        refreshable,
        credential: blob.clone(),
    });
    config.save(&state.paths)?;
    store.save(&state.paths)?;
    state.pool.reload_if_changed(&state.paths);
    state.pool.refresh_credentials(&state.paths);
    state.pool.clear_dead(channel, account_id);
    Ok(json!({
        "id": account_id,
        "nickname": nickname,
        "expiresAt": expires_at,
    }))
}

enum LoginFlow {
    /// WorkBuddy (CN + global) OAuth state/token flow; resolves to a flat
    /// WorkBuddy credential blob (`accessToken` / `refreshToken` / …).
    WorkBuddy,
    /// Raccoon loopback callback flow; resolves to a flat raccoon credential
    /// blob (`access_token` / `refresh_token` / `expires_at` / …).
    Raccoon,
}

fn set_login_state(state: &AppState, channel: &str, next: LoginState) {
    let mut map = state.logins.lock().unwrap();
    map.insert(channel.to_string(), next);
}

fn get_login_state(
    state: &AppState,
    channel: &str,
) -> Option<(String, Option<String>, Option<String>, Option<Value>)> {
    let map = state.logins.lock().unwrap();
    map.get(channel).map(|s| {
        (
            s.status.clone(),
            s.url.clone(),
            s.message.clone(),
            s.account.clone(),
        )
    })
}

/// Start a browser/OAuth login for one channel. Returns the
/// URL to open; the gateway polls upstream in the background and saves the
/// account when the user approves. `GET /control/login/status?channel=`.
async fn channel_login_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    if let Err(error) = authorize(&state, &headers) {
        return error.into_response();
    }
    let channel = body
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let save = body.get("save").and_then(Value::as_bool).unwrap_or(true);
    let flow = match channel.as_str() {
        "workbuddy" | "workbuddy-global" => LoginFlow::WorkBuddy,
        "raccoon" => LoginFlow::Raccoon,
        other => {
            return GatewayError::BadRequest(format!("该渠道不支持网页登录：{other}"))
                .into_response()
        }
    };
    if let Some((status, url, _, _)) = get_login_state(&state, &channel) {
        if status == "authorizing" {
            return Json(json!({"ok": true, "status": status, "url": url})).into_response();
        }
    }
    set_login_state(
        &state,
        &channel,
        LoginState {
            status: "authorizing".into(),
            url: None,
            message: None,
            account: None,
        },
    );
    // Task resolves to (url, credential blob, nickname).
    let (handle, url, flow) = match flow {
        LoginFlow::WorkBuddy => {
            match crate::providers::workbuddy_login::start_web_login(&channel).await {
                Ok((handle, url)) => (
                    tokio::spawn(async move {
                        let credential = handle
                            .await
                            .map_err(|e| GatewayError::Internal(format!("登录任务失败：{e}")))?
                            .map_err(GatewayError::Upstream)?;
                        Ok::<Value, GatewayError>(credential)
                    }),
                    url,
                    LoginFlow::WorkBuddy,
                ),
                Err(message) => {
                    set_login_state(
                        &state,
                        &channel,
                        LoginState {
                            status: "failed".into(),
                            url: None,
                            message: Some(message.clone()),
                            account: None,
                        },
                    );
                    return GatewayError::Upstream(message).into_response();
                }
            }
        }
        LoginFlow::Raccoon => match crate::providers::raccoon_login::start_web_login().await {
            Ok((handle, url)) => (
                tokio::spawn(async move {
                    let credential = handle
                        .await
                        .map_err(|e| GatewayError::Internal(format!("登录任务失败：{e}")))?
                        .map_err(GatewayError::Upstream)?;
                    Ok::<Value, GatewayError>(credential)
                }),
                url,
                LoginFlow::Raccoon,
            ),
            Err(message) => {
                set_login_state(
                    &state,
                    &channel,
                    LoginState {
                        status: "failed".into(),
                        url: None,
                        message: Some(message.clone()),
                        account: None,
                    },
                );
                return GatewayError::Upstream(message).into_response();
            }
        },
    };
    set_login_state(
        &state,
        &channel,
        LoginState {
            status: "authorizing".into(),
            url: Some(url.clone()),
            message: None,
            account: None,
        },
    );
    let state_for_task = state.clone();
    let channel_for_task = channel.clone();
    tokio::spawn(async move {
        let outcome: GatewayResult<(String, Option<i64>, Value)> = match handle.await {
            Ok(Ok(credential)) => match flow {
                LoginFlow::WorkBuddy => {
                    // Stable per-uid id (`workbuddy-cn-<12 hex>`), the same
                    // shape the desktop import / vault migration uses so a
                    // re-login updates the existing pool entry instead of
                    // adding a duplicate.
                    let uid = crate::providers::common::string_field(&credential, "uid");
                    let seed = if uid.is_empty() {
                        credential.to_string()
                    } else {
                        uid
                    };
                    let prefix = if channel_for_task == "workbuddy-global" {
                        "workbuddy-global"
                    } else {
                        "workbuddy-cn"
                    };
                    let id = format!("{prefix}-{}", &short_hash(&seed)[..12]);
                    let expires_at = credential.get("expiresAt").and_then(Value::as_i64);
                    Ok((id, expires_at, credential))
                }
                LoginFlow::Raccoon => {
                    // Stable id from the IAM `sub` (`raccoon-<sha256(sub)[:12]>`),
                    // the same id `import_credential` derives, so re-login of a
                    // previously imported account updates its pool entry instead
                    // of adding a duplicate. Nickname stays empty for the caller
                    // to fill from `user_info` (the exchange response has none).
                    let id =
                        crate::providers::raccoon::RaccoonProvider::stable_account_id(&credential)
                            .unwrap_or_else(|| {
                                format!("raccoon-{}", &short_hash(&credential.to_string())[..12])
                            });
                    let expires_at =
                        credential
                            .get("expires_at")
                            .and_then(Value::as_i64)
                            .map(|secs| {
                                if secs > 1_000_000_000_000 {
                                    secs
                                } else {
                                    secs * 1000
                                }
                            });
                    Ok((id, expires_at, credential))
                }
            },
            Ok(Err(error)) => Err(error),
            Err(error) => Err(GatewayError::Internal(format!("登录任务失败：{error}"))),
        };
        let result = match outcome {
            Ok((account_id, expires_at, credential)) => {
                if !save {
                    set_login_state(
                        &state_for_task,
                        &channel_for_task,
                        LoginState {
                            status: "success".into(),
                            url: None,
                            message: Some("登录成功（未保存账号）".into()),
                            account: None,
                        },
                    );
                    return;
                }
                let mut credential = credential;
                if channel_for_task == "raccoon"
                    && crate::providers::common::string_field(&credential, "nickname").is_empty()
                {
                    // 兑换响应里没有昵称；读一次 user_info 补���，失败就留空。
                    if let Some(info) = crate::providers::raccoon_login::fetch_user_info(
                        &crate::providers::common::string_field(&credential, "access_token"),
                    )
                    .await
                    {
                        for (source, target) in [
                            ("name", "nickname"),
                            ("phone", "phone"),
                            ("office_identity", "office_identity"),
                        ] {
                            let value = crate::providers::common::string_field(&info, source);
                            if !value.is_empty() {
                                credential[target] = Value::String(value);
                            }
                        }
                    }
                }
                let nickname = crate::providers::common::string_field(&credential, "nickname");
                let nickname = if nickname.is_empty() {
                    crate::providers::common::string_field(&credential, "phone")
                } else {
                    nickname
                };
                let nickname = if nickname.is_empty() {
                    // 该账号之前存过昵称就沿用它，别把“商汤小浣熊”这种泛称写回去。
                    crate::config::CredentialStore::load(&state_for_task.paths)
                        .ok()
                        .and_then(|store| store.find(&account_id).map(|a| a.nickname.clone()))
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| {
                            crate::config::channel_display_name(&channel_for_task).to_string()
                        })
                } else {
                    nickname
                };
                match save_channel_account(
                    &state_for_task,
                    &channel_for_task,
                    &account_id,
                    &nickname,
                    expires_at,
                    &credential,
                ) {
                    Ok(account) => (
                        "success".to_string(),
                        format!(
                            "已添加 {} 账号：{nickname}",
                            crate::config::channel_display_name(&channel_for_task)
                        ),
                        Some(account),
                    ),
                    Err(error) => ("failed".to_string(), error.message(), None),
                }
            }
            Err(error) => ("failed".to_string(), error.message(), None),
        };
        set_login_state(
            &state_for_task,
            &channel_for_task,
            LoginState {
                status: result.0,
                url: None,
                message: Some(result.1),
                account: result.2,
            },
        );
    });
    Json(json!({"ok": true, "status": "authorizing", "url": url})).into_response()
}

async fn channel_login_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    if let Err(error) = authorize(&state, &headers) {
        return error.into_response();
    }
    let channel = query.get("channel").cloned().unwrap_or_default();
    match get_login_state(&state, &channel) {
        Some((status, url, message, account)) => Json(json!({
            "ok": true,
            "channel": channel,
            "status": status,
            "url": url,
            "message": message,
            "account": account,
        }))
        .into_response(),
        None => Json(json!({
            "ok": true,
            "channel": channel,
            "status": "idle",
            "url": null,
            "message": null,
            "account": null,
        }))
        .into_response(),
    }
}

/// 12-hex-char account id suffix from a seed string.
fn short_hash(seed: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(seed.as_bytes());
    hex::encode(&digest[..6])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{GatewayConfig, GatewayPaths};
    use crate::pool::AccountPool;

    fn test_state(dir: &std::path::Path) -> AppState {
        let paths = GatewayPaths {
            dir: dir.to_path_buf(),
            config: dir.join("gateway.json"),
            credentials: dir.join("gateway-credentials.json"),
            runtime: dir.join("gateway-runtime.json"),
        };
        let mut config = GatewayConfig {
            api_key: "test-key".into(),
            ..Default::default()
        };
        config.providers.get_mut("trae").unwrap().enabled_models = vec!["m1".into()];
        config.save(&paths).unwrap();
        let pool = AccountPool::new(config, Default::default());
        AppState {
            pool: Arc::new(pool),
            paths,
            logins: Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::new())),
        }
    }

    #[tokio::test]
    async fn models_requires_key_and_filters_whitelist() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_state(dir.path());
        let app = build_router(state);
        use tower::ServiceExt;
        let response = app
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .uri("/v1/models")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/v1/models")
                    .header("authorization", "Bearer test-key")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&body).unwrap();
        let data = value["data"].as_array().unwrap();
        assert_eq!(data.len(), 1);
        assert_eq!(data[0]["id"], "trae/m1");
    }

    #[tokio::test]
    async fn non_whitelisted_model_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_state(dir.path());
        let app = build_router(state);
        use tower::ServiceExt;
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/v1/chat/completions")
                    .header("authorization", "Bearer test-key")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(
                        json!({"model": "trae/other", "messages": [{"role": "user", "content": "hi"}]}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["error"]["code"], "model_not_allowed");
    }
}
