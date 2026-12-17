//! The reporter must keep working after the 900 s access token expires.
//!
//! A connector WebSocket stays connected for hours, so every HTTP upload used to
//! carry the token captured at connect time. The Server answered 401 once that
//! token expired, which the usage loop treated as a permanent failure.

use aa_connector::ingest::{IngestError, IngestReporter, TokenSource};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Default)]
struct MockState {
    auth_calls: AtomicUsize,
    ingest_calls: AtomicUsize,
    /// Answer the next ingest with 401 even though the token is current.
    reject_once: AtomicBool,
    rejected_bearers: std::sync::Mutex<Vec<String>>,
}

/// The first issued token is already expired; later ones are valid.
fn is_current(bearer: &str) -> bool {
    !bearer.ends_with(".sig1")
}

async fn auth_handler(State(state): State<Arc<MockState>>) -> impl IntoResponse {
    let call = state.auth_calls.fetch_add(1, Ordering::SeqCst) + 1;
    let expires_at = if call == 1 {
        chrono::Utc::now().timestamp() - 1
    } else {
        chrono::Utc::now().timestamp() + 900
    };
    Json(json!({"accessToken": format!("conn_1.{expires_at}.sig{call}"), "expiresIn": 900}))
}

async fn ingest_handler(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    state.ingest_calls.fetch_add(1, Ordering::SeqCst);
    let bearer = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    if state.reject_once.swap(false, Ordering::SeqCst) {
        state.rejected_bearers.lock().unwrap().push(bearer);
        return (StatusCode::UNAUTHORIZED, "token rejected").into_response();
    }
    if !is_current(&bearer) {
        state.rejected_bearers.lock().unwrap().push(bearer);
        return (StatusCode::UNAUTHORIZED, "expired token").into_response();
    }
    (StatusCode::OK, Json(json!({"accepted": 1, "rejected": []}))).into_response()
}

async fn spawn(state: Arc<MockState>) -> (String, tokio::task::JoinHandle<()>) {
    let app = Router::new()
        .route("/api/v2/connector/auth", post(auth_handler))
        .route("/api/v2/connector/ingest", post(ingest_handler))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), server)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expired_cached_token_is_refreshed_before_posting() {
    let state = Arc::new(MockState::default());
    let (server_url, server) = spawn(state.clone()).await;
    let tokens = TokenSource::new(server_url, "conn_1", "connector-token");
    let primed = tokens.token(true).await.expect("prime token");
    assert!(primed.ends_with(".sig1"), "primed: {primed}");

    let reporter = IngestReporter::new(tokens);
    let result = reporter
        .post_notifications(
            &[json!({"method": "connector.heartbeat", "params": {}})],
            Duration::from_secs(10),
        )
        .await;
    assert!(matches!(result, Ok(())), "post: {result:?}");
    assert_eq!(state.auth_calls.load(Ordering::SeqCst), 2);
    assert_eq!(state.ingest_calls.load(Ordering::SeqCst), 1);
    assert!(
        state.rejected_bearers.lock().unwrap().is_empty(),
        "no request may carry an expired token"
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_401_is_retried_once_with_a_fresh_token() {
    let state = Arc::new(MockState::default());
    let (server_url, server) = spawn(state.clone()).await;
    let tokens = TokenSource::new(server_url, "conn_1", "connector-token");
    // A current token the Server still rejects once, as after a key rotation.
    tokens.token(true).await.expect("prime token");
    tokens.token(true).await.expect("prime current token");
    state.reject_once.store(true, Ordering::SeqCst);

    let reporter = IngestReporter::new(tokens);
    let result = reporter
        .post_notifications(
            &[json!({"method": "connector.heartbeat", "params": {}})],
            Duration::from_secs(10),
        )
        .await;
    assert!(matches!(result, Ok(())), "post after retry: {result:?}");
    assert_eq!(state.ingest_calls.load(Ordering::SeqCst), 2);
    assert_eq!(state.rejected_bearers.lock().unwrap().len(), 1);
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_revoked_credential_is_not_reported_as_retryable() {
    let app = Router::new().route(
        "/api/v2/connector/auth",
        post(|| async { (StatusCode::UNAUTHORIZED, "denied").into_response() }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let reporter = IngestReporter::new(TokenSource::new(
        format!("http://{addr}"),
        "conn_1",
        "bad-token",
    ));
    let result = reporter
        .post_notifications(
            &[json!({"method": "connector.heartbeat", "params": {}})],
            Duration::from_secs(10),
        )
        .await;
    assert!(
        matches!(result, Err(IngestError::Rejected(_))),
        "revoked credential must not look retryable: {result:?}"
    );
    server.abort();
}
