//! Shared upstream HTTP helpers: timeouts, error mapping and stream handoff.

use std::time::Duration;

use futures_util::future::BoxFuture;
use reqwest::header::HeaderMap;
use reqwest::StatusCode;
use serde_json::Value;

use crate::error::{GatewayError, GatewayResult};

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

pub fn build_client() -> GatewayResult<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .user_agent("Agentary-Gateway/3.1")
        .build()
        .map_err(|e| GatewayError::Internal(format!("build http client: {e}")))
}

pub async fn send_upstream(
    client: &reqwest::Client,
    method: &str,
    url: &str,
    headers: HeaderMap,
    body: Option<Value>,
) -> GatewayResult<reqwest::Response> {
    let mut request = match method {
        "GET" => client.get(url),
        "POST" => client.post(url),
        _ => client.request(
            reqwest::Method::from_bytes(method.as_bytes())
                .map_err(|e| GatewayError::Internal(format!("bad method: {e}")))?,
            url,
        ),
    };
    request = request.headers(headers);
    if let Some(body) = body {
        request = request.json(&body);
    }
    request
        .send()
        .await
        .map_err(|e| GatewayError::Upstream(format!("upstream transport: {e}")))
}

pub fn map_status(status: StatusCode, provider: &str, body: &str) -> GatewayError {
    let message = crate::providers::common::error_text(body);
    match status.as_u16() {
        401 | 403 => GatewayError::AuthRequired(format!("{provider}: {message}")),
        429 => GatewayError::RateLimited(format!("{provider}: {message}")),
        code if (400..500).contains(&code) => {
            GatewayError::Upstream(format!("{provider}: HTTP {code}: {message}"))
        }
        code => GatewayError::Upstream(format!("{provider}: HTTP {code}: {message}")),
    }
}

/// Type alias used by provider trait methods to keep their futures `'static`
/// friendly when spawning tasks.
pub type SharedFuture<'a, T> = BoxFuture<'a, GatewayResult<T>>;
