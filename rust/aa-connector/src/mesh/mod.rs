//! Local MeshCall Router management and a `meshcall/1` WebSocket client.
//!
//! The Rust connector owns one Go Router subprocess on a private Unix socket,
//! publishes the DSH plugin rendezvous, serves `aa.local.v2.Logs` and
//! `aa.dsh.v2.Sync` on it, and calls the plugin's `aa.dsh.v2.Bridge` service
//! through the same router.

use crate::error::ConnectorError;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, oneshot, Mutex, Notify};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

pub const PROTOCOL_VERSION: &str = "meshcall/1";
pub const CONTROL_SERVICE: &str = "aa.local.v2.Control";
pub const LOGS_SERVICE: &str = "aa.local.v2.Logs";
pub const DSH_SYNC_SERVICE: &str = "aa.dsh.v2.Sync";
pub const DSH_BRIDGE_SERVICE: &str = "aa.dsh.v2.Bridge";
pub const REGISTRY_SERVICE: &str = "meshcall.router.v1.Registry";

pub const CONNECTOR_ROLE: &str = "connector";
pub const DSH_BRIDGE_ROLE: &str = "dsh-bridge";
pub const HOST_ROLE: &str = "host";

const INITIAL_STREAM_CREDIT: u32 = 16;

/// Peers must ping often enough that a Router does not drop them as idle.
pub const PING_INTERVAL: Duration = Duration::from_secs(15);

fn random_nonce() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos() as u64)
        .unwrap_or(0);
    format!("{:x}-{:x}", nanos, COUNTER.fetch_add(1, Ordering::Relaxed))
}
const MAX_FRAME_SIZE: usize = 64 * 1024 * 1024;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        if file.read_exact(&mut buffer).is_ok() {
            return hex(&buffer);
        }
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    format!(
        "{:016x}{:016x}",
        nanos as u64,
        (nanos >> 64) as u64 ^ u64::from(std::process::id())
    )[..bytes * 2]
        .to_string()
}

pub fn role_permissions(role: &str) -> (&'static [&'static str], Vec<&'static str>) {
    match role {
        CONNECTOR_ROLE => (
            &[CONTROL_SERVICE, LOGS_SERVICE, DSH_SYNC_SERVICE],
            vec!["aa.dsh.v2.Bridge/*", "meshcall.router.v1.Registry/*"],
        ),
        DSH_BRIDGE_ROLE => (
            &[DSH_BRIDGE_SERVICE],
            vec![
                "aa.dsh.v2.Sync/*",
                "aa.local.v2.Logs/write",
                "aa.local.v2.Logs/read",
                "aa.local.v2.Logs/tail",
            ],
        ),
        _ => (
            &[],
            vec![
                "aa.local.v2.Control/*",
                "aa.local.v2.Logs/*",
                "meshcall.router.v1.Registry/*",
            ],
        ),
    }
}

fn api_key(role: &str) -> (String, String) {
    let key_id = role.replace('_', "-");
    let key = format!("mk_{key_id}_{}", random_hex(32));
    let digest = hex(&Sha256::digest(key.as_bytes()));
    (key, digest)
}

pub fn write_private_json(path: &Path, payload: &Value) -> Result<(), ConnectorError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let temporary = path.with_file_name(format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("rendezvous"),
        random_hex(4)
    ));
    let text = serde_json::to_string(payload)?;
    {
        #[cfg(unix)]
        let mut file = {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?
        };
        #[cfg(not(unix))]
        let mut file = std::fs::File::create(&temporary)?;
        use std::io::Write;
        file.write_all(text.as_bytes())?;
    }
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.into());
    }
    Ok(())
}

pub fn rendezvous_path() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".agents-anywhere")
        .join("dsh-bridge")
        .join("connector.json")
}

pub fn router_directory() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".agents-anywhere").join("router")
}

/// Locate the installed Go Router binary.
pub fn find_router_binary() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(configured) = std::env::var("AA_MESHCALL_ROUTER") {
        if !configured.trim().is_empty() {
            candidates.push(PathBuf::from(configured));
        }
    }
    candidates.push(PathBuf::from(
        "/opt/DSH NEXT/resources/app.asar.unpacked/node_modules/meshcall-router-linux-x64/bin/meshcall-router",
    ));
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        candidates.push(
            home.join(
                ".dsh/desktop-deps/node_modules/meshcall-router-linux-x64/bin/meshcall-router",
            ),
        );
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            candidates.push(dir.join("meshcall-router"));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

pub struct RouterProcess {
    child: Mutex<Child>,
    stdin: Mutex<Option<ChildStdin>>,
    socket: PathBuf,
    pub ready: Value,
}

impl RouterProcess {
    /// Spawn the Go Router; its stdin must stay open for the lifetime of this process.
    pub async fn spawn(
        binary: &Path,
        socket: &Path,
        auth_file: &Path,
    ) -> Result<RouterProcess, ConnectorError> {
        if let Some(parent) = socket.parent() {
            std::fs::create_dir_all(parent)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
        if socket.exists() && !socket_is_live(socket) {
            let _ = std::fs::remove_file(socket);
        }
        let mut command = Command::new(binary);
        command
            .arg("--shutdown-on-stdin-close")
            .arg("--max-frame-size")
            .arg(MAX_FRAME_SIZE.to_string())
            .arg("--unix-socket")
            .arg(socket)
            .arg("--auth-file")
            .arg(auth_file)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command.spawn().map_err(|error| {
            ConnectorError::Invalid(format!("failed to start meshcall router: {error}"))
        })?;
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ConnectorError::Invalid("router stdout unavailable".to_string()))?;
        let stderr = child.stderr.take();
        if let Some(mut stderr) = stderr {
            tokio::spawn(async move {
                let mut lines = BufReader::new(&mut stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!(target: "meshcall_router", "{line}");
                }
            });
        }
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let ready = tokio::time::timeout(Duration::from_secs(10), reader.read_line(&mut line))
            .await
            .map_err(|_| {
                ConnectorError::Invalid("meshcall router did not become ready".to_string())
            })??;
        if ready == 0 {
            return Err(ConnectorError::Invalid(
                "meshcall router exited before becoming ready".to_string(),
            ));
        }
        let value: Value = serde_json::from_str(line.trim()).map_err(|error| {
            ConnectorError::Invalid(format!("invalid meshcall router ready line: {error}"))
        })?;
        if value.get("kind").and_then(Value::as_str) != Some("router.ready") {
            return Err(ConnectorError::Invalid(format!(
                "unexpected meshcall router ready line: {}",
                line.trim()
            )));
        }
        // Keep draining stdout so the router never blocks on a full pipe.
        tokio::spawn(async move {
            let mut lines = reader.lines();
            while let Ok(Some(line)) = lines.next_line().await {
                tracing::debug!(target: "meshcall_router", "stdout: {line}");
            }
        });
        Ok(RouterProcess {
            child: Mutex::new(child),
            stdin: Mutex::new(stdin),
            socket: socket.to_path_buf(),
            ready: value,
        })
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    pub async fn stop(&self) {
        // Closing stdin asks the router to shut down; then wait briefly and kill.
        if let Some(mut stdin) = self.stdin.lock().await.take() {
            let _ = stdin.shutdown().await;
            drop(stdin);
        }
        let mut child = self.child.lock().await;
        let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
        let _ = child.kill().await;
        let _ = std::fs::remove_file(&self.socket);
    }
}

fn socket_is_live(path: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(path).is_ok()
}

fn sweep_stale_sockets(directory: &Path) {
    if let Ok(entries) = std::fs::read_dir(directory) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) == Some("sock")
                && !socket_is_live(&path)
            {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// One Router and one set of per-role API keys, shared by the connector process.
pub struct Hub {
    pub instance_id: String,
    directory: PathBuf,
    keys: HashMap<String, String>,
    socket: PathBuf,
    router: Mutex<Option<Arc<RouterProcess>>>,
}

impl Hub {
    pub fn new() -> Self {
        let instance_id = random_hex(8);
        let mut keys = HashMap::new();
        for role in [CONNECTOR_ROLE, DSH_BRIDGE_ROLE, HOST_ROLE] {
            keys.insert(role.to_string(), api_key(role).0);
        }
        let directory = router_directory();
        let mut socket = directory.join(format!("{instance_id}.sock"));
        // Portable Unix socket path limit is 103 bytes.
        if socket.to_string_lossy().len() > 100 {
            socket = std::env::temp_dir()
                .join(format!("agents-anywhere-{}", std::process::id()))
                .join(format!("{instance_id}.sock"));
        }
        Self {
            instance_id,
            directory,
            keys,
            socket,
            router: Mutex::new(None),
        }
    }

    pub fn key(&self, role: &str) -> String {
        self.keys.get(role).cloned().unwrap_or_default()
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    pub fn endpoint_json(&self) -> Value {
        json!({"unixPath": self.socket.display().to_string()})
    }

    pub fn auth_document(&self) -> Value {
        let mut entries = Vec::new();
        for role in [CONNECTOR_ROLE, DSH_BRIDGE_ROLE, HOST_ROLE] {
            let key = self.key(role);
            let digest = hex(&Sha256::digest(key.as_bytes()));
            let (register, call) = role_permissions(role);
            entries.push(json!({
                "id": role.replace('_', "-"),
                "key_hash": digest,
                "roles": if register.is_empty() { json!(["client"]) } else { json!(["client", "server"]) },
                "register": register,
                "call": call,
            }));
        }
        json!({"api_keys": entries})
    }

    /// Start the router if it is not running; returns the running router.
    pub async fn ensure_started(&self) -> Result<Arc<RouterProcess>, ConnectorError> {
        let mut guard = self.router.lock().await;
        if let Some(router) = guard.as_ref() {
            return Ok(router.clone());
        }
        let binary = find_router_binary().ok_or_else(|| {
            ConnectorError::Invalid(
                "meshcall-router binary was not found on this device".to_string(),
            )
        })?;
        sweep_stale_sockets(&self.directory);
        let auth_file = self
            .directory
            .join(format!("{}.auth.json", self.instance_id));
        write_private_json(&auth_file, &self.auth_document())?;
        let started = RouterProcess::spawn(&binary, &self.socket, &auth_file).await;
        // The Router reads its accounts once, at startup.
        let _ = std::fs::remove_file(&auth_file);
        let router = Arc::new(started?);
        *guard = Some(router.clone());
        Ok(router)
    }

    pub async fn stop(&self) {
        let router = self.router.lock().await.take();
        if let Some(router) = router {
            router.stop().await;
        }
    }

    pub async fn running(&self) -> bool {
        self.router.lock().await.is_some()
    }
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// MeshCall errors and handler types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct RpcError {
    pub code: String,
    pub message: String,
    pub retryable: bool,
    pub details: Option<Value>,
}

impl RpcError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            retryable: false,
            details: None,
        }
    }

    pub fn retryable(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            retryable: true,
            details: None,
        }
    }

    pub fn to_frame(&self, call_id: &str) -> Value {
        let mut error = json!({
            "code": self.code,
            "message": self.message,
            "retryable": self.retryable,
        });
        if let Some(details) = &self.details {
            error["details"] = details.clone();
        }
        json!({"kind": "call.error", "call_id": call_id, "error": error})
    }
}

pub type BoxFuture<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>>;
pub type UnaryHandler =
    Arc<dyn Fn(Value, Value) -> BoxFuture<Result<Value, RpcError>> + Send + Sync>;
pub type ClientStreamHandler = Arc<
    dyn Fn(Value, Value, mpsc::Receiver<Value>) -> BoxFuture<Result<Value, RpcError>> + Send + Sync,
>;
pub type ServerStreamHandler =
    Arc<dyn Fn(Value, Value, mpsc::Sender<Value>) -> BoxFuture<Result<(), RpcError>> + Send + Sync>;

#[derive(Clone)]
pub enum Handler {
    Unary(UnaryHandler),
    ClientStream(ClientStreamHandler),
    ServerStream(ServerStreamHandler),
}

pub struct MethodDef {
    pub name: String,
    pub stream: &'static str,
    pub handler: Handler,
}

pub struct ServiceDef {
    pub name: String,
    pub methods: Vec<MethodDef>,
}

impl ServiceDef {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            methods: Vec::new(),
        }
    }

    pub fn unary<F>(mut self, name: &str, handler: F) -> Self
    where
        F: Fn(Value, Value) -> BoxFuture<Result<Value, RpcError>> + Send + Sync + 'static,
    {
        self.methods.push(MethodDef {
            name: name.to_string(),
            stream: "unary",
            handler: Handler::Unary(Arc::new(handler)),
        });
        self
    }

    pub fn client_stream<F>(mut self, name: &str, handler: F) -> Self
    where
        F: Fn(Value, Value, mpsc::Receiver<Value>) -> BoxFuture<Result<Value, RpcError>>
            + Send
            + Sync
            + 'static,
    {
        self.methods.push(MethodDef {
            name: name.to_string(),
            stream: "client_stream",
            handler: Handler::ClientStream(Arc::new(handler)),
        });
        self
    }

    pub fn server_stream<F>(mut self, name: &str, handler: F) -> Self
    where
        F: Fn(Value, Value, mpsc::Sender<Value>) -> BoxFuture<Result<(), RpcError>>
            + Send
            + Sync
            + 'static,
    {
        self.methods.push(MethodDef {
            name: name.to_string(),
            stream: "server_stream",
            handler: Handler::ServerStream(Arc::new(handler)),
        });
        self
    }

    fn registration(&self) -> Value {
        let methods: Vec<Value> = self
            .methods
            .iter()
            .map(|method| {
                json!({
                    "name": method.name,
                    "stream": method.stream,
                    "balance": {"kind": "round_robin"},
                })
            })
            .collect();
        json!({"name": self.name, "methods": methods})
    }
}

// ---------------------------------------------------------------------------
// WebSocket frame plumbing
// ---------------------------------------------------------------------------

type Writer = Arc<
    Mutex<
        futures_util::stream::SplitSink<
            tokio_tungstenite::WebSocketStream<tokio::net::UnixStream>,
            Message,
        >,
    >,
>;

async fn send_frame(writer: &Writer, frame: &Value) -> Result<(), String> {
    let text = serde_json::to_string(frame).map_err(|error| error.to_string())?;
    if text.len() > MAX_FRAME_SIZE {
        return Err("frame too large".to_string());
    }
    writer
        .lock()
        .await
        .send(Message::Text(text.into()))
        .await
        .map_err(|error| error.to_string())
}

async fn connect_ws(
    socket: &Path,
    key: &str,
) -> Result<
    (
        Writer,
        futures_util::stream::SplitStream<
            tokio_tungstenite::WebSocketStream<tokio::net::UnixStream>,
        >,
    ),
    String,
> {
    let stream = UnixStream::connect(socket)
        .await
        .map_err(|error| format!("connect router: {error}"))?;
    let mut request = "ws://localhost/"
        .into_client_request()
        .map_err(|error| error.to_string())?;
    request.headers_mut().insert(
        "authorization",
        HeaderValue::from_str(&format!("Bearer {key}")).map_err(|error| error.to_string())?,
    );
    let (websocket, _response) = tokio_tungstenite::client_async(request, stream)
        .await
        .map_err(|error| format!("meshcall websocket handshake: {error}"))?;
    let (write, read) = websocket.split();
    Ok((Arc::new(Mutex::new(write)), read))
}

async fn send_pong(writer: &Writer, nonce: &str) {
    let _ = send_frame(writer, &json!({"kind": "pong", "nonce": nonce})).await;
}

// ---------------------------------------------------------------------------
// Client side: call Bridge services through the Router
// ---------------------------------------------------------------------------

struct PendingCall {
    result: oneshot::Sender<Result<Value, RpcError>>,
    stream_items: Option<mpsc::UnboundedSender<Value>>,
}

struct ClientState {
    calls: Mutex<HashMap<String, PendingCall>>,
    input_credit: Mutex<HashMap<String, InputCredit>>,
}

struct InputCredit {
    credit: u32,
    closed: bool,
    notify: Arc<Notify>,
}

#[derive(Clone)]
pub struct MeshClient {
    writer: Writer,
    state: Arc<ClientState>,
    peer_id: String,
    instance_id: String,
    next_id: Arc<AtomicU64>,
    reader: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl MeshClient {
    pub async fn connect(socket: &Path, key: &str, peer_id: &str) -> Result<Self, String> {
        let (writer, mut read) = connect_ws(socket, key).await?;
        let instance_id = peer_id.to_string();
        let hello = json!({
            "kind": "hello",
            "protocol": PROTOCOL_VERSION,
            "role": "client",
            "peer_id": peer_id,
        });
        send_frame(&writer, &hello).await?;
        let ack = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match read.next().await {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(value) = serde_json::from_str::<Value>(text.as_str()) {
                            if value.get("kind").and_then(Value::as_str) == Some("hello.ack") {
                                return Ok(value);
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => {
                        return Err("router closed during hello".to_string())
                    }
                    Some(Err(error)) => return Err(error.to_string()),
                    _ => {}
                }
            }
        })
        .await
        .map_err(|_| "router hello timed out".to_string())??;
        if ack.get("protocol").and_then(Value::as_str) != Some(PROTOCOL_VERSION) {
            return Err(format!("unsupported meshcall protocol: {ack}"));
        }
        let state = Arc::new(ClientState {
            calls: Mutex::new(HashMap::new()),
            input_credit: Mutex::new(HashMap::new()),
        });
        let reader_state = state.clone();
        let reader_writer = writer.clone();
        // Keepalive: a Router drops a peer that stays silent past its idle timeout.
        let ping_writer = writer.clone();
        let ping_task = tokio::spawn(async move {
            loop {
                tokio::time::sleep(PING_INTERVAL).await;
                let nonce = format!("cli-{}", random_nonce());
                if send_frame(&ping_writer, &json!({"kind": "ping", "nonce": nonce}))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        let handle = tokio::spawn(async move {
            loop {
                match read.next().await {
                    Some(Ok(Message::Text(text))) => {
                        let Ok(frame) = serde_json::from_str::<Value>(text.as_str()) else {
                            continue;
                        };
                        handle_client_frame(&reader_state, &reader_writer, frame).await;
                    }
                    Some(Ok(Message::Ping(payload))) => {
                        let _ = reader_writer
                            .lock()
                            .await
                            .send(Message::Pong(payload))
                            .await;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
            ping_task.abort();
            // Fail every in-flight call.
            let mut calls = reader_state.calls.lock().await;
            for (_, pending) in calls.drain() {
                let _ = pending.result.send(Err(RpcError::retryable(
                    "unavailable",
                    "router connection closed",
                )));
            }
        });
        Ok(Self {
            writer,
            state,
            peer_id: peer_id.to_string(),
            instance_id,
            next_id: Arc::new(AtomicU64::new(1)),
            reader: Arc::new(Mutex::new(Some(handle))),
        })
    }

    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    fn call_id(&self) -> String {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        format!("rust-{}-{}-{}", std::process::id(), self.peer_id, id)
    }

    async fn open_call(
        &self,
        service: &str,
        method: &str,
        payload: Value,
        metadata: Option<Value>,
        timeout: Option<Duration>,
    ) -> Result<
        (
            String,
            oneshot::Receiver<Result<Value, RpcError>>,
            Option<mpsc::UnboundedReceiver<Value>>,
        ),
        RpcError,
    > {
        let call_id = self.call_id();
        let (result_tx, result_rx) = oneshot::channel();
        let (stream_tx, stream_rx) = mpsc::unbounded_channel();
        let pending = PendingCall {
            result: result_tx,
            stream_items: Some(stream_tx),
        };
        self.state
            .calls
            .lock()
            .await
            .insert(call_id.clone(), pending);
        let mut frame = json!({
            "kind": "call.open",
            "call_id": call_id,
            "service": service,
            "method": method,
            "payload": payload,
        });
        if let Some(metadata) = metadata {
            frame["metadata"] = metadata;
        }
        if let Some(timeout) = timeout {
            let ms = timeout.as_millis().max(1) as u64;
            frame["timeout_ms"] = json!(ms);
        }
        if let Err(error) = send_frame(&self.writer, &frame).await {
            self.state.calls.lock().await.remove(&call_id);
            return Err(RpcError::retryable(
                "unavailable",
                format!("router send failed: {error}"),
            ));
        }
        Ok((call_id, result_rx, Some(stream_rx)))
    }

    pub async fn call_unary(
        &self,
        service: &str,
        method: &str,
        payload: Value,
        metadata: Option<Value>,
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        let (call_id, result_rx, _) = self
            .open_call(service, method, payload, metadata, Some(timeout))
            .await?;
        let outcome = tokio::time::timeout(timeout, result_rx).await;
        let outcome = match outcome {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(RpcError::retryable("unavailable", "call channel closed")),
            Err(_) => {
                let _ = send_frame(
                    &self.writer,
                    &json!({"kind": "call.cancel", "call_id": call_id, "reason": "deadline_exceeded"}),
                )
                .await;
                Err(RpcError::new("deadline_exceeded", "call timed out"))
            }
        };
        self.state.calls.lock().await.remove(&call_id);
        outcome
    }

    pub async fn call_server_stream(
        &self,
        service: &str,
        method: &str,
        payload: Value,
        metadata: Option<Value>,
    ) -> Result<
        (
            mpsc::UnboundedReceiver<Value>,
            mpsc::UnboundedReceiver<Result<Value, RpcError>>,
        ),
        RpcError,
    > {
        let (call_id, result_rx, stream_rx) = self
            .open_call(service, method, payload, metadata, None)
            .await?;
        // Grant the server its initial output credit.
        send_frame(
            &self.writer,
            &json!({
                "kind": "stream.window",
                "call_id": call_id,
                "direction": "server",
                "credit": INITIAL_STREAM_CREDIT,
            }),
        )
        .await
        .map_err(|error| RpcError::retryable("unavailable", error))?;
        let (done_tx, done_rx) = mpsc::unbounded_channel();
        let state = self.state.clone();
        let call = call_id.clone();
        tokio::spawn(async move {
            let _ = done_tx.send(result_rx.await.unwrap_or_else(|_| {
                Err(RpcError::retryable("unavailable", "call channel closed"))
            }));
            state.calls.lock().await.remove(&call);
        });
        Ok((stream_rx.expect("stream channel"), done_rx))
    }

    /// Send a client stream call (ingestSnapshot), waiting for input windows.
    pub async fn call_client_stream(
        &self,
        service: &str,
        method: &str,
        payload: Value,
        metadata: Option<Value>,
        items: Vec<Value>,
        timeout: Duration,
    ) -> Result<Value, RpcError> {
        let call_id = self.call_id();
        let (result_tx, result_rx) = oneshot::channel();
        self.state.calls.lock().await.insert(
            call_id.clone(),
            PendingCall {
                result: result_tx,
                stream_items: None,
            },
        );
        let notify = Arc::new(Notify::new());
        self.state.input_credit.lock().await.insert(
            call_id.clone(),
            InputCredit {
                credit: 0,
                closed: false,
                notify: notify.clone(),
            },
        );
        let mut frame = json!({
            "kind": "call.open",
            "call_id": call_id,
            "service": service,
            "method": method,
            "payload": payload,
        });
        if let Some(metadata) = metadata {
            frame["metadata"] = metadata;
        }
        frame["timeout_ms"] = json!(timeout.as_millis().max(1) as u64);
        if let Err(error) = send_frame(&self.writer, &frame).await {
            self.state.calls.lock().await.remove(&call_id);
            self.state.input_credit.lock().await.remove(&call_id);
            return Err(RpcError::retryable(
                "unavailable",
                format!("router send failed: {error}"),
            ));
        }
        let pump = async {
            for (sequence, item) in items.into_iter().enumerate() {
                loop {
                    let waited = {
                        let mut credit = self.state.input_credit.lock().await;
                        match credit.get_mut(&call_id) {
                            Some(entry) if entry.closed => {
                                return Err(RpcError::new("cancelled", "call closed"))
                            }
                            Some(entry) if entry.credit > 0 => {
                                entry.credit -= 1;
                                true
                            }
                            _ => false,
                        }
                    };
                    if waited {
                        break;
                    }
                    let notified = notify.notified();
                    let still = {
                        let credit = self.state.input_credit.lock().await;
                        credit
                            .get(&call_id)
                            .is_some_and(|entry| !entry.closed && entry.credit == 0)
                    };
                    if still {
                        notified.await;
                    }
                }
                send_frame(
                    &self.writer,
                    &json!({
                        "kind": "stream.item",
                        "call_id": call_id,
                        "direction": "client",
                        "sequence": sequence,
                        "payload": item,
                    }),
                )
                .await
                .map_err(|error| RpcError::retryable("unavailable", error))?;
            }
            send_frame(
                &self.writer,
                &json!({"kind": "stream.end", "call_id": call_id, "direction": "client"}),
            )
            .await
            .map_err(|error| RpcError::retryable("unavailable", error))?;
            Ok::<(), RpcError>(())
        };
        let outcome = tokio::time::timeout(timeout, async {
            let mut pump = std::pin::pin!(pump);
            let mut result_rx = result_rx;
            let pump_result = tokio::select! {
                pumped = &mut pump => Some(pumped),
                result = &mut result_rx => {
                    return match result {
                        Ok(outcome) => outcome,
                        Err(_) => Err(RpcError::retryable("unavailable", "call channel closed")),
                    };
                }
            };
            if let Some(Err(error)) = pump_result {
                return Err(error);
            }
            match result_rx.await {
                Ok(outcome) => outcome,
                Err(_) => Err(RpcError::retryable("unavailable", "call channel closed")),
            }
        })
        .await;
        self.state.calls.lock().await.remove(&call_id);
        self.state.input_credit.lock().await.remove(&call_id);
        match outcome {
            Ok(result) => result,
            Err(_) => {
                let _ = send_frame(
                    &self.writer,
                    &json!({"kind": "call.cancel", "call_id": call_id, "reason": "deadline_exceeded"}),
                )
                .await;
                Err(RpcError::new("deadline_exceeded", "call timed out"))
            }
        }
    }

    pub async fn cancel(&self, call_id: &str) {
        let _ = send_frame(
            &self.writer,
            &json!({"kind": "call.cancel", "call_id": call_id, "reason": "caller_cancelled"}),
        )
        .await;
    }

    pub async fn close(&self) {
        if let Some(handle) = self.reader.lock().await.take() {
            handle.abort();
        }
        let _ = self.writer.lock().await.close().await;
    }
}

async fn handle_client_frame(state: &Arc<ClientState>, writer: &Writer, frame: Value) {
    match frame.get("kind").and_then(Value::as_str).unwrap_or("") {
        "ping" => {
            if let Some(nonce) = frame.get("nonce").and_then(Value::as_str) {
                send_pong(writer, nonce).await;
            }
        }
        "call.result" => {
            let Some(call_id) = frame.get("call_id").and_then(Value::as_str) else {
                return;
            };
            if let Some(pending) = state.calls.lock().await.remove(call_id) {
                let payload = frame.get("payload").cloned().unwrap_or(Value::Null);
                let _ = pending.result.send(Ok(payload));
            }
        }
        "call.error" => {
            let Some(call_id) = frame.get("call_id").and_then(Value::as_str) else {
                return;
            };
            let error = frame
                .get("error")
                .cloned()
                .unwrap_or_else(|| json!({"code": "internal", "message": "call failed"}));
            let rpc = RpcError {
                code: error
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("internal")
                    .to_string(),
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("call failed")
                    .to_string(),
                retryable: error
                    .get("retryable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                details: error.get("details").cloned(),
            };
            if let Some(pending) = state.calls.lock().await.remove(call_id) {
                let _ = pending.result.send(Err(rpc));
            }
        }
        "stream.item" => {
            let Some(call_id) = frame.get("call_id").and_then(Value::as_str) else {
                return;
            };
            if frame.get("direction").and_then(Value::as_str) != Some("server") {
                return;
            }
            let payload = frame.get("payload").cloned().unwrap_or(Value::Null);
            let mut calls = state.calls.lock().await;
            if let Some(pending) = calls.get_mut(call_id) {
                if let Some(sender) = &pending.stream_items {
                    let _ = sender.send(payload);
                }
            }
            drop(calls);
            // Grant one more item credit as the item is delivered.
            let _ = send_frame(
                writer,
                &json!({
                    "kind": "stream.window",
                    "call_id": call_id,
                    "direction": "server",
                    "credit": 1,
                }),
            )
            .await;
        }
        "stream.end" => {
            let Some(call_id) = frame.get("call_id").and_then(Value::as_str) else {
                return;
            };
            if frame.get("direction").and_then(Value::as_str) != Some("server") {
                return;
            }
            let mut calls = state.calls.lock().await;
            if let Some(pending) = calls.get_mut(call_id) {
                pending.stream_items = None;
            }
        }
        "stream.window" => {
            let Some(call_id) = frame.get("call_id").and_then(Value::as_str) else {
                return;
            };
            if frame.get("direction").and_then(Value::as_str) != Some("client") {
                return;
            }
            let credit = frame.get("credit").and_then(Value::as_u64).unwrap_or(0) as u32;
            let notify = {
                let mut credits = state.input_credit.lock().await;
                credits.get_mut(call_id).map(|entry| {
                    entry.credit = entry.credit.saturating_add(credit);
                    entry.notify.clone()
                })
            };
            if let Some(notify) = notify {
                notify.notify_waiters();
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Server side: register services on the Router and answer routed calls
// ---------------------------------------------------------------------------

pub struct ServiceHost {
    services: Arc<Vec<ServiceDef>>,
    instance_id: String,
}

impl ServiceHost {
    /// Connect as a server role, register the services, and serve calls until the
    /// connection ends or `shutdown` is notified.
    pub async fn serve(
        hub: Arc<Hub>,
        key_role: &str,
        instance_id: &str,
        services: Vec<ServiceDef>,
        shutdown: Arc<Notify>,
    ) -> Result<(), String> {
        let host = ServiceHost {
            services: Arc::new(services),
            instance_id: instance_id.to_string(),
        };
        let socket = hub.socket().to_path_buf();
        let key = hub.key(key_role);
        let peer_id = format!("connector-{}", hub.instance_id);
        let (writer, mut read) = connect_ws(&socket, &key).await?;
        let hello = json!({
            "kind": "hello",
            "protocol": PROTOCOL_VERSION,
            "role": "server",
            "peer_id": peer_id,
            "instance_id": instance_id,
        });
        send_frame(&writer, &hello).await?;
        loop {
            match tokio::time::timeout(Duration::from_secs(10), read.next()).await {
                Ok(Some(Ok(Message::Text(text)))) => {
                    if let Ok(value) = serde_json::from_str::<Value>(text.as_str()) {
                        match value.get("kind").and_then(Value::as_str) {
                            Some("hello.ack") => break,
                            Some("call.open") => {
                                // Router routed a call before our register ack; ignore.
                                let _ = &host;
                            }
                            _ => {}
                        }
                    }
                }
                Ok(Some(Ok(Message::Close(_)))) | Ok(None) => {
                    return Err("router closed during server hello".to_string())
                }
                Ok(Some(Err(error))) => return Err(error.to_string()),
                Ok(Some(Ok(_))) => {}
                Err(_) => return Err("router server hello timed out".to_string()),
            }
        }
        let registered: Vec<Value> = host.services.iter().map(ServiceDef::registration).collect();
        send_frame(
            &writer,
            &json!({
                "kind": "server.register",
                "instance_id": host.instance_id,
                "services": registered,
            }),
        )
        .await?;
        // Wait for server.register.ack.
        loop {
            match tokio::time::timeout(Duration::from_secs(10), read.next()).await {
                Ok(Some(Ok(Message::Text(text)))) => {
                    if let Ok(value) = serde_json::from_str::<Value>(text.as_str()) {
                        if value.get("kind").and_then(Value::as_str) == Some("server.register.ack")
                        {
                            break;
                        }
                    }
                }
                Ok(Some(Ok(Message::Close(_)))) | Ok(None) => {
                    return Err("router closed before register ack".to_string())
                }
                Ok(Some(Err(error))) => return Err(error.to_string()),
                Ok(Some(Ok(_))) => {}
                Err(_) => return Err("router register ack timed out".to_string()),
            }
        }
        tracing::info!(instance_id = %host.instance_id, services = ?host.services.iter().map(|service| service.name.clone()).collect::<Vec<_>>(), "registered meshcall services on local router");
        // Keepalive: a Router drops peers that stay silent past its idle timeout.
        let ping_handle = {
            let writer = writer.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(PING_INTERVAL).await;
                    let nonce = format!("srv-{}", random_nonce());
                    if send_frame(&writer, &json!({"kind": "ping", "nonce": nonce}))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            })
        };

        // Per-call input channels for client streams.
        let inputs: Arc<Mutex<HashMap<String, mpsc::Sender<Value>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let tasks: Arc<Mutex<HashMap<String, JoinHandle<()>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let credits = Arc::new(CreditPool::default());
        let shutdown_notify = shutdown.notified();
        tokio::pin!(shutdown_notify);
        loop {
            let message = tokio::select! {
                _ = &mut shutdown_notify => break,
                message = read.next() => message,
            };
            let message = match message {
                Some(Ok(message)) => message,
                _ => break,
            };
            match message {
                Message::Text(text) => {
                    let Ok(frame) = serde_json::from_str::<Value>(text.as_str()) else {
                        continue;
                    };
                    let frame_kind = frame
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    tracing::trace!(kind = %frame_kind, "service host frame");
                    match frame_kind.as_str() {
                        "ping" => {
                            if let Some(nonce) = frame.get("nonce").and_then(Value::as_str) {
                                send_pong(&writer, nonce).await;
                            }
                        }
                        "call.open" => {
                            let Some(call_id) = frame
                                .get("call_id")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                            else {
                                continue;
                            };
                            let service = frame
                                .get("service")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let method_name = frame
                                .get("method")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let payload = frame.get("payload").cloned().unwrap_or(Value::Null);
                            let metadata =
                                frame.get("metadata").cloned().unwrap_or_else(|| json!({}));
                            let definition = host
                                .services
                                .iter()
                                .find(|entry| entry.name == service)
                                .and_then(|service| {
                                    service
                                        .methods
                                        .iter()
                                        .find(|method| method.name == method_name)
                                });
                            let Some(definition) = definition else {
                                let error = RpcError::new(
                                    "method_not_found",
                                    format!("Unknown method {service}.{method_name}"),
                                );
                                let _ = send_frame(&writer, &error.to_frame(&call_id)).await;
                                continue;
                            };
                            let handler = definition.handler.clone();
                            let _stream_kind = definition.stream;
                            credits
                                .notify
                                .lock()
                                .await
                                .insert(call_id.clone(), credits.token(&call_id));
                            let writer_clone = writer.clone();
                            let inputs_clone = inputs.clone();
                            let tasks_clone = tasks.clone();
                            let credits = credits.clone();
                            let call = call_id.clone();
                            let handle = tokio::spawn(async move {
                                let result = match handler {
                                    Handler::Unary(function) => function(payload, metadata).await,
                                    Handler::ClientStream(function) => {
                                        let (tx, rx) = mpsc::channel(64);
                                        inputs_clone.lock().await.insert(call.clone(), tx);
                                        let _ = send_frame(
                                            &writer_clone,
                                            &json!({
                                                "kind": "stream.window",
                                                "call_id": call,
                                                "direction": "client",
                                                "credit": INITIAL_STREAM_CREDIT,
                                            }),
                                        )
                                        .await;
                                        function(payload, metadata, rx).await
                                    }
                                    Handler::ServerStream(function) => {
                                        let (tx, mut rx) = mpsc::channel(16);
                                        let writer = writer_clone.clone();
                                        let end_call_id = call.clone();
                                        let _ = &writer;
                                        let producer = tokio::spawn(async move {
                                            function(payload, metadata, tx).await
                                        });
                                        let mut sequence = 0u64;
                                        let notify = credits
                                            .notify
                                            .lock()
                                            .await
                                            .get(&call)
                                            .cloned()
                                            .unwrap_or_else(|| Arc::new(Notify::new()));
                                        while let Some(item) = rx.recv().await {
                                            loop {
                                                let granted = {
                                                    let mut map = credits.credits.lock().await;
                                                    match map.get_mut(&call) {
                                                        Some(value) if *value > 0 => {
                                                            *value -= 1;
                                                            true
                                                        }
                                                        _ => false,
                                                    }
                                                };
                                                if granted {
                                                    break;
                                                }
                                                let notified = notify.notified();
                                                let still_zero = {
                                                    let map = credits.credits.lock().await;
                                                    map.get(&call).is_none_or(|value| *value == 0)
                                                };
                                                if still_zero {
                                                    notified.await;
                                                }
                                            }
                                            if send_frame(
                                                &writer_clone,
                                                &json!({
                                                    "kind": "stream.item",
                                                    "call_id": call,
                                                    "direction": "server",
                                                    "sequence": sequence,
                                                    "payload": item,
                                                }),
                                            )
                                            .await
                                            .is_err()
                                            {
                                                break;
                                            }
                                            sequence += 1;
                                        }
                                        credits.credits.lock().await.remove(&call);
                                        credits.notify.lock().await.remove(&call);
                                        let _ = send_frame(
                                            &writer_clone,
                                            &json!({
                                                "kind": "stream.end",
                                                "call_id": end_call_id,
                                                "direction": "server",
                                            }),
                                        )
                                        .await;
                                        match producer.await {
                                            Ok(Ok(())) => Ok(Value::Null),
                                            Ok(Err(error)) => Err(error),
                                            Err(_) => Err(RpcError::new(
                                                "internal",
                                                "stream producer failed",
                                            )),
                                        }
                                    }
                                };
                                match &result {
                                    Ok(value) => {
                                        let _ = send_frame(
                                            &writer_clone,
                                            &json!({"kind": "call.result", "call_id": call, "payload": value}),
                                        )
                                        .await;
                                    }
                                    Err(error) => {
                                        let _ =
                                            send_frame(&writer_clone, &error.to_frame(&call)).await;
                                    }
                                }
                                inputs_clone.lock().await.remove(&call);
                                tasks_clone.lock().await.remove(&call);
                            });
                            tasks.lock().await.insert(call_id, handle);
                        }
                        "stream.item" => {
                            let Some(call_id) = frame.get("call_id").and_then(Value::as_str) else {
                                continue;
                            };
                            if frame.get("direction").and_then(Value::as_str) != Some("client") {
                                continue;
                            }
                            let payload = frame.get("payload").cloned().unwrap_or(Value::Null);
                            let sender = inputs.lock().await.get(call_id).cloned();
                            if let Some(sender) = sender {
                                if sender.send(payload).await.is_ok() {
                                    let _ = send_frame(
                                        &writer,
                                        &json!({
                                            "kind": "stream.window",
                                            "call_id": call_id,
                                            "direction": "client",
                                            "credit": 1,
                                        }),
                                    )
                                    .await;
                                }
                            }
                        }
                        "stream.end" => {
                            let Some(call_id) = frame.get("call_id").and_then(Value::as_str) else {
                                continue;
                            };
                            if frame.get("direction").and_then(Value::as_str) == Some("client") {
                                inputs.lock().await.remove(call_id);
                            }
                        }
                        "stream.window" => {
                            let Some(call_id) = frame.get("call_id").and_then(Value::as_str) else {
                                continue;
                            };
                            if frame.get("direction").and_then(Value::as_str) == Some("server") {
                                let credit =
                                    frame.get("credit").and_then(Value::as_u64).unwrap_or(0) as u32;
                                {
                                    let mut map = credits.credits.lock().await;
                                    *map.entry(call_id.to_string()).or_insert(0) += credit;
                                }
                                let notify = credits.notify.lock().await.get(call_id).cloned();
                                if let Some(notify) = notify {
                                    notify.notify_waiters();
                                }
                            }
                        }
                        "call.cancel" => {
                            if let Some(call_id) = frame.get("call_id").and_then(Value::as_str) {
                                if let Some(task) = tasks.lock().await.remove(call_id) {
                                    task.abort();
                                }
                                inputs.lock().await.remove(call_id);
                            }
                        }
                        _ => {}
                    }
                }
                Message::Ping(payload) => {
                    let _ = writer.lock().await.send(Message::Pong(payload)).await;
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        ping_handle.abort();
        for (_, task) in tasks.lock().await.drain() {
            task.abort();
        }
        let _ = host;
        Ok(())
    }
}

#[derive(Default)]
struct CreditPool {
    credits: Mutex<HashMap<String, u32>>,
    notify: Mutex<HashMap<String, Arc<Notify>>>,
}

impl CreditPool {
    fn token(&self, _call_id: &str) -> Arc<Notify> {
        Arc::new(Notify::new())
    }
}
