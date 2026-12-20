use std::fs;
use std::path::{Path, PathBuf};

use crate::state::{create_dir_mode, home_dir};

pub fn autostart_path() -> PathBuf {
    home_dir()
        .join(".config")
        .join("autostart")
        .join("agentary.desktop")
}

/// Prefer the AppImage path when running from one, so autostart survives updates.
pub fn executable_path() -> PathBuf {
    if let Ok(appimage) = std::env::var("APPIMAGE") {
        let path = PathBuf::from(&appimage);
        if path.is_absolute() && path.exists() {
            return path;
        }
    }
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("agentary"))
}

fn quote_exec(path: &Path) -> String {
    let raw = path.display().to_string();
    if raw.contains(' ') || raw.contains('"') || raw.contains('\'') {
        format!("\"{}\"", raw.replace('"', "\\\""))
    } else {
        raw
    }
}

pub fn is_enabled() -> bool {
    autostart_path().is_file()
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let path = autostart_path();
    if enabled {
        let exec = quote_exec(&executable_path());
        let content = format!(
            "[Desktop Entry]\nType=Application\nName=Agentary\nComment=Agentary desktop host\nExec={exec} --autostart\nIcon=agentary\nTerminal=false\nStartupNotify=false\nX-GNOME-Autostart-enabled=true\n"
        );
        if let Some(parent) = path.parent() {
            create_dir_mode(parent, 0o700)?;
        }
        fs::write(&path, content).map_err(|e| format!("写入开机自启配置失败：{e}"))?;
    } else if path.exists() {
        fs::remove_file(&path).map_err(|e| format!("移除开机自启配置失败：{e}"))?;
    }
    Ok(())
}

/// Default to enabled on first run unless the user previously turned it off.
pub fn ensure_default(preference: Option<bool>) {
    let desired = preference.unwrap_or(true);
    if desired {
        if !is_enabled() {
            let _ = set_enabled(true);
        }
    } else if is_enabled() {
        let _ = set_enabled(false);
    }
}
