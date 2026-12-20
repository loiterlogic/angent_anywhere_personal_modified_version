use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::state::{create_dir_mode, now_ms, set_mode, VERSION};

const CONNECTOR_BIN_EMBED: &[u8] = include_bytes!(env!("AA_CONNECTOR_BIN_EMBED_PATH"));
const CONNECTOR_BIN_SHA256: &str = env!("AA_CONNECTOR_BIN_SHA256");

fn file_sha256(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Materialize the bundled connector binary under `~/.agentary/desktop/connector-bin/<version>/`.
pub fn ensure_binary(root: &Path) -> Result<PathBuf, String> {
    let dir = root.join("connector-bin").join(VERSION);
    create_dir_mode(&dir, 0o700)?;
    let path = dir.join("aa-connector");
    let up_to_date = fs::metadata(&path)
        .map(|meta| meta.len() == CONNECTOR_BIN_EMBED.len() as u64)
        .unwrap_or(false)
        && file_sha256(&path)
            .map(|hash| hash == CONNECTOR_BIN_SHA256)
            .unwrap_or(false);
    if !up_to_date {
        let tmp = dir.join(format!(".aa-connector.tmp-{}", std::process::id()));
        fs::write(&tmp, CONNECTOR_BIN_EMBED)
            .map_err(|e| format!("物化 Connector 二进制失败：{e}"))?;
        set_mode(&tmp, 0o755);
        fs::rename(&tmp, &path).map_err(|e| format!("物化 Connector 二进制失败：{e}"))?;
        set_mode(&path, 0o755);
    }
    Ok(path)
}

pub fn append_log(path: &Path, line: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{line}");
    }
}

pub fn read_tail(path: &Path, max_lines: usize) -> String {
    let Ok(mut file) = File::open(path) else {
        return String::new();
    };
    let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    let max_bytes: u64 = 256 * 1024;
    let start = len.saturating_sub(max_bytes);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut buffer = Vec::new();
    if file.read_to_end(&mut buffer).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&buffer);
    let mut lines: Vec<&str> = text.lines().collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    let from = lines.len().saturating_sub(max_lines);
    lines[from..].join("\n")
}

pub struct ConnectorSpec {
    pub connector_id: String,
    pub bin_path: PathBuf,
    pub config_path: PathBuf,
    pub connector_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub proxy: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorStatus {
    pub state: String,
    pub pid: Option<u32>,
    pub connector_id: Option<String>,
    pub control_ready: bool,
    pub running: bool,
    pub auth_failed: bool,
    pub last_exit_code: Option<i32>,
    pub last_error: Option<String>,
    pub restart_attempt: u32,
    pub started_at: Option<u64>,
    pub logs_dir: Option<String>,
    pub config_path: Option<String>,
    pub binary_path: Option<String>,
    pub binary_version: String,
    pub last_line: Option<String>,
}

impl Default for ConnectorStatus {
    fn default() -> Self {
        Self {
            state: "stopped".into(),
            pid: None,
            connector_id: None,
            control_ready: false,
            running: false,
            auth_failed: false,
            last_exit_code: None,
            last_error: None,
            restart_attempt: 0,
            started_at: None,
            logs_dir: None,
            config_path: None,
            binary_path: None,
            binary_version: VERSION.into(),
            last_line: None,
        }
    }
}

struct Shared {
    status: Mutex<ConnectorStatus>,
    generation: AtomicU64,
}

enum Cmd {
    Set(Box<ConnectorSpec>),
    Stop(Option<Sender<()>>),
    Quit(Option<Sender<()>>),
}

pub struct Supervisor {
    tx: Sender<Cmd>,
    shared: Arc<Shared>,
}

impl Default for Supervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl Supervisor {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let shared = Arc::new(Shared {
            status: Mutex::new(ConnectorStatus::default()),
            generation: AtomicU64::new(0),
        });
        let thread_shared = shared.clone();
        thread::Builder::new()
            .name("connector-supervisor".into())
            .spawn(move || supervisor_loop(rx, thread_shared))
            .ok();
        Self { tx, shared }
    }

    pub fn status(&self) -> ConnectorStatus {
        self.shared.status.lock().unwrap().clone()
    }

    pub fn set_spec(&self, spec: ConnectorSpec) {
        {
            let mut status = self.shared.status.lock().unwrap();
            status.connector_id = Some(spec.connector_id.clone());
            status.logs_dir = Some(spec.logs_dir.display().to_string());
            status.config_path = Some(spec.config_path.display().to_string());
            status.binary_path = Some(spec.bin_path.display().to_string());
        }
        let _ = self.tx.send(Cmd::Set(Box::new(spec)));
    }

    pub fn stop(&self) {
        let (done_tx, done_rx) = mpsc::channel::<()>();
        if self.tx.send(Cmd::Stop(Some(done_tx))).is_ok() {
            let _ = done_rx.recv_timeout(Duration::from_secs(8));
        }
    }

    pub fn shutdown(&self) {
        let (done_tx, done_rx) = mpsc::channel::<()>();
        if self.tx.send(Cmd::Quit(Some(done_tx))).is_ok() {
            let _ = done_rx.recv_timeout(Duration::from_secs(8));
        }
    }
}

fn backoff_secs(attempt: u32) -> u64 {
    match attempt {
        0 | 1 => 3,
        2 => 5,
        3 => 10,
        4 => 20,
        _ => 30,
    }
}

fn kill_child(child: Option<Child>) -> Option<i32> {
    let mut child = child?;
    let pid = child.id() as i32;
    unsafe {
        libc::kill(-pid, libc::SIGTERM);
    }
    let deadline = Instant::now() + Duration::from_millis(1500);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return None,
        }
    }
    unsafe {
        libc::kill(-pid, libc::SIGKILL);
    }
    match child.wait() {
        Ok(status) => status.code(),
        Err(_) => None,
    }
}

fn supervisor_loop(rx: mpsc::Receiver<Cmd>, shared: Arc<Shared>) {
    let mut spec: Option<ConnectorSpec> = None;
    let mut child: Option<Child> = None;
    let mut restart_attempt: u32 = 0;
    let mut next_start: Option<Instant> = None;
    let mut started_instant: Option<Instant> = None;

    loop {
        let wait = if child.is_some() {
            Duration::from_millis(120)
        } else {
            Duration::from_millis(200)
        };
        match rx.recv_timeout(wait) {
            Ok(Cmd::Set(new_spec)) => {
                let logs_dir = new_spec.logs_dir.clone();
                if let Some(old) = child.take() {
                    shared.generation.fetch_add(1, Ordering::SeqCst);
                    let code = kill_child(Some(old));
                    append_log(
                        &logs_dir,
                        &format!("[supervisor] previous connector stopped code={code:?}"),
                    );
                }
                spec = Some(*new_spec);
                restart_attempt = 0;
                next_start = Some(Instant::now());
                started_instant = None;
                {
                    let mut status = shared.status.lock().unwrap();
                    status.state = "starting".into();
                    status.pid = None;
                    status.control_ready = false;
                    status.running = false;
                    status.auth_failed = false;
                    status.last_error = None;
                    status.restart_attempt = 0;
                    status.started_at = None;
                    status.last_line = None;
                }
            }
            Ok(Cmd::Stop(ack)) => {
                spec = None;
                next_start = None;
                started_instant = None;
                restart_attempt = 0;
                shared.generation.fetch_add(1, Ordering::SeqCst);
                kill_child(child.take());
                {
                    let mut status = shared.status.lock().unwrap();
                    status.state = "stopped".into();
                    status.pid = None;
                    status.control_ready = false;
                    status.running = false;
                    status.auth_failed = false;
                    status.last_error = None;
                    status.restart_attempt = 0;
                }
                if let Some(ack) = ack {
                    let _ = ack.send(());
                }
            }
            Ok(Cmd::Quit(ack)) => {
                shared.generation.fetch_add(1, Ordering::SeqCst);
                kill_child(child.take());
                {
                    let mut status = shared.status.lock().unwrap();
                    status.state = "stopped".into();
                    status.pid = None;
                    status.control_ready = false;
                    status.running = false;
                    status.auth_failed = false;
                }
                if let Some(ack) = ack {
                    let _ = ack.send(());
                }
                break;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                kill_child(child.take());
                break;
            }
        }

        if let Some(active) = child.as_mut() {
            match active.try_wait() {
                Ok(Some(exit)) => {
                    let code = exit.code();
                    child = None;
                    started_instant = None;
                    shared.generation.fetch_add(1, Ordering::SeqCst);
                    if let Some(current_spec) = spec.as_ref() {
                        append_log(
                            &current_spec.logs_dir,
                            &format!("[supervisor] connector exited code={code:?}"),
                        );
                        restart_attempt += 1;
                        let delay = backoff_secs(restart_attempt);
                        let message = match code {
                            Some(code) => {
                                format!("Connector 已退出（退出码 {code}），{delay} 秒后自动重启。")
                            }
                            None => format!("Connector 已被终止，{delay} 秒后自动重启。"),
                        };
                        {
                            let mut status = shared.status.lock().unwrap();
                            status.state = "backoff".into();
                            status.pid = None;
                            status.control_ready = false;
                            status.running = false;
                            status.auth_failed = false;
                            status.last_exit_code = code;
                            status.last_error = Some(message);
                            status.restart_attempt = restart_attempt;
                        }
                        next_start = Some(Instant::now() + Duration::from_secs(delay));
                    } else {
                        let mut status = shared.status.lock().unwrap();
                        status.state = "stopped".into();
                        status.pid = None;
                        status.control_ready = false;
                        status.running = false;
                        status.auth_failed = false;
                        status.last_exit_code = code;
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    let logs_dir = spec
                        .as_ref()
                        .map(|current| current.logs_dir.clone())
                        .unwrap_or_else(|| PathBuf::from("."));
                    append_log(&logs_dir, &format!("[supervisor] try_wait failed: {error}"));
                    shared.generation.fetch_add(1, Ordering::SeqCst);
                    kill_child(child.take());
                    child = None;
                    started_instant = None;
                    restart_attempt += 1;
                    let delay = backoff_secs(restart_attempt);
                    {
                        let mut status = shared.status.lock().unwrap();
                        status.state = "backoff".into();
                        status.pid = None;
                        status.last_error = Some(format!("Connector 进程异常：{error}"));
                        status.restart_attempt = restart_attempt;
                    }
                    next_start = Some(Instant::now() + Duration::from_secs(delay));
                }
            }
        }

        if child.is_none() {
            if let Some(current_spec) = spec.as_ref() {
                let due = next_start
                    .map(|time| Instant::now() >= time)
                    .unwrap_or(false);
                if due {
                    match spawn_child(&shared, current_spec) {
                        Ok(spawned) => {
                            let pid = spawned.id();
                            child = Some(spawned);
                            started_instant = Some(Instant::now());
                            next_start = None;
                            {
                                let mut status = shared.status.lock().unwrap();
                                status.state = "starting".into();
                                status.pid = Some(pid);
                                status.running = false;
                                status.control_ready = false;
                                status.auth_failed = false;
                                status.last_exit_code = None;
                                status.started_at = Some(now_ms());
                                status.restart_attempt = restart_attempt;
                            }
                            append_log(
                                &current_spec.logs_dir,
                                &format!(
                                    "[supervisor] started pid={pid} bin={} config={}",
                                    current_spec.bin_path.display(),
                                    current_spec.config_path.display()
                                ),
                            );
                        }
                        Err(error) => {
                            restart_attempt += 1;
                            let delay = backoff_secs(restart_attempt);
                            append_log(
                                &current_spec.logs_dir,
                                &format!("[supervisor] spawn failed: {error}"),
                            );
                            {
                                let mut status = shared.status.lock().unwrap();
                                status.state = "backoff".into();
                                status.pid = None;
                                status.control_ready = false;
                                status.running = false;
                                status.last_error =
                                    Some(format!("{error}，{delay} 秒后自动重启。"));
                                status.restart_attempt = restart_attempt;
                            }
                            next_start = Some(Instant::now() + Duration::from_secs(delay));
                        }
                    }
                }
            }
        }

        // A connector build without the stdio control protocol is still considered running
        // once its process has stayed alive for a few seconds.
        if child.is_some()
            && started_instant
                .map(|time| time.elapsed() > Duration::from_secs(4))
                .unwrap_or(false)
        {
            let mut status = shared.status.lock().unwrap();
            if status.state == "starting" && !status.control_ready {
                status.state = "running".into();
                status.running = true;
            }
        }
    }
}

fn apply_control_state(shared: &Arc<Shared>, generation: u64, state: &Value) {
    if shared.generation.load(Ordering::SeqCst) != generation {
        return;
    }
    let Some(running) = state.get("running").and_then(Value::as_bool) else {
        return;
    };
    let auth_failed = state
        .get("authFailed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let last_error = state
        .get("lastError")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let mut status = shared.status.lock().unwrap();
    if shared.generation.load(Ordering::SeqCst) != generation {
        return;
    }
    status.running = running;
    status.auth_failed = auth_failed;
    if auth_failed {
        if last_error.is_some() {
            status.last_error = last_error;
        }
        status.state = "auth_failed".into();
    } else if running {
        status.state = "running".into();
    } else if let Some(error) = last_error {
        status.last_error = Some(error);
        status.state = "error".into();
    } else {
        status.state = "connecting".into();
    }
}

fn spawn_child(shared: &Arc<Shared>, spec: &ConnectorSpec) -> Result<Child, String> {
    create_dir_mode(&spec.logs_dir, 0o700)?;
    let log_path = spec.logs_dir.join("connector-stdout.log");
    let generation = shared.generation.fetch_add(1, Ordering::SeqCst) + 1;

    let mut command = Command::new(&spec.bin_path);
    command
        .arg("rpc")
        .arg("--config")
        .arg(&spec.config_path)
        .current_dir(&spec.connector_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("AA_CONNECTOR_OWNER_KIND", "desktop-app")
        .env("AA_CONNECTOR_LOG_DIR", &spec.logs_dir)
        .env(
            "AA_CONNECTOR_TRACE_LOG",
            spec.logs_dir.join("connector-trace.log"),
        );
    if let Some(proxy) = &spec.proxy {
        command.env("AA_CONNECTOR_PROXY", proxy);
    }
    if let Ok(dsh_home) = std::env::var("DSH_HOME") {
        if !dsh_home.is_empty() {
            command.env("DSH_HOME", dsh_home);
        }
    }
    if let Ok(no_proxy) = std::env::var("NO_PROXY") {
        command.env("NO_PROXY", no_proxy.replace("[::1]", "::1"));
    }
    if let Ok(no_proxy) = std::env::var("no_proxy") {
        command.env("no_proxy", no_proxy.replace("[::1]", "::1"));
    }
    command.process_group(0);
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            crate::state::mark_inherited_cloexec();
            Ok(())
        });
    }

    let mut child = command
        .spawn()
        .map_err(|e| format!("Connector 进程启动失败（{}）：{e}", spec.bin_path.display()))?;
    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    if let Some(stdout) = stdout {
        let shared = shared.clone();
        let log_path = log_path.clone();
        thread::Builder::new()
            .name("connector-stdout".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut buffer = Vec::new();
                loop {
                    buffer.clear();
                    match reader.read_until(b'\n', &mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    let line = String::from_utf8_lossy(&buffer);
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    append_log(&log_path, trimmed);
                    if shared.generation.load(Ordering::SeqCst) != generation {
                        continue;
                    }
                    let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
                        continue;
                    };
                    if value.get("kind").and_then(Value::as_str) == Some("connector.ready") {
                        {
                            let mut status = shared.status.lock().unwrap();
                            if shared.generation.load(Ordering::SeqCst) == generation {
                                status.control_ready = true;
                                status.last_line = Some(format!(
                                    "control ready pid={}",
                                    value.get("pid").and_then(Value::as_u64).unwrap_or(0)
                                ));
                            }
                        }
                        if let Some(writer) = stdin.as_mut() {
                            let _ = writer
                                .write_all(b"{\"id\":\"1\",\"method\":\"start\",\"params\":{}}\n");
                            let _ = writer.flush();
                        }
                    } else if value.get("type").and_then(Value::as_str) == Some("event") {
                        if let Some(state) = value.get("state") {
                            apply_control_state(&shared, generation, state);
                        }
                    } else if value.get("type").and_then(Value::as_str) == Some("response") {
                        if value.get("ok").and_then(Value::as_bool) == Some(true) {
                            if let Some(result) = value.get("result") {
                                if result.get("running").is_some()
                                    || result.get("authFailed").is_some()
                                {
                                    apply_control_state(&shared, generation, result);
                                }
                            }
                        } else if let Some(error) = value.get("error") {
                            let message = error
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("Connector 控制请求失败。");
                            let mut status = shared.status.lock().unwrap();
                            if shared.generation.load(Ordering::SeqCst) == generation
                                && status.last_error.is_none()
                            {
                                status.last_error = Some(message.to_string());
                                if status.state == "starting" {
                                    status.state = "error".into();
                                }
                            }
                        }
                    }
                }
                drop(stdin.take());
            })
            .ok();
    }

    if let Some(stderr) = stderr {
        let log_path = log_path.clone();
        thread::Builder::new()
            .name("connector-stderr".into())
            .spawn(move || {
                let mut reader = BufReader::new(stderr);
                let mut buffer = Vec::new();
                loop {
                    buffer.clear();
                    match reader.read_until(b'\n', &mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    let line = String::from_utf8_lossy(&buffer);
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    if !trimmed.is_empty() {
                        append_log(&log_path, trimmed);
                    }
                }
            })
            .ok();
    }

    Ok(child)
}

pub fn logs_snapshot(root: &Path) -> Value {
    let logs_dir = root.join("logs");
    let trace_path = logs_dir.join("connector-trace.log");
    let stdout_path = logs_dir.join("connector-stdout.log");
    let desktop_path = logs_dir.join("desktop.log");
    serde_json::json!({
        "trace": read_tail(&trace_path, 200),
        "stdout": read_tail(&stdout_path, 200),
        "desktop": read_tail(&desktop_path, 100),
        "logsDir": logs_dir.display().to_string(),
    })
}
