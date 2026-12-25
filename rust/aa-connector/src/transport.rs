//! Authenticated connector transport to the Server (HTTP auth + WebSocket JSON-RPC).

use crate::config::ConnectorConfig;
use crate::control::ConnectorShared;
use crate::delivery::Delivery;
use crate::error::ConnectorError;
use crate::ingest::{IngestReporter, TokenError, TokenSource};
use crate::local;
use crate::runtime::{RuntimeFailure, RuntimeManager};
use crate::state::StateStore;
use crate::usage::sync::UsageSync;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Mutex, Semaphore};
use tokio::task::JoinSet;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use url::Url;

pub const CONNECTOR_CONTRACT_VERSION: u32 = crate::CONNECTOR_CONTRACT_VERSION;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendExit {
    AuthFailed(String),
    Fatal(String),
    Cancelled,
}

impl BackendExit {
    pub fn message(&self) -> Option<&str> {
        match self {
            Self::AuthFailed(message) | Self::Fatal(message) => Some(message),
            Self::Cancelled => None,
        }
    }
}

#[derive(Debug)]
enum BackendError {
    AuthFailed(String),
    Transient(String),
}

#[allow(deprecated)]
fn ensure_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

fn api_url(server_url: &str, suffix: &str) -> Result<String, ConnectorError> {
    let mut url = Url::parse(server_url)
        .map_err(|error| ConnectorError::Invalid(format!("invalid server URL: {error}")))?;
    let base = url.path().trim_end_matches('/');
    let path = if base.is_empty() || base == "/" {
        format!("/api/v2{suffix}")
    } else {
        format!("{base}/api/v2{suffix}")
    };
    url.set_path(&path);
    url.set_query(None);
    url.set_fragment(None);
    Ok(url.to_string())
}

fn websocket_url(server_url: &str) -> Result<String, ConnectorError> {
    let mut url = Url::parse(&api_url(server_url, "/connector/ws")?)
        .map_err(|error| ConnectorError::Invalid(format!("invalid server URL: {error}")))?;
    let scheme = match url.scheme() {
        "https" => "wss",
        "http" => "ws",
        other => {
            return Err(ConnectorError::Invalid(format!(
                "unsupported server scheme: {other}"
            )))
        }
    };
    let _ = url.set_scheme(scheme);
    Ok(url.to_string())
}

async fn authenticate(tokens: &Arc<TokenSource>) -> Result<String, BackendError> {
    match tokens.token(true).await {
        Ok(token) => Ok(token),
        Err(TokenError::Unauthorized(message)) => Err(BackendError::AuthFailed(message)),
        Err(TokenError::Unavailable(message)) => Err(BackendError::Transient(message)),
    }
}

fn device_os() -> &'static str {
    std::env::consts::OS
}

struct RpcError {
    code: String,
    message: String,
}

impl RpcError {
    fn from_connector(error: ConnectorError) -> Self {
        let message = error.to_string();
        Self {
            code: if message.contains("stale") {
                "stale".to_string()
            } else {
                "connector_error".to_string()
            },
            message,
        }
    }
}

impl From<RuntimeFailure> for RpcError {
    fn from(error: RuntimeFailure) -> Self {
        Self {
            code: error.code,
            message: error.message,
        }
    }
}

async fn dispatch_request(
    method: &str,
    params: &Value,
    shared: &Arc<ConnectorShared>,
    runtime: &Arc<RuntimeManager>,
    config: &ConnectorConfig,
    tokens: &Arc<TokenSource>,
) -> Result<Value, RpcError> {
    match method {
        "connector.deviceSettings.apply" => {
            let settings = params.get("settings").cloned().unwrap_or(Value::Null);
            shared
                .update_device_settings(settings)
                .map_err(RpcError::from_connector)?;
            Ok(json!({ "applied": true }))
        }
        "fs.uploadPreparedDownload" => {
            let transfer_id = params.get("transferId").cloned().unwrap_or(Value::Null);
            let server_url = config.server_url.clone();
            let tokens = tokens.clone();
            let upload_params = params.clone();
            tokio::spawn(async move {
                if let Err(error) =
                    upload_prepared_download(&server_url, &tokens, &upload_params).await
                {
                    tracing::warn!(%error, "prepared download upload failed");
                }
            });
            Ok(json!({"transferId": transfer_id, "uploadStarted": true}))
        }
        method if local::LOCAL_METHODS.contains(&method) => local::dispatch(method, params)
            .await
            .map_err(RpcError::from_connector),
        method => runtime
            .dispatch(method, params)
            .await
            .map_err(RpcError::from),
    }
}

async fn upload_prepared_download(
    server_url: &str,
    tokens: &Arc<TokenSource>,
    params: &Value,
) -> Result<(), ConnectorError> {
    let path = local::prepared_download_path(params)?;
    let upload_url = params
        .get("uploadUrl")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ConnectorError::Invalid("uploadUrl is required".to_string()))?;
    let token = params
        .get("token")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ConnectorError::Invalid("token is required".to_string()))?;
    // Query tokens travel in the URL; the shared client applies the base path
    // from `serverUrl` and keeps the full exchange under one timeout.
    let upload_path = if upload_url.starts_with('/') {
        format!("{upload_url}?token={token}")
    } else {
        format!("/{upload_url}?token={token}")
    };
    let access_token = tokens
        .token(false)
        .await
        .map_err(|error| ConnectorError::Invalid(error.to_string()))?;
    let body = tokio::fs::read(&path).await?;
    let (status, _text) = tokens
        .http()
        .put_bytes(
            server_url,
            &upload_path,
            &format!("Bearer {access_token}"),
            "application/octet-stream",
            &body,
            Duration::from_secs(300),
        )
        .await
        .map_err(|error| ConnectorError::Invalid(error.to_string()))?;
    if !(200..300).contains(&status) {
        return Err(ConnectorError::Invalid(format!(
            "prepared download upload returned HTTP {status}"
        )));
    }
    Ok(())
}

const MAX_CONCURRENT_RPC: usize = 16;
const OUTBOUND_CAPACITY: usize = 256;
type SessionLocks = Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>;

fn is_priority_request(method: &str) -> bool {
    matches!(method, "session.interrupt" | "interaction.respond")
}

fn is_session_write(method: &str) -> bool {
    matches!(
        method,
        "session.create"
            | "session.send_message"
            | "session.steer"
            | "session.selections.update"
            | "session.close"
    )
}

fn session_lock_key(method: &str, params: &Value) -> Option<String> {
    if !is_session_write(method) {
        return None;
    }
    let runtime = params
        .get("runtime")
        .or_else(|| params.get("runtimeType"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let runtime_id = params
        .get("runtimeId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(runtime);
    let session = params
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or("");
    Some(format!("{runtime_id}\u{0}{session}"))
}

async fn release_session_lock(locks: &SessionLocks, key: Option<String>) {
    let Some(key) = key else {
        return;
    };
    let mut map = locks.lock().await;
    let removable = map
        .get(&key)
        .is_some_and(|lock| Arc::strong_count(lock) == 1);
    if removable {
        map.remove(&key);
    }
}

fn response_for(id: &str, result: Result<Value, RpcError>) -> Value {
    match result {
        Ok(value) => json!({
            "type": "response",
            "id": id,
            "ok": true,
            "result": value,
        }),
        Err(error) => json!({
            "type": "response",
            "id": id,
            "ok": false,
            "error": { "code": error.code, "message": error.message },
        }),
    }
}

/// Runs the authenticated backend transport, reconnecting until a fatal error
/// or process shutdown.
pub async fn run_backend(config: ConnectorConfig, shared: Arc<ConnectorShared>) -> BackendExit {
    let runtime = Arc::new(RuntimeManager::new());
    runtime.set_connector_id(&config.connector_id).await;
    runtime.set_state_dir(connector_sidecar_dir(&config)).await;
    match open_operations_state(&config) {
        Ok(state) => {
            runtime.set_operations_store(Arc::new(state)).await;
        }
        Err(error) => {
            shared.log(
                "warn",
                &format!("runtime operations state unavailable: {error}"),
                None,
            );
        }
    }
    let archive_sync = runtime.clone().start_archive_sync().await;
    shared.log("info", "native runtime manager ready", None);
    let usage = match open_usage_state(&config) {
        Ok(state) => {
            let usage = Arc::new(UsageSync::new(Arc::new(state)));
            usage.start().await;
            Some(usage)
        }
        Err(error) => {
            shared.log(
                "warn",
                &format!("usage state database unavailable: {error}"),
                None,
            );
            None
        }
    };
    let tokens = TokenSource::new(
        &config.server_url,
        &config.connector_id,
        &config.connector_token,
    );
    runtime
        .set_attachment_source(
            config.server_url.clone(),
            tokens.clone(),
            connector_sidecar_dir(&config).join("attachments"),
        )
        .await;
    let delivery = match open_delivery_state(&config) {
        Ok(state) => {
            let delivery = Delivery::new(Arc::new(state), tokens.clone());
            delivery.start().await;
            Some(delivery)
        }
        Err(error) => {
            shared.log(
                "warn",
                &format!("ingest delivery state unavailable: {error}"),
                None,
            );
            None
        }
    };
    let reporter = match &delivery {
        Some(delivery) => IngestReporter::with_delivery(tokens.clone(), delivery.clone()),
        None => IngestReporter::new(tokens.clone()),
    };
    runtime.set_reporter(reporter.clone()).await;
    if let Some(usage) = &usage {
        usage.set_reporter(reporter).await;
    }
    let exit = run_backend_loop(
        &config,
        &shared,
        &runtime,
        usage.clone(),
        tokens,
        delivery.clone(),
    )
    .await;
    if let Some(usage) = &usage {
        usage.stop().await;
    }
    if let Some(delivery) = &delivery {
        delivery.stop().await;
    }
    archive_sync.abort();
    runtime.stop_all().await;
    exit
}

/// Connector sidecar state directory (session maps, etc.), derived from the
/// connector config's `statePath` parent, matching the desktop layout default.
fn connector_sidecar_dir(config: &ConnectorConfig) -> std::path::PathBuf {
    if let Some(state_path) = config
        .state_path
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        if let Some(parent) = std::path::Path::new(state_path).parent() {
            if !parent.as_os_str().is_empty() {
                return parent.to_path_buf();
            }
        }
    }
    crate::runtime::expand_home("~/.agentary/desktop/connector")
}

/// The usage queue lives next to the connector config (`statePath` parent) as
/// `usage/<sha256(serverUrl, connectorId)>.sqlite3`, matching the Python
/// connector layout so existing pending records survive the migration.
fn open_usage_state(config: &ConnectorConfig) -> Result<StateStore, ConnectorError> {
    let base = state_base_dir(config);
    let scope = usage_scope(&config.server_url, &config.connector_id);
    let path = base.join("usage").join(format!("{scope}.sqlite3"));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    StateStore::open(&path)
}

/// Pending ingest notifications survive a reconnect or process restart under
/// the same state directory layout as usage, scoped by server + connector.
fn open_delivery_state(config: &ConnectorConfig) -> Result<StateStore, ConnectorError> {
    let base = state_base_dir(config);
    let scope = usage_scope(&config.server_url, &config.connector_id);
    let path = base.join("ingest").join(format!("{scope}.sqlite3"));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    StateStore::open(&path)
}

/// Deduplication ledger for ordinary send / steer operations, scoped by the
/// same server+connector hash as usage and ingest state.
fn open_operations_state(config: &ConnectorConfig) -> Result<StateStore, ConnectorError> {
    let base = state_base_dir(config);
    let scope = usage_scope(&config.server_url, &config.connector_id);
    let path = base.join("operations").join(format!("{scope}.sqlite3"));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    StateStore::open(&path)
}

fn state_base_dir(config: &ConnectorConfig) -> std::path::PathBuf {
    config
        .state_path
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .map(|value| {
            let path = std::path::PathBuf::from(value);
            path.parent()
                .map(std::path::Path::to_path_buf)
                .unwrap_or_else(|| std::path::PathBuf::from("."))
        })
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from("."))
                .join(".agentary")
        })
}

fn usage_scope(server_url: &str, connector_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let payload = format!(
        "[{},{}]",
        crate::usage::record::json_string_ascii(server_url.trim_end_matches('/')),
        crate::usage::record::json_string_ascii(connector_id)
    );
    let digest = Sha256::digest(payload.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

async fn run_backend_loop(
    config: &ConnectorConfig,
    shared: &Arc<ConnectorShared>,
    runtime: &Arc<RuntimeManager>,
    _usage: Option<Arc<UsageSync>>,
    tokens: Arc<TokenSource>,
    delivery: Option<Arc<Delivery>>,
) -> BackendExit {
    loop {
        match run_once(config, shared, runtime, tokens.clone(), delivery.clone()).await {
            Ok(()) => {
                shared.log("info", "connector connection closed; reconnecting", None);
            }
            Err(BackendError::AuthFailed(message)) => {
                shared.log("error", "connector authentication failed", None);
                return BackendExit::AuthFailed(message);
            }
            Err(BackendError::Transient(message)) => {
                shared.log(
                    "warn",
                    &format!("connector backend connection failed: {message}"),
                    None,
                );
            }
        }
        let delay = config.reconnect_seconds.max(0.05);
        tokio::time::sleep(Duration::from_secs_f64(delay)).await;
    }
}

fn protocol_capabilities(discovery: &Value, revision: u64) -> Value {
    const MAP: &[(&str, &str)] = &[
        ("modelCatalog", "catalog.model"),
        ("modelCatalog", "catalog.effort"),
        ("permissionCatalog", "catalog.permission"),
        ("startTurn", "session.send_message"),
        ("steerTurn", "session.steer"),
        ("interruptTurn", "session.interrupt"),
        ("commands", "session.commands"),
        ("interactions", "session.interaction.approval"),
        ("attachments", "runtime.attachment"),
    ];
    let mut capabilities = Vec::new();
    if let Some(runtimes) = discovery.get("runtimeTypes").and_then(Value::as_array) {
        for item in runtimes {
            let Some(runtime_id) = item.get("runtimeType").and_then(Value::as_str) else {
                continue;
            };
            let raw = item
                .get("capabilities")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let available = item.get("available").and_then(Value::as_bool) == Some(true);
            for (inventory_key, protocol_id) in MAP {
                if raw.get(*inventory_key).is_none() {
                    continue;
                }
                let supported = raw.get(*inventory_key).and_then(Value::as_bool) == Some(true);
                capabilities.push(json!({
                    "capabilityId": protocol_id,
                    "scope": "runtime",
                    "runtime": runtime_id,
                    "supported": supported,
                    "available": supported && available,
                    "allowed": true,
                }));
            }
            if item
                .get("configSchema")
                .is_some_and(|value| !value.is_null())
            {
                capabilities.push(json!({
                    "capabilityId": "runtime.config",
                    "scope": "runtime",
                    "runtime": runtime_id,
                    "supported": true,
                    "available": available,
                    "allowed": true,
                }));
            }
        }
    }
    json!({"revision": revision, "capabilities": capabilities})
}

async fn run_connection(
    websocket: tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    config: &ConnectorConfig,
    shared: &Arc<ConnectorShared>,
    runtime: &Arc<RuntimeManager>,
    tokens: &Arc<TokenSource>,
) -> Result<(), BackendError> {
    // Publish protocol capability inventory in the background so discovery
    // probing never delays the first RPC on this connection.
    {
        let runtime = runtime.clone();
        tokio::spawn(async move {
            let Some(reporter) = runtime.reporter().await else {
                return;
            };
            let discovery = runtime.discover().await;
            let revision = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_millis() as u64)
                .unwrap_or(1);
            let payload = protocol_capabilities(&discovery, revision);
            if let Err(error) = reporter
                .notify("protocol.capabilitiesUpdated", payload)
                .await
            {
                tracing::warn!(%error, "protocol capability report failed");
            }
        });
    }
    let (mut write, mut read) = websocket.split();
    let (outgoing, mut outgoing_rx) = mpsc::channel::<Message>(OUTBOUND_CAPACITY);
    let pong_outgoing = outgoing.clone();
    let heartbeat_seconds = config.heartbeat_seconds.max(0.2);
    let writer = tokio::spawn(async move {
        let mut heartbeat = tokio::time::interval(Duration::from_secs_f64(heartbeat_seconds));
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let message = tokio::select! {
                _ = heartbeat.tick() => Message::Text(json!({
                    "type": "notification",
                    "method": "connector.heartbeat",
                    "params": {},
                }).to_string().into()),
                incoming = outgoing_rx.recv() => {
                    let Some(message) = incoming else {
                        return Err(BackendError::Transient(
                            "connector websocket writer stopped".to_string(),
                        ));
                    };
                    message
                }
            };
            tokio::time::timeout(Duration::from_secs(30), write.send(message))
                .await
                .map_err(|_| BackendError::Transient("websocket write timed out".to_string()))?
                .map_err(|error| BackendError::Transient(error.to_string()))?;
        }
    });
    let (requests_tx, mut requests_rx) = mpsc::channel::<Value>(OUTBOUND_CAPACITY);
    let reader = tokio::spawn(async move {
        loop {
            let Some(incoming) = read.next().await else {
                return Err(BackendError::Transient(
                    "backend websocket ended".to_string(),
                ));
            };
            let message = incoming.map_err(|error| BackendError::Transient(error.to_string()))?;
            match message {
                Message::Text(text) => {
                    let Ok(value) = serde_json::from_str::<Value>(text.as_str()) else {
                        continue;
                    };
                    if value.get("type").and_then(Value::as_str) != Some("request") {
                        continue;
                    }
                    if value.get("id").and_then(Value::as_str).is_none() {
                        continue;
                    }
                    requests_tx.send(value).await.map_err(|_| {
                        BackendError::Transient("connector RPC dispatcher stopped".to_string())
                    })?;
                }
                Message::Ping(payload) => {
                    pong_outgoing
                        .send(Message::Pong(payload))
                        .await
                        .map_err(|_| {
                            BackendError::Transient(
                                "connector websocket writer stopped".to_string(),
                            )
                        })?;
                }
                Message::Close(frame) => {
                    if let Some(frame) = frame {
                        let code = u16::from(frame.code);
                        let reason = frame.reason.as_str().to_ascii_lowercase();
                        let auth_close = code == 4001
                            && reason.contains("connector")
                            && ["invalid", "revok", "delet", "credential"]
                                .iter()
                                .any(|marker| reason.contains(marker));
                        if auth_close {
                            return Err(BackendError::AuthFailed(format!(
                                "connector credential no longer valid: {reason}"
                            )));
                        }
                        return Err(BackendError::Transient(format!(
                            "backend websocket closed code={code} reason={reason}"
                        )));
                    }
                    return Err(BackendError::Transient(
                        "backend websocket closed".to_string(),
                    ));
                }
                _ => {}
            }
        }
    });
    let concurrency = Arc::new(Semaphore::new(MAX_CONCURRENT_RPC));
    let session_locks: SessionLocks = Arc::new(Mutex::new(HashMap::new()));
    let mut tasks = JoinSet::new();
    let mut writer = writer;
    let mut reader = reader;
    let mut requests_open = true;
    let result = loop {
        while tasks.try_join_next().is_some() {}
        tokio::select! {
            incoming = requests_rx.recv(), if requests_open => {
                let Some(request) = incoming else {
                    requests_open = false;
                    continue;
                };
                let id = request
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let method = request
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let params = request.get("params").cloned().unwrap_or(Value::Null);
                tracing::debug!(method = %method, session = ?params.get("sessionId"), "connector rpc request");
                let shared = shared.clone();
                let runtime = runtime.clone();
                let tokens = tokens.clone();
                let config = config.clone();
                let concurrency = concurrency.clone();
                let session_locks = session_locks.clone();
                let outgoing = outgoing.clone();
                tasks.spawn(async move {
                    let session_key = session_lock_key(&method, &params);
                    let lock = match session_key.as_ref() {
                        Some(key) => {
                            let existing = {
                                let mut locks = session_locks.lock().await;
                                locks
                                    .entry(key.clone())
                                    .or_insert_with(|| Arc::new(Mutex::new(())))
                                    .clone()
                            };
                            Some(existing.lock_owned().await)
                        }
                        None => None,
                    };
                    let _permit = if is_priority_request(&method) {
                        None
                    } else {
                        match concurrency.acquire_owned().await {
                            Ok(permit) => Some(permit),
                            Err(_) => {
                                drop(lock);
                                release_session_lock(&session_locks, session_key).await;
                                return;
                            }
                        }
                    };
                    let result =
                        dispatch_request(&method, &params, &shared, &runtime, &config, &tokens)
                            .await;
                    if let Err(error) = &result {
                        tracing::debug!(method = %method, code = %error.code, message = %error.message, "connector rpc failed");
                    }
                    drop(_permit);
                    drop(lock);
                    release_session_lock(&session_locks, session_key).await;
                    let response = response_for(&id, result);
                    let _ = outgoing
                        .send(Message::Text(response.to_string().into()))
                        .await;
                });
            }
            finished = &mut writer => {
                break match finished {
                    Ok(result) => result,
                    Err(_) => Err(BackendError::Transient("connector websocket writer stopped".to_string())),
                };
            }
            finished = &mut reader => {
                break match finished {
                    Ok(result) => result,
                    Err(_) => Err(BackendError::Transient("connector websocket reader stopped".to_string())),
                };
            }
        }
    };
    reader.abort();
    writer.abort();
    tasks.abort_all();
    result
}

async fn run_once(
    config: &ConnectorConfig,
    shared: &Arc<ConnectorShared>,
    runtime: &Arc<RuntimeManager>,
    tokens: Arc<TokenSource>,
    delivery: Option<Arc<Delivery>>,
) -> Result<(), BackendError> {
    let access_token = authenticate(&tokens).await?;
    if let Some(delivery) = &delivery {
        delivery.wake();
    }
    let ws_url = websocket_url(&config.server_url)
        .map_err(|error| BackendError::Transient(error.to_string()))?;
    ensure_crypto_provider();
    let mut request = ws_url
        .as_str()
        .into_client_request()
        .map_err(|error| BackendError::Transient(format!("invalid websocket request: {error}")))?;
    request.headers_mut().insert(
        "authorization",
        HeaderValue::from_str(&format!("Bearer {access_token}"))
            .map_err(|error| BackendError::Transient(error.to_string()))?,
    );
    request
        .headers_mut()
        .insert("x-device-os", HeaderValue::from_static(device_os()));
    let (websocket, _response) =
        tokio_tungstenite::connect_async(request)
            .await
            .map_err(|error| match &error {
                tokio_tungstenite::tungstenite::Error::Http(response)
                    if matches!(response.status().as_u16(), 401 | 403) =>
                {
                    BackendError::AuthFailed(format!(
                        "connector websocket rejected with HTTP {}",
                        response.status().as_u16()
                    ))
                }
                other => BackendError::Transient(other.to_string()),
            })?;
    shared.log("info", "connector connected to backend websocket", None);
    run_connection(websocket, config, shared, runtime, &tokens).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_methods_and_session_write_keys_are_classified() {
        assert!(is_priority_request("session.interrupt"));
        assert!(is_priority_request("interaction.respond"));
        assert!(!is_priority_request("session.send_message"));
        assert!(!is_priority_request("runtime.discover"));
        let params = json!({"runtime": "dsh", "runtimeId": "dsh", "sessionId": "s1"});
        assert_eq!(
            session_lock_key("session.send_message", &params).as_deref(),
            Some("dsh\u{0}s1")
        );
        assert!(session_lock_key("session.state", &params).is_none());
        assert_ne!(
            session_lock_key("session.send_message", &params),
            session_lock_key(
                "session.send_message",
                &json!({"runtime": "dsh", "runtimeId": "dsh", "sessionId": "s2"})
            )
        );
    }

    #[tokio::test]
    async fn concurrent_requests_are_bounded_by_the_semaphore() {
        let semaphore = Arc::new(Semaphore::new(1));
        let permit = semaphore.clone().acquire_owned().await.unwrap();
        let waiting = {
            let semaphore = semaphore.clone();
            tokio::spawn(async move { semaphore.acquire_owned().await.is_ok() })
        };
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        drop(permit);
        assert!(waiting.await.unwrap());
    }

    #[tokio::test]
    async fn session_lock_serializes_same_session_and_releases_on_drop() {
        let locks: SessionLocks = Arc::new(Mutex::new(HashMap::new()));
        let params = json!({"runtime": "dsh", "runtimeId": "dsh", "sessionId": "s1"});
        let key = session_lock_key("session.send_message", &params).unwrap();
        let lock = {
            let mut map = locks.lock().await;
            map.entry(key.clone())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let first = lock.clone().lock_owned().await;
        let second = {
            let lock = lock.clone();
            tokio::spawn(async move {
                let _guard = lock.lock_owned().await;
                true
            })
        };
        drop(lock);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!second.is_finished());
        drop(first);
        assert!(second.await.unwrap());
        release_session_lock(&locks, Some(key)).await;
        assert!(locks.lock().await.is_empty());
    }
}
