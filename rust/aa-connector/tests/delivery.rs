//! Delivery and pooled-HTTP behaviour for Connector ingest.

use aa_connector::delivery::Delivery;
use aa_connector::http::HttpClient;
use aa_connector::ingest::{IngestReporter, TokenSource};
use aa_connector::queue;
use aa_connector::state::StateStore;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Default)]
struct ServerState {
    calls: AtomicUsize,
    keys: std::sync::Mutex<Vec<String>>,
    bodies: std::sync::Mutex<Vec<Value>>,
    fail_first: AtomicUsize,
    reject_first: std::sync::Mutex<Option<Value>>,
}

async fn auth_handler() -> impl IntoResponse {
    let expires = chrono::Utc::now().timestamp() + 900;
    Json(json!({"accessToken": format!("conn_1.{expires}.sig"), "expiresIn": 900}))
}

async fn ingest_handler(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let call = state.calls.fetch_add(1, Ordering::SeqCst);
    state.keys.lock().unwrap().push(
        headers
            .get("idempotency-key")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string(),
    );
    state.bodies.lock().unwrap().push(body);
    if call < state.fail_first.load(Ordering::SeqCst) {
        return (StatusCode::INTERNAL_SERVER_ERROR, "temporary").into_response();
    }
    if call == 0 {
        if let Some(rejected) = state.reject_first.lock().unwrap().take() {
            return Json(json!({"accepted": 0, "rejected": [rejected]})).into_response();
        }
    }
    Json(json!({"accepted": 1, "rejected": []})).into_response()
}

async fn spawn(state: Arc<ServerState>) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/api/v2/connector/auth", post(auth_handler))
        .route("/api/v2/connector/ingest", post(ingest_handler))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), task)
}

async fn wait_until(timeout: Duration, condition: impl Fn() -> bool) {
    let started = Instant::now();
    while !condition() {
        assert!(
            started.elapsed() < timeout,
            "condition not reached within {timeout:?}"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

#[tokio::test]
async fn pooled_http_client_reuses_one_tcp_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let accepts = Arc::new(AtomicUsize::new(0));
    let seen = accepts.clone();
    let server = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            seen.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buffer = Vec::new();
                let mut chunk = [0u8; 4096];
                while let Ok(read) = socket.read(&mut chunk).await {
                    if read == 0 {
                        break;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                    while let Some(head_end) = find_head_end(&buffer) {
                        let head = String::from_utf8_lossy(&buffer[..head_end]).to_string();
                        let content_length = head
                            .lines()
                            .find_map(|line| {
                                line.split_once(':').and_then(|(name, value)| {
                                    name.eq_ignore_ascii_case("content-length")
                                        .then(|| value.trim().parse::<usize>().ok())
                                        .flatten()
                                })
                            })
                            .unwrap_or(0);
                        if buffer.len() < head_end + 4 + content_length {
                            break;
                        }
                        buffer.drain(..head_end + 4 + content_length);
                        if socket
                            .write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}",
                            )
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                }
            });
        }
    });

    let client = HttpClient::new();
    let base = format!("http://{addr}");
    for _ in 0..2 {
        let (status, body) = client
            .post_bytes(
                &base,
                "/api/v2/connector/ingest",
                "Bearer token",
                &[],
                b"{}",
                Duration::from_secs(5),
            )
            .await
            .expect("post");
        assert_eq!(status, 200);
        assert_eq!(body, "{}");
    }
    assert_eq!(
        accepts.load(Ordering::SeqCst),
        1,
        "keep-alive must reuse the pooled connection"
    );
    server.abort();
}

fn find_head_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

async fn delivery_fixture(
    state: Arc<ServerState>,
) -> (
    String,
    Arc<StateStore>,
    Arc<TokenSource>,
    tokio::task::JoinHandle<()>,
) {
    let (url, server) = spawn(state).await;
    let tokens = TokenSource::new(url.clone(), "conn_1", "connector-token");
    tokens.token(true).await.expect("prime token");
    let store = Arc::new(StateStore::open_in_memory().unwrap());
    (url, store, tokens, server)
}

#[tokio::test]
async fn delivery_retries_with_the_same_idempotency_key() {
    let state = Arc::new(ServerState::default());
    state.fail_first.store(1, Ordering::SeqCst);
    let (_url, store, tokens, server) = delivery_fixture(state.clone()).await;
    let delivery = Delivery::new(store.clone(), tokens.clone());
    delivery.start().await;
    let reporter = IngestReporter::with_delivery(tokens, delivery.clone());
    reporter
        .notify(
            "session.state.updated",
            json!({"sessionId": "sess_1", "status": "running"}),
        )
        .await
        .unwrap();
    wait_until(Duration::from_secs(8), || {
        state.calls.load(Ordering::SeqCst) >= 2
    })
    .await;
    let keys = state.keys.lock().unwrap().clone();
    assert_eq!(keys.len(), 2);
    assert!(!keys[0].is_empty());
    assert_eq!(keys[0], keys[1], "retry must keep the same idempotency key");
    assert_eq!(state.bodies.lock().unwrap().len(), 2);
    wait_until(Duration::from_secs(4), || {
        queue::stats(&store).unwrap().total_count == 0
    })
    .await;
    delivery.stop().await;
    server.abort();
}

#[tokio::test]
async fn retryable_rejection_is_reenqueued_with_a_fresh_key() {
    let state = Arc::new(ServerState::default());
    *state.reject_first.lock().unwrap() = Some(json!({
        "index": 0,
        "method": "session.state.updated",
        "code": "notification_failed",
        "message": "retry",
        "retryable": true
    }));
    let (_url, store, tokens, server) = delivery_fixture(state.clone()).await;
    let delivery = Delivery::new(store.clone(), tokens.clone());
    delivery.start().await;
    let reporter = IngestReporter::with_delivery(tokens, delivery.clone());
    reporter
        .notify("session.state.updated", json!({"sessionId": "sess_1"}))
        .await
        .unwrap();
    wait_until(Duration::from_secs(6), || {
        state.calls.load(Ordering::SeqCst) >= 2
    })
    .await;
    let keys = state.keys.lock().unwrap().clone();
    assert_ne!(keys[0], keys[1], "a rejected batch needs a fresh key");
    wait_until(Duration::from_secs(4), || {
        queue::stats(&store).unwrap().total_count == 0
    })
    .await;
    delivery.stop().await;
    server.abort();
}

#[tokio::test]
async fn permanent_rejection_does_not_block_following_notifications() {
    let state = Arc::new(ServerState::default());
    *state.reject_first.lock().unwrap() = Some(json!({
        "index": 0,
        "method": "session.state.updated",
        "code": "invalid_params",
        "message": "bad",
        "retryable": false
    }));
    let (_url, store, tokens, server) = delivery_fixture(state.clone()).await;
    let delivery = Delivery::new(store.clone(), tokens.clone());
    delivery.start().await;
    let reporter = IngestReporter::with_delivery(tokens, delivery.clone());
    reporter
        .notify("session.state.updated", json!({"sessionId": "sess_1"}))
        .await
        .unwrap();
    reporter
        .notify("session.state.updated", json!({"sessionId": "sess_2"}))
        .await
        .unwrap();
    wait_until(Duration::from_secs(6), || {
        queue::stats(&store).unwrap().total_count == 0
    })
    .await;
    delivery.stop().await;
    server.abort();
}
