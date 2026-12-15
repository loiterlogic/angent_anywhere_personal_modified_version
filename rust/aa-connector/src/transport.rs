//! Authenticated connector transport to the Server (HTTP auth + WebSocket JSON-RPC).

use crate::config::ConnectorConfig;
use crate::control::ConnectorShared;
use crate::error::ConnectorError;
use crate::worker::{Worker, WorkerConfig, WorkerError};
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
    fn unsupported(method: &str) -> Self {
        Self {
            code: "unsupported_method".to_string(),
            message: format!("Rust connector does not implement {method} yet"),
        }
    }

    fn from_worker(error: WorkerError) -> Self {
        match error {
            WorkerError::Remote { code, message } => Self { code, message },
            other => Self {
                code: "runtime_unavailable".to_string(),
                message: other.to_string(),
            },
        }
    }
}

fn worker_config_for(config: &ConnectorConfig) -> Option<WorkerConfig> {
    WorkerConfig::resolve(config.worker.as_ref())
}

fn worker_env(
    config: &ConnectorConfig,
    config_path: Option<&std::path::Path>,
) -> std::collections::HashMap<String, String> {
    let mut env = std::collections::HashMap::new();
    if let Some(path) = config_path {
        env.insert(
            "AGENT_CONNECTOR_CONFIG".to_string(),
            path.display().to_string(),
        );
    }
    if let Some(state_path) = &config.state_path {
        if let Some(parent) = std::path::Path::new(state_path).parent() {
            env.insert(
                "AGENT_CONNECTOR_DATA_DIR".to_string(),
                parent.display().to_string(),
            );
        }
    }
    env
}

async fn dispatch_request(
    method: &str,
    params: &Value,
    shared: &Arc<ConnectorShared>,
    worker: Option<&Arc<Worker>>,
) -> Result<Value, RpcError> {
    match method {
        "runtime.discover" if worker.is_none() => Ok(json!({ "runtimeTypes": [], "features": [] })),
        "connector.deviceSettings.apply" => {
            let settings = params.get("settings").cloned().unwrap_or(Value::Null);
            shared
                .update_device_settings(settings)
                .map_err(|error| RpcError {
                    code: "connector_error".to_string(),
                    message: error.to_string(),
                })?;
            Ok(json!({ "applied": true }))
        }
        method => match worker {
            Some(worker) => worker
                .request(
                    "runtime.call",
                    json!({ "method": method, "params": params }),
                )
                .await
                .map_err(RpcError::from_worker),
            None => Err(RpcError::unsupported(method)),
        },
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
    let worker = match worker_config_for(&config) {
        Some(mut worker_config) => {
            // The worker runs with the same connector identity and state
            // location as this process.
            let config_path = shared.config_path().to_path_buf();
            worker_config.env.retain(|key, _| {
                !matches!(
                    key.as_str(),
                    "AGENT_CONNECTOR_CONFIG" | "AGENT_CONNECTOR_DATA_DIR"
                )
            });
            worker_config
                .env
                .extend(worker_env(&config, Some(config_path.as_path())));
            match Worker::spawn(&worker_config).await {
                Ok(worker) => {
                    shared.log("info", "runtime worker started", None);
                    Some(worker)
                }
                Err(error) => {
                    shared.log(
                        "error",
                        &format!("runtime worker failed to start: {error}"),
                        None,
                    );
                    return BackendExit::Fatal(format!("runtime worker failed to start: {error}"));
                }
            }
        }
        None => None,
    };
    let result = run_backend_loop(&config, &shared, worker.as_ref()).await;
    if let Some(worker) = worker.as_ref() {
        let _ = worker.shutdown().await;
    }
    result
}

async fn run_backend_loop(
    config: &ConnectorConfig,
    shared: &Arc<ConnectorShared>,
    worker: Option<&Arc<Worker>>,
) -> BackendExit {
    loop {
        match run_once(config, shared, worker).await {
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

async fn run_once(
    config: &ConnectorConfig,
    shared: &Arc<ConnectorShared>,
    worker: Option<&Arc<Worker>>,
) -> Result<(), BackendError> {
    let access_token = authenticate(config).await?;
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
    if let Some(worker) = worker {
        // A fresh server connection means event runtimes recover their feeds.
        if let Err(error) = worker.request("sync.reconnect", json!({})).await {
            shared.log(
                "warn",
                &format!("runtime reconnect notification failed: {error}"),
                None,
            );
        }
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
                            dispatch_request(method, &params, shared, worker).await,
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
