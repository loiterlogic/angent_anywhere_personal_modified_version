//! HTTP ingest reporter used by native runtime adapters and the DSH sync service.

use crate::error::ConnectorError;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::RwLock;
use url::Url;

/// A rejected notification returned by the Server's ingest endpoint.
#[derive(Debug, Clone)]
pub struct IngestRejection {
    pub method: String,
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

impl IngestRejection {
    pub fn describe(&self) -> String {
        format!(
            "backend ingest rejected {} method={} code={}: {}",
            if self.retryable {
                "retryable"
            } else {
                "notification"
            },
            self.method,
            self.code,
            self.message
        )
    }
}

#[derive(Debug, Clone)]
pub enum IngestError {
    /// The Server could not be reached or answered with 5xx; safe to retry.
    Unavailable(String),
    /// The request reached the Server but the body was refused.
    Rejected(String),
    /// The Server answered 2xx but listed notifications as rejected.
    NotificationRejected {
        retryable: bool,
        first: IngestRejection,
        count: usize,
    },
    /// Other protocol/usage error.
    Failed(String),
}

impl std::fmt::Display for IngestError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(message) | Self::Rejected(message) | Self::Failed(message) => {
                formatter.write_str(message)
            }
            Self::NotificationRejected {
                first,
                count,
                retryable,
            } => write!(
                formatter,
                "backend ingest rejected {count} notification(s); {}",
                first.describe()
            )
            .and_then(|_| {
                if *retryable {
                    formatter.write_str(" (retryable)")
                } else {
                    Ok(())
                }
            }),
        }
    }
}

/// Failure of a connector access-token refresh.
#[derive(Debug, Clone)]
pub enum TokenError {
    /// The stored connector credential was rejected; retrying cannot help.
    Unauthorized(String),
    /// The Server could not be reached or answered with a non-success status.
    Unavailable(String),
}

/// Refresh the access token this far before it expires.
const TOKEN_REFRESH_SKEW_SECONDS: i64 = 60;
/// Fallback lifetime when a token carries no readable expiry.
const TOKEN_FALLBACK_TTL_SECONDS: i64 = 300;

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs() as i64)
        .unwrap_or(0)
}

/// `aa-server` issues `connector_id.expires_at.signature`; the middle field is
/// the Unix expiry, so a cached token can be reused without a second auth call.
fn token_expiry(token: &str) -> Option<i64> {
    token.split('.').nth(1)?.parse::<i64>().ok()
}

/// Owns the connector credential and hands out access tokens that are still
/// valid. Long-lived WebSocket connections outlive one 900 s token, so every
/// HTTP call goes through here instead of capturing a token at connect time.
pub struct TokenSource {
    server_url: String,
    connector_id: String,
    connector_token: String,
    cached: RwLock<Option<(String, i64)>>,
}

impl TokenSource {
    pub fn new(
        server_url: impl Into<String>,
        connector_id: impl Into<String>,
        connector_token: impl Into<String>,
    ) -> Arc<Self> {
        Arc::new(Self {
            server_url: server_url.into(),
            connector_id: connector_id.into(),
            connector_token: connector_token.into(),
            cached: RwLock::new(None),
        })
    }

    /// The cached token, refreshed when it is missing, forced, or near expiry.
    pub async fn token(&self, force: bool) -> Result<String, TokenError> {
        if !force {
            if let Some((token, expires_at)) = self.cached.read().await.clone() {
                if expires_at - TOKEN_REFRESH_SKEW_SECONDS > now_seconds() {
                    return Ok(token);
                }
            }
        }
        let authorization = format!("Connector {}:{}", self.connector_id, self.connector_token);
        let (status, text) = http_post(
            &self.server_url,
            "/api/v2/connector/auth",
            &authorization,
            &[],
            Duration::from_secs(30),
        )
        .await
        .map_err(|error| TokenError::Unavailable(error.to_string()))?;
        if status == 401 || status == 403 {
            return Err(TokenError::Unauthorized(
                "invalid connector credential".to_string(),
            ));
        }
        if !(200..300).contains(&status) {
            return Err(TokenError::Unavailable(format!(
                "connector authentication returned HTTP {status}"
            )));
        }
        let value: Value = serde_json::from_str(&text)
            .map_err(|error| TokenError::Unavailable(format!("invalid auth response: {error}")))?;
        let token = value
            .get("accessToken")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                TokenError::Unavailable("auth response missing accessToken".to_string())
            })?
            .to_string();
        let expires_at =
            token_expiry(&token).unwrap_or_else(|| now_seconds() + TOKEN_FALLBACK_TTL_SECONDS);
        *self.cached.write().await = Some((token.clone(), expires_at));
        Ok(token)
    }
}

impl std::fmt::Display for TokenError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unauthorized(message) | Self::Unavailable(message) => {
                formatter.write_str(message)
            }
        }
    }
}

fn token_error(error: TokenError) -> IngestError {
    match error {
        TokenError::Unauthorized(message) => IngestError::Rejected(message),
        TokenError::Unavailable(message) => IngestError::Unavailable(message),
    }
}

#[derive(Clone)]
pub struct IngestReporter {
    tokens: Arc<TokenSource>,
}

trait IoStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> IoStream for T {}

#[allow(deprecated)]
fn ensure_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

pub(crate) fn host_header(url: &Url) -> String {
    match (url.host_str(), url.port()) {
        (Some(host), Some(port)) if Some(port) != url.port_or_known_default() => {
            format!("{host}:{port}")
        }
        (Some(host), _) => host.to_string(),
        _ => "localhost".to_string(),
    }
}

impl IngestReporter {
    pub fn new(tokens: Arc<TokenSource>) -> Self {
        Self { tokens }
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<(), ConnectorError> {
        self.notify_many(&[json!({"method": method, "params": params})])
            .await
    }

    pub async fn notify_many(&self, notifications: &[Value]) -> Result<(), ConnectorError> {
        match self
            .post_notifications(notifications, Duration::from_secs(30))
            .await
        {
            Ok(()) => Ok(()),
            Err(error) => Err(ConnectorError::Invalid(error.to_string())),
        }
    }

    /// POST one ingest batch, returning the Server's response semantics.
    pub async fn post_notifications(
        &self,
        notifications: &[Value],
        timeout: Duration,
    ) -> Result<(), IngestError> {
        let body = json!({"notifications": notifications});
        let (status, text) = self
            .post_json("/api/v2/connector/ingest", &body, timeout)
            .await?;
        if status == 413 {
            return Err(IngestError::Rejected(
                "backend ingest returned HTTP 413 (body too large)".to_string(),
            ));
        }
        if status >= 500 || status == 0 {
            return Err(IngestError::Unavailable(format!(
                "backend ingest returned HTTP {status}"
            )));
        }
        if !(200..300).contains(&status) {
            return Err(IngestError::Rejected(format!(
                "backend ingest returned HTTP {status}: {}",
                text.chars().take(300).collect::<String>()
            )));
        }
        let payload: Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(_) => return Ok(()),
        };
        let rejected = payload
            .get("rejected")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if rejected.is_empty() {
            return Ok(());
        }
        let first = rejected
            .first()
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let entry = IngestRejection {
            method: first
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string(),
            code: first
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("notification_rejected")
                .to_string(),
            message: first
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("backend rejected connector notification")
                .to_string(),
            retryable: first
                .get("retryable")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        };
        let retryable = rejected.iter().all(|item| {
            item.get("retryable")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        });
        Err(IngestError::NotificationRejected {
            retryable,
            first: entry,
            count: rejected.len(),
        })
    }

    /// POST a pre-encoded JSON body to an API path, returning `(status, body)`.
    pub async fn post_json(
        &self,
        path: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<(u16, String), IngestError> {
        let bytes = serde_json::to_vec(body)
            .map_err(|error| IngestError::Failed(format!("serialize ingest body: {error}")))?;
        self.post_bytes(path, &bytes, timeout).await
    }

    /// POST raw JSON bytes, refreshing the access token once when the Server
    /// answers 401. A long-lived connection outlives one token, so a captured
    /// token would otherwise turn every later upload into a permanent failure.
    pub async fn post_bytes(
        &self,
        path: &str,
        body: &[u8],
        timeout: Duration,
    ) -> Result<(u16, String), IngestError> {
        let token = self.tokens.token(false).await.map_err(token_error)?;
        let (status, text) = http_post(
            &self.tokens.server_url,
            path,
            &format!("Bearer {token}"),
            body,
            timeout,
        )
        .await?;
        if status != 401 {
            return Ok((status, text));
        }
        let token = self.tokens.token(true).await.map_err(token_error)?;
        http_post(
            &self.tokens.server_url,
            path,
            &format!("Bearer {token}"),
            body,
            timeout,
        )
        .await
    }
}

/// One HTTP/1.1 POST with `Connection: close`, returning `(status, body)`.
async fn http_post(
    server_url: &str,
    path: &str,
    authorization: &str,
    body: &[u8],
    timeout: Duration,
) -> Result<(u16, String), IngestError> {
    let mut url = Url::parse(server_url)
        .map_err(|error| IngestError::Failed(format!("invalid server URL: {error}")))?;
    let base = url.path().trim_end_matches('/');
    let full_path = if base.is_empty() || base == "/" {
        path.to_string()
    } else {
        format!("{base}/{path}")
    };
    url.set_path(&full_path);
    url.set_query(None);
    let host = url
        .host_str()
        .ok_or_else(|| IngestError::Failed("server URL has no host".to_string()))?
        .to_string();
    let port = url
        .port_or_known_default()
        .unwrap_or(if url.scheme() == "https" { 443 } else { 80 });
    let tcp = TcpStream::connect((host.as_str(), port))
        .await
        .map_err(|error| IngestError::Unavailable(format!("connect backend: {error}")))?;
    let stream: Box<dyn IoStream> = if url.scheme() == "https" {
        ensure_crypto_provider();
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[allow(deprecated)]
        let config = rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
        let server_name = rustls::pki_types::ServerName::try_from(host.clone())
            .map_err(|error| IngestError::Failed(format!("invalid TLS host: {error}")))?;
        Box::new(
            connector
                .connect(server_name, tcp)
                .await
                .map_err(|error| IngestError::Unavailable(format!("tls handshake: {error}")))?,
        )
    } else {
        Box::new(tcp)
    };
    let request = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nAccept: application/json\r\nContent-Type: application/json\r\nAuthorization: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        url.path(),
        host_header(&url),
        authorization,
        body.len()
    );
    let exchange = async move {
        let mut stream = stream;
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|error| IngestError::Unavailable(format!("write request: {error}")))?;
        stream
            .write_all(body)
            .await
            .map_err(|error| IngestError::Unavailable(format!("write body: {error}")))?;
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .await
            .map_err(|error| IngestError::Unavailable(format!("read response: {error}")))?;
        Ok::<Vec<u8>, IngestError>(response)
    };
    let response = tokio::time::timeout(timeout, exchange)
        .await
        .map_err(|_| IngestError::Unavailable("ingest request timed out".to_string()))??;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_expiry_reads_the_middle_field() {
        assert_eq!(token_expiry("conn_1.1797507599.sig"), Some(1_797_507_599));
        assert_eq!(token_expiry("opaque-token"), None);
    }

    #[tokio::test]
    async fn token_source_refreshes_when_forced() {
        let source = TokenSource::new("http://127.0.0.1:1", "conn_1", "token");
        assert!(matches!(
            source.token(true).await,
            Err(TokenError::Unavailable(_))
        ));
    }
}
