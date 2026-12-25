use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use agentary_desktop::codex_accounts;
use agentary_desktop::connector::Supervisor;
use agentary_desktop::gateway::{GatewaySupervisor, http_get};
use agentary_desktop::ipc;
use agentary_desktop::state;
use ksni::blocking::{Handle as TrayHandle, TrayMethods};
use serde_json::{json, Value};

const DAEMON_LOG: &str = "daemon.log";
const USAGE_REFRESH_INTERVAL: Duration = Duration::from_secs(60);

type SharedTrayHandle = Arc<Mutex<Option<TrayHandle<DaemonTray>>>>;

struct DaemonTray {
    root: PathBuf,
    shutdown: Arc<AtomicBool>,
    icons: Vec<ksni::Icon>,
    handle: SharedTrayHandle,
}

impl ksni::Tray for DaemonTray {
    fn id(&self) -> String {
        "agentary".into()
    }

    fn title(&self) -> String {
        "Agentary".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icons.clone()
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        vec![
            StandardItem {
                label: "打开窗口".into(),
                activate: Box::new(|tray: &mut Self| {
                    if let Err(error) = launch_gui(&tray.root) {
                        state::log_line(
                            &tray.root,
                            DAEMON_LOG,
                            &format!("open window failed: {error}"),
                        );
                    }
                }),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            SubMenu {
                label: "切换账号".into(),
                submenu: build_codex_submenu(&self.root, &self.handle),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "退出".into(),
                activate: Box::new(|tray: &mut Self| {
                    tray.shutdown.store(true, Ordering::SeqCst);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        if let Err(error) = launch_gui(&self.root) {
            state::log_line(
                &self.root,
                DAEMON_LOG,
                &format!("open window failed: {error}"),
            );
        }
    }
}

fn load_usage_cache_readonly(root: &Path) -> Option<codex_accounts::UsageCache> {
    let path = codex_accounts::usage_cache_path(root);
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn codex_menu_label(name: &str, entry: &codex_accounts::UsageCacheEntry) -> String {
    let mut parts = Vec::new();
    if let Some(used) = entry.primary_used_percent {
        parts.push(format!(
            "5h {}%",
            codex_accounts::remaining_percent(used).round() as i64
        ));
    }
    if let Some(used) = entry.secondary_used_percent {
        parts.push(format!(
            "周 {}%",
            codex_accounts::remaining_percent(used).round() as i64
        ));
    }
    if parts.is_empty() {
        name.to_string()
    } else {
        format!("{name} · {}", parts.join(" / "))
    }
}

fn build_codex_submenu(
    root: &Path,
    handle: &SharedTrayHandle,
) -> Vec<ksni::menu::MenuItem<DaemonTray>> {
    use ksni::menu::*;
    let store = match codex_accounts::load_store(root) {
        Ok(store) => store,
        Err(error) => {
            return vec![StandardItem {
                label: format!("账号库读取失败：{error}"),
                enabled: false,
                ..Default::default()
            }
            .into()];
        }
    };
    if store.accounts.is_empty() {
        return vec![StandardItem {
            label: "暂无账号".into(),
            enabled: false,
            ..Default::default()
        }
        .into()];
    }
    let cache = load_usage_cache_readonly(root);
    let active_id = store.active_account_id.clone();
    let accounts = codex_accounts::sorted_accounts(&store);
    accounts
        .into_iter()
        .map(|account| {
            let is_active = active_id.as_deref() == Some(account.id.as_str());
            let name = if account.name.trim().is_empty() {
                account
                    .email
                    .clone()
                    .filter(|email| !email.trim().is_empty())
                    .unwrap_or_else(|| "未命名账号".into())
            } else {
                account.name.clone()
            };
            let label = if is_active {
                match cache.as_ref().and_then(|cache| cache.get(&account.id)) {
                    Some(entry) => codex_menu_label(&name, entry),
                    None => name.clone(),
                }
            } else {
                name.clone()
            };
            let account_id = account.id.clone();
            let switch_root = root.to_path_buf();
            let switch_handle = handle.clone();
            let log_name = name;
            CheckmarkItem {
                label,
                checked: is_active,
                activate: Box::new(move |_tray: &mut DaemonTray| {
                    let root = switch_root.clone();
                    let handle = switch_handle.clone();
                    let account_id = account_id.clone();
                    let log_name = log_name.clone();
                    let _ = thread::Builder::new()
                        .name("codex-switch".into())
                        .spawn(move || {
                            let codex_home = codex_accounts::default_codex_home();
                            match codex_accounts::switch_account(&root, &codex_home, &account_id) {
                                Ok(()) => state::log_line(
                                    &root,
                                    DAEMON_LOG,
                                    &format!("codex account switched via tray: {log_name}"),
                                ),
                                Err(error) => state::log_line(
                                    &root,
                                    DAEMON_LOG,
                                    &format!("codex account switch failed ({log_name}): {error}"),
                                ),
                            }
                            let tray = handle.lock().ok().and_then(|guard| guard.clone());
                            if let Some(tray) = tray {
                                tray.update(|_| {});
                            }
                        });
                }),
                ..Default::default()
            }
            .into()
        })
        .collect()
}

fn file_mtime(path: &Path) -> Option<std::time::SystemTime> {
    fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

fn tray_is_available(handle: &SharedTrayHandle) -> bool {
    handle
        .lock()
        .ok()
        .and_then(|guard| guard.as_ref().map(|tray| !tray.is_closed()))
        .unwrap_or(false)
}

fn refresh_active_codex_usage(root: &Path, runtime: &tokio::runtime::Runtime) {
    let store = match codex_accounts::load_store(root) {
        Ok(store) => store,
        Err(_) => return,
    };
    let Some(active_id) = store.active_account_id else {
        return;
    };
    let codex_home = codex_accounts::default_codex_home();
    let _ = runtime.block_on(codex_accounts::fetch_usage_for_account(
        root,
        &codex_home,
        &active_id,
    ));
}

fn codex_monitor_loop(
    root: PathBuf,
    shutdown: Arc<AtomicBool>,
    handle: SharedTrayHandle,
    refresh_requested: Arc<AtomicBool>,
) {
    let accounts_file = codex_accounts::accounts_path(&root);
    let cache_file = codex_accounts::usage_cache_path(&root);
    let mut last_accounts_mtime = file_mtime(&accounts_file);
    let mut last_cache_mtime = file_mtime(&cache_file);
    let mut last_mtime_check = Instant::now();
    let mut last_usage_refresh = Instant::now();
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            state::log_line(
                &root,
                DAEMON_LOG,
                &format!("codex monitor runtime failed: {error}"),
            );
            return;
        }
    };
    while !shutdown.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(250));
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        let mut dirty = refresh_requested.swap(false, Ordering::SeqCst);
        if last_mtime_check.elapsed() >= Duration::from_secs(1) {
            last_mtime_check = Instant::now();
            let accounts_mtime = file_mtime(&accounts_file);
            let cache_mtime = file_mtime(&cache_file);
            if accounts_mtime != last_accounts_mtime || cache_mtime != last_cache_mtime {
                last_accounts_mtime = accounts_mtime;
                last_cache_mtime = cache_mtime;
                dirty = true;
            }
        }
        if last_usage_refresh.elapsed() >= USAGE_REFRESH_INTERVAL {
            last_usage_refresh = Instant::now();
            if tray_is_available(&handle) {
                refresh_active_codex_usage(&root, &runtime);
                dirty = true;
            }
        }
        if dirty {
            let tray = handle.lock().ok().and_then(|guard| guard.clone());
            if let Some(tray) = tray {
                if tray.is_closed() {
                    break;
                }
                tray.update(|_| {});
            }
        }
    }
}

fn load_icons() -> Vec<ksni::Icon> {
    [
        &include_bytes!("../icons/32x32.png")[..],
        &include_bytes!("../icons/128x128.png")[..],
    ]
    .into_iter()
    .filter_map(|bytes| decode_png_argb(bytes).ok())
    .collect()
}

fn decode_png_argb(bytes: &[u8]) -> Result<ksni::Icon, String> {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| "PNG 尺寸无效".to_string())?;
    let mut buffer = vec![0u8; size];
    let info = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
    if info.color_type != png::ColorType::Rgba {
        return Err("仅支持 RGBA 图标".into());
    }
    let pixels = &buffer[..info.buffer_size()];
    let mut data = Vec::with_capacity((info.width * info.height * 4) as usize);
    for pixel in pixels.as_chunks::<4>().0 {
        data.push(pixel[3]);
        data.push(pixel[0]);
        data.push(pixel[1]);
        data.push(pixel[2]);
    }
    Ok(ksni::Icon {
        width: info.width as i32,
        height: info.height as i32,
        data,
    })
}

fn spawn_tray(
    root: &Path,
    shutdown: Arc<AtomicBool>,
    shared_handle: SharedTrayHandle,
) -> Option<TrayHandle<DaemonTray>> {
    if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return None;
    }
    let tray = DaemonTray {
        root: root.to_path_buf(),
        shutdown,
        icons: load_icons(),
        handle: shared_handle.clone(),
    };
    match tray.assume_sni_available(true).spawn() {
        Ok(handle) => {
            if let Ok(mut guard) = shared_handle.lock() {
                *guard = Some(handle.clone());
            }
            Some(handle)
        }
        Err(error) => {
            state::log_line(root, DAEMON_LOG, &format!("tray unavailable: {error}"));
            None
        }
    }
}

fn launch_gui(root: &Path) -> Result<(), String> {
    let paths = state::desktop_paths(root);
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(appimage) = std::env::var("APPIMAGE") {
        if !appimage.is_empty() {
            candidates.push(PathBuf::from(appimage));
        }
    }
    if let Some(path) = paths.app_image_path {
        candidates.push(PathBuf::from(path));
    }
    if let Some(path) = paths.gui_path {
        candidates.push(PathBuf::from(path));
    }
    candidates.push(
        state::home_dir()
            .join("Applications")
            .join("Agentary.AppImage"),
    );
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("agentary"));
        }
    }
    let program = candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| "未找到桌面应用可执行文件。".to_string())?;
    let mut command = Command::new(&program);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            state::mark_inherited_cloexec();
            Ok(())
        });
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("启动窗口失败：{error}"))?;
    // Reap the GUI child when its window closes so no zombies accumulate.
    thread::spawn(move || {
        let _ = child.wait();
    });
    state::log_line(
        root,
        DAEMON_LOG,
        &format!("launched GUI: {}", program.display()),
    );
    Ok(())
}

fn start_connector_from_disk(root: &Path, supervisor: &Supervisor) -> Result<bool, String> {
    match state::prepare_connector_from_disk(root)? {
        Some(spec) => {
            supervisor.set_spec(spec);
            Ok(true)
        }
        None => Ok(false),
    }
}

fn status_response(root: &Path, supervisor: &Supervisor) -> Value {
    let mut status =
        serde_json::to_value(supervisor.status()).unwrap_or_else(|_| json!({ "state": "unknown" }));
    if let Some(object) = status.as_object_mut() {
        object.insert("daemonPid".into(), json!(std::process::id()));
        object.insert("daemonVersion".into(), json!(state::VERSION));
    }
    json!({
        "ok": true,
        "status": status,
        "root": root.display().to_string(),
    })
}

fn error_response(root: &Path, supervisor: &Supervisor, error: &str) -> Value {
    let mut value = status_response(root, supervisor);
    if let Some(object) = value.as_object_mut() {
        object.insert("ok".into(), Value::Bool(false));
        object.insert("error".into(), Value::String(error.to_string()));
    }
    value
}

fn handle_client(
    root: &Path,
    stream: UnixStream,
    supervisor: &Supervisor,
    shutdown: &AtomicBool,
    codex_refresh: &AtomicBool,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut reader = match stream.try_clone() {
        Ok(clone) => BufReader::new(clone),
        Err(_) => return,
    };
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let request: Value = serde_json::from_str(line.trim()).unwrap_or_else(|_| json!({}));
    let cmd = request
        .get("cmd")
        .and_then(Value::as_str)
        .unwrap_or("status");
    let mut trigger_shutdown = false;
    let response = match cmd {
        "status" | "ping" => status_response(root, supervisor),
        "start" | "reload" => match start_connector_from_disk(root, supervisor) {
            Ok(true) => status_response(root, supervisor),
            Ok(false) => error_response(
                root,
                supervisor,
                "尚未登录或未绑定设备，无法启动 Connector。",
            ),
            Err(error) => error_response(root, supervisor, &error),
        },
        "stop" => {
            supervisor.stop();
            status_response(root, supervisor)
        }
        "restart" => {
            supervisor.stop();
            match start_connector_from_disk(root, supervisor) {
                Ok(true) => {
                    state::log_line(root, DAEMON_LOG, "connector restart requested");
                    status_response(root, supervisor)
                }
                Ok(false) => error_response(
                    root,
                    supervisor,
                    "尚未登录或未绑定设备，无法启动 Connector。",
                ),
                Err(error) => error_response(root, supervisor, &error),
            }
        }
        "codex_changed" => {
            codex_refresh.store(true, Ordering::SeqCst);
            json!({ "ok": true })
        }
        "gateway_start" => {
            let supervisor = GatewaySupervisor::new(root.to_path_buf());
            match supervisor.start() {
                Ok(status) => json!({ "ok": true, "gateway": status }),
                Err(error) => json!({ "ok": false, "error": error }),
            }
        }
        "gateway_stop" => {
            let supervisor = GatewaySupervisor::new(root.to_path_buf());
            supervisor.stop();
            json!({ "ok": true, "gateway": supervisor.status() })
        }
        "gateway_status" => {
            let supervisor = GatewaySupervisor::new(root.to_path_buf());
            let mut status = supervisor.status();
            if let Some(config) = agentary_desktop::gateway::load_config(root) {
                if let Ok(control) = http_get(config.port, &config.api_key, "/control/status") {
                    status["control"] = control;
                }
            }
            json!({ "ok": true, "gateway": status })
        }
        "shutdown" => {
            trigger_shutdown = true;
            json!({ "ok": true, "stopping": true })
        }
        other => json!({ "ok": false, "error": format!("unknown command: {other}") }),
    };
    let mut writer = stream;
    let _ = writer.write_all(format!("{}\n", response).as_bytes());
    let _ = writer.flush();
    if trigger_shutdown {
        state::log_line(root, DAEMON_LOG, "shutdown requested via IPC");
        shutdown.store(true, Ordering::SeqCst);
    }
}

fn ipc_loop(
    root: PathBuf,
    listener: UnixListener,
    supervisor: Arc<Supervisor>,
    shutdown: Arc<AtomicBool>,
    codex_refresh: Arc<AtomicBool>,
) {
    loop {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let root = root.clone();
                let supervisor = supervisor.clone();
                let shutdown = shutdown.clone();
                let codex_refresh = codex_refresh.clone();
                let _ = thread::Builder::new()
                    .name("daemon-ipc-client".into())
                    .spawn(move || {
                        handle_client(&root, stream, &supervisor, &shutdown, &codex_refresh);
                    });
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(40));
            }
            Err(_) => {
                if shutdown.load(Ordering::SeqCst) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn main() {
    let root = state::default_root();
    if let Err(error) = state::initialize_state(&root) {
        eprintln!("daemon init failed: {error}");
        std::process::exit(1);
    }
    let appimage = std::env::var("APPIMAGE")
        .ok()
        .filter(|value| Path::new(value).is_file());
    if let Some(appimage) = appimage.as_deref() {
        state::record_desktop_paths(&root, Some(appimage), None, None);
    } else {
        let exe = std::env::current_exe()
            .ok()
            .map(|path| path.display().to_string());
        state::record_desktop_paths(&root, None, None, exe.as_deref());
    }

    let lock_path = root.join("daemon.lock");
    let lock_file = match OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
    {
        Ok(file) => file,
        Err(error) => {
            eprintln!("daemon lock open failed: {error}");
            std::process::exit(1);
        }
    };
    let locked = unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
    if !locked {
        // Another daemon already owns the socket and connector.
        return;
    }
    state::set_mode(&lock_path, 0o600);

    let socket_path = ipc::socket_path(&root);
    if socket_path.exists() {
        let _ = fs::remove_file(&socket_path);
    }
    let listener = match UnixListener::bind(&socket_path) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("daemon socket bind failed: {error}");
            std::process::exit(1);
        }
    };
    state::set_mode(&socket_path, 0o600);
    let _ = listener.set_nonblocking(true);
    state::log_line(
        &root,
        DAEMON_LOG,
        &format!("daemon started pid={}", std::process::id()),
    );
    // The gateway is owned by the aa-gateway.service user unit; make sure it
    // is installed against the bundled binary and running. A failure must not
    // stop the daemon (the connector is independent of the gateway).
    {
        let gateway_root = root.clone();
        let _ = thread::Builder::new()
            .name("gateway-ensure".into())
            .spawn(move || {
                let supervisor = GatewaySupervisor::new(gateway_root.clone());
                match supervisor.ensure_started() {
                    Ok(status) => state::log_line(
                        &gateway_root,
                        DAEMON_LOG,
                        &format!(
                            "gateway ensured via systemd state={}",
                            status.get("state").and_then(Value::as_str).unwrap_or("?")
                        ),
                    ),
                    Err(error) => state::log_line(
                        &gateway_root,
                        DAEMON_LOG,
                        &format!("gateway ensure failed: {error}"),
                    ),
                }
            });
    }
    let supervisor = Arc::new(Supervisor::new());
    match start_connector_from_disk(&root, &supervisor) {
        Ok(true) => state::log_line(
            &root,
            DAEMON_LOG,
            "connector start requested from disk state",
        ),
        Ok(false) => state::log_line(
            &root,
            DAEMON_LOG,
            "connector not started: not logged in or not bound",
        ),
        Err(error) => state::log_line(
            &root,
            DAEMON_LOG,
            &format!("connector start failed: {error}"),
        ),
    }

    let shutdown = Arc::new(AtomicBool::new(false));
    let tray_shared: SharedTrayHandle = Arc::new(Mutex::new(None));
    let codex_refresh = Arc::new(AtomicBool::new(false));
    let tray_handle = spawn_tray(&root, shutdown.clone(), tray_shared.clone());
    if tray_handle.is_none() {
        state::log_line(&root, DAEMON_LOG, "tray not available; running headless");
    } else {
        let monitor_root = root.clone();
        let monitor_shutdown = shutdown.clone();
        let monitor_handle = tray_shared.clone();
        let monitor_refresh = codex_refresh.clone();
        let _ = thread::Builder::new()
            .name("codex-monitor".into())
            .spawn(move || {
                codex_monitor_loop(
                    monitor_root,
                    monitor_shutdown,
                    monitor_handle,
                    monitor_refresh,
                );
            });
    }

    {
        let root = root.clone();
        let supervisor = supervisor.clone();
        let shutdown = shutdown.clone();
        let codex_refresh = codex_refresh.clone();
        let _ = thread::Builder::new()
            .name("daemon-ipc".into())
            .spawn(move || {
                ipc_loop(root, listener, supervisor, shutdown, codex_refresh);
            });
    }

    while !shutdown.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(100));
    }
    state::log_line(&root, DAEMON_LOG, "daemon shutting down");
    supervisor.shutdown();
    let _ = fs::remove_file(&socket_path);
    if let Some(handle) = tray_handle {
        let awaiter = handle.shutdown();
        thread::spawn(move || awaiter.wait());
        thread::sleep(Duration::from_millis(150));
    }
    state::log_line(&root, DAEMON_LOG, "daemon stopped");
    drop(lock_file);
}
