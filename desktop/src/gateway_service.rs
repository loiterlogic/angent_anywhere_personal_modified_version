//! systemd user-unit management for `aa-gateway`.
//!
//! The gateway runs as the `aa-gateway.service` user unit so it survives the
//! GUI closing and is restarted automatically if it exits. The desktop app
//! only writes the unit file, enables it and talks to it through `systemctl`;
//! it never owns the gateway process itself.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::state::{home_dir, set_mode};

pub const UNIT_NAME: &str = "aa-gateway.service";

pub fn unit_dir() -> PathBuf {
    home_dir().join(".config").join("systemd").join("user")
}

pub fn unit_path() -> PathBuf {
    unit_dir().join(UNIT_NAME)
}

/// Write the unit file (atomically, replacing the previous one) so its
/// `ExecStart` always points at the freshly materialized gateway binary.
pub fn install_unit(binary: &Path, root: &Path) -> Result<(), String> {
    let dir = unit_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("创建 systemd 用户单元目录失败：{e}"))?;
    let content = format!(
        "[Unit]\n\
         Description=Agentary local model gateway (aa-gateway, 127.0.0.1:18832)\n\
         After=network.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart=\"{}\" --data-dir \"{}\" serve\n\
         Restart=always\n\
         RestartSec=2\n\
         StandardOutput=append:{}\n\
         StandardError=append:{}\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        binary.display(),
        root.display(),
        root.join("logs").join("gateway-service.log").display(),
        root.join("logs").join("gateway-service.log").display(),
    );
    let tmp = unit_path().with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&tmp, content).map_err(|e| format!("写入 gateway 单元失败：{e}"))?;
    set_mode(&tmp, 0o644);
    fs::rename(&tmp, unit_path()).map_err(|e| format!("替换 gateway 单元失败：{e}"))?;
    Ok(())
}

fn systemctl(args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("systemctl")
        .arg("--user")
        .args(args)
        .output()
        .map_err(|e| format!("调用 systemctl 失败：{e}"))
}

fn run(args: &[&str]) -> Result<(), String> {
    let output = systemctl(args)?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if stderr.is_empty() {
            format!("systemctl --user {} 退出码 {}", args.join(" "), output.status)
        } else {
            stderr
        })
    }
}

pub fn daemon_reload() -> Result<(), String> {
    run(&["daemon-reload"])
}

pub fn enable() -> Result<(), String> {
    run(&["enable", UNIT_NAME])
}

pub fn disable() -> Result<(), String> {
    run(&["disable", UNIT_NAME])
}

pub fn start() -> Result<(), String> {
    run(&["start", UNIT_NAME])
}

pub fn stop() -> Result<(), String> {
    run(&["stop", UNIT_NAME])
}

pub fn restart() -> Result<(), String> {
    run(&["restart", UNIT_NAME])
}

pub fn is_active() -> bool {
    systemctl(&["is-active", "--quiet", UNIT_NAME])
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// Main PID reported by systemd (`0` when the unit is not running).
pub fn main_pid() -> Option<u32> {
    let output = systemctl(&["show", "-p", "MainPID", "--value", UNIT_NAME]).ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    text.parse::<u32>().ok().filter(|pid| *pid > 0)
}

/// Whether the unit file on disk already points at `binary` and has no
/// invalid quoted `append:"..."` log paths (systemd ignores those lines and
/// warns on every reload, so an old unit must be rewritten).
pub fn unit_points_at(binary: &Path) -> bool {
    fs::read_to_string(unit_path())
        .map(|text| {
            let points = text
                .lines()
                .any(|line| line.starts_with("ExecStart=") && line.contains(&binary.display().to_string()));
            let clean_logs = !text.contains("append:\"");
            points && clean_logs
        })
        .unwrap_or(false)
}
