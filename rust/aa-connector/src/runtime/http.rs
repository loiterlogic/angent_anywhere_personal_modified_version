//! Minimal loopback HTTP/1.1 client for local runtime bridges.
//!
//! The Antigravity desktop bridge sidecar listens on 127.0.0.1 with a bearer
//! token published in `~/.agents-anywhere/antigravity-bridge.json`. It is a
//! plain JSON POST/response surface, so the connector only needs a tiny client
//! without pulling in a full HTTP stack.

use serde_json::Value;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Debug, Clone)]
pub struct LocalHttpError {
    pub message: String,
    pub status: Option<u16>,
}

impl LocalHttpError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            status: None,
        }
    }
}

/// POST one JSON body to `http://127.0.0.1:<port><path>`.
pub async fn post_json(
    host: &str,
    port: u16,
    path: &str,
    token: &str,
    body: &Value,
    timeout: Duration,
) -> Result<Value, LocalHttpError> {
    let payload = serde_json::to_vec(body)
        .map_err(|error| LocalHttpError::new(format!("serialize bridge request: {error}")))?;
    let exchange = async {
        let mut stream = TcpStream::connect((host, port))
            .await
            .map_err(|error| LocalHttpError::new(format!("bridge unreachable: {error}")))?;
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nAccept: application/json\r\nContent-Type: application/json\r\nx-sidecar-token: {token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            payload.len()
        );
        stream
            .write_all(head.as_bytes())
            .await
            .map_err(|error| LocalHttpError::new(format!("write bridge request: {error}")))?;
        stream
            .write_all(&payload)
            .await
            .map_err(|error| LocalHttpError::new(format!("write bridge body: {error}")))?;
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .await
            .map_err(|error| LocalHttpError::new(format!("read bridge response: {error}")))?;
        Ok::<Vec<u8>, LocalHttpError>(response)
    };
    let response = tokio::time::timeout(timeout, exchange)
        .await
        .map_err(|_| LocalHttpError::new("bridge request timed out"))??;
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
    if !(200..300).contains(&status) {
        let detail: String = body.chars().take(300).collect();
        return Err(LocalHttpError {
            message: format!("bridge error {status}: {detail}"),
            status: Some(status),
        });
    }
    serde_json::from_str(&body)
        .map_err(|error| LocalHttpError::new(format!("invalid bridge response: {error}")))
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
