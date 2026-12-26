//! Native local operations for the Rust connector: workspace files, host
//! metrics, power controls and desktop applications. These replace the Python
//! `connector.local` package and never spawn a Python worker.

use crate::error::ConnectorError;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAX_DIR_ENTRIES: usize = 500;
const MAX_READ_TEXT_BYTES: usize = 4 * 1024 * 1024;
const DEFAULT_READ_TEXT_BYTES: usize = 1024 * 1024;
const PROFILES: [&str; 3] = ["performance", "balanced", "power-saver"];

fn stale(message: impl Into<String>) -> ConnectorError {
    ConnectorError::Invalid(format!("stale: {}", message.into()))
}

fn required_string<'a>(params: &'a Value, key: &str) -> Result<&'a str, ConnectorError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ConnectorError::Invalid(format!("{key} is required")))
}

fn expand_home(raw: &str) -> PathBuf {
    if raw == "~" {
        return std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(raw));
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(raw)
}

fn workspace_root(params: &Value) -> Result<PathBuf, ConnectorError> {
    let raw = params
        .get("root")
        .and_then(Value::as_str)
        .or_else(|| params.get("cwd").and_then(Value::as_str))
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| ConnectorError::Invalid("root is required".to_string()))?;
    let path = expand_home(raw);
    Ok(fs::canonicalize(&path).unwrap_or(path))
}

fn resolve_path(root: &Path, raw: &str) -> PathBuf {
    let path = expand_home(raw);
    let joined = if path.is_absolute() {
        path
    } else {
        root.join(path)
    };
    fs::canonicalize(&joined).unwrap_or(joined)
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn guess_media_type(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "txt" | "md" | "log" | "json" | "yaml" | "yml" | "toml" | "rs" | "py" | "ts" | "tsx"
        | "js" | "css" | "html" | "xml" | "csv" => "text/plain",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        _ => "application/octet-stream",
    }
}

fn read_text(params: &Value) -> Result<Value, ConnectorError> {
    let root = workspace_root(params)?;
    let path = resolve_path(&root, required_string(params, "path")?);
    if !path.is_file() {
        return Err(ConnectorError::Invalid(format!(
            "file not found: {}",
            path.display()
        )));
    }
    let full = fs::read(&path)?;
    let raw_max = params
        .get("maxBytes")
        .and_then(Value::as_i64)
        .unwrap_or(DEFAULT_READ_TEXT_BYTES as i64);
    if raw_max < 0 {
        return Err(ConnectorError::Invalid(
            "maxBytes must be an integer".to_string(),
        ));
    }
    let max_bytes = (raw_max as usize).clamp(1, MAX_READ_TEXT_BYTES);
    let clipped = &full[..full.len().min(max_bytes)];
    let binary = clipped.contains(&0);
    let content = if binary {
        String::new()
    } else {
        String::from_utf8_lossy(clipped).into_owned()
    };
    Ok(json!({
        "path": path.display().to_string(),
        "name": path.file_name().and_then(|v| v.to_str()).unwrap_or(""),
        "size": full.len(),
        "sha256": sha256_hex(&full),
        "encoding": "utf8",
        "content": content,
        "truncated": full.len() > max_bytes,
        "binary": binary,
    }))
}

fn write_file(params: &Value) -> Result<Value, ConnectorError> {
    let root = workspace_root(params)?;
    let path = resolve_path(&root, required_string(params, "path")?);
    let encoding = params
        .get("encoding")
        .and_then(Value::as_str)
        .unwrap_or("utf8");
    if !matches!(encoding, "utf8" | "utf-8") {
        return Err(ConnectorError::Invalid(
            "only utf8 encoding is supported".to_string(),
        ));
    }
    let content = params
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| ConnectorError::Invalid("content is required".to_string()))?;
    let parent = path
        .parent()
        .ok_or_else(|| ConnectorError::Invalid("path has no parent".to_string()))?;
    if !parent.is_dir() {
        return Err(ConnectorError::Invalid(format!(
            "parent directory not found: {}",
            parent.display()
        )));
    }
    if let Some(expected) = params.get("ifMatch") {
        let expected = expected
            .as_str()
            .ok_or_else(|| ConnectorError::Invalid("ifMatch must be a sha256 hex string".into()))?;
        let current = if path.is_file() {
            sha256_hex(&fs::read(&path)?)
        } else {
            String::new()
        };
        if !expected.is_empty() && current != expected {
            return Err(stale(format!(
                "file changed on disk (expected sha256={expected}, found sha256={})",
                if current.is_empty() { "none" } else { &current }
            )));
        }
        if expected.is_empty() && !current.is_empty() {
            return Err(stale("file already exists"));
        }
    }
    let bytes = content.as_bytes();
    fs::write(&path, bytes)?;
    Ok(json!({
        "path": path.display().to_string(),
        "encoding": "utf8",
        "bytesWritten": bytes.len(),
        "sha256": sha256_hex(bytes),
    }))
}

fn nearest_existing_dir(mut path: PathBuf, fallback: &Path) -> PathBuf {
    loop {
        if path.is_dir() {
            return path;
        }
        let Some(parent) = path.parent().map(Path::to_path_buf) else {
            break;
        };
        if parent == path {
            break;
        }
        path = parent;
    }
    let mut current = fallback.to_path_buf();
    loop {
        if current.is_dir() {
            return current;
        }
        let Some(parent) = current.parent().map(Path::to_path_buf) else {
            break;
        };
        if parent == current {
            break;
        }
        current = parent;
    }
    PathBuf::from(".")
}

fn read_dir(params: &Value) -> Result<Value, ConnectorError> {
    let root = workspace_root(params)?;
    let raw_path = params.get("path").and_then(Value::as_str);
    let target = match raw_path {
        None => root.clone(),
        Some(raw) => resolve_path(&root, raw),
    };
    let target_type = if target.is_dir() {
        "directory"
    } else if target.is_file() {
        "file"
    } else if target.exists() {
        "other"
    } else {
        "missing"
    };
    let path = nearest_existing_dir(target.clone(), &root);
    let mut children: Vec<fs::DirEntry> = match fs::read_dir(&path) {
        Ok(entries) => entries.filter_map(Result::ok).collect(),
        Err(_) => Vec::new(),
    };
    children.sort_by_key(|entry| entry.file_name());
    let truncated = children.len() > MAX_DIR_ENTRIES;
    if children.len() > MAX_DIR_ENTRIES {
        children.truncate(MAX_DIR_ENTRIES);
    }
    let entries: Vec<Value> = children
        .iter()
        .map(|entry| {
            let child_path = entry.path();
            let metadata = entry.metadata().ok();
            let kind = if child_path.is_dir() {
                "directory"
            } else if child_path.is_file() {
                "file"
            } else {
                "other"
            };
            json!({
                "name": entry.file_name().to_string_lossy(),
                "path": child_path.display().to_string(),
                "type": kind,
                "size": if kind == "file" { metadata.map(|m| m.len()) } else { None },
            })
        })
        .collect();
    Ok(json!({
        "path": path.display().to_string(),
        "entries": entries,
        "truncated": truncated,
        "targetPath": target.display().to_string(),
        "targetType": target_type,
    }))
}

pub fn prepared_download_path(params: &Value) -> Result<PathBuf, ConnectorError> {
    let root = workspace_root(params)?;
    Ok(resolve_path(&root, required_string(params, "path")?))
}

fn prepare_download(params: &Value) -> Result<Value, ConnectorError> {
    let root = workspace_root(params)?;
    let path = resolve_path(&root, required_string(params, "path")?);
    if !path.is_file() {
        return Err(ConnectorError::Invalid(format!(
            "file not found: {}",
            path.display()
        )));
    }
    let mut file = fs::File::open(&path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        size += read as u64;
        hasher.update(&buffer[..read]);
    }
    let name = path.file_name().and_then(|v| v.to_str()).unwrap_or("");
    Ok(json!({
        "path": path.display().to_string(),
        "name": name,
        "size": size,
        "sha256": format!("{:x}", hasher.finalize()),
        "mediaType": guess_media_type(name),
    }))
}

// ---------------------------------------------------------------------------
// System metrics
// ---------------------------------------------------------------------------

struct CpuSample {
    total: f64,
    idle: f64,
    at: Instant,
}

fn cpu_sample() -> Option<CpuSample> {
    let raw = fs::read_to_string("/proc/stat").ok()?;
    let first = raw.lines().next()?;
    let fields: Vec<&str> = first.split_whitespace().collect();
    if fields.len() < 5 || fields[0] != "cpu" {
        return None;
    }
    let values: Vec<f64> = fields[1..]
        .iter()
        .filter_map(|value| value.parse::<f64>().ok())
        .collect();
    if values.len() < 4 {
        return None;
    }
    let idle = values[3] + values.get(4).copied().unwrap_or(0.0);
    Some(CpuSample {
        total: values.iter().sum(),
        idle,
        at: Instant::now(),
    })
}

fn metrics_state() -> &'static Mutex<Option<CpuSample>> {
    static STATE: OnceLock<Mutex<Option<CpuSample>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(cpu_sample()))
}

fn collect_metrics() -> Value {
    let cpu = {
        let mut previous = metrics_state()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let current = cpu_sample();
        let mut percent = 0.0f64;
        if let (Some(old), Some(new)) = (previous.as_ref(), current.as_ref()) {
            let total_delta = new.total - old.total;
            let idle_delta = new.idle - old.idle;
            if total_delta > 0.0 && new.at.duration_since(old.at).as_secs_f64() >= 0.2 {
                percent = ((total_delta - idle_delta) / total_delta * 100.0).clamp(0.0, 100.0);
            }
        }
        *previous = current;
        let cores = std::thread::available_parallelism()
            .ok()
            .map(|value| value.get());
        json!({"percent": (percent * 10.0).round() / 10.0, "cores": cores})
    };
    let memory = read_meminfo().map(|(total, available)| {
        let used = total.saturating_sub(available);
        json!({
            "totalBytes": total,
            "usedBytes": used,
            "percent": if total > 0 { ((used as f64 / total as f64) * 1000.0).round() / 10.0 } else { 0.0 },
        })
    });
    json!({
        "capturedAt": crate::time::utc_now(),
        "cpu": cpu,
        "memory": memory,
        "battery": read_battery(),
        "temperature": read_temperatures(),
        "fans": read_fans(),
        "platform": {"system": std::env::consts::OS},
    })
}

fn read_meminfo() -> Option<(u64, u64)> {
    let raw = fs::read_to_string("/proc/meminfo").ok()?;
    let mut total = None;
    let mut available = None;
    for line in raw.lines() {
        let (key, value) = line.split_once(':')?;
        let kb = value.split_whitespace().next()?.parse::<u64>().ok()?;
        match key {
            "MemTotal" => total = Some(kb * 1024),
            "MemAvailable" => available = Some(kb * 1024),
            _ => {}
        }
        if total.is_some() && available.is_some() {
            break;
        }
    }
    Some((total?, available?))
}

fn read_battery() -> Option<Value> {
    let base = Path::new("/sys/class/power_supply");
    let entries = fs::read_dir(base).ok()?;
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("BAT") {
            continue;
        }
        let dir = entry.path();
        let capacity = fs::read_to_string(dir.join("capacity"))
            .ok()?
            .trim()
            .parse::<f64>()
            .ok()?;
        let status = fs::read_to_string(dir.join("status")).unwrap_or_default();
        let plugged = matches!(status.trim(), "Charging" | "Full");
        return Some(json!({
            "percent": (capacity * 10.0).round() / 10.0,
            "plugged": plugged,
            "secondsRemaining": Value::Null,
        }));
    }
    None
}

fn read_temperatures() -> Option<Value> {
    let root = Path::new("/sys/class/hwmon");
    let mut readings: Vec<(String, String, f64)> = Vec::new();
    for dir in fs::read_dir(root).ok()?.filter_map(Result::ok) {
        let path = dir.path();
        let driver = fs::read_to_string(path.join("name"))
            .unwrap_or_else(|_| dir.file_name().to_string_lossy().to_string())
            .trim()
            .to_lowercase();
        if matches!(
            driver.as_str(),
            "nvme" | "mt7921_phy0" | "iwlwifi" | "spd5118"
        ) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&path) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("temp") || !name.ends_with("_input") {
                continue;
            }
            let Ok(raw) = fs::read_to_string(entry.path()) else {
                continue;
            };
            let Ok(milli) = raw.trim().parse::<i64>() else {
                continue;
            };
            if milli <= 0 {
                continue;
            }
            let label_name = name.replace("_input", "_label");
            let label = fs::read_to_string(path.join(label_name))
                .unwrap_or_default()
                .trim()
                .to_lowercase();
            readings.push((driver.clone(), label, milli as f64 / 1000.0));
        }
    }
    if readings.is_empty() {
        return None;
    }
    let pick = |needles: &[&str]| {
        readings
            .iter()
            .find(|(driver, label, _)| {
                let haystack = format!("{label} {driver}");
                needles.iter().any(|needle| haystack.contains(needle))
            })
            .map(|(_, _, value)| *value)
    };
    let cpu = pick(&["cpu", "tctl", "tccd", "package", "core"]);
    let gpu = pick(&["gpu", "amdgpu", "nouveau", "nvidia"]);
    let primary = cpu.unwrap_or_else(|| {
        readings
            .iter()
            .map(|(_, _, value)| *value)
            .fold(f64::MIN, f64::max)
    });
    Some(json!({
        "celsius": (primary * 10.0).round() / 10.0,
        "cpuCelsius": cpu.map(|value| (value * 10.0).round() / 10.0),
        "gpuCelsius": gpu.map(|value| (value * 10.0).round() / 10.0),
    }))
}

fn read_fans() -> Option<Value> {
    let root = Path::new("/sys/class/hwmon");
    let mut values: Vec<u64> = Vec::new();
    for dir in fs::read_dir(root).ok()?.filter_map(Result::ok) {
        let entries = match fs::read_dir(dir.path()) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().to_string();
            if !name.starts_with("fan") || !name.ends_with("_input") {
                continue;
            }
            if let Ok(raw) = fs::read_to_string(entry.path()) {
                if let Ok(rpm) = raw.trim().parse::<u64>() {
                    if rpm > 0 {
                        values.push(rpm);
                    }
                }
            }
        }
    }
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let max = *values.last().unwrap_or(&0);
    Some(json!({
        "rpm": max,
        "perFanRpm": values,
    }))
}

// ---------------------------------------------------------------------------
// Power controls
// ---------------------------------------------------------------------------

fn which(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        let path = PathBuf::from(program);
        return path.is_file().then_some(path);
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(program))
            .find(|candidate| candidate.is_file())
    })
}

fn graphical_env() -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = std::env::vars().collect();
    env.retain(|(key, _)| key != "LD_LIBRARY_PATH" && key != "LD_PRELOAD");
    let has_display = env
        .iter()
        .any(|(key, value)| (key == "DISPLAY" || key == "WAYLAND_DISPLAY") && !value.is_empty());
    if !has_display && std::env::consts::OS == "linux" {
        if let Ok(output) = Command::new("systemctl")
            .args(["--user", "show-environment"])
            .output()
        {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if let Some((key, value)) = line.split_once('=') {
                    if matches!(
                        key,
                        "DISPLAY"
                            | "WAYLAND_DISPLAY"
                            | "XAUTHORITY"
                            | "DBUS_SESSION_BUS_ADDRESS"
                            | "XDG_RUNTIME_DIR"
                    ) {
                        env.retain(|(existing, _)| existing != key);
                        env.push((key.to_string(), value.to_string()));
                    }
                }
            }
        }
        let has_display = env.iter().any(|(key, value)| {
            (key == "DISPLAY" || key == "WAYLAND_DISPLAY") && !value.is_empty()
        });
        if !has_display {
            for (display, socket) in [(":0", "/tmp/.X11-unix/X0"), (":1", "/tmp/.X11-unix/X1")] {
                if Path::new(socket).exists() {
                    env.push(("DISPLAY".to_string(), display.to_string()));
                    break;
                }
            }
        }
    }
    env
}

fn run_command(
    program: &str,
    args: &[&str],
    env: Vec<(String, String)>,
) -> Result<String, ConnectorError> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_clear()
        .envs(env);
    let output = command.output()?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(ConnectorError::Invalid(format!(
            "command_failed: {program}: {detail}"
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

struct InhibitState {
    child: Option<Child>,
    since: Option<String>,
}

fn inhibit_state() -> &'static Mutex<InhibitState> {
    static STATE: OnceLock<Mutex<InhibitState>> = OnceLock::new();
    STATE.get_or_init(|| {
        Mutex::new(InhibitState {
            child: None,
            since: None,
        })
    })
}

fn can_inhibit() -> bool {
    match std::env::consts::OS {
        "windows" => true,
        "macos" => which("caffeinate").is_some(),
        "linux" => which("systemd-inhibit").is_some(),
        _ => false,
    }
}

fn can_display_off() -> bool {
    match std::env::consts::OS {
        "windows" => true,
        "macos" => which("pmset").is_some(),
        "linux" => {
            let env = graphical_env();
            let wayland = env
                .iter()
                .any(|(key, value)| key == "WAYLAND_DISPLAY" && !value.is_empty());
            if wayland {
                which("gdbus").is_some() || which("wlopm").is_some()
            } else {
                env.iter()
                    .any(|(key, value)| key == "DISPLAY" && !value.is_empty())
                    && which("xset").is_some()
            }
        }
        _ => false,
    }
}

fn can_profile() -> bool {
    match std::env::consts::OS {
        "windows" => which("powercfg").is_some(),
        "macos" => which("pmset").is_some(),
        "linux" => which("powerprofilesctl").is_some(),
        _ => false,
    }
}

fn current_profile() -> Option<String> {
    if std::env::consts::OS == "linux" && which("powerprofilesctl").is_some() {
        if let Ok(value) = run_command("powerprofilesctl", &["get"], std::env::vars().collect()) {
            let normalized = value.trim().to_lowercase();
            if PROFILES.contains(&normalized.as_str()) {
                return Some(normalized);
            }
        }
    }
    None
}

fn power_state() -> Value {
    let mut state = inhibit_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(child) = state.child.as_mut() {
        if let Ok(Some(_)) = child.try_wait() {
            state.child = None;
            state.since = None;
        }
    }
    let available_profiles: Vec<&str> = if can_profile() {
        PROFILES.to_vec()
    } else {
        Vec::new()
    };
    json!({
        "platform": std::env::consts::OS,
        "supported": {
            "inhibit": can_inhibit(),
            "displayOff": can_display_off(),
            "profile": can_profile(),
        },
        "inhibited": state.child.is_some(),
        "inhibitSince": state.since,
        "profile": current_profile(),
        "availableProfiles": available_profiles,
    })
}

fn power_inhibit(params: &Value) -> Result<Value, ConnectorError> {
    let active = params
        .get("active")
        .and_then(Value::as_bool)
        .ok_or_else(|| ConnectorError::Invalid("active must be a boolean".to_string()))?;
    let mut state = inhibit_state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if active {
        if let Some(child) = state.child.as_mut() {
            if child.try_wait().ok().flatten().is_none() {
                return Ok(power_state());
            }
            state.child = None;
        }
        let mut command = match std::env::consts::OS {
            "linux" => {
                if which("systemd-inhibit").is_none() {
                    return Err(ConnectorError::Invalid(
                        "systemd-inhibit is not available on this host".to_string(),
                    ));
                }
                let mut command = Command::new("systemd-inhibit");
                command.args([
                    "--what=idle:sleep",
                    "--mode=block",
                    "--who=Agentary",
                    "--why=Agentary is running work on this device",
                    "sleep",
                    "infinity",
                ]);
                command
            }
            "macos" => {
                if which("caffeinate").is_none() {
                    return Err(ConnectorError::Invalid(
                        "caffeinate is not available".to_string(),
                    ));
                }
                let mut command = Command::new("caffeinate");
                command.args(["-i", "-m"]);
                command
            }
            _ => {
                return Err(ConnectorError::Invalid(
                    "unsupported_platform: sleep inhibit is unavailable".to_string(),
                ))
            }
        };
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = command.spawn()?;
        state.child = Some(child);
        state.since = Some(crate::time::utc_now());
    } else if let Some(mut child) = state.child.take() {
        let _ = child.kill();
        let _ = child.wait();
        state.since = None;
    }
    drop(state);
    Ok(power_state())
}

fn power_display_off() -> Result<Value, ConnectorError> {
    match std::env::consts::OS {
        "macos" => {
            run_command("pmset", &["displaysleepnow"], std::env::vars().collect())?;
        }
        "linux" => {
            let env = graphical_env();
            let wayland = env
                .iter()
                .any(|(key, value)| key == "WAYLAND_DISPLAY" && !value.is_empty());
            if wayland {
                if which("gdbus").is_some() {
                    run_command(
                        "gdbus",
                        &[
                            "call",
                            "--session",
                            "--dest",
                            "org.gnome.ScreenSaver",
                            "--object-path",
                            "/org/gnome/ScreenSaver",
                            "--method",
                            "org.gnome.ScreenSaver.SetActive",
                            "true",
                        ],
                        env,
                    )?;
                } else if which("wlopm").is_some() {
                    run_command("wlopm", &["--off"], env)?;
                } else {
                    return Err(ConnectorError::Invalid(
                        "no Wayland display-off command found (gdbus or wlopm)".to_string(),
                    ));
                }
            } else {
                let display = env
                    .iter()
                    .find(|(key, _)| key == "DISPLAY")
                    .map(|(_, value)| value.clone())
                    .ok_or_else(|| {
                        ConnectorError::Invalid("no graphical session available".to_string())
                    })?;
                if which("xset").is_none() {
                    return Err(ConnectorError::Invalid("xset is not available".to_string()));
                }
                run_command("xset", &["-display", &display, "dpms", "force", "off"], env)?;
            }
        }
        _ => {
            return Err(ConnectorError::Invalid(
                "unsupported_platform: display off is unavailable".to_string(),
            ))
        }
    }
    Ok(json!({"display": "off", "platform": std::env::consts::OS}))
}

fn power_profile(params: &Value) -> Result<Value, ConnectorError> {
    let profile = params
        .get("profile")
        .and_then(Value::as_str)
        .filter(|value| PROFILES.contains(value))
        .ok_or_else(|| {
            ConnectorError::Invalid(format!("profile must be one of {}", PROFILES.join(", ")))
        })?;
    match std::env::consts::OS {
        "linux" => {
            if which("powerprofilesctl").is_none() {
                return Err(ConnectorError::Invalid(
                    "powerprofilesctl is not available".to_string(),
                ));
            }
            run_command(
                "powerprofilesctl",
                &["set", profile],
                std::env::vars().collect(),
            )?;
        }
        "macos" => {
            let low = if profile == "power-saver" { "1" } else { "0" };
            run_command(
                "pmset",
                &["-a", "lowpowermode", low],
                std::env::vars().collect(),
            )?;
        }
        _ => {
            return Err(ConnectorError::Invalid(
                "unsupported_platform: power profiles are unavailable".to_string(),
            ))
        }
    }
    let mut state = power_state();
    if let Some(map) = state.as_object_mut() {
        map.insert("profile".into(), json!(profile));
    }
    Ok(state)
}

// ---------------------------------------------------------------------------
// Desktop apps
// ---------------------------------------------------------------------------

struct DesktopApp {
    app_id: String,
    name: String,
    exec_line: String,
    icon: Option<String>,
}

fn application_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let data_home = std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| expand_home("~/.local/share"));
    dirs.push(data_home.join("applications"));
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .unwrap_or_else(|_| "/usr/local/share:/usr/share".to_string());
    for raw in data_dirs.split(':') {
        if !raw.is_empty() {
            dirs.push(PathBuf::from(raw).join("applications"));
        }
    }
    dirs
}

fn parse_desktop_file(path: &Path) -> Option<DesktopApp> {
    let text = fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut fields = std::collections::HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.contains('[') {
            continue;
        }
        fields
            .entry(key.to_string())
            .or_insert_with(|| value.trim().to_string());
    }
    if fields
        .get("Type")
        .map(String::as_str)
        .unwrap_or("Application")
        != "Application"
    {
        return None;
    }
    if fields
        .get("NoDisplay")
        .is_some_and(|value| value.eq_ignore_ascii_case("true"))
        || fields
            .get("Hidden")
            .is_some_and(|value| value.eq_ignore_ascii_case("true"))
    {
        return None;
    }
    let exec_line = fields.get("Exec")?.clone();
    Some(DesktopApp {
        app_id: path.file_stem()?.to_string_lossy().to_string(),
        name: fields.get("Name").cloned().unwrap_or_else(|| {
            path.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()
        }),
        exec_line,
        icon: fields.get("Icon").cloned(),
    })
}

fn discover_apps() -> Vec<DesktopApp> {
    if std::env::consts::OS != "linux" {
        return Vec::new();
    }
    let mut seen: std::collections::BTreeMap<String, DesktopApp> =
        std::collections::BTreeMap::new();
    for dir in application_dirs() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) != Some("desktop") {
                continue;
            }
            let Some(app) = parse_desktop_file(&path) else {
                continue;
            };
            seen.entry(app.app_id.clone()).or_insert(app);
        }
    }
    let mut apps: Vec<DesktopApp> = seen.into_values().collect();
    apps.sort_by_key(|app| app.name.to_lowercase());
    apps
}

fn split_exec(exec_line: &str) -> Result<Vec<String>, ConnectorError> {
    let cleaned = regex_strip_field_codes(exec_line);
    let mut argv = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in cleaned.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
        } else if ch == '\\' && quote != Some('\'') {
            escaped = true;
        } else if let Some(active) = quote {
            if ch == active {
                quote = None;
            } else {
                current.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                argv.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        argv.push(current);
    }
    Ok(argv)
}

fn regex_strip_field_codes(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            if let Some(&next) = chars.peek() {
                if matches!(
                    next,
                    'f' | 'F' | 'u' | 'U' | 'd' | 'D' | 'n' | 'N' | 'i' | 'c' | 'k' | 'v' | 'm'
                ) {
                    chars.next();
                    continue;
                }
            }
        }
        out.push(ch);
    }
    out
}

/// The only desktop apps the connector will launch or stop on behalf of a
/// client. Keyed by desktop-entry id (lowercased, with common aliases), so an
/// unknown or arbitrary `appId` never reaches the process table. Each entry
/// carries the executable basenames used to find the app's processes.
const MANAGED_APPS: &[(&str, &[&str])] = &[
    ("awesun", &["awesun", "awesun_daemon", "sunloginclient"]),
    (
        "flclash",
        &["flclash", "flclashcore", "flclashhelperservice"],
    ),
    ("chatgpt", &["chatgpt", "codex"]),
    ("antigravity", &["antigravity"]),
    ("com.anthropic.claude", &["claude-desktop", "claude"]),
    ("dsh-desktop-next", &["dsh-desktop-next", "dsh-float-chat"]),
];

fn managed_app_entry(app_id: &str) -> Option<&'static (&'static str, &'static [&'static str])> {
    let needle = app_id.trim().to_ascii_lowercase();
    MANAGED_APPS.iter().find(|(id, _)| *id == needle)
}

#[cfg(target_os = "linux")]
fn is_running_binary(names: &[&str]) -> bool {
    let Ok(entries) = fs::read_dir("/proc") else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|value| value.parse::<u32>().ok()) else {
            continue;
        };
        // Never consider ourselves (the connector) as one of the apps.
        if pid == std::process::id() {
            continue;
        }
        let Ok(comm) = fs::read_to_string(format!("/proc/{pid}/comm")) else {
            continue;
        };
        let comm = comm.trim().to_ascii_lowercase();
        if names.iter().any(|candidate| comm == *candidate) {
            return true;
        }
    }
    false
}

#[cfg(not(target_os = "linux"))]
fn is_running_binary(_names: &[&str]) -> bool {
    false
}

/// Cooperative stop: SIGTERM every process of the app, wait up to 3 s for
/// them to go away, then SIGKILL the rest. Processes are matched by
/// executable basename via /proc/<pid>/comm (no shell, no pattern from the
/// request), so only the whitelisted app's own processes can be signalled.
#[cfg(target_os = "linux")]
fn signal_binaries(names: &[&str], signal: &str) -> Result<usize, ConnectorError> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Ok(0);
    };
    let mut signalled = 0usize;
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|value| value.parse::<u32>().ok())
        else {
            continue;
        };
        if pid <= 1 || pid == std::process::id() {
            continue;
        }
        let Ok(comm) = fs::read_to_string(format!("/proc/{pid}/comm")) else {
            continue;
        };
        let comm = comm.trim().to_ascii_lowercase();
        if !names.iter().any(|candidate| comm == *candidate) {
            continue;
        }
        // Skip zombies: signalling them is a no-op and they linger until reaped.
        if let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) {
            if stat
                .rsplit(')')
                .next()
                .is_some_and(|rest| rest.trim_start().starts_with('Z'))
            {
                continue;
            }
        }
        let status = Command::new("kill")
            .args([signal, &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| ConnectorError::Invalid(format!("kill_failed: {error}")))?;
        if status.success() {
            signalled += 1;
        }
    }
    Ok(signalled)
}

#[cfg(target_os = "linux")]
fn apps_stop(app_id: &str, names: &[&str]) -> Result<Value, ConnectorError> {
    if !is_running_binary(names) {
        return Ok(json!({"appId": app_id, "stopped": false, "wasRunning": false}));
    }
    signal_binaries(names, "-TERM")?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if !is_running_binary(names) {
            return Ok(json!({"appId": app_id, "stopped": true, "wasRunning": true}));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // Grace period over: force-kill whatever is left of the app's processes.
    signal_binaries(names, "-KILL")?;
    std::thread::sleep(Duration::from_millis(300));
    let still = is_running_binary(names);
    Ok(json!({"appId": app_id, "stopped": !still, "wasRunning": true}))
}

#[cfg(not(target_os = "linux"))]
fn apps_stop(app_id: &str, _names: &[&str]) -> Result<Value, ConnectorError> {
    Ok(json!({"appId": app_id, "stopped": false, "wasRunning": false}))
}

/// Enable the GNOME system proxy pointing at the local FlClash mixed port.
/// FlClash exposes no CLI/dbus switch for "system proxy" (only its UI and its
/// own prefs), so the launch flow sets GNOME's proxy settings directly, the
/// same keys FlClash itself writes when its "system proxy" toggle is on:
///   mode=manual, http/https host=127.0.0.1 port=7890, socks 4/5 port=7890,
///   ignore-hosts includes localhost/127.0.0.0/8/link-local.
/// Best effort: missing gsettings (non-GNOME session) is reported, not fatal.
#[cfg(target_os = "linux")]
fn enable_flclash_system_proxy() -> Result<Value, ConnectorError> {
    if which("gsettings").is_none() {
        return Ok(json!({"enabled": false, "reason": "gsettings not available"}));
    }
    const SCHEMA: &str = "org.gnome.system.proxy";
    let port = 7890u16;
    let host = "127.0.0.1";
    let ignore_hosts = "['localhost', '127.0.0.0/8', '::1']";
    let run = |args: &[&str]| -> Result<String, ConnectorError> {
        let output = Command::new("gsettings")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|error| ConnectorError::Invalid(format!("gsettings_failed: {error}")))?;
        if !output.status.success() {
            return Err(ConnectorError::Invalid(format!(
                "gsettings_failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    for (schema, key, value) in [
        (SCHEMA, "mode", "manual"),
        ("org.gnome.system.proxy.http", "host", host),
        ("org.gnome.system.proxy.http", "port", &port.to_string()),
        ("org.gnome.system.proxy.https", "host", host),
        ("org.gnome.system.proxy.https", "port", &port.to_string()),
        ("org.gnome.system.proxy.socks", "host", host),
        ("org.gnome.system.proxy.socks", "port", &port.to_string()),
        (SCHEMA, "ignore-hosts", ignore_hosts),
    ] {
        run(&["set", schema, key, value])?;
    }
    let mode = run(&["get", SCHEMA, "mode"])?;
    Ok(
        json!({"enabled": mode.contains("manual"), "mode": mode.trim_matches('\''), "host": host, "port": port}),
    )
}

#[cfg(not(target_os = "linux"))]
fn enable_flclash_system_proxy() -> Result<Value, ConnectorError> {
    Ok(json!({"enabled": false, "reason": "platform unsupported"}))
}

fn apps_list() -> Value {
    // Only report apps that `apps.launch`/`apps.stop` actually accept (the
    // MANAGED_APPS whitelist). discover_apps() walks every installed .desktop
    // entry, so unfiltered it would list apps the client can never open.
    let apps: Vec<DesktopApp> = discover_apps()
        .into_iter()
        .filter(|app| managed_app_entry(&app.app_id).is_some())
        .collect();
    let views: Vec<Value> = apps
        .iter()
        .map(|app| {
            let running = managed_app_entry(&app.app_id)
                .map(|(_, names)| is_running_binary(names))
                .unwrap_or(false);
            json!({
                "appId": app.app_id,
                "name": app.name,
                "icon": app.icon,
                "running": running,
            })
        })
        .collect();
    json!({"apps": views})
}

fn apps_launch(params: &Value) -> Result<Value, ConnectorError> {
    let app_id = params
        .get("appId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && !value.contains('/'))
        .ok_or_else(|| ConnectorError::Invalid("appId must be a desktop entry id".to_string()))?;
    let managed = managed_app_entry(app_id)
        .ok_or_else(|| ConnectorError::Invalid(format!("app not managed: {app_id}")))?;
    let app = discover_apps()
        .into_iter()
        .find(|app| app.app_id == app_id)
        .ok_or_else(|| ConnectorError::Invalid(format!("app not found: {app_id}")))?;
    let already_running = is_running_binary(managed.1);
    if already_running {
        // Starting an already-running app is a no-op (its single-instance
        // handling focuses the window); still make sure the proxy state the
        // launch flow promises is in place for FlClash.
        let proxy = if app_id.eq_ignore_ascii_case("flclash") {
            Some(enable_flclash_system_proxy()?)
        } else {
            None
        };
        let mut result = json!({"appId": app_id, "launched": true, "alreadyRunning": true});
        if let Some(proxy) = proxy {
            result["proxy"] = proxy;
        }
        return Ok(result);
    }
    let app_env = graphical_env();
    if std::env::consts::OS == "linux"
        && !app_env
            .iter()
            .any(|(key, value)| (key == "DISPLAY" || key == "WAYLAND_DISPLAY") && !value.is_empty())
    {
        return Err(ConnectorError::Invalid(
            "no graphical session available on the device".to_string(),
        ));
    }
    let argv = split_exec(&app.exec_line)?;
    let program = argv
        .first()
        .ok_or_else(|| ConnectorError::Invalid("empty Exec line".to_string()))?;
    let mut child = Command::new(program)
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .current_dir(
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(".")),
        )
        .envs(app_env)
        .spawn()
        .map_err(|error| ConnectorError::Invalid(format!("launch_failed: {error}")))?;
    std::thread::sleep(Duration::from_millis(150));
    if let Ok(Some(status)) = child.try_wait() {
        if !status.success() {
            return Err(ConnectorError::Invalid(format!(
                "app exited immediately with code {:?}",
                status.code()
            )));
        }
    }
    let mut result = json!({"appId": app_id, "launched": true, "alreadyRunning": false});
    if app_id.eq_ignore_ascii_case("flclash") {
        // Launching FlClash turns the system proxy on (same as its UI toggle).
        result["proxy"] = enable_flclash_system_proxy()?;
    }
    Ok(result)
}

fn apps_stop_command(params: &Value) -> Result<Value, ConnectorError> {
    let app_id = params
        .get("appId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && !value.contains('/'))
        .ok_or_else(|| ConnectorError::Invalid("appId must be a desktop entry id".to_string()))?;
    let (managed_id, names) = managed_app_entry(app_id)
        .map(|(id, names)| (*id, *names))
        .ok_or_else(|| ConnectorError::Invalid(format!("app not managed: {app_id}")))?;
    let stopped = apps_stop(managed_id, names)?;
    // Stopping FlClash also turns the system proxy back off, so the desktop
    // is not left pointing at a closed proxy port.
    if managed_id == "flclash" {
        #[cfg(target_os = "linux")]
        {
            if which("gsettings").is_some() {
                let _ = Command::new("gsettings")
                    .args(["set", "org.gnome.system.proxy", "mode", "none"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
    }
    Ok(stopped)
}

pub async fn dispatch(method: &str, params: &Value) -> Result<Value, ConnectorError> {
    match method {
        "fs.prepareDownload" => prepare_download(params),
        "fs.writeFile" => write_file(params),
        "fs.readDir" => read_dir(params),
        "fs.readText" => read_text(params),
        "system.metrics" => Ok(collect_metrics()),
        "system.power.state" => Ok(power_state()),
        "system.power.inhibit" => power_inhibit(params),
        "system.power.displayOff" => power_display_off(),
        "system.power.profile" => power_profile(params),
        "apps.list" => Ok(apps_list()),
        "apps.launch" => apps_launch(params),
        "apps.stop" => apps_stop_command(params),
        other => Err(ConnectorError::Invalid(format!(
            "unsupported local method: {other}"
        ))),
    }
}

pub const LOCAL_METHODS: &[&str] = &[
    "fs.prepareDownload",
    "fs.uploadPreparedDownload",
    "fs.writeFile",
    "fs.readDir",
    "fs.readText",
    "apps.list",
    "apps.launch",
    "apps.stop",
    "system.metrics",
    "system.power.state",
    "system.power.inhibit",
    "system.power.displayOff",
    "system.power.profile",
];

#[cfg(test)]
mod tests {
    use super::*;

    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn reads_and_writes_workspace_text() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().display().to_string();
        let written = write_file(&json!({
            "root": root,
            "path": "note.txt",
            "content": "hello"
        }))
        .unwrap();
        assert_eq!(written["bytesWritten"], json!(5));
        let read = read_text(&json!({"root": root, "path": "note.txt"})).unwrap();
        assert_eq!(read["content"], json!("hello"));
        let listing = read_dir(&json!({"root": root, "path": ""})).unwrap();
        assert_eq!(listing["entries"][0]["name"], json!("note.txt"));
        let prepared = prepare_download(&json!({"root": root, "path": "note.txt"})).unwrap();
        assert_eq!(prepared["size"], json!(5));
    }

    #[test]
    fn if_match_rejects_stale_writes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().display().to_string();
        write_file(&json!({"root": root, "path": "a.txt", "content": "one"})).unwrap();
        let error = write_file(&json!({
            "root": root,
            "path": "a.txt",
            "content": "two",
            "ifMatch": "deadbeef"
        }))
        .unwrap_err();
        assert!(error.to_string().contains("stale"));
    }

    #[test]
    fn managed_app_whitelist_covers_the_six_apps_and_nothing_else() {
        for id in [
            "awesun",
            "FlClash",
            "com.anthropic.Claude",
            "dsh-desktop-next",
            "antigravity",
            "chatgpt",
        ] {
            assert!(managed_app_entry(id).is_some(), "{id} must be managed");
        }
        for id in ["org.gnome.Calculator", "some-arbitrary-app", "", "bas h"] {
            assert!(managed_app_entry(id).is_none(), "{id} must be rejected");
        }
        let error = apps_stop_command(&json!({"appId": "org.gnome.Calculator"}))
            .expect_err("non-whitelisted stop must fail");
        assert!(error.to_string().contains("app not managed"));
    }

    #[test]
    fn apps_list_only_reports_managed_apps() {
        // Isolate discovery to a temp XDG_DATA_HOME with one managed and one
        // arbitrary desktop entry; apps.list must return only the managed one.
        let dir = tempfile::tempdir().unwrap();
        let apps_dir = dir.path().join("applications");
        fs::create_dir_all(&apps_dir).unwrap();
        fs::write(
            apps_dir.join("FlClash.desktop"),
            "[Desktop Entry]\nType=Application\nName=FlClash\nExec=flclash\n",
        )
        .unwrap();
        fs::write(
            apps_dir.join("org.gnome.Calculator.desktop"),
            "[Desktop Entry]\nType=Application\nName=Calculator\nExec=gnome-calculator\n",
        )
        .unwrap();
        let prev_home = std::env::var_os("XDG_DATA_HOME");
        let prev_dirs = std::env::var_os("XDG_DATA_DIRS");
        // Serialize env mutation against other tests in this module.
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("XDG_DATA_HOME", dir.path());
        std::env::set_var("XDG_DATA_DIRS", dir.path().join("empty"));
        let listed = apps_list();
        match prev_home {
            Some(v) => std::env::set_var("XDG_DATA_HOME", v),
            None => std::env::remove_var("XDG_DATA_HOME"),
        }
        match prev_dirs {
            Some(v) => std::env::set_var("XDG_DATA_DIRS", v),
            None => std::env::remove_var("XDG_DATA_DIRS"),
        }
        if std::env::consts::OS != "linux" {
            return;
        }
        let ids: Vec<&str> = listed["apps"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|app| app["appId"].as_str())
            .collect();
        assert_eq!(ids, vec!["FlClash"], "only managed apps may be listed");
    }

    #[test]
    fn apps_stop_reports_was_running_for_an_idle_app() {
        // A name that cannot match any real process: stop reports it was not running.
        let result = apps_stop("test-app-not-running", &["aa-connector-no-such-process"]).unwrap();
        assert_eq!(result["wasRunning"], json!(false));
        assert_eq!(result["stopped"], json!(false));
    }
}
