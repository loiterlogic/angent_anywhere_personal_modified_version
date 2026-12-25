//! HTTP ingest reporter used by native runtime adapters and the DSH sync service.

use crate::error::ConnectorError;
use crate::http::{HttpClient, HttpError};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::RwLock;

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

/// One rejected notification from a batched ingest POST, with its position in
/// the submitted `notifications` array.
#[derive(Debug, Clone)]
pub struct BatchRejection {
    pub index: usize,
    pub rejection: IngestRejection,
}

/// Outcome of a batched ingest POST that the Server answered with 2xx.
#[derive(Debug, Clone, Default)]
pub struct BatchPostOutcome {
    pub rejected: Vec<BatchRejection>,
    /// The Server reported a rejection without an index, so every row in the
    /// batch must be treated as rejected.
    pub whole_batch_rejected: bool,
}

impl BatchPostOutcome {
    pub fn is_clean(&self) -> bool {
        self.rejected.is_empty()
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
    http: Arc<HttpClient>,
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
            http: HttpClient::new(),
        })
    }

    /// Shared pooled HTTP client bound to this Connector's credentials.
    pub fn http(&self) -> Arc<HttpClient> {
        self.http.clone()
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
            &self.http,
            &self.server_url,
            "/api/v2/connector/auth",
            &authorization,
            &[],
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
    delivery: Option<Arc<crate::delivery::Delivery>>,
}

#[allow(deprecated)]
pub(crate) fn ensure_crypto_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}

impl IngestReporter {
    pub fn new(tokens: Arc<TokenSource>) -> Self {
        Self {
            tokens,
            delivery: None,
        }
    }

    pub fn with_delivery(
        tokens: Arc<TokenSource>,
        delivery: Arc<crate::delivery::Delivery>,
    ) -> Self {
        Self {
            tokens,
            delivery: Some(delivery),
        }
    }

    /// Enqueue a notification on the durable ordered delivery lane. Errors are
    /// returned when no queue is configured; callers then fall back to the
    /// synchronous path.
    pub async fn notify(&self, method: &str, params: Value) -> Result<(), ConnectorError> {
        let notification = crate::delivery::notification_envelope(method, params);
        self.notify_many(&[notification]).await
    }

    pub async fn notify_many(&self, notifications: &[Value]) -> Result<(), ConnectorError> {
        if let Some(delivery) = &self.delivery {
            delivery.enqueue_many(notifications)?;
            return Ok(());
        }
        match self
            .post_notifications_with_key(notifications, Duration::from_secs(30), None)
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
        self.post_notifications_with_key(notifications, timeout, None)
            .await
    }

    /// POST one ingest batch with an optional `Idempotency-Key` header.
    pub async fn post_notifications_with_key(
        &self,
        notifications: &[Value],
        timeout: Duration,
        idempotency_key: Option<&str>,
    ) -> Result<(), IngestError> {
        let outcome = self
            .post_notifications_batch(notifications, timeout, idempotency_key)
            .await?;
        if outcome.rejected.is_empty() {
            return Ok(());
        }
        let first = &outcome.rejected[0].rejection;
        let retryable = outcome.rejected.iter().all(|item| item.rejection.retryable);
        Err(IngestError::NotificationRejected {
            retryable,
            first: first.clone(),
            count: outcome.rejected.len(),
        })
    }

    /// POST one ingest batch and return which notifications the Server
    /// rejected, keyed by their index in `notifications`. A 2xx response is
    /// not "all accepted": the Server reports per-notification rejections in
    /// the body, and a batched caller must be able to retry only those.
    pub async fn post_notifications_batch(
        &self,
        notifications: &[Value],
        timeout: Duration,
        idempotency_key: Option<&str>,
    ) -> Result<BatchPostOutcome, IngestError> {
        let body = json!({"notifications": notifications});
        let extra: Vec<(&str, &str)> = idempotency_key
            .filter(|value| !value.is_empty())
            .map(|value| vec![("Idempotency-Key", value)])
            .unwrap_or_default();
        let (status, text) = self
            .post_json_with_headers("/api/v2/connector/ingest", &body, timeout, &extra)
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
            Err(_) => return Ok(BatchPostOutcome::default()),
        };
        let rejected = payload
            .get("rejected")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut outcome = BatchPostOutcome::default();
        for item in &rejected {
            let Some(object) = item.as_object() else {
                continue;
            };
            let index = object
                .get("index")
                .and_then(Value::as_u64)
                .map(|value| value as usize);
            let rejection = IngestRejection {
                method: object
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string(),
                code: object
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("notification_rejected")
                    .to_string(),
                message: object
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("backend rejected connector notification")
                    .to_string(),
                retryable: object
                    .get("retryable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            };
            if let Some(index) = index {
                outcome.rejected.push(BatchRejection { index, rejection });
            } else {
                // A Server that omits the index rejects the batch as a whole.
                outcome.whole_batch_rejected = true;
                outcome.rejected.push(BatchRejection {
                    index: 0,
                    rejection,
                });
            }
        }
        Ok(outcome)
    }

    /// POST a pre-encoded JSON body to an API path, returning `(status, body)`.
    pub async fn post_json(
        &self,
        path: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<(u16, String), IngestError> {
        self.post_json_with_headers(path, body, timeout, &[]).await
    }

    pub async fn post_json_with_headers(
        &self,
        path: &str,
        body: &Value,
        timeout: Duration,
        extra_headers: &[(&str, &str)],
    ) -> Result<(u16, String), IngestError> {
        let bytes = serde_json::to_vec(body)
            .map_err(|error| IngestError::Failed(format!("serialize ingest body: {error}")))?;
        self.post_bytes_with_headers(path, &bytes, timeout, extra_headers)
            .await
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
        self.post_bytes_with_headers(path, body, timeout, &[]).await
    }

    pub async fn post_bytes_with_headers(
        &self,
        path: &str,
        body: &[u8],
        timeout: Duration,
        extra_headers: &[(&str, &str)],
    ) -> Result<(u16, String), IngestError> {
        let token = self.tokens.token(false).await.map_err(token_error)?;
        let (status, text) = http_post(
            &self.tokens.http,
            &self.tokens.server_url,
            path,
            &format!("Bearer {token}"),
            extra_headers,
            body,
            timeout,
        )
        .await?;
        if status != 401 {
            return Ok((status, text));
        }
        let token = self.tokens.token(true).await.map_err(token_error)?;
        http_post(
            &self.tokens.http,
            &self.tokens.server_url,
            path,
            &format!("Bearer {token}"),
            extra_headers,
            body,
            timeout,
        )
        .await
    }
}

/// One POST through the shared pooled client, returning `(status, body)`.
async fn http_post(
    http: &HttpClient,
    server_url: &str,
    path: &str,
    authorization: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
    timeout: Duration,
) -> Result<(u16, String), IngestError> {
    match http
        .post_bytes(
            server_url,
            path,
            authorization,
            extra_headers,
            body,
            timeout,
        )
        .await
    {
        Ok(result) => Ok(result),
        Err(HttpError::Unavailable(message)) => Err(IngestError::Unavailable(message)),
        Err(HttpError::Invalid(message)) => Err(IngestError::Failed(message)),
    }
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
