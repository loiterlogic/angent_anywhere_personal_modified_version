use axum::extract::ws::{Message as WsMessage, WebSocketUpgrade};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

#[derive(Default)]
struct MockState {
    auth_headers: Mutex<Vec<String>>,
    ws_authorization: Mutex<Vec<String>>,
    ws_device_os: Mutex<Vec<String>>,
    frames: Mutex<Vec<Value>>,
    auth_status: Mutex<u16>,
}

async fn auth_handler(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let authorization = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    state
        .auth_headers
        .lock()
        .unwrap()
        .push(authorization.clone());
    let status = *state.auth_status.lock().unwrap();
    if status != 200 {
        return (
            axum::http::StatusCode::from_u16(status).unwrap(),
            Json(json!({"detail":"denied"})),
        )
            .into_response();
    }
    if authorization != "Connector conn_1:connector-token" {
        return (
            axum::http::StatusCode::UNAUTHORIZED,
            Json(json!({"detail":"bad auth"})),
        )
            .into_response();
    }
    (
        axum::http::StatusCode::OK,
        Json(json!({"accessToken":"access-token-1","expiresIn":3600})),
    )
        .into_response()
}

async fn ws_handler(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> impl IntoResponse {
    let authorization = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let device_os = headers
        .get("x-device-os")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    state
        .ws_authorization
        .lock()
        .unwrap()
        .push(authorization.clone());
    state.ws_device_os.lock().unwrap().push(device_os);
    if authorization != "Bearer access-token-1" {
        return (axum::http::StatusCode::UNAUTHORIZED, "bad token").into_response();
    }
    upgrade.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(socket: axum::extract::ws::WebSocket, state: Arc<MockState>) {
    let (mut write, mut read) = socket.split();
    let discover = json!({
        "type": "request",
        "id": "req-discover",
        "method": "runtime.discover",
        "params": {},
    });
    let _ = write
        .send(WsMessage::Text(discover.to_string().into()))
        .await;
    let mut sent_device_settings = false;
    while let Some(Ok(message)) = read.next().await {
        if let WsMessage::Text(text) = message {
            let Ok(value) = serde_json::from_str::<Value>(text.as_str()) else {
                continue;
            };
            state.frames.lock().unwrap().push(value.clone());
            if value.get("type") == Some(&json!("response"))
                && value.get("id") == Some(&json!("req-discover"))
            {
                let request = json!({
                    "type": "request",
                    "id": "req-settings",
                    "method": "connector.deviceSettings.apply",
                    "params": { "settings": { "confirmQuitOnShutdown": true, "unknown": 1 } },
                });
                let _ = write
                    .send(WsMessage::Text(request.to_string().into()))
                    .await;
                sent_device_settings = true;
            } else if value.get("type") == Some(&json!("response"))
                && value.get("id") == Some(&json!("req-settings"))
            {
                let _ = sent_device_settings;
            }
        } else if matches!(message, WsMessage::Close(_)) {
            break;
        }
    }
}

struct Harness {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Harness {
    async fn spawn(config_path: &std::path::Path, log_dir: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_aa-connector"))
            .arg("rpc")
            .arg("--config")
            .arg(config_path)
            .env("AA_CONNECTOR_LOG_DIR", log_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn aa-connector rpc");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            stdin,
            stdout,
        }
    }

    async fn send(&mut self, value: Value) {
        self.stdin
            .write_all(format!("{}\n", value).as_bytes())
            .await
            .unwrap();
        self.stdin.flush().await.unwrap();
    }

    async fn next(&mut self) -> Value {
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(5), self.stdout.read_line(&mut line))
            .await
            .expect("timed out reading connector stdout")
            .unwrap();
        assert!(!line.is_empty(), "connector stdout closed unexpectedly");
        serde_json::from_str(&line).expect("connector stdout must be JSON")
    }

    async fn request(&mut self, id: &str, method: &str, params: Value) -> Value {
        self.send(json!({"id": id, "method": method, "params": params}))
            .await;
        loop {
            let message = self.next().await;
            if message.get("type") == Some(&json!("response"))
                && message.get("id") == Some(&json!(id))
            {
                return message;
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rpc_control_starts_authenticated_websocket_rpc_and_updates_state() {
    let state = Arc::new(MockState::default());
    *state.auth_status.lock().unwrap() = 200;
    let app = Router::new()
        .route("/api/v2/connector/auth", post(auth_handler))
        .route("/api/v2/connector/ws", get(ws_handler))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    let directory = tempfile::tempdir().unwrap();
    let config_path = directory.path().join("connector.json");
    let log_dir = directory.path().join("logs");
    std::fs::write(
        &config_path,
        serde_json::to_string_pretty(&json!({
            "serverUrl": format!("http://{addr}"),
            "connectorId": "conn_1",
            "connectorToken": "connector-token",
            "heartbeatSeconds": 0.2,
            "reconnectSeconds": 0.1,
        }))
        .unwrap(),
    )
    .unwrap();

    let mut harness = Harness::spawn(&config_path, &log_dir).await;
    let ready = harness.next().await;
    assert_eq!(ready["kind"], "connector.ready");
    assert_eq!(ready["version"], 2);
    assert_eq!(ready["protocol"], "stdio-json-v1");
    assert!(ready["pid"].as_u64().is_some());

    let state_response = harness.request("1", "getState", Value::Null).await;
    assert_eq!(state_response["ok"], true);
    assert_eq!(state_response["result"]["running"], false);
    assert_eq!(state_response["result"]["status"], "stopped");
    assert_eq!(state_response["result"]["hasConfig"], true);

    let paths = harness.request("2", "getPaths", Value::Null).await;
    assert_eq!(paths["ok"], true);
    assert!(paths["result"]["logsPath"]
        .as_str()
        .unwrap()
        .ends_with("logs"));

    let start = harness.request("3", "start", Value::Null).await;
    assert_eq!(start["ok"], true);
    assert_eq!(start["result"]["running"], true);

    // Wait until the mock server sees runtime.discover response and heartbeat.
    let mut discovery_response = None;
    for _ in 0..60 {
        {
            let frames = state.frames.lock().unwrap();
            if let Some(frame) = frames
                .iter()
                .find(|frame| frame.get("id") == Some(&json!("req-discover")))
            {
                discovery_response = Some(frame.clone());
                if frames.iter().any(|frame| {
                    frame.get("type") == Some(&json!("notification"))
                        && frame.get("method") == Some(&json!("connector.heartbeat"))
                }) {
                    break;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let discovery = discovery_response.expect("discover response");
    assert_eq!(discovery["ok"], true);
    let types: Vec<&str> = discovery["result"]["runtimeTypes"]
        .as_array()
        .expect("runtimeTypes array")
        .iter()
        .filter_map(|item| item["runtimeType"].as_str())
        .collect();
    assert_eq!(
        types,
        vec!["codex", "dsh", "antigravity-desktop", "raccoon"]
    );

    // Wait for the device settings request to be answered and reflected in state.
    let mut applied = false;
    for _ in 0..60 {
        {
            let frames = state.frames.lock().unwrap();
            if frames.iter().any(|frame| {
                frame.get("id") == Some(&json!("req-settings"))
                    && frame.get("ok") == Some(&json!(true))
                    && frame.get("result") == Some(&json!({"applied": true}))
            }) {
                applied = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(applied, "device settings response missing");

    let state_response = harness.request("4", "getState", Value::Null).await;
    assert_eq!(
        state_response["result"]["deviceSettings"]["confirmQuitOnShutdown"],
        true
    );

    let stop = harness.request("5", "stop", Value::Null).await;
    assert_eq!(stop["ok"], true);
    assert_eq!(stop["result"]["running"], false);

    let shutdown = harness.request("6", "shutdown", Value::Null).await;
    assert_eq!(shutdown["ok"], true);
    drop(harness.stdin);
    let status = tokio::time::timeout(Duration::from_secs(5), harness.child.wait())
        .await
        .unwrap()
        .unwrap();
    assert!(status.success());

    {
        let auth = state.auth_headers.lock().unwrap();
        assert_eq!(
            auth.first().map(String::as_str),
            Some("Connector conn_1:connector-token")
        );
        let ws_auth = state.ws_authorization.lock().unwrap();
        assert_eq!(
            ws_auth.first().map(String::as_str),
            Some("Bearer access-token-1")
        );
        let os = state.ws_device_os.lock().unwrap();
        assert!(!os.first().unwrap().is_empty());
    }
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invalid_connector_credential_is_reported_as_expired() {
    let state = Arc::new(MockState::default());
    *state.auth_status.lock().unwrap() = 401;
    let app = Router::new()
        .route("/api/v2/connector/auth", post(auth_handler))
        .route("/api/v2/connector/ws", get(ws_handler))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let directory = tempfile::tempdir().unwrap();
    let config_path = directory.path().join("connector.json");
    let log_dir = directory.path().join("logs");
    std::fs::write(
        &config_path,
        serde_json::to_string(&json!({
            "serverUrl": format!("http://{addr}"),
            "connectorId": "conn_1",
            "connectorToken": "bad-token",
            "heartbeatSeconds": 0.2,
            "reconnectSeconds": 0.1,
        }))
        .unwrap(),
    )
    .unwrap();
    let mut harness = Harness::spawn(&config_path, &log_dir).await;
    let _ready = harness.next().await;
    let start = harness.request("1", "start", Value::Null).await;
    assert_eq!(start["ok"], true);
    let mut expired = false;
    for index in 0..60 {
        let state = harness
            .request(&format!("state-{index}"), "getState", Value::Null)
            .await;
        if state["result"]["authFailed"] == json!(true)
            && state["result"]["status"] == json!("expired credential")
        {
            expired = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(expired, "auth failure was not surfaced");
    let _ = harness.request("shutdown", "shutdown", Value::Null).await;
    drop(harness.stdin);
    let _ = tokio::time::timeout(Duration::from_secs(5), harness.child.wait()).await;
    server.abort();
}
