use std::sync::Arc;
use std::time::Duration;

use agentary_desktop::api;
use agentary_desktop::auth;
use agentary_desktop::autostart;
use agentary_desktop::binding;
use agentary_desktop::codex_accounts;
use agentary_desktop::connector;
use agentary_desktop::gateway;
use agentary_desktop::ipc;
use agentary_desktop::state::{self, Account, AppCore};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::DialogExt;

#[tauri::command]
fn get_app_state(core: State<'_, Arc<AppCore>>) -> Value {
    core.snapshot()
}

fn codex_usage_view(info: &codex_accounts::UsageInfo) -> Value {
    json!({
        "accountId": info.account_id,
        "planType": info.plan_type,
        "primaryUsedPercent": info.primary_used_percent,
        "primaryWindowMinutes": info.primary_window_minutes,
        "primaryResetsAt": info.primary_resets_at,
        "secondaryUsedPercent": info.secondary_used_percent,
        "secondaryWindowMinutes": info.secondary_window_minutes,
        "secondaryResetsAt": info.secondary_resets_at,
        "fetchedAt": info.fetched_at,
        "error": info.error,
    })
}

fn notify_daemon_codex_changed(root: &std::path::Path) {
    let _ = ipc::call_with_timeout(
        root,
        &json!({ "cmd": "codex_changed" }),
        Duration::from_secs(2),
    );
}

fn spawn_codex_login_notifier(root: std::path::PathBuf) {
    let _ = std::thread::Builder::new()
        .name("codex-login-notify".into())
        .spawn(move || {
            for _ in 0..1200 {
                std::thread::sleep(Duration::from_millis(500));
                match codex_accounts::login_state().status.as_str() {
                    "authorizing" => continue,
                    "ready" => {
                        notify_daemon_codex_changed(&root);
                        break;
                    }
                    _ => break,
                }
            }
        });
}

#[tauri::command]
fn codex_list_accounts(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    let codex_home = codex_accounts::default_codex_home();
    let accounts = codex_accounts::list_accounts(&core.root, &codex_home)?;
    let active_account_id = codex_accounts::load_store(&core.root)
        .ok()
        .and_then(|store| store.active_account_id);
    let items: Vec<Value> = accounts
        .iter()
        .map(|account| {
            let is_active = active_account_id.as_deref() == Some(account.id.as_str());
            let usage = codex_accounts::cached_usage_info(&core.root, &account.id);
            let plan_type = usage
                .as_ref()
                .and_then(|info| info.plan_type.clone())
                .or_else(|| account.plan_type.clone());
            json!({
                "id": account.id,
                "name": account.name,
                "email": account.email,
                "planType": plan_type,
                "isActive": is_active,
                "createdAt": account.created_at.to_rfc3339(),
                "lastUsedAt": account.last_used_at.map(|time| time.to_rfc3339()),
                "usage": usage.as_ref().map(codex_usage_view),
            })
        })
        .collect();
    let login = serde_json::to_value(codex_accounts::login_state())
        .map_err(|e| format!("序列化登录状态失败：{e}"))?;
    Ok(json!({
        "accounts": items,
        "activeAccountId": active_account_id,
        "login": login,
    }))
}

#[tauri::command]
fn codex_switch_account(
    core: State<'_, Arc<AppCore>>,
    account_id: String,
) -> Result<Value, String> {
    let codex_home = codex_accounts::default_codex_home();
    codex_accounts::switch_account(&core.root, &codex_home, &account_id)?;
    notify_daemon_codex_changed(&core.root);
    Ok(json!({ "ok": true }))
}

#[tauri::command]
fn codex_rename_account(
    core: State<'_, Arc<AppCore>>,
    account_id: String,
    name: String,
) -> Result<Value, String> {
    codex_accounts::rename_account(&core.root, &account_id, &name)?;
    notify_daemon_codex_changed(&core.root);
    Ok(json!({ "ok": true }))
}

#[tauri::command]
fn codex_delete_account(
    core: State<'_, Arc<AppCore>>,
    account_id: String,
) -> Result<Value, String> {
    let codex_home = codex_accounts::default_codex_home();
    codex_accounts::delete_account(&core.root, &codex_home, &account_id)?;
    notify_daemon_codex_changed(&core.root);
    Ok(json!({ "ok": true }))
}

#[tauri::command]
async fn codex_import_accounts(
    app: AppHandle,
    core: State<'_, Arc<AppCore>>,
) -> Result<Value, String> {
    let picked = app
        .dialog()
        .file()
        .add_filter("JSON", &["json"])
        .blocking_pick_file();
    let Some(picked) = picked else {
        return Ok(json!({ "cancelled": true }));
    };
    let path = picked
        .into_path()
        .map_err(|e| format!("无法解析所选文件路径：{e}"))?;
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("读取导入文件失败 {}：{e}", path.display()))?;
    let summary = codex_accounts::import_accounts(&core.root, &text)?;
    notify_daemon_codex_changed(&core.root);
    let message = format!(
        "已导入 {} 个账号，跳过 {} 个",
        summary.added, summary.skipped
    );
    Ok(json!({
        "ok": true,
        "added": summary.added,
        "skipped": summary.skipped,
        "message": message,
    }))
}

#[tauri::command]
async fn codex_export_accounts(
    app: AppHandle,
    core: State<'_, Arc<AppCore>>,
) -> Result<Value, String> {
    let picked = app
        .dialog()
        .file()
        .add_filter("JSON", &["json"])
        .set_file_name("codex-accounts-export.json")
        .blocking_save_file();
    let Some(picked) = picked else {
        return Ok(json!({ "cancelled": true }));
    };
    let path = picked
        .into_path()
        .map_err(|e| format!("无法解析保存路径：{e}"))?;
    codex_accounts::export_accounts_to_file(&core.root, &path)?;
    let message = format!(
        "已导出到 {}（导出文件包含登录凭据，请妥善保管）",
        path.display()
    );
    Ok(json!({
        "ok": true,
        "path": path.display().to_string(),
        "message": message,
    }))
}

#[tauri::command]
async fn codex_start_login(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    let codex_home = codex_accounts::default_codex_home();
    let status = codex_accounts::start_login(&core.root, &codex_home).await?;
    spawn_codex_login_notifier(core.root.clone());
    serde_json::to_value(&status).map_err(|e| format!("序列化登录状态失败：{e}"))
}

#[tauri::command]
fn codex_login_state() -> Result<Value, String> {
    serde_json::to_value(codex_accounts::login_state())
        .map_err(|e| format!("序列化登录状态失败：{e}"))
}

#[tauri::command]
fn codex_cancel_login() -> Result<Value, String> {
    codex_accounts::cancel_login();
    Ok(json!({ "status": "idle", "message": "已取消登录。", "url": null }))
}

#[tauri::command]
async fn codex_refresh_usage(
    core: State<'_, Arc<AppCore>>,
    account_id: Option<String>,
) -> Result<Value, String> {
    let codex_home = codex_accounts::default_codex_home();
    let account_id = account_id
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let mut usage = serde_json::Map::new();
    if let Some(account_id) = account_id {
        let info =
            codex_accounts::fetch_usage_for_account(&core.root, &codex_home, &account_id).await?;
        usage.insert(info.account_id.clone(), codex_usage_view(&info));
    } else {
        let infos = codex_accounts::refresh_usage_all(&core.root, &codex_home).await?;
        for info in &infos {
            usage.insert(info.account_id.clone(), codex_usage_view(info));
        }
    }
    Ok(json!({ "usage": Value::Object(usage) }))
}

#[tauri::command]
async fn start_login(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    auth::start_login(core.inner().clone()).await
}

#[tauri::command]
fn cancel_login(core: State<'_, Arc<AppCore>>) -> Value {
    auth::cancel_login_task(&core);
    core.snapshot()
}

#[tauri::command]
fn logout(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    auth::cancel_login_task(&core);
    let _ = ipc::call_with_timeout(
        &core.root,
        &json!({ "cmd": "stop" }),
        Duration::from_secs(10),
    );
    core.clear_account()?;
    auth::reset_login(&core, "已退出登录，本机连接已停止。");
    core.log("logout");
    Ok(core.snapshot())
}

#[tauri::command]
async fn migrate_server(
    core: State<'_, Arc<AppCore>>,
    api_base_url: String,
) -> Result<Value, String> {
    let base = state::normalize_server_origin(&api_base_url)?;
    api::check_server(&base).await.map_err(|e| e.to_string())?;
    auth::cancel_login_task(&core);
    let _ = ipc::call_with_timeout(
        &core.root,
        &json!({ "cmd": "stop" }),
        Duration::from_secs(10),
    );
    core.migrate_server(&base)?;
    auth::reset_login(&core, "服务器已迁移，请重新登录。");
    core.log(&format!("server migrated to {base}"));
    Ok(core.snapshot())
}

async fn check_device(
    account: &Account,
    connector_id: &str,
    connector_token: Option<&str>,
) -> Value {
    let device = match api::get_connector(
        &account.api_base_url,
        &account.access_token,
        connector_id,
    )
    .await
    {
        Ok(device) => device,
        Err(error) if error.status == 404 => {
            return json!({
                "status": "deleted",
                "message": "本机设备已被删除，请执行“重建并注册设备”。",
            });
        }
        Err(error) if error.status == 401 => {
            return json!({
                "status": "login_required",
                "message": "账号登录已失效，请重新登录。",
            });
        }
        Err(error) => {
            return json!({
                "status": "unavailable",
                "message": format!("暂时无法确认设备状态：{}", error.message),
            });
        }
    };
    if device.user_id != account.user_id {
        return json!({
            "status": "unavailable",
            "message": "设备归属与当前账号不一致。",
        });
    }
    let token = connector_token.unwrap_or_default();
    if token.is_empty() {
        return json!({
            "status": "disconnected",
            "deviceId": device.id,
            "deviceStatus": device.status,
            "message": "本机设备凭据缺失，请执行“重新连接”。",
        });
    }
    match api::verify_connector(&account.api_base_url, connector_id, token).await {
        Ok(true) => json!({
            "status": "connected",
            "deviceId": device.id,
            "deviceName": device.name,
            "deviceStatus": device.status,
            "lastSeenAt": device.last_seen_at,
            "message": if device.status == "online" { "设备连接正常，当前在线。" } else { "设备凭据有效，当前离线（Connector 可能未运行）。" },
        }),
        Ok(false) => json!({
            "status": "disconnected",
            "deviceId": device.id,
            "deviceStatus": device.status,
            "message": "本机设备已断开连接，请执行“重新连接”。",
        }),
        Err(error) if error.status == 401 => json!({
            "status": "login_required",
            "message": "账号登录已失效，请重新登录。",
        }),
        Err(error) => json!({
            "status": "unavailable",
            "message": format!("暂时无法确认设备状态：{}", error.message),
        }),
    }
}

#[tauri::command]
async fn recover_device(core: State<'_, Arc<AppCore>>, action: String) -> Result<Value, String> {
    let (account, binding) = {
        let inner = core.inner.lock().unwrap();
        let account = inner
            .account
            .clone()
            .ok_or_else(|| "请先登录账号。".to_string())?;
        let binding = inner
            .binding
            .clone()
            .or_else(|| binding::read_bound_device(&core.root, &account))
            .ok_or_else(|| "当前没有设备绑定记录。".to_string())?;
        (account, binding)
    };
    let id = binding
        .connector_id
        .clone()
        .or_else(|| binding.replaces_connector_id.clone())
        .ok_or_else(|| "当前没有设备绑定记录。".to_string())?;

    if action == "check" {
        let token = binding.connector_token.clone();
        let result = check_device(&account, &id, token.as_deref()).await;
        return Ok(json!({ "result": result }));
    }
    if action != "reconnect" && action != "recreate" {
        return Err("不支持的设备恢复操作。".into());
    }
    auth::cancel_login_task(&core);
    let _ = ipc::call_with_timeout(
        &core.root,
        &json!({ "cmd": "stop" }),
        Duration::from_secs(10),
    );
    match binding::recover_binding(&core.root, &account, &id, &action).await {
        Ok(updated) => {
            core.inner.lock().unwrap().binding = Some(updated);
            state::write_connector_config_from_disk(&core.root)?;
            ipc::ensure_and_call(&core.root, &json!({ "cmd": "reload" }))?;
            core.log(&format!("device recovery action={action} connector={id}"));
            Ok(json!({
                "ok": true,
                "message": if action == "reconnect" { "设备连接已恢复。" } else { "已注册替换设备。" },
                "state": core.snapshot(),
            }))
        }
        Err(error) => Err(auth::format_binding_error(&error)),
    }
}

#[tauri::command]
async fn get_device_status(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    let (account, binding) = {
        let inner = core.inner.lock().unwrap();
        (inner.account.clone(), inner.binding.clone())
    };
    let Some(account) = account else {
        return Ok(json!({ "available": false, "reason": "not_logged_in", "message": "尚未登录" }));
    };
    let Some(connector_id) = binding.and_then(|b| b.connector_id) else {
        return Ok(
            json!({ "available": false, "reason": "no_binding", "message": "尚未绑定设备" }),
        );
    };
    Ok(
        match api::get_connector(&account.api_base_url, &account.access_token, &connector_id).await
        {
            Ok(device) => json!({
                "available": true,
                "id": device.id,
                "name": device.name,
                "online": device.status == "online",
                "status": device.status,
                "lastSeenAt": device.last_seen_at,
            }),
            Err(error) if error.status == 401 => {
                json!({ "available": false, "reason": "expired", "message": "登录已失效，请重新登录。" })
            }
            Err(error) => {
                json!({ "available": false, "reason": "error", "message": error.message })
            }
        },
    )
}

#[tauri::command]
fn restart_connector(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    let ready = {
        let inner = core.inner.lock().unwrap();
        inner.account.is_some() && inner.binding.as_ref().is_some_and(|b| b.is_bound())
    };
    if !ready {
        return Err("尚未登录或未绑定设备，无法启动 Connector。".into());
    }
    state::write_connector_config_from_disk(&core.root)?;
    ipc::ensure_and_call(&core.root, &json!({ "cmd": "restart" }))?;
    core.log("connector restart requested");
    Ok(core.snapshot())
}

#[tauri::command]
fn get_connector_logs(core: State<'_, Arc<AppCore>>) -> Value {
    let mut logs = connector::logs_snapshot(&core.root);
    let (status, daemon_running) = ipc::status_with_fallback(&core.root);
    if let Some(object) = logs.as_object_mut() {
        object.insert("status".into(), status);
        object.insert("daemonRunning".into(), Value::Bool(daemon_running));
    }
    logs
}

fn normalize_usage_filters(values: Option<Vec<String>>) -> Vec<String> {
    let mut result = Vec::new();
    for value in values.unwrap_or_default() {
        let trimmed = value.trim();
        if trimmed.is_empty() || result.iter().any(|item| item == trimmed) {
            continue;
        }
        result.push(trimmed.to_string());
    }
    result
}

#[tauri::command]
async fn get_usage(
    core: State<'_, Arc<AppCore>>,
    period: String,
    tools: Option<Vec<String>>,
    models: Option<Vec<String>>,
) -> Result<Value, String> {
    let period = match period.as_str() {
        "today" | "7d" | "30d" | "90d" | "all" => period,
        _ => "7d".to_string(),
    };
    let tools = normalize_usage_filters(tools);
    let models = normalize_usage_filters(models);
    let account = {
        let inner = core.inner.lock().unwrap();
        inner.account.clone()
    };
    let Some(account) = account else {
        return Ok(
            json!({ "ok": false, "reason": "not_logged_in", "error": "尚未登录，请先登录账号。" }),
        );
    };
    if account.expired() {
        return Ok(
            json!({ "ok": false, "reason": "expired", "error": "登录已失效，请重新登录。" }),
        );
    }
    Ok(
        match api::usage_report(
            &account.api_base_url,
            &account.access_token,
            &period,
            "Asia/Shanghai",
            &tools,
            &models,
        )
        .await
        {
            Ok(report) => json!({
                "ok": true,
                "period": period,
                "tools": tools,
                "models": models,
                "report": report,
            }),
            Err(error) if error.status == 401 => {
                json!({ "ok": false, "reason": "expired", "error": "登录已失效，请重新登录。" })
            }
            Err(error) => {
                json!({ "ok": false, "reason": "error", "error": error.message })
            }
        },
    )
}

#[tauri::command]
async fn get_usage_settings(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    let account = {
        let inner = core.inner.lock().unwrap();
        inner.account.clone()
    };
    let Some(account) = account else {
        return Ok(
            json!({ "ok": false, "reason": "not_logged_in", "error": "尚未登录，请先登录账号。" }),
        );
    };
    if account.expired() {
        return Ok(
            json!({ "ok": false, "reason": "expired", "error": "登录已失效，请重新登录。" }),
        );
    }
    Ok(
        match api::usage_settings(&account.api_base_url, &account.access_token).await {
            Ok(settings) => json!({ "ok": true, "settings": settings }),
            Err(error) if error.status == 401 => {
                json!({ "ok": false, "reason": "expired", "error": "登录已失效，请重新登录。" })
            }
            Err(error) => {
                json!({ "ok": false, "reason": "error", "error": error.message })
            }
        },
    )
}

#[tauri::command]
async fn save_usage_price(
    core: State<'_, Arc<AppCore>>,
    model: String,
    rates: Value,
    peak: Option<Value>,
) -> Result<Value, String> {
    let account = {
        let inner = core.inner.lock().unwrap();
        inner.account.clone()
    };
    let Some(account) = account else {
        return Err("尚未登录，请先登录账号。".into());
    };
    if account.expired() {
        return Err("登录已失效，请重新登录。".into());
    }
    match api::save_usage_price(
        &account.api_base_url,
        &account.access_token,
        &model,
        rates,
        peak.unwrap_or(Value::Null),
    )
    .await
    {
        Ok(version) => Ok(version),
        Err(error) if error.status == 401 => Err("登录已失效，请重新登录。".into()),
        Err(error) => Err(error.message),
    }
}

fn account_and_connector(core: &AppCore) -> Result<(Account, String), String> {
    let inner = core.inner.lock().unwrap();
    let account = inner
        .account
        .clone()
        .ok_or_else(|| "尚未登录，请先在设置页登录。".to_string())?;
    if account.expired() {
        return Err("登录已失效，请重新登录。".into());
    }
    let binding = inner
        .binding
        .clone()
        .or_else(|| binding::read_bound_device(&core.root, &account))
        .ok_or_else(|| "当前没有已绑定的设备。".to_string())?;
    let connector_id = binding
        .connector_id
        .ok_or_else(|| "当前没有已绑定的设备。".to_string())?;
    Ok((account, connector_id))
}

#[tauri::command]
async fn list_runtimes(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    let (account, connector_id) = account_and_connector(&core)?;
    api::list_runtimes(&account.api_base_url, &account.access_token, &connector_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_session_runtime_status(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    let (account, connector_id) = account_and_connector(&core)?;
    api::session_runtime_status(&account.api_base_url, &account.access_token, &connector_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn discover_runtimes(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    let (account, connector_id) = account_and_connector(&core)?;
    api::discover_runtimes(&account.api_base_url, &account.access_token, &connector_id)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_runtime_config(
    core: State<'_, Arc<AppCore>>,
    connector_id: String,
    runtime_id: String,
    config: Value,
) -> Result<Value, String> {
    let (account, _) = account_and_connector(&core)?;
    api::put_runtime_config(
        &account.api_base_url,
        &account.access_token,
        &connector_id,
        &runtime_id,
        config,
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn save_connector_settings(
    core: State<'_, Arc<AppCore>>,
    connector_proxy: String,
    sync_interval_seconds: i64,
) -> Result<Value, String> {
    let settings = state::validate_connector_settings(&connector_proxy, sync_interval_seconds)?;
    core.write_connector_settings(settings)?;
    let active = {
        let inner = core.inner.lock().unwrap();
        inner.account.is_some() && inner.binding.as_ref().is_some_and(|b| b.is_bound())
    };
    if active {
        state::write_connector_config_from_disk(&core.root)?;
        ipc::ensure_and_call(&core.root, &json!({ "cmd": "reload" }))?;
    }
    core.log("connector settings saved");
    Ok(core.snapshot())
}

#[tauri::command]
fn set_autostart(core: State<'_, Arc<AppCore>>, enabled: bool) -> Result<Value, String> {
    autostart::set_enabled(enabled)?;
    {
        let mut inner = core.inner.lock().unwrap();
        inner.preferences.autostart = Some(enabled);
    }
    core.save_preferences()?;
    core.log(&format!("autostart set to {enabled}"));
    Ok(core.snapshot())
}

#[tauri::command]
fn quit_app(app: AppHandle, core: State<'_, Arc<AppCore>>) -> Value {
    core.log("quit requested");
    let _ = ipc::call_with_timeout(
        &core.root,
        &json!({ "cmd": "shutdown" }),
        Duration::from_secs(8),
    );
    for (_label, window) in app.webview_windows() {
        let _ = window.destroy();
    }
    app.exit(0);
    json!({ "ok": true })
}

fn create_main_window(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        return Ok(());
    }
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/128x128.png"))
        .map_err(|e| e.to_string())?;
    let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Agentary")
        .inner_size(1080.0, 780.0)
        .min_inner_size(880.0, 640.0)
        .visible(true)
        .icon(icon)
        .map_err(|e| e.to_string())?
        .build()
        .map_err(|e| e.to_string())?;
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
    Ok(())
}

fn ensure_gateway_started(core: &AppCore) -> Result<Value, String> {
    let supervisor = gateway::GatewaySupervisor::new(core.root.clone());
    supervisor.ensure_started()
}

#[tauri::command]
fn gateway_status(core: State<'_, Arc<AppCore>>) -> Value {
    let supervisor = gateway::GatewaySupervisor::new(core.root.clone());
    let mut status = supervisor.status();
    let view = gateway::config_view(&core.root);
    status["config"] = view["config"].clone();
    status["credentialAccounts"] = view["credentialAccounts"].clone();
    status["configPath"] = view["configPath"].clone();
    status
}

/// 账号池实时状态：正在处理的请求数与最近调用时间，来自运行中的网关。
#[tauri::command]
fn gateway_live_accounts(core: State<'_, Arc<AppCore>>) -> Value {
    gateway::fetch_live_accounts(&core.root)
}

#[tauri::command]
fn gateway_start(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    let result = ensure_gateway_started(&core)?;
    Ok(result)
}

#[tauri::command]
fn gateway_stop(core: State<'_, Arc<AppCore>>) -> Value {
    let supervisor = gateway::GatewaySupervisor::new(core.root.clone());
    supervisor.stop();
    supervisor.status()
}

#[tauri::command]
fn gateway_restart(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    let supervisor = gateway::GatewaySupervisor::new(core.root.clone());
    supervisor.restart()
}

#[tauri::command]
fn gateway_config(core: State<'_, Arc<AppCore>>) -> Value {
    gateway::config_view(&core.root)
}

#[tauri::command]
fn gateway_set_model(
    core: State<'_, Arc<AppCore>>,
    channel: String,
    model: String,
    enabled: bool,
) -> Result<Value, String> {
    gateway::set_model_enabled(&core.root, &channel, &model, enabled)
}

#[tauri::command]
fn gateway_reorder_accounts(
    core: State<'_, Arc<AppCore>>,
    channel: String,
    order: Vec<String>,
) -> Result<Value, String> {
    gateway::reorder_accounts(&core.root, &channel, &order)
}

#[tauri::command]
fn gateway_import_credential(
    core: State<'_, Arc<AppCore>>,
    channel: String,
    json_text: String,
    nickname: Option<String>,
) -> Result<Value, String> {
    gateway::import_credential(&core.root, &channel, &json_text, nickname.as_deref())
}

#[tauri::command]
fn gateway_remove_account(
    core: State<'_, Arc<AppCore>>,
    channel: String,
    account_id: String,
) -> Result<Value, String> {
    gateway::remove_account(&core.root, &channel, &account_id)
}

#[tauri::command]
fn gateway_raccoon_switch_account(
    core: State<'_, Arc<AppCore>>,
    account_id: String,
) -> Result<Value, String> {
    gateway::raccoon_switch_account(&core.root, &account_id)
}

#[tauri::command]
fn gateway_refresh_models(core: State<'_, Arc<AppCore>>, channel: String) -> Result<Value, String> {
    let supervisor = gateway::GatewaySupervisor::new(core.root.clone());
    supervisor.ensure_started()?;
    gateway::refresh_models(&core.root, &channel)
}

#[tauri::command]
fn gateway_open_login(core: State<'_, Arc<AppCore>>, channel: String) -> Result<Value, String> {
    if gateway::is_oauth_login_channel(&channel) {
        let started = gateway::channel_login_start(&core.root, &channel)?;
        let url = started
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("网关未返回 {} 授权地址", channel))?
            .to_string();
        if !url.is_empty() {
            gateway::open_in_browser(&url)?;
        }
        return Ok(json!({
            "ok": true,
            "url": url,
            "mode": if channel == "raccoon" { "oauth-loopback" } else { "oauth-device" },
        }));
    }
    let Some(url) = gateway::login_url(&channel) else {
        return Err(format!("未知渠道：{channel}"));
    };
    let _ = core;
    gateway::open_in_browser(url)?;
    Ok(json!({"ok": true, "url": url}))
}

#[tauri::command]
fn gateway_channel_login_status(
    core: State<'_, Arc<AppCore>>,
    channel: String,
) -> Result<Value, String> {
    gateway::channel_login_status(&core.root, &channel)
}

#[tauri::command]
fn gateway_credits(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    gateway::fetch_credits(&core.root)
}

#[tauri::command]
fn gateway_checkin(
    core: State<'_, Arc<AppCore>>,
    channel: Option<String>,
) -> Result<Value, String> {
    gateway::run_checkin(&core.root, channel.as_deref())
}

#[tauri::command]
fn gateway_test_account(
    core: State<'_, Arc<AppCore>>,
    channel: String,
    account_id: String,
) -> Result<Value, String> {
    gateway::test_account(&core.root, &channel, &account_id)
}

#[tauri::command]
fn gateway_test_accounts(core: State<'_, Arc<AppCore>>, channel: String) -> Result<Value, String> {
    gateway::test_accounts(&core.root, &channel)
}

#[tauri::command]
fn gateway_sync_claude_models(core: State<'_, Arc<AppCore>>) -> Result<Value, String> {
    gateway::sync_claude_models(&core.root)
}

#[tauri::command]
fn gateway_logs(core: State<'_, Arc<AppCore>>, lines: Option<usize>) -> Value {
    json!({"text": gateway::read_log_tail(&core.root, lines.unwrap_or(200))})
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            get_app_state,
            start_login,
            cancel_login,
            logout,
            migrate_server,
            recover_device,
            get_device_status,
            restart_connector,
            get_connector_logs,
            get_usage,
            get_usage_settings,
            save_usage_price,
            list_runtimes,
            get_session_runtime_status,
            discover_runtimes,
            save_runtime_config,
            save_connector_settings,
            set_autostart,
            quit_app,
            codex_list_accounts,
            codex_switch_account,
            codex_rename_account,
            codex_delete_account,
            codex_import_accounts,
            codex_export_accounts,
            codex_start_login,
            codex_login_state,
            codex_cancel_login,
            codex_refresh_usage,
            gateway_status,
            gateway_live_accounts,
            gateway_start,
            gateway_stop,
            gateway_restart,
            gateway_config,
            gateway_set_model,
            gateway_reorder_accounts,
            gateway_remove_account,
            gateway_raccoon_switch_account,
            gateway_import_credential,
            gateway_refresh_models,
            gateway_open_login,
            gateway_channel_login_status,
            gateway_credits,
            gateway_checkin,
            gateway_test_account,
            gateway_test_accounts,
            gateway_sync_claude_models,
            gateway_logs,
        ])
        .setup(|app| {
            let core = AppCore::new().map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
            let autostart_pref = core.inner.lock().unwrap().preferences.autostart;
            autostart::ensure_default(autostart_pref);
            let exe = std::env::current_exe()
                .ok()
                .map(|path| path.display().to_string());
            let appimage = std::env::var("APPIMAGE")
                .ok()
                .filter(|value| std::path::Path::new(value).is_file());
            if let Some(appimage) = appimage.as_deref() {
                state::record_desktop_paths(&core.root, Some(appimage), None, None);
            } else {
                state::record_desktop_paths(&core.root, None, exe.as_deref(), None);
            }
            if let Err(error) = ipc::ensure_daemon(&core.root) {
                core.log(&format!("ensure daemon failed: {error}"));
            }
            app.manage(core);
            create_main_window(app.handle())
                .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_app, _event| {});
}
