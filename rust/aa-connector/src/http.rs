//! Shared HTTP/1.1 client for connector-to-Server traffic.
//!
//! Every request goes through one pooled client so TCP/TLS setup is paid once
//! per connection instead of per ingest. A single `timeout` covers DNS, TCP
//! connect, the TLS handshake, writing the request and reading the complete
//! response.

use crate::ingest::ensure_crypto_provider;
use http_body_util::{BodyExt, Full};
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::client::legacy::connect::{Connected, Connection};
use hyper_util::client::legacy::Client;
use hyper_util::rt::{TokioExecutor, TokioIo};
use rustls::RootCertStore;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context as TaskContext, Poll};
use std::time::Duration;
use url::Url;

#[derive(Debug, Clone)]
pub enum HttpError {
    /// Could not reach the Server, or the whole exchange timed out.
    Unavailable(String),
    /// The request itself was malformed (bad URL, header, etc.).
    Invalid(String),
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(message) | Self::Invalid(message) => formatter.write_str(message),
        }
    }
}

#[derive(Clone)]
pub struct HttpClient {
    client: Client<HttpsConnector, Full<bytes::Bytes>>,
}

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Connect over TCP and optionally TLS. Hyper's legacy client pools the
/// returned stream, so keep-alive requests reuse it.
#[derive(Clone)]
pub struct HttpsConnector {
    inner: HttpConnector,
    roots: Arc<RootCertStore>,
}

impl HttpsConnector {
    fn new(roots: Arc<RootCertStore>, connect_timeout: Duration) -> Self {
        let mut inner = HttpConnector::new();
        inner.enforce_http(false);
        inner.set_connect_timeout(Some(connect_timeout));
        inner.set_nodelay(true);
        Self { inner, roots }
    }
}

/// A stream that either wraps plain TCP or a TLS session, both exposed as
/// hyper IO. Hyper's legacy client only needs a pooled connection type.
pub struct TlsStream(Box<dyn PooledStream>);

trait PooledStream: hyper::rt::Read + hyper::rt::Write + Send + Unpin {}
impl<T: hyper::rt::Read + hyper::rt::Write + Send + Unpin> PooledStream for T {}

impl Connection for TlsStream {
    fn connected(&self) -> Connected {
        Connected::new()
    }
}

impl hyper::rt::Read for TlsStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: hyper::rt::ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_read(cx, buf)
    }
}

impl hyper::rt::Write for TlsStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}

impl tower_service::Service<http::Uri> for HttpsConnector {
    type Response = TlsStream;
    type Error = io::Error;
    type Future = BoxFuture<Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, cx: &mut TaskContext<'_>) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut self.inner)
            .poll_ready(cx)
            .map_err(io::Error::other)
    }

    fn call(&mut self, uri: http::Uri) -> Self::Future {
        let host = uri.host().map(str::to_string).unwrap_or_default();
        let is_https = uri.scheme_str() == Some("https");
        let roots = self.roots.clone();
        let mut inner = self.inner.clone();
        Box::pin(async move {
            let stream = tower_service::Service::call(&mut inner, uri)
                .await
                .map_err(io::Error::other)?;
            if !is_https {
                // Plain HTTP uses the raw TCP stream; wrap it in the TLS
                // adapter type only when encryption is requested.
                return Ok(TlsStream(Box::new(stream)));
            }
            ensure_crypto_provider();
            let server_name =
                rustls::pki_types::ServerName::try_from(host).map_err(io::Error::other)?;
            #[allow(deprecated)]
            let config = rustls::ClientConfig::builder()
                .with_root_certificates((*roots).clone())
                .with_no_client_auth();
            let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
            let tls = connector
                .connect(server_name, stream.into_inner())
                .await
                .map_err(io::Error::other)?;
            Ok::<TlsStream, io::Error>(TlsStream(Box::new(TokioIo::new(tls))))
        })
    }
}

impl HttpClient {
    pub fn new() -> Arc<Self> {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let roots = Arc::new(roots);
        let connect_timeout = Duration::from_secs(10);
        let connector = HttpsConnector::new(roots, connect_timeout);
        let client = Client::builder(TokioExecutor::new()).build(connector);
        Arc::new(Self { client })
    }

    /// POST JSON bytes and return `(status, body)`. `extra_headers` are merged
    /// with the default `Accept: application/json`.
    pub async fn post_bytes(
        &self,
        server_url: &str,
        path: &str,
        authorization: &str,
        extra_headers: &[(&str, &str)],
        body: &[u8],
        timeout: Duration,
    ) -> Result<(u16, String), HttpError> {
        self.send(
            "POST",
            server_url,
            path,
            authorization,
            "application/json",
            extra_headers,
            Some(body),
            timeout,
        )
        .await
    }

    pub async fn put_bytes(
        &self,
        server_url: &str,
        path: &str,
        authorization: &str,
        content_type: &str,
        body: &[u8],
        timeout: Duration,
    ) -> Result<(u16, String), HttpError> {
        self.send(
            "PUT",
            server_url,
            path,
            authorization,
            content_type,
            &[],
            Some(body),
            timeout,
        )
        .await
    }

    /// GET a binary resource such as a session attachment. The full response
    /// body is returned as bytes; attachment sizes are bounded by the caller.
    pub async fn get_bytes(
        &self,
        server_url: &str,
        path: &str,
        authorization: &str,
        timeout: Duration,
    ) -> Result<(u16, Vec<u8>), HttpError> {
        let url = build_url(server_url, path)?;
        let exchange = self.exchange(
            "GET",
            url.as_str(),
            authorization,
            "application/octet-stream",
            &[],
            None,
        );
        tokio::time::timeout(timeout, exchange)
            .await
            .map_err(|_| HttpError::Unavailable(format!("GET {path} timed out")))?
    }

    #[allow(clippy::too_many_arguments)]
    async fn send(
        &self,
        method: &str,
        server_url: &str,
        path: &str,
        authorization: &str,
        content_type: &str,
        extra_headers: &[(&str, &str)],
        body: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<(u16, String), HttpError> {
        let url = build_url(server_url, path)?;
        let exchange = self.exchange(
            method,
            url.as_str(),
            authorization,
            content_type,
            extra_headers,
            body.map(|bytes| bytes.to_vec()),
        );
        let (status, body) = tokio::time::timeout(timeout, exchange)
            .await
            .map_err(|_| HttpError::Unavailable(format!("{method} {path} timed out")))??;
        Ok((status, String::from_utf8_lossy(&body).into_owned()))
    }

    async fn exchange(
        &self,
        method: &str,
        url: &str,
        authorization: &str,
        content_type: &str,
        extra_headers: &[(&str, &str)],
        body: Option<Vec<u8>>,
    ) -> Result<(u16, Vec<u8>), HttpError> {
        let mut builder = hyper::Request::builder()
            .method(method)
            .uri(url)
            .header(http::header::ACCEPT, "application/json")
            .header(http::header::CONTENT_TYPE, content_type);
        if !authorization.is_empty() {
            builder = builder.header(http::header::AUTHORIZATION, authorization);
        }
        for (name, value) in extra_headers {
            builder = builder.header(*name, *value);
        }
        let request = builder
            .body(Full::new(bytes::Bytes::from(body.unwrap_or_default())))
            .map_err(|error| HttpError::Invalid(format!("build HTTP request: {error}")))?;
        let response = self
            .client
            .request(request)
            .await
            .map_err(|error| HttpError::Unavailable(format!("HTTP request failed: {error}")))?;
        let status = response.status().as_u16();
        let collected = response
            .into_body()
            .collect()
            .await
            .map_err(|error| HttpError::Unavailable(format!("read HTTP response: {error}")))?;
        Ok((status, collected.to_bytes().to_vec()))
    }
}

fn build_url(server_url: &str, path: &str) -> Result<Url, HttpError> {
    let mut url = Url::parse(server_url)
        .map_err(|error| HttpError::Invalid(format!("invalid server URL: {error}")))?;
    let base = url.path().trim_end_matches('/');
    let full_path = if base.is_empty() || base == "/" {
        path.to_string()
    } else {
        format!("{base}/{}", path.trim_start_matches('/'))
    };
    url.set_path(&full_path);
    url.set_query(None);
    if url.host_str().is_none() {
        return Err(HttpError::Invalid("server URL has no host".to_string()));
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_url_keeps_base_path_and_drops_query() {
        let url = build_url("https://example.test/base/?x=1", "/api/v2/connector/ingest").unwrap();
        assert_eq!(
            url.as_str(),
            "https://example.test/base/api/v2/connector/ingest"
        );
    }

    #[test]
    fn build_url_rejects_invalid_input() {
        assert!(build_url("not a url", "/x").is_err());
    }
}
