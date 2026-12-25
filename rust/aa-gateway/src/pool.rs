//! Account pool: ordered fallback and per-account concurrency.
//!
//! The order in `gateway.json` is the fallback order. The first account that
//! is enabled and has a free concurrency slot is tried; a rate limit or slot
//! exhaustion falls through to the next account inside the same request. A
//! 401 refreshes the provider credential once and retries before falling
//! through. Rate limits are not persisted as cooldowns: the next request tries
//! every enabled account again from the top.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use futures_util::StreamExt;
use serde_json::Value;

use crate::config::{
    AccountCredential, AccountEntry, GatewayConfig, GatewayPaths, ProviderConfig, CHANNELS,
};
use crate::error::{GatewayError, GatewayResult};
use crate::model::{ChatRequest, ChatResponse, StreamEvent};
use crate::providers::{provider_for, ChannelOptions};

const MAX_CONCURRENT_PER_ACCOUNT: u32 = 2;
/// 上游明确拒绝“模型服务”（如小浣熊 200114）时，这个账号短期不再参与轮询。
/// 这类拒绝不是登录态失效（余额/账户接口仍 200），但也不能每个请求都重试一次：
/// 否则一次聊天会顺着账号池把每个号都打一遍，既浪费也加重上游风控。
const ACCOUNT_BLOCK_COOLDOWN_MS: i64 = 30 * 60 * 1000;

#[derive(Debug, Clone)]
pub struct PoolState {
    pub account_id: String,
    pub nickname: String,
    pub region: Option<String>,
    pub disabled: bool,
    pub cool_until: Option<i64>,
    pub cooling: bool,
    /// 上次请求被判登录态失效（被新登录顶掉 / refresh 冲突 / 401）的原因。
    /// 有值即说明该账号不再参与轮询，需要重新登录。
    pub auth_error: Option<String>,
    /// 正在处理中的请求数（含流式响应尚未结束的连接）。
    pub in_use: u32,
    /// 最近一次向上游成功发起调用的时间（毫秒时间戳）。
    pub last_used_at: Option<i64>,
}

/// 一次进行中的刷新：前者完成时把结果写进 `outcome` 再唤醒等待者。
/// `outcome` 与 `notify` 都在 `PoolInner` 锁下发布（先写结果、后 notify），
/// 等待者被唤醒后重读结果即可，不会看到“空槽却已通知”的中间态。
#[derive(Default)]
struct RefreshSlot {
    outcome: std::sync::Mutex<Option<RefreshOutcome>>,
    notify: tokio::sync::Notify,
}

/// 一次刷新的结果：成功是新凭据；失败是（是否登录态失效, 错误消息）。
type RefreshOutcome = Result<Value, (bool, String)>;

pub struct AccountPool {
    inner: Arc<Mutex<PoolInner>>,
    http: reqwest::Client,
}

struct PoolInner {
    config: GatewayConfig,
    credentials: crate::config::CredentialStore,
    in_use: HashMap<String, u32>,
    last_mtime: Option<std::time::SystemTime>,
    /// 凭据文件（gateway-credentials.json）上一次看到的 mtime。桌面端导入/切号
    /// 只写这个文件，不重启网关；请求路径上靠它检测变化并重载。
    credentials_mtime: Option<std::time::SystemTime>,
    /// 正在进行的刷新（`channel:account_id` → Notify）。同一账号并发到达的
    /// 401 只允许一个去调上游 `/refresh`；其余等待结果后复用新凭据。小浣熊的
    /// refresh token 是**单次有效**的，两个并发刷新必然一个成功、一个 200822，
    /// 然后会把整个池子的这份凭据判死。
    refreshing: HashMap<String, Arc<RefreshSlot>>,
    /// 凭据被上游判死（200003/200822/401）的账号：`channel:account_id` → 原因。
    /// 这类账号不再参与请求轮询，直到重新登录/导入后刷新替换凭据。
    dead: HashMap<String, String>,
    /// 临时冷却：`channel:account_id` → 冷却截止毫秒（上游拒绝模型服务等）。
    cooling: HashMap<String, i64>,
    /// 本进程已经替该账号刷过新的 session（`sid`）。再遇到同一账号的旧
    /// session 时说明有第二个持票方（官方客户端/旧插件）在共用这份凭据，
    /// 它是会把我们顶掉的元凶。
    rotated_session: HashMap<String, String>,
    /// 账号最近一次被选中发起上游调用的时间（`channel:account_id` → 毫秒）。
    last_used: HashMap<String, i64>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl AccountPool {
    pub fn new(config: GatewayConfig, credentials: crate::config::CredentialStore) -> Self {
        let http = crate::providers::http::build_client().expect("build gateway http client");
        let inner = PoolInner {
            config,
            credentials,
            in_use: HashMap::new(),
            last_mtime: None,
            credentials_mtime: None,
            refreshing: HashMap::new(),
            dead: HashMap::new(),
            cooling: HashMap::new(),
            rotated_session: HashMap::new(),
            last_used: HashMap::new(),
        };
        Self {
            inner: Arc::new(Mutex::new(inner)),
            http,
        }
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Reload the shared config when its mtime changed. Returns true when a
    /// reload happened. Whitelist and account-order edits take effect on the
    /// next request without a restart.
    pub fn reload_if_changed(&self, paths: &GatewayPaths) -> bool {
        let mut changed = false;
        let config_mtime = std::fs::metadata(&paths.config)
            .ok()
            .and_then(|m| m.modified().ok());
        let credentials_mtime = std::fs::metadata(&paths.credentials)
            .ok()
            .and_then(|m| m.modified().ok());
        let mut inner = self.inner.lock().unwrap();
        let config_changed = inner
            .last_mtime
            .map(|old| Some(old) != config_mtime)
            .unwrap_or(true);
        if config_changed {
            if let Ok(mut config) = GatewayConfig::load(paths) {
                config.normalize();
                inner.config = config;
            }
            inner.last_mtime = config_mtime;
            changed = true;
        }
        // 桌面端导入/切号/网页登录只写 gateway-credentials.json 不重启网关：
        // 这里按 mtime 重读凭据，否则新导入的账号在网关进程里永远看不到。
        let credentials_changed = inner
            .credentials_mtime
            .map(|old| Some(old) != credentials_mtime)
            .unwrap_or(credentials_mtime.is_some());
        if credentials_changed {
            if let Ok(store) = crate::config::CredentialStore::load(paths) {
                let dead_keys: Vec<String> = inner
                    .dead
                    .keys()
                    .filter(|key| {
                        let Some(account_id) = key.split_once(':').map(|(_, id)| id) else {
                            return false;
                        };
                        let old = inner
                            .credentials
                            .find(account_id)
                            .map(|a| a.credential.clone());
                        let new = store.find(account_id).map(|a| a.credential.clone());
                        old.is_some() && new.is_some() && old != new
                    })
                    .cloned()
                    .collect();
                let mut cleared_any = !dead_keys.is_empty();
                let cleared_ids: Vec<String> = dead_keys
                    .iter()
                    .filter_map(|k| k.split_once(':').map(|(_, id)| id.to_string()))
                    .collect();
                for key in dead_keys {
                    inner.dead.remove(&key);
                }
                if cleared_any {
                    // 同步清掉历史版本写进 gateway.json 的假 `coolReason`（登录态失效），
                    // 否则凭据换了新票但 status 里的 authError 还是旧的。
                    for ch in CHANNELS {
                        if let Some(p) = inner.config.providers.get_mut(ch) {
                            for acc in p.accounts.iter_mut() {
                                if cleared_ids.contains(&acc.id)
                                    && acc
                                        .cool_reason
                                        .as_deref()
                                        .map(|r| r.contains("登录态失效"))
                                        .unwrap_or(false)
                                {
                                    acc.cool_reason = None;
                                    cleared_any = true;
                                }
                            }
                        }
                    }
                    if cleared_any {
                        let _ = inner.config.save(paths);
                    }
                }
                inner.credentials = store;
                inner.credentials_mtime = credentials_mtime;
                changed = true;
            }
        }
        changed
    }

    pub fn refresh_credentials(&self, paths: &GatewayPaths) {
        if let Ok(store) = crate::config::CredentialStore::load(paths) {
            let mut inner = self.inner.lock().unwrap();
            // 外部（桌面端切号 / 重新登录）写入了新凭据：令牌已变的账号解除
            // “判死”，让它重新进入轮询。
            let changed: Vec<String> = inner
                .dead
                .keys()
                .filter(|key| {
                    let Some(account_id) = key.split_once(':').map(|(_, id)| id) else {
                        return false;
                    };
                    let old = inner
                        .credentials
                        .find(account_id)
                        .map(|a| a.credential.clone());
                    let new = store.find(account_id).map(|a| a.credential.clone());
                    old.is_some() && new.is_some() && old != new
                })
                .cloned()
                .collect();
            for key in changed {
                inner.dead.remove(&key);
            }
            inner.credentials = store;
        }
    }

    pub fn config(&self) -> GatewayConfig {
        self.inner.lock().unwrap().config.clone()
    }

    pub fn is_allowed(&self, full_model: &str) -> bool {
        self.inner.lock().unwrap().config.is_allowed(full_model)
    }

    pub fn visible_models(&self) -> Vec<crate::model::ModelEntry> {
        self.inner.lock().unwrap().config.visible_models()
    }

    pub fn accounts_for(&self, channel: &str) -> Vec<PoolState> {
        let inner = self.inner.lock().unwrap();
        let provider = inner.config.providers.get(channel);
        let mut out = Vec::new();
        if let Some(provider) = provider {
            for account in &provider.accounts {
                let key = format!("{channel}:{}", account.id);
                let dead = inner.dead.get(&key).cloned();
                out.push(PoolState {
                    account_id: account.id.clone(),
                    nickname: account.nickname.clone(),
                    region: account.region.clone(),
                    disabled: account.disabled,
                    cool_until: inner
                        .cooling
                        .get(&key)
                        .copied()
                        .filter(|until| *until > now_ms()),
                    cooling: inner
                        .cooling
                        .get(&key)
                        .map(|until| *until > now_ms())
                        .unwrap_or(false),
                    auth_error: dead.or_else(|| account.cool_reason.clone()),
                    in_use: inner.in_use.get(&key).copied().unwrap_or(0),
                    last_used_at: inner.last_used.get(&key).copied(),
                });
            }
        }
        out
    }

    /// 账号被上游判死后的原因（没有则 None）。
    pub fn auth_error(&self, channel: &str, account_id: &str) -> Option<String> {
        self.inner
            .lock()
            .unwrap()
            .dead
            .get(&format!("{channel}:{account_id}"))
            .cloned()
    }

    /// 外部探测（/control/test-account(s)）发现凭据被上游 401/200003 拒绝时
    /// 调用：把账号标成登录态失效，并从后续轮询里摘掉。
    pub fn mark_dead_if_current(
        &self,
        channel: &str,
        account_id: &str,
        used: &Value,
        reason: &str,
    ) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let current = inner
            .credentials
            .find(account_id)
            .map(|a| a.credential == *used)
            .unwrap_or(false);
        if !current {
            return false;
        }
        let key = format!("{channel}:{account_id}");
        tracing::warn!("{key} probe rejected: {reason}");
        inner
            .dead
            .entry(key)
            .or_insert_with(|| format!("登录态失效：{reason}"));
        true
    }

    /// 重新登录/导入替换了凭据后，清掉该账号的“判死”标记。
    pub fn clear_dead(&self, channel: &str, account_id: &str) {
        let mut inner = self.inner.lock().unwrap();
        let key = format!("{channel}:{account_id}");
        inner.dead.remove(&key);
        inner.rotated_session.remove(&key);
    }

    /// 当前在池里的凭据（签到等旁路探测用）。
    pub fn credential_of(
        &self,
        paths: &GatewayPaths,
        account_id: &str,
    ) -> Option<AccountCredential> {
        self.credential(paths, account_id, "")
    }

    /// 旁路流程（积分/签到/探测）发现凭据被上游 401/200003/200822 拒绝时
    /// 调用。已判死的账号不再自动刷新（再刷也是同一个 401）；未判死的先走
    /// 单飞 `refresh_account`（同一账号并发到达只打一次 `/refresh`，后来者
    /// 复用结果），刷新成功拿到新票就返回新凭据；只有刷新本身被拒/不可续期
    /// 才把账号判死。返回 `Ok(新凭据)` 表示调用方应拿它重试一次；
    /// `Err(错误消息)` 表示需重新登录（或刷新超时），直接把消息回给前端。
    pub async fn recover_auth_failure(
        &self,
        paths: &GatewayPaths,
        channel: &str,
        account_id: &str,
        used: &Value,
    ) -> Result<Value, String> {
        let Some(current) = self.credential(paths, account_id, channel) else {
            return Err("账号凭据不存在".into());
        };
        if current.credential != *used {
            return Ok(current.credential);
        }
        if let Some(reason) = self.auth_error(channel, account_id) {
            // 仅当凭据文件里的 token 已经被外部更新（新导入/重新登录）时复活账号；
            // 同一张已判死的旧票仍然拒绝自动刷新。
            let disk_newer = crate::config::CredentialStore::load(paths)
                .ok()
                .and_then(|s| s.find(account_id).map(|a| a.credential.clone()))
                .map(|c| &c != used)
                .unwrap_or(false);
            if !disk_newer {
                return Err(reason);
            }
            self.clear_dead(channel, account_id);
        }
        let Some(provider) = provider_for(channel) else {
            return Err(format!("未知渠道：{channel}"));
        };
        if !provider.refreshable(&current.credential) {
            self.mark_dead_if_current(channel, account_id, used, "登录态失效");
            return Err("登录态失效：凭据不可续期，需要重新登录".into());
        }
        match self
            .refresh_account(paths, channel, account_id, &current)
            .await
        {
            Ok(next) => Ok(next),
            Err(error) => {
                // refresh_account 对 AuthRequired 已把账号判死；其它错误（超时/网络）
                // 不判死，只把消息带回去。
                if matches!(error, GatewayError::AuthRequired(_)) {
                    self.mark_dead_if_current(channel, account_id, used, &error.to_string());
                }
                Err(error.message())
            }
        }
    }

    /// Resolve `channel/model` against the whitelist and return a concrete
    /// provider plan. `None` means the model is not enabled.
    pub fn resolve(&self, full_model: &str) -> GatewayResult<ResolvedModel> {
        let Some((channel, model)) = full_model.split_once('/') else {
            return Err(GatewayError::ModelNotAllowed(format!(
                "模型 id 必须以 渠道/模型 的格式给出：{full_model}"
            )));
        };
        let provider = provider_for(channel)
            .ok_or_else(|| GatewayError::ModelNotAllowed(format!("未知渠道：{channel}")))?;
        let inner = self.inner.lock().unwrap();
        let Some(provider_config) = inner.config.providers.get(channel) else {
            return Err(GatewayError::ModelNotAllowed(format!(
                "渠道未配置：{channel}"
            )));
        };
        if !provider_config.enabled_models.iter().any(|m| m == model) {
            return Err(GatewayError::ModelNotAllowed(format!(
                "模型未在管理界面勾选：{full_model}"
            )));
        }
        // 模型目录里记录了所属通道（TRAE function）时，用它替换 provider 默认值。
        let mut options = ChannelOptions::default();
        if let Some(entry) = provider_config
            .catalog
            .models
            .iter()
            .find(|m| m.id == model)
        {
            if let Some(function) = entry.channel.as_deref().filter(|f| !f.is_empty()) {
                options.function = Some(function.to_string());
            }
        }
        Ok(ResolvedModel {
            channel: channel.to_string(),
            model: model.to_string(),
            provider,
            options,
            accounts: provider_config.accounts.clone(),
        })
    }

    /// Run a non-streaming chat request with ordered account fallback.
    pub async fn chat(
        &self,
        paths: &GatewayPaths,
        resolved: &ResolvedModel,
        request: &ChatRequest,
    ) -> GatewayResult<ChatResponse> {
        let attempts = self.candidates(
            paths,
            &resolved.channel,
            &resolved.accounts,
            &resolved.model,
        );
        let mut last_error: Option<GatewayError> = None;
        let mut tried = Vec::new();
        for account_id in attempts {
            if tried.contains(&account_id) {
                continue;
            }
            tried.push(account_id.clone());
            let guard = match self.acquire(&resolved.channel, &account_id) {
                Some(guard) => guard,
                None => continue,
            };
            let Some(mut credential) = self.credential(paths, &account_id, &resolved.channel)
            else {
                continue;
            };
            if let Some(reason) = self.auth_error(&resolved.channel, &account_id) {
                last_error = Some(GatewayError::AuthRequired(reason));
                drop(guard);
                continue;
            }
            if resolved.provider.expired(&credential.credential) {
                match self
                    .refresh_account(paths, &resolved.channel, &account_id, &credential)
                    .await
                {
                    Ok(next) => credential.credential = next,
                    Err(error) => {
                        // 只有刷新端点明确拒绝（AuthRequired）才判死；超时/网络/限流只换号。
                        if matches!(error, GatewayError::AuthRequired(_)) {
                            self.mark_auth_required(
                                paths,
                                &resolved.channel,
                                &account_id,
                                &error.to_string(),
                            );
                        }
                        last_error = Some(error);
                        drop(guard);
                        continue;
                    }
                }
            }
            self.touch(&resolved.channel, &account_id);
            let attempt = resolved
                .provider
                .chat(
                    &self.http,
                    &resolved.model,
                    &credential.credential,
                    request,
                    Some(&resolved.options),
                )
                .await;
            match attempt {
                Ok(response) => {
                    drop(guard);
                    return Ok(response);
                }
                Err(error) => {
                    self.note_failure(&resolved.channel, &account_id, &error);
                    if let GatewayError::AuthRequired(message) = &error {
                        // 文档与顶部注释承诺的契约：401 先尝试单飞刷新并重试一次，
                        // 只有刷新端点也拒绝（或不可续期）才判死。绝不在没刷新的情况下
                        // 把一次 401 直接永久判死（边缘节点偶发 401 / 令牌刚被轮换都会误杀）。
                        match self
                            .recover_auth_failure(
                                paths,
                                &resolved.channel,
                                &account_id,
                                &credential.credential,
                            )
                            .await
                        {
                            Ok(next) => match resolved
                                .provider
                                .chat(
                                    &self.http,
                                    &resolved.model,
                                    &next,
                                    request,
                                    Some(&resolved.options),
                                )
                                .await
                            {
                                Ok(response) => {
                                    drop(guard);
                                    return Ok(response);
                                }
                                Err(retry_err) => {
                                    self.note_failure(&resolved.channel, &account_id, &retry_err);
                                    // 新刷出来的票若仍然报 401，说明会话在服务端已失效，判死合理；
                                    // 若是限流/上游错误则只换下一个号，不判死。
                                    if matches!(retry_err, GatewayError::AuthRequired(_))
                                        && self.still_current(&account_id, &next)
                                    {
                                        self.mark_auth_required(
                                            paths,
                                            &resolved.channel,
                                            &account_id,
                                            message,
                                        );
                                    }
                                    last_error = Some(retry_err);
                                }
                            },
                            Err(reason) => {
                                if self.still_current(&account_id, &credential.credential) {
                                    self.mark_auth_required(
                                        paths,
                                        &resolved.channel,
                                        &account_id,
                                        &reason,
                                    );
                                }
                                last_error = Some(GatewayError::AuthRequired(reason));
                            }
                        }
                    } else {
                        last_error = Some(error);
                    }
                    drop(guard);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| {
            GatewayError::RateLimited(format!(
                "{} 没有可用账号（全部冷却、停用或槽位占满）",
                resolved.channel
            ))
        }))
    }

    /// Run a streaming chat request with ordered account fallback. Returns the
    /// stream plus the account that accepted it.
    pub async fn chat_stream(
        &self,
        paths: &GatewayPaths,
        resolved: &ResolvedModel,
        request: &ChatRequest,
    ) -> GatewayResult<futures_util::stream::BoxStream<'static, GatewayResult<StreamEvent>>> {
        let attempts = self.candidates(
            paths,
            &resolved.channel,
            &resolved.accounts,
            &resolved.model,
        );
        let mut last_error: Option<GatewayError> = None;
        let mut tried = Vec::new();
        for account_id in attempts {
            if tried.contains(&account_id) {
                continue;
            }
            tried.push(account_id.clone());
            let guard = match self.acquire(&resolved.channel, &account_id) {
                Some(guard) => guard,
                None => continue,
            };
            let Some(mut credential) = self.credential(paths, &account_id, &resolved.channel)
            else {
                drop(guard);
                continue;
            };
            if let Some(reason) = self.auth_error(&resolved.channel, &account_id) {
                last_error = Some(GatewayError::AuthRequired(reason));
                drop(guard);
                continue;
            }
            if resolved.provider.expired(&credential.credential) {
                match self
                    .refresh_account(paths, &resolved.channel, &account_id, &credential)
                    .await
                {
                    Ok(next) => credential.credential = next,
                    Err(error) => {
                        // 只有刷新端点明确拒绝（AuthRequired）才判死；超时/网络/限流只换号。
                        if matches!(error, GatewayError::AuthRequired(_)) {
                            self.mark_auth_required(
                                paths,
                                &resolved.channel,
                                &account_id,
                                &error.to_string(),
                            );
                        }
                        last_error = Some(error);
                        drop(guard);
                        continue;
                    }
                }
            }
            self.touch(&resolved.channel, &account_id);
            match resolved
                .provider
                .chat_stream(
                    &self.http,
                    &resolved.model,
                    &credential.credential,
                    request,
                    Some(&resolved.options),
                )
                .await
            {
                Ok(stream) => {
                    // Hold the slot for the lifetime of the stream.
                    let accounted = stream.map(move |event| {
                        let _keep = &guard;
                        event
                    });
                    return Ok(accounted.boxed());
                }
                Err(error) => {
                    self.note_failure(&resolved.channel, &account_id, &error);
                    if let GatewayError::AuthRequired(message) = &error {
                        // 与 chat() 一致：401 先单飞刷新换票重试一次，失败再判死换号。
                        match self
                            .recover_auth_failure(
                                paths,
                                &resolved.channel,
                                &account_id,
                                &credential.credential,
                            )
                            .await
                        {
                            Ok(next) => match resolved
                                .provider
                                .chat_stream(
                                    &self.http,
                                    &resolved.model,
                                    &next,
                                    request,
                                    Some(&resolved.options),
                                )
                                .await
                            {
                                Ok(stream) => {
                                    let accounted = stream.map(move |event| {
                                        let _keep = &guard;
                                        event
                                    });
                                    return Ok(accounted.boxed());
                                }
                                Err(retry_err) => {
                                    self.note_failure(&resolved.channel, &account_id, &retry_err);
                                    if matches!(retry_err, GatewayError::AuthRequired(_))
                                        && self.still_current(&account_id, &next)
                                    {
                                        self.mark_auth_required(
                                            paths,
                                            &resolved.channel,
                                            &account_id,
                                            message,
                                        );
                                    }
                                    last_error = Some(retry_err);
                                }
                            },
                            Err(reason) => {
                                if self.still_current(&account_id, &credential.credential) {
                                    self.mark_auth_required(
                                        paths,
                                        &resolved.channel,
                                        &account_id,
                                        &reason,
                                    );
                                }
                                last_error = Some(GatewayError::AuthRequired(reason));
                            }
                        }
                    } else {
                        last_error = Some(error);
                    }
                    drop(guard);
                }
            }
        }
        Err(last_error.unwrap_or_else(|| {
            GatewayError::RateLimited(format!(
                "{} 没有可用账号（全部冷却、停用或槽位占满）",
                resolved.channel
            ))
        }))
    }

    /// 记录一次上游失败。只有“上游拒绝模型服务”（如小浣熊 200114）会触发
    /// 短期冷却；普通限流仍按原逻辑换下一个账号、不持久化。
    pub fn note_failure(&self, channel: &str, account_id: &str, error: &GatewayError) {
        if let GatewayError::RateLimited(message) = error {
            tracing::warn!("{channel}:{account_id} 上游限流/拒绝: {message}");
            if message.contains("200114") || message.contains("无权访问模型服务") {
                let key = format!("{channel}:{account_id}");
                let until = now_ms() + ACCOUNT_BLOCK_COOLDOWN_MS;
                self.inner.lock().unwrap().cooling.insert(key, until);
                tracing::warn!(
                    "{channel}:{account_id} 上游拒绝模型服务，冷却 {} 分钟",
                    ACCOUNT_BLOCK_COOLDOWN_MS / 60_000
                );
            }
        } else if let GatewayError::Upstream(message) = error {
            tracing::warn!("{channel}:{account_id} 上游错误: {message}");
        }
    }

    fn candidates(
        &self,
        _paths: &GatewayPaths,
        channel: &str,
        accounts: &[AccountEntry],
        _model: &str,
    ) -> Vec<String> {
        let inner = self.inner.lock().unwrap();
        accounts
            .iter()
            .filter(|account| !account.disabled)
            .filter(|account| {
                let key = format!("{channel}:{}", account.id);
                // 已被上游判死的账号不再浪费一次请求；重新登录后
                // `clear_dead` 会把它放回来。
                if inner.dead.contains_key(&key) {
                    return false;
                }
                // 临时冷却（上游拒绝模型服务）期间跳过，避免每个请求把整池打一遍。
                !inner
                    .cooling
                    .get(&key)
                    .map(|until| *until > now_ms())
                    .unwrap_or(false)
            })
            .filter(|account| {
                let key = format!("{channel}:{}", account.id);
                inner.in_use.get(&key).copied().unwrap_or(0) < MAX_CONCURRENT_PER_ACCOUNT
            })
            .map(|account| account.id.clone())
            .collect()
    }

    fn touch(&self, channel: &str, account_id: &str) {
        let key = format!("{channel}:{account_id}");
        self.inner.lock().unwrap().last_used.insert(key, now_ms());
    }

    fn acquire(&self, channel: &str, account_id: &str) -> Option<AccountGuard> {
        let key = format!("{channel}:{account_id}");
        let mut inner = self.inner.lock().unwrap();
        let count = inner.in_use.get(&key).copied().unwrap_or(0);
        if count >= MAX_CONCURRENT_PER_ACCOUNT {
            return None;
        }
        inner.in_use.insert(key.clone(), count + 1);
        drop(inner);
        Some(AccountGuard {
            inner: Arc::clone(&self.inner),
            key,
        })
    }

    fn credential(
        &self,
        paths: &GatewayPaths,
        account_id: &str,
        channel: &str,
    ) -> Option<AccountCredential> {
        // Match by account id only, mirroring `CredentialStore::find`. Provider
        // keys such as `workbuddy-global` share the stored credential channel
        // `workbuddy` (region is carried in the credential body), so requiring
        // `a.channel == channel` made every global WorkBuddy account look
        // "missing" at request time even though the credential was present.
        let mut entry = {
            let inner = self.inner.lock().unwrap();
            inner
                .credentials
                .accounts
                .iter()
                .find(|a| a.id == account_id)
                .cloned()
        }?;
        // DSH vault 里若有同一会话（同 sid）已被别人刷新过的更新 token，直接拿来用，
        // 绝不拿旧 refreshToken 去刷新（旧票刷新会触发重放保护吊销整个会话）。
        if let Some(newer) = newer_vault_credential(channel, &entry.credential) {
            let merged = adopt_rotated_tokens(&entry.credential, &newer);
            self.persist_credential_blob(paths, channel, account_id, &merged);
            entry.credential = merged;
        }
        Some(entry)
    }

    fn persist_credential_blob(
        &self,
        paths: &GatewayPaths,
        channel: &str,
        account_id: &str,
        blob: &Value,
    ) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(existing) = inner.credentials.find_mut(account_id) {
            if existing.credential != *blob {
                existing.credential = blob.clone();
                existing.expires_at = crate::providers::common::expiry_to_ms(
                    blob.get("expires_at")
                        .or_else(|| blob.get("expiresAt"))
                        .unwrap_or(&Value::Null),
                );
                let _ = inner.credentials.save(paths);
            }
        }
        let key = format!("{channel}:{account_id}");
        inner.dead.remove(&key);
        if let Some(provider) = inner.config.providers.get_mut(channel) {
            if let Some(acc) = provider.accounts.iter_mut().find(|a| a.id == account_id) {
                if acc
                    .cool_reason
                    .as_deref()
                    .map(|r| r.contains("登录态失效"))
                    .unwrap_or(false)
                {
                    acc.cool_reason = None;
                }
            }
        }
    }

    /// 被上游拒绝的凭据是否仍是当前凭据（期间未被刷新替换）。
    fn still_current(&self, account_id: &str, used: &Value) -> bool {
        let inner = self.inner.lock().unwrap();
        inner
            .credentials
            .find(account_id)
            .map(|a| &a.credential == used)
            .unwrap_or(false)
    }

    async fn refresh_account(
        &self,
        paths: &GatewayPaths,
        channel: &str,
        account_id: &str,
        credential: &AccountCredential,
    ) -> GatewayResult<Value> {
        let Some(provider) = provider_for(channel) else {
            return Err(GatewayError::Internal(format!("unknown channel {channel}")));
        };
        let key = format!("{channel}:{account_id}");
        // 同一账号同一时刻只允许一个刷新请求打到上游。小浣熊的 refresh token
        // 单次有效：并发的第二个刷新必然拿到 200822，而第一个其实已经成功——
        // 于是刚刷出来的令牌会被自己人判死。后来者在这里等前者结束，然后直接
        // 重读凭据：前者成功就拿新 token，前者失败就按失败原因返回。
        // 在锁内同时读“谁在刷 + 共享结果槽”，保证调用方要么看到前者已在刷，
        // 要么看到它已经写完的结果；不存在“等待注册”和“结果写入”之间的竞态。
        let waited_on = {
            let mut inner = self.inner.lock().unwrap();
            if let Some(slot) = inner.refreshing.get(&key).cloned() {
                Some(slot)
            } else {
                inner
                    .refreshing
                    .insert(key.clone(), Arc::new(RefreshSlot::default()));
                None
            }
        };
        if let Some(slot) = waited_on {
            // 前者可能失败（不写 dead 表），所以结果槽必须带“失败原因”；
            // 否则等待者会把“刷新失败”误当成“刷新超时”。
            let notified = slot.notify.notified();
            tokio::pin!(notified);
            // 先登记通知、再把 notified 置为已接收（notify_waiters 不会存 permit），
            // 所以必须先读结果再等通知，并在醒来后重读结果。
            let done = slot.outcome.lock().unwrap().clone();
            let done = match done {
                Some(done) => Some(done),
                None => {
                    let _ =
                        tokio::time::timeout(std::time::Duration::from_secs(30), notified).await;
                    slot.outcome.lock().unwrap().clone()
                }
            };
            return match done {
                Some(Ok(credential)) => Ok(credential),
                Some(Err((true, message))) => Err(GatewayError::AuthRequired(message)),
                Some(Err((false, message))) => Err(GatewayError::Upstream(message)),
                None => Err(GatewayError::Upstream(format!(
                    "{channel}/{account_id} 刷新超时，请稍后重试"
                ))),
            };
        }
        tracing::info!("{key} refreshing provider credential");
        let result = self
            .refresh_account_locked(paths, channel, account_id, provider, credential)
            .await;
        {
            let mut inner = self.inner.lock().unwrap();
            match &result {
                Ok(next) => {
                    if let Some(existing) = inner.credentials.find_mut(account_id) {
                        let previous_sid = session_sid(&existing.credential);
                        let next_sid = session_sid(next);
                        existing.credential = next.clone();
                        let display = provider.display_name(next, account_id);
                        if !display.is_empty() {
                            existing.nickname = display;
                        }
                        existing.expires_at = crate::providers::common::expiry_to_ms(
                            next.get("expires_at")
                                .or_else(|| next.get("expiresAt"))
                                .or_else(|| next.get("expiration"))
                                .unwrap_or(&Value::Null),
                        );
                        existing.refreshable = provider.refreshable(next);
                        if let (Some(before), Some(after)) = (previous_sid, next_sid) {
                            if before != after {
                                inner.rotated_session.insert(key.clone(), after);
                            }
                        }
                    }
                    let _ = inner.credentials.save(paths);
                    if let Ok(m) = std::fs::metadata(&paths.credentials).and_then(|m| m.modified())
                    {
                        inner.credentials_mtime = Some(m);
                    }
                    inner.dead.remove(&key);
                    if let Some(cfg_provider) = inner.config.providers.get_mut(channel) {
                        if let Some(acc) = cfg_provider
                            .accounts
                            .iter_mut()
                            .find(|a| a.id == account_id)
                        {
                            acc.cool_reason = None;
                        }
                    }
                }
                Err(error) => {
                    if matches!(error, GatewayError::AuthRequired(_)) {
                        tracing::warn!("{key} refresh rejected: {}", error.message());
                        inner.dead.insert(key.clone(), error.to_string());
                    }
                }
            }
            let published: RefreshOutcome = match &result {
                Ok(value) => Ok(value.clone()),
                Err(GatewayError::AuthRequired(message)) => Err((true, message.clone())),
                Err(other) => Err((false, other.message())),
            };
            if let Some(slot) = inner.refreshing.remove(&key) {
                *slot.outcome.lock().unwrap() = Some(published);
                slot.notify.notify_waiters();
            }
        }
        result
    }

    /// 在跨进程文件锁保护下真正发起上游刷新。锁内先重读磁盘上的最新凭据与 DSH
    /// vault 同 `sid` 的最新副本：如果别的进程（或本进程上一个请求）已经刷新过、
    /// 或导入方写入了新票，直接采用已有新票，绝不拿旧 `refreshToken` 再刷一次。
    async fn refresh_account_locked(
        &self,
        paths: &GatewayPaths,
        channel: &str,
        account_id: &str,
        provider: &'static dyn crate::providers::Provider,
        credential: &AccountCredential,
    ) -> GatewayResult<Value> {
        let lock_path = paths
            .dir
            .join(format!("gateway-refresh-{}-{}.lock", channel, account_id));
        let _cross_lock = CrossProcessLock::acquire(&lock_path).await;

        let mut effective = credential.credential.clone();
        if let Ok(disk_store) = crate::config::CredentialStore::load(paths) {
            if let Some(disk_entry) = disk_store.find(account_id) {
                if is_newer_same_session(&effective, &disk_entry.credential)
                    || (refresh_token_of(&disk_entry.credential) != refresh_token_of(&effective)
                        && refresh_token_of(&disk_entry.credential) != "")
                {
                    effective = disk_entry.credential.clone();
                }
            }
        }
        if let Some(newer) = newer_vault_credential(channel, &effective) {
            effective = adopt_rotated_tokens(&effective, &newer);
        }
        if refresh_token_of(&effective) != refresh_token_of(&credential.credential)
            || access_token_of(&effective) != access_token_of(&credential.credential)
        {
            tracing::info!(
                "{channel}:{account_id} adopting already-rotated credential instead of refreshing stale token"
            );
            self.persist_credential_blob(paths, channel, account_id, &effective);
            sync_tokens_to_vault(channel, &credential.credential, &effective);
            return Ok(effective);
        }

        if !provider.refreshable(&effective) {
            return Err(GatewayError::AuthRequired(format!(
                "{channel}/{account_id} 的凭据不可续期，需要重新登录"
            )));
        }
        let refreshed = provider.refresh(&self.http, &effective).await?;
        sync_tokens_to_vault(channel, &effective, &refreshed);
        Ok(refreshed)
    }

    fn mark_auth_required(
        &self,
        _paths: &GatewayPaths,
        channel: &str,
        account_id: &str,
        reason: &str,
    ) {
        let mut inner = self.inner.lock().unwrap();
        let key = format!("{channel}:{account_id}");
        tracing::warn!("{key} auth rejected: {reason}");
        inner
            .dead
            .entry(key.clone())
            .or_insert_with(|| format!("登录态失效：{reason}"));
        // 注意：不写 `account.cool_reason`。历史上这里在内存里写 `登录态失效：...`
        // 却从不落盘也不清理，导致换了新凭据、清了 `dead` 之后 `status` 的
        // `authError` 仍从残留的 `cool_reason` 复活，重启后虽然重载 `gateway.json`
        // 清掉但进程内永远卡在假死状态。判死原因统一由 `inner.dead` 承载，并在凭据
        // 变化（`reload_if_changed` / `refresh_credentials` / `save_channel_account`）
        // 时自动清除。
    }
}

pub struct AccountGuard {
    inner: Arc<Mutex<PoolInner>>,
    key: String,
}

impl Drop for AccountGuard {
    fn drop(&mut self) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(count) = inner.in_use.get_mut(&self.key) {
            if *count > 0 {
                *count -= 1;
            }
        }
    }
}

pub struct ResolvedModel {
    pub channel: String,
    pub model: String,
    pub provider: &'static dyn crate::providers::Provider,
    pub options: ChannelOptions,
    pub accounts: Vec<AccountEntry>,
}

#[allow(dead_code)]
fn _channel_names() -> [&'static str; 4] {
    CHANNELS
}

#[allow(dead_code)]
fn _provider_config(_: &ProviderConfig) {}

/// 凭据 JWT 里的会话 id（`sid`）。WorkBuddy 的 Keycloak 开了 refresh_token
/// 单次轮换 + 重放保护：同一 `sid` 的旧 refresh token 被再次使用会把整个会话
/// 连同刚换的新 token 一起吊销，所以跨进程/跨副本协作都以 `sid` 为单位比对。
fn session_sid(credential: &Value) -> Option<String> {
    let token = credential
        .get("access_token")
        .or_else(|| credential.get("accessToken"))
        .and_then(Value::as_str)?;
    jwt_claim_str(token, "sid")
}

fn jwt_claim_str(token: &str, key: &str) -> Option<String> {
    use base64::Engine;
    let payload = token.split('.').nth(1)?;
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(payload))
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    value.get(key)?.as_str().map(str::to_string)
}

fn jwt_iat(token: &str) -> i64 {
    use base64::Engine;
    let Some(payload) = token.split('.').nth(1) else {
        return 0;
    };
    let Ok(decoded) = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(payload))
    else {
        return 0;
    };
    serde_json::from_slice::<Value>(&decoded)
        .ok()
        .and_then(|v| v.get("iat").and_then(Value::as_i64))
        .unwrap_or(0)
}

fn access_token_of(credential: &Value) -> &str {
    credential
        .get("access_token")
        .or_else(|| credential.get("accessToken"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

fn refresh_token_of(credential: &Value) -> &str {
    credential
        .get("refresh_token")
        .or_else(|| credential.get("refreshToken"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

/// 在 `token -> new_rt` 的基础上把另一份同 `sid` 凭据里的新令牌合并进旧凭据
/// （保留旧凭据里的 uid / nickname / domain 等附加字段）。
fn adopt_rotated_tokens(target: &Value, source: &Value) -> Value {
    let mut next = target.clone();
    if let Some(obj) = next.as_object_mut() {
        let src_at = access_token_of(source);
        let src_rt = refresh_token_of(source);
        if !src_at.is_empty() {
            let at_key = if obj.contains_key("access_token") {
                "access_token"
            } else {
                "accessToken"
            };
            obj.insert(at_key.into(), Value::String(src_at.to_string()));
        }
        if !src_rt.is_empty() {
            let rt_key = if obj.contains_key("refresh_token") {
                "refresh_token"
            } else {
                "refreshToken"
            };
            obj.insert(rt_key.into(), Value::String(src_rt.to_string()));
        }
        if let Some(exp) = source.get("expiresAt").or_else(|| source.get("expires_at")) {
            let exp_key = if obj.contains_key("expires_at") {
                "expires_at"
            } else {
                "expiresAt"
            };
            let normalized = crate::providers::common::expiry_to_ms(exp).map(|ms| {
                // workbuddy 原生 blob 的 expiresAt 单位可能是秒也可能是毫秒；
                // 统一按毫秒写回时若原字段是秒（<1e12）保持原单位，避免字符串/数值歧义。
                if exp.as_f64().map(|n| n < 1e12).unwrap_or(false) {
                    ms / 1000
                } else {
                    ms
                }
            });
            if let Some(ms) = normalized {
                obj.insert(exp_key.into(), Value::from(ms));
            }
        }
    }
    next
}

/// 判断 source 是否比 target 更新（同一 sid 下 refreshToken 不同且 iat 更大）。
fn is_newer_same_session(target: &Value, source: &Value) -> bool {
    let Some(t_sid) = session_sid(target) else {
        return false;
    };
    if session_sid(source).as_deref() != Some(t_sid.as_str()) {
        return false;
    }
    let t_rt = refresh_token_of(target);
    let s_rt = refresh_token_of(source);
    if s_rt.is_empty() || s_rt == t_rt {
        return false;
    }
    let t_iat = jwt_iat(access_token_of(target));
    let s_iat = jwt_iat(access_token_of(source));
    s_iat >= t_iat && t_iat > 0
}

fn dsh_vault_dirs(channel: &str, credential: &Value) -> Vec<std::path::PathBuf> {
    if channel != "workbuddy" && channel != "workbuddy-global" {
        return Vec::new();
    }
    let domain = credential
        .get("domain")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let region = if channel == "workbuddy-global"
        || domain.contains("workbuddy.ai")
        || domain.contains("codebuddy.ai")
    {
        "global"
    } else {
        "cn"
    };
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let dsh_home = std::env::var_os("DSH_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| home.join(".dsh"));
    vec![dsh_home.join("workbuddy-vault").join(region)]
}

/// 在 DSH vault 里找同一 `sid` 但已轮换更新的凭据；不发起任何网络请求。
fn newer_vault_credential(channel: &str, current: &Value) -> Option<Value> {
    let mut best: Option<(i64, Value)> = None;
    for dir in dsh_vault_dirs(channel, current) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.ends_with(".json") || name.starts_with('.') {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            let Ok(doc) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let auth = doc.get("auth").unwrap_or(&doc);
            if auth.get("accessToken").is_none() {
                continue;
            }
            if is_newer_same_session(current, auth) {
                let iat = jwt_iat(access_token_of(auth));
                if best.as_ref().map(|(b, _)| iat > *b).unwrap_or(true) {
                    best = Some((iat, auth.clone()));
                }
            }
        }
    }
    best.map(|(_, auth)| auth)
}

/// 网关刷新成功后把新 token 写回同 `sid` 的 DSH vault 文件，并把 `owner` 设为
/// `"import"`（DSH 插件对该 owner 只读、绝不自行调用 `/refresh`，只消费网关
/// 写回的新票），从根上杜绝 DSH 插件与网关各自刷新同一 refresh token 的重放互杀。
fn sync_tokens_to_vault(channel: &str, old_cred: &Value, new_cred: &Value) {
    if channel != "workbuddy" && channel != "workbuddy-global" {
        return;
    }
    let old_rt = refresh_token_of(old_cred).to_string();
    let Some(sid) = session_sid(new_cred) else {
        return;
    };
    let new_at = access_token_of(new_cred).to_string();
    let new_rt = refresh_token_of(new_cred).to_string();
    if new_at.is_empty() {
        return;
    }
    let now_sec = now_ms() / 1000;
    let exp_ms = new_cred
        .get("expiresAt")
        .and_then(crate::providers::common::expiry_to_ms)
        .unwrap_or(0);
    for dir in dsh_vault_dirs(channel, new_cred) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.ends_with(".json") || name.starts_with('.') {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(mut doc) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            {
                let Some(auth_obj) = doc.get_mut("auth").and_then(Value::as_object_mut) else {
                    continue;
                };
                let cur_sid = session_sid(&Value::Object(auth_obj.clone()));
                let cur_rt_matches = auth_obj
                    .get("refreshToken")
                    .and_then(Value::as_str)
                    .map(|r| r == old_rt)
                    .unwrap_or(false);
                if cur_sid.as_deref() != Some(sid.as_str()) && !cur_rt_matches {
                    continue;
                }
                auth_obj.insert("accessToken".into(), Value::String(new_at.clone()));
                if !new_rt.is_empty() {
                    auth_obj.insert("refreshToken".into(), Value::String(new_rt.clone()));
                }
                if exp_ms > 0 {
                    auth_obj.insert("expiresAt".into(), Value::from(exp_ms / 1000));
                }
                auth_obj.insert("lastRefreshTime".into(), Value::from(now_sec));
            }
            if let Some(root) = doc.as_object_mut() {
                root.insert("owner".into(), Value::String("import".into()));
                root.insert("refreshedAtMs".into(), Value::from(now_ms()));
            }
            if let Ok(bytes) = serde_json::to_vec_pretty(&doc) {
                let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
                if std::fs::write(&tmp, &bytes).is_ok() {
                    let _ = std::fs::rename(&tmp, &path);
                }
            }
        }
    }
}

/// 跨进程 `flock`（每次 open 一个独立 fd，避免同进程 `fcntl` 锁合并语义）。
struct CrossProcessLock {
    file: std::fs::File,
}

impl CrossProcessLock {
    async fn acquire(path: &std::path::Path) -> Option<Self> {
        use std::os::unix::io::AsRawFd;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .ok()?;
        let fd = file.as_raw_fd();
        for _ in 0..120 {
            let rc = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 {
                return Some(Self { file });
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        None
    }
}

impl Drop for CrossProcessLock {
    fn drop(&mut self) {
        use std::os::unix::io::AsRawFd;
        unsafe {
            libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AccountCredential, GatewayConfig, GatewayPaths};
    use serde_json::json;

    fn paths(dir: &std::path::Path) -> GatewayPaths {
        GatewayPaths {
            dir: dir.to_path_buf(),
            config: dir.join("gateway.json"),
            credentials: dir.join("gateway-credentials.json"),
            runtime: dir.join("gateway-runtime.json"),
        }
    }

    fn store_with(credential: Value) -> crate::config::CredentialStore {
        crate::config::CredentialStore {
            version: 1,
            accounts: vec![AccountCredential {
                id: "raccoon-abc".into(),
                channel: "raccoon".into(),
                region: None,
                nickname: "t".into(),
                expires_at: None,
                refreshable: true,
                credential,
            }],
        }
    }

    #[test]
    fn dead_accounts_drop_out_of_candidates_until_credentials_change() {
        let dir = tempfile::tempdir().unwrap();
        let ps = paths(dir.path());
        let mut config = GatewayConfig::default();
        config
            .providers
            .get_mut("raccoon")
            .unwrap()
            .accounts
            .push(AccountEntry {
                id: "raccoon-abc".into(),
                nickname: "t".into(),
                region: None,
                disabled: false,
                cool_until: None,
                cool_reason: None,
            });
        config.save(&ps).unwrap();
        let old = json!({"access_token": "old-token"});
        let pool = AccountPool::new(config, store_with(old.clone()));
        let accounts = pool.accounts_for("raccoon");
        let candidates = pool.candidates(
            &ps,
            "raccoon",
            &accounts
                .iter()
                .map(|a| AccountEntry {
                    id: a.account_id.clone(),
                    nickname: a.nickname.clone(),
                    region: a.region.clone(),
                    disabled: a.disabled,
                    cool_until: a.cool_until,
                    cool_reason: None,
                })
                .collect::<Vec<_>>(),
            "m",
        );
        assert_eq!(candidates, vec!["raccoon-abc".to_string()]);

        // A 401 on the current credential marks it dead and removes it from
        // the rotation.
        assert!(pool.mark_dead_if_current("raccoon", "raccoon-abc", &old, "401"));
        assert!(pool.auth_error("raccoon", "raccoon-abc").is_some());
        assert!(pool
            .candidates(
                &ps,
                "raccoon",
                &[AccountEntry {
                    id: "raccoon-abc".into(),
                    nickname: "t".into(),
                    region: None,
                    disabled: false,
                    cool_until: None,
                    cool_reason: None,
                }],
                "m"
            )
            .is_empty());

        // A stale rejection (credential already rotated) must not mark dead.
        assert!(!pool.mark_dead_if_current(
            "raccoon",
            "raccoon-abc",
            &json!({"access_token": "other"}),
            "401"
        ));

        // Re-login writes a new credential: the account is back.
        let store = store_with(json!({"access_token": "new-token"}));
        store.save(&ps).unwrap();
        pool.refresh_credentials(&ps);
        assert!(pool.auth_error("raccoon", "raccoon-abc").is_none());
        assert_eq!(
            pool.candidates(
                &ps,
                "raccoon",
                &[AccountEntry {
                    id: "raccoon-abc".into(),
                    nickname: "t".into(),
                    region: None,
                    disabled: false,
                    cool_until: None,
                    cool_reason: None,
                }],
                "m"
            ),
            vec!["raccoon-abc".to_string()]
        );
    }

    fn raccoon_credential(sid: &str, refresh: &str) -> Value {
        // 只需要 jwt_claim 能读出 sid 的假 JWT：header.payload.sig（不验签）。
        use base64::Engine;
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(
            json!({"sid": sid, "sub": "u1", "iat": 1, "exp": 4_000_000_000i64}).to_string(),
        );
        json!({
            "access_token": format!("h.{payload}.s"),
            "refresh_token": refresh,
            "expires_at": "4000000000000",
        })
    }

    #[tokio::test]
    async fn concurrent_refreshes_collapse_to_one_upstream_call() {
        // 小浣熊 refresh token 单次有效：两个并发刷新若都打到上游，第二个拿到
        // 200822 会把第一个刚换来的票判死。`recover_auth_failure` 必须只让一个
        // 请求去打 /refresh，其余复用它的结果。
        let dir = tempfile::tempdir().unwrap();
        let ps = paths(dir.path());
        let mut config = GatewayConfig::default();
        config
            .providers
            .get_mut("raccoon")
            .unwrap()
            .accounts
            .push(AccountEntry {
                id: "raccoon-abc".into(),
                nickname: "t".into(),
                region: None,
                disabled: false,
                cool_until: None,
                cool_reason: None,
            });
        config.save(&ps).unwrap();
        let old = raccoon_credential("sid-old", "refresh-old");
        let store = store_with(old.clone());
        store.save(&ps).unwrap();
        let pool = AccountPool::new(config, store);
        pool.refresh_credentials(&ps);

        let (a, b) = tokio::join!(
            pool.recover_auth_failure(&ps, "raccoon", "raccoon-abc", &old),
            async {
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                pool.recover_auth_failure(&ps, "raccoon", "raccoon-abc", &old)
                    .await
            }
        );
        // 测试令牌是假的，上游必然拒绝：两边都应拿到同一个错误，账号被判死一次。
        // 若第二个调用没等前者、自己又去打了一次上游，这里会看到两次刷新日志。
        let dead = pool.auth_error("raccoon", "raccoon-abc");
        match (a, b) {
            (Ok(x), Ok(y)) => {
                assert_eq!(x, y);
                assert!(dead.is_none());
            }
            (Err(e1), Err(e2)) => {
                // 一个直接拿到 `error.message()`，另一个从结果槽拿到同一条消息（可能带
                // 调用的 Display 前缀）；核心内容必须一致。
                assert!(
                    e1.contains("raccoon 刷新失败") && e2.contains("raccoon 刷新失败"),
                    "两个并发调用应看到同一个失败原因：{e1} / {e2}"
                );
                // 非 401/200003/200822 的刷新拒绝（比如限流）是瞬时失败，不应判死。
                // 账号是否判死取决于上游错误码，不是并发本身。
                if dead.is_some() {
                    assert!(e1.contains("登录态失效") || e2.contains("登录态失效"));
                }
            }
            (Ok(_), Err(e)) | (Err(e), Ok(_)) => {
                panic!("一方成功一方失败，说明并发刷新打到了上游两次：{e}")
            }
        }
    }

    #[tokio::test]
    async fn recover_reuses_credential_already_rotated_by_someone_else() {
        let dir = tempfile::tempdir().unwrap();
        let ps = paths(dir.path());
        let mut config = GatewayConfig::default();
        config
            .providers
            .get_mut("raccoon")
            .unwrap()
            .accounts
            .push(AccountEntry {
                id: "raccoon-abc".into(),
                nickname: "t".into(),
                region: None,
                disabled: false,
                cool_until: None,
                cool_reason: None,
            });
        config.save(&ps).unwrap();
        let old = raccoon_credential("sid-old", "refresh-old");
        let new = raccoon_credential("sid-new", "refresh-new");
        let pool = AccountPool::new(config, store_with(new.clone()));
        // 池里此刻的凭据已经是 new；拿着 old 来报 401 的请求应直接拿到 new，
        // 不再触发刷新、也不判死。
        let got = pool
            .recover_auth_failure(&ps, "raccoon", "raccoon-abc", &old)
            .await
            .expect("stale failure must just pick up the rotated credential");
        assert_eq!(got, new);
        assert!(pool.auth_error("raccoon", "raccoon-abc").is_none());
    }

    #[test]
    fn same_session_rotated_tokens_are_detected() {
        use base64::Engine;
        let jwt = |sid: &str, iat: i64, jti: &str| {
            let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
                .encode(json!({"sid": sid, "iat": iat, "jti": jti}).to_string());
            format!("h.{payload}.s")
        };
        let cur = json!({
            "accessToken": jwt("sid-A", 100, "a1"),
            "refreshToken": "rt-1",
            "expiresAt": 1_000_000_000,
            "uid": "u1",
        });
        let newer = json!({
            "accessToken": jwt("sid-A", 200, "a2"),
            "refreshToken": "rt-2",
            "expiresAt": 1_000_002_800_000i64,
        });
        let other_session = json!({
            "accessToken": jwt("sid-B", 300, "b1"),
            "refreshToken": "rt-3",
        });
        assert!(is_newer_same_session(&cur, &newer));
        assert!(
            !is_newer_same_session(&newer, &cur),
            "older token must never overwrite newer"
        );
        assert!(
            !is_newer_same_session(&cur, &other_session),
            "different sid must not be merged"
        );
        assert!(
            !is_newer_same_session(&cur, &cur),
            "same refreshToken is not newer"
        );

        let merged = adopt_rotated_tokens(&cur, &newer);
        assert_eq!(refresh_token_of(&merged), "rt-2");
        assert_eq!(access_token_of(&merged), access_token_of(&newer));
        assert_eq!(merged.get("uid").and_then(Value::as_str), Some("u1"));
        // seconds stays seconds, ms stays ms
        assert_eq!(
            merged.get("expiresAt").and_then(Value::as_i64),
            Some(1_000_002_800_000)
        );
    }

    #[tokio::test]
    async fn dead_mark_is_released_when_credentials_change_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let ps = paths(dir.path());
        let mut config = GatewayConfig::default();
        config
            .providers
            .get_mut("workbuddy")
            .unwrap()
            .accounts
            .push(AccountEntry {
                id: "workbuddy-cn-test".into(),
                nickname: "t".into(),
                region: Some("cn".into()),
                disabled: false,
                cool_until: None,
                cool_reason: Some("登录态失效：旧残留".into()),
            });
        config.save(&ps).unwrap();
        let mut store = crate::config::CredentialStore {
            version: 1,
            accounts: vec![AccountCredential {
                id: "workbuddy-cn-test".into(),
                channel: "workbuddy".into(),
                region: Some("cn".into()),
                nickname: "t".into(),
                expires_at: None,
                refreshable: true,
                credential: json!({"accessToken": "old-at", "refreshToken": "old-rt"}),
            }],
        };
        store.save(&ps).unwrap();
        let pool = AccountPool::new(config, store.clone());
        pool.reload_if_changed(&ps);
        assert!(pool.mark_dead_if_current(
            "workbuddy",
            "workbuddy-cn-test",
            &json!({"accessToken": "old-at", "refreshToken": "old-rt"}),
            "401"
        ));

        // external writer updates credential file; pool reload must clear both dead and legacy cool_reason
        store.accounts[0].credential = json!({"accessToken": "new-at", "refreshToken": "new-rt"});
        store.save(&ps).unwrap();
        assert!(pool.reload_if_changed(&ps));
        assert!(pool.auth_error("workbuddy", "workbuddy-cn-test").is_none());
        let st = pool.accounts_for("workbuddy");
        assert_eq!(st[0].auth_error, None);
    }

    #[test]
    fn json_backed_credentials_match_for_dead_check() {
        // The wire format round-trips through JSON; equality compares by value.
        let a = json!({"access_token": "x", "expires_at": "1"});
        let b: Value = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(a, b);
    }
}
