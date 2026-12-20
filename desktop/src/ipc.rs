use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::state;

pub fn socket_path(root: &Path) -> PathBuf {
    root.join("daemon.sock")
}

enum CallError {
    Transport(String),
    Rejected(String),
}

fn call_raw(root: &Path, payload: &Value, timeout: Duration) -> Result<Value, CallError> {
    let path = socket_path(root);
    let mut stream = UnixStream::connect(&path)
        .map_err(|error| CallError::Transport(format!("无法连接后台守护进程：{error}")))?;
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_read_timeout(Some(timeout));
    let mut line = format!("{}\n", payload);
    stream
        .write_all(line.as_bytes())
        .map_err(|error| CallError::Transport(format!("写入后台守护进程失败：{error}")))?;
    let _ = stream.flush();
    line.clear();
    let mut reader = BufReader::new(stream);
    reader
        .read_line(&mut line)
        .map_err(|error| CallError::Transport(format!("后台守护进程响应失败：{error}")))?;
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err(CallError::Transport("后台守护进程无响应。".into()));
    }
    let value: Value = serde_json::from_str(trimmed)
        .map_err(|_| CallError::Transport("后台守护进程响应格式无效。".into()))?;
    if value.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(value)
    } else {
        let message = value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("后台守护进程返回错误。")
            .to_string();
        Err(CallError::Rejected(message))
    }
}

pub fn call_with_timeout(root: &Path, payload: &Value, timeout: Duration) -> Result<Value, String> {
    match call_raw(root, payload, timeout) {
        Ok(value) => Ok(value),
        Err(CallError::Transport(message)) | Err(CallError::Rejected(message)) => Err(message),
    }
}

pub fn call(root: &Path, payload: &Value) -> Result<Value, String> {
    call_with_timeout(root, payload, Duration::from_secs(15))
}

/// Run a command against the daemon, starting the daemon if it is not running yet.
pub fn ensure_and_call(root: &Path, payload: &Value) -> Result<Value, String> {
    match call_raw(root, payload, Duration::from_secs(15)) {
        Ok(value) => Ok(value),
        Err(CallError::Rejected(message)) => Err(message),
        Err(CallError::Transport(_)) => {
            ensure_daemon(root)?;
            call_with_timeout(root, payload, Duration::from_secs(15))
        }
    }
}

pub fn status_with_fallback(root: &Path) -> (Value, bool) {
    match call_with_timeout(
        root,
        &json!({ "cmd": "status" }),
        Duration::from_millis(1200),
    ) {
        Ok(response) => {
            let status = response
                .get("status")
                .cloned()
                .unwrap_or_else(|| json!({ "state": "unknown" }));
            (status, true)
        }
        Err(_) => (
            json!({
                "state": "unknown",
                "lastError": "后台守护进程未运行",
            }),
            false,
        ),
    }
}

pub fn spawn_daemon(_root: &Path) -> Result<(), String> {
    let appimage = std::env::var("APPIMAGE")
        .ok()
        .filter(|value| !value.is_empty() && Path::new(value).is_file());
    let program: PathBuf;
    if let Some(appimage) = &appimage {
        program = PathBuf::from(appimage);
    } else {
        let exe = std::env::current_exe().map_err(|e| format!("无法确定可执行文件路径：{e}"))?;
        let sibling = exe
            .parent()
            .map(|dir| dir.join("agentary-daemon"))
            .unwrap_or_else(|| PathBuf::from("agentary-daemon"));
        if sibling.is_file() {
            program = sibling;
        } else {
            let fallback = state::home_dir()
                .join("Applications")
                .join("Agentary.AppImage");
            if fallback.is_file() {
                program = fallback;
            } else {
                return Err(format!("未找到后台守护二进制：{}", sibling.display()));
            }
        }
    }
    let mut command = Command::new(&program);
    command
        .arg("--daemon")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(appimage) = &appimage {
        command.env("APPIMAGE", appimage);
    }
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            crate::state::mark_inherited_cloexec();
            Ok(())
        });
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("启动后台守护进程失败：{error}"))
}

pub fn ensure_daemon(root: &Path) -> Result<Value, String> {
    if let Ok(response) = call_raw(
        root,
        &json!({ "cmd": "status" }),
        Duration::from_millis(800),
    ) {
        return Ok(response);
    }
    spawn_daemon(root)?;
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        if let Ok(response) = call_raw(
            root,
            &json!({ "cmd": "status" }),
            Duration::from_millis(800),
        ) {
            return Ok(response);
        }
        if Instant::now() >= deadline {
            return Err("后台守护进程启动超时。".into());
        }
        std::thread::sleep(Duration::from_millis(120));
    }
}
