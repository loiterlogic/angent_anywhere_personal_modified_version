//! Authenticated connector transport to the Server (HTTP auth + WebSocket JSON-RPC).

use crate::config::ConnectorConfig;
use crate::control::ConnectorShared;
use crate::error::ConnectorError;
use crate::ingest::IngestReporter;
use crate::local;
use crate::runtime::{RuntimeFailure, RuntimeManager};
use crate::state::StateStore;
use crate::usage::sync::UsageSync;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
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

trait IoStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> IoStream for T {}

#[allow(deprecated)]
fn ensure_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

#[allow(deprecated)]
fn tls_config(roots: rustls::RootCertStore) -> rustls::ClientConfig {
    rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth()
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

fn host_header(url: &Url) -> String {
    match (url.host_str(), url.port()) {
        (Some(host), Some(port)) if Some(port) != url.port_or_known_default() => {
            format!("{host}:{port}")
        }
        (Some(host), _) => host.to_string(),
        _ => "localhost".to_string(),
    }
}

async fn http_post_json(url: &Url, authorization: &str) -> Result<(u16, String), ConnectorError> {
    let host = url
        .host_str()
        .ok_or_else(|| ConnectorError::Invalid("server URL has no host".to_string()))?
        .to_string();
    let port = url
        .port_or_known_default()
        .unwrap_or(if url.scheme() == "https" { 443 } else { 80 });
    let tcp = TcpStream::connect((host.as_str(), port)).await?;
    let stream: Box<dyn IoStream> = if url.scheme() == "https" {
        ensure_crypto_provider();
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = tls_config(roots);
        let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
        let server_name = rustls::pki_types::ServerName::try_from(host.clone())
            .map_err(|error| ConnectorError::Invalid(format!("invalid TLS host: {error}")))?;
        let tls = connector.connect(server_name, tcp).await?;
        Box::new(tls)
    } else {
        Box::new(tcp)
    };
    let mut request = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\nAuthorization: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        url.path(),
        host_header(url),
        authorization,
    );
    if let Some(query) = url.query() {
        request = format!(
            "POST {}?{} HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\nAuthorization: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            url.path(),
            query,
            host_header(url),
            authorization,
        );
    }
    let exchange = async move {
        let mut stream = stream;
        stream.write_all(request.as_bytes()).await?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await?;
        Ok::<Vec<u8>, ConnectorError>(response)
    };
    let response = tokio::time::timeout(Duration::from_secs(30), exchange)
        .await
        .map_err(|_| ConnectorError::Invalid("authentication request timed out".to_string()))??;
    let text = String::from_utf8_lossy(&response);
    let (head, raw_body) = text
        .split_once("\r\n\r\n")
        .or_else(|| text.split_once("\n\n"))
        .unwrap_or((text.as_ref(), ""));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(0);
    let chunked = head
        .to_ascii_lowercase()
        .lines()
        .any(|line| line.starts_with("transfer-encoding:") && line.contains("chunked"));
    let body = if chunked {
        decode_chunked(raw_body)
    } else {
        raw_body.to_string()
    };
    Ok((status, body))
}

fn decode_chunked(input: &str) -> String {
    let mut output = String::new();
    let mut remaining = input;
    while let Some((size_line, rest)) = remaining.split_once("\r\n") {
        let size = usize::from_str_radix(size_line.trim().split(';').next().unwrap_or(""), 16)
            .unwrap_or(0);
        if size == 0 || rest.len() < size {
            break;
        }
        output.push_str(&rest[..size]);
        remaining = rest
            .get(size + 2..)
            .or_else(|| rest.get(size..))
            .unwrap_or("");
        if remaining.is_empty() {
            break;
        }
    }
    output
}

async fn authenticate(config: &ConnectorConfig) -> Result<String, BackendError> {
    let url = api_url(&config.server_url, "/connector/auth")
        .map_err(|error| BackendError::Transient(error.to_string()))?;
    let parsed = Url::parse(&url).map_err(|error| BackendError::Transient(error.to_string()))?;
    let authorization = format!(
        "Connector {}:{}",
        config.connector_id, config.connector_token
    );
    let (status, body) = http_post_json(&parsed, &authorization)
        .await
        .map_err(|error| BackendError::Transient(error.to_string()))?;
    if status == 401 || status == 403 {
        return Err(BackendError::AuthFailed(
            "invalid connector credential".to_string(),
        ));
    }
    if !(200..300).contains(&status) {
        return Err(BackendError::Transient(format!(
            "connector authentication returned HTTP {status}"
        )));
    }
    let value: Value = serde_json::from_str(&body)
        .map_err(|error| BackendError::Transient(format!("invalid auth response: {error}")))?;
    let token = value
        .get("accessToken")
        .and_then(Value::as_str)
        .ok_or_else(|| BackendError::Transient("auth response missing accessToken".to_string()))?;
    Ok(token.to_string())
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
    access_token: &str,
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
            let token = access_token.to_string();
            let upload_params = params.clone();
            tokio::spawn(async move {
                if let Err(error) =
                    upload_prepared_download(&server_url, &token, &upload_params).await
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
    access_token: &str,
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
    let mut url = Url::parse(server_url)
        .map_err(|error| ConnectorError::Invalid(format!("invalid server URL: {error}")))?;
    let base = url.path().trim_end_matches('/');
    let suffix = if upload_url.starts_with('/') {
        upload_url.to_string()
    } else {
        format!("/{upload_url}")
    };
    let full_path = if base.is_empty() || base == "/" {
        suffix
    } else {
        format!("{base}{suffix}")
    };
    url.set_path(&full_path);
    url.set_query(Some(&format!("token={}", token)));
    let body = std::fs::read(&path)?;
    let host = url
        .host_str()
        .ok_or_else(|| ConnectorError::Invalid("server URL has no host".to_string()))?;
    let port = url
        .port_or_known_default()
        .unwrap_or(if url.scheme() == "https" { 443 } else { 80 });
    let tcp = TcpStream::connect((host, port)).await?;
    let stream: Box<dyn IoStream> = if url.scheme() == "https" {
        ensure_crypto_provider();
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = tls_config(roots);
        let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
        let server_name = rustls::pki_types::ServerName::try_from(host.to_string())
            .map_err(|error| ConnectorError::Invalid(format!("invalid TLS host: {error}")))?;
        let tls = connector.connect(server_name, tcp).await?;
        Box::new(tls)
    } else {
        Box::new(tcp)
    };
    let request = format!(
        "PUT {}?token={} HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\nAuthorization: Bearer {}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        url.path(),
        token,
        host_header(&url),
        access_token,
        body.len()
    );
    let exchange = async move {
        let mut stream = stream;
        stream.write_all(request.as_bytes()).await?;
        stream.write_all(&body).await?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await?;
        Ok::<Vec<u8>, ConnectorError>(response)
    };
    let response = tokio::time::timeout(Duration::from_secs(300), exchange)
        .await
        .map_err(|_| ConnectorError::Invalid("prepared download upload timed out".to_string()))??;
    let text = String::from_utf8_lossy(&response);
    let status = text
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(0);
    if !(200..300).contains(&status) {
        return Err(ConnectorError::Invalid(format!(
            "prepared download upload returned HTTP {status}"
        )));
    }
    Ok(())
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
    runtime.start_local_services().await;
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
    let exit = run_backend_loop(&config, &shared, &runtime, usage.clone()).await;
    if let Some(usage) = &usage {
        usage.stop().await;
    }
    runtime.stop_all().await;
    exit
}

/// The usage queue lives next to the connector config (`statePath` parent) as
/// `usage/<sha256(serverUrl, connectorId)>.sqlite3`, matching the Python
/// connector layout so existing pending records survive the migration.
fn open_usage_state(config: &ConnectorConfig) -> Result<StateStore, ConnectorError> {
    let base = config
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
                .join(".agents-anywhere")
        });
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
    usage: Option<Arc<UsageSync>>,
) -> BackendExit {
    loop {
        match run_once(config, shared, runtime, usage.clone()).await {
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

async fn run_once(
    config: &ConnectorConfig,
    shared: &Arc<ConnectorShared>,
    runtime: &Arc<RuntimeManager>,
    usage: Option<Arc<UsageSync>>,
) -> Result<(), BackendError> {
    let access_token = authenticate(config).await?;
    runtime
        .set_reporter(IngestReporter::new(&config.server_url, &access_token))
        .await;
    // Usage collection shares the freshly authenticated reporter, so a re-auth
    // always uploads with a valid token.
    if let Some(usage) = &usage {
        usage
            .set_reporter(IngestReporter::new(&config.server_url, &access_token))
            .await;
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
    // Publish protocol capability inventory right after connecting, mirroring
    // the Python connector's `protocol.capabilitiesUpdated` notification.
    if let Some(reporter) = runtime.reporter().await {
        let discovery = runtime.discover().await;
        let revision = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(1);
        let payload = protocol_capabilities(&discovery, revision);
        let _ = reporter
            .notify("protocol.capabilitiesUpdated", payload)
            .await;
    }
    let (mut write, mut read) = websocket.split();
    let heartbeat_seconds = config.heartbeat_seconds.max(0.2);
    let mut heartbeat = tokio::time::interval(Duration::from_secs_f64(heartbeat_seconds));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                let notification = json!({
                    "type": "notification",
                    "method": "connector.heartbeat",
                    "params": {},
                });
                write
                    .send(Message::Text(notification.to_string().into()))
                    .await
                    .map_err(|error| BackendError::Transient(error.to_string()))?;
            }
            incoming = read.next() => {
                let Some(message) = incoming else {
                    return Err(BackendError::Transient("backend websocket ended".to_string()));
                };
                let message = message.map_err(|error| BackendError::Transient(error.to_string()))?;
                match message {
                    Message::Text(text) => {
                        let value: Value = match serde_json::from_str(text.as_str()) {
                            Ok(value) => value,
                            Err(_) => continue,
                        };
                        if value.get("type").and_then(Value::as_str) != Some("request") {
                            continue;
                        }
                        let id = match value.get("id").and_then(Value::as_str) {
                            Some(id) => id.to_string(),
                            None => continue,
                        };
                        let method = value.get("method").and_then(Value::as_str).unwrap_or("");
                        let params = value.get("params").cloned().unwrap_or(Value::Null);
                        let response = response_for(
                            &id,
                            dispatch_request(
                                method,
                                &params,
                                shared,
                                runtime,
                                config,
                                &access_token,
                            )
                            .await,
                        );
                        write
                            .send(Message::Text(response.to_string().into()))
                            .await
                            .map_err(|error| BackendError::Transient(error.to_string()))?;
                    }
                    Message::Ping(payload) => {
                        write
                            .send(Message::Pong(payload))
                            .await
                            .map_err(|error| BackendError::Transient(error.to_string()))?;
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
        }
    }
}
