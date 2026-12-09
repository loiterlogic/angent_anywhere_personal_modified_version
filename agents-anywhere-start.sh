#!/usr/bin/env bash
# Agents Anywhere 轻量后台启动器（双击运行）。
#
# 只运行 Connector：连接官方云（或已保存的自托管地址），把本机 Agent 提供给
# 手机/其他设备。不启动本地 Server、Web 或 Electron；实测常驻内存约 130MB
# （Connector ~121MB + 本机路由 ~8MB），空闲 CPU 接近 0。
#
# 用法：
#   ./agents-anywhere-start.sh            # 双击入口：配对→启动常驻后台→可关窗口
#   ./agents-anywhere-start.sh --install  # 安装桌面图标与开机自启（systemd user）
#   ./agents-anywhere-start.sh --uninstall# 移除桌面图标与开机自启
#   ./agents-anywhere-start.sh --status   # 查看后台状态
#   ./agents-anywhere-start.sh --stop     # 停止后台
#   ./agents-anywhere-start.sh --debug    # 前台调试运行（Ctrl-C 停止）
#
# 首次运行会进入配对流程：终端显示配对码，在手机 App / Web 的「添加设备」里
# 输入即可；配对成功后凭据保存在 ~/.agents-anywhere/connector.json，之后
# 每次启动直接连接。

set -Eeuo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
CONNECTOR_DIR="${ROOT_DIR}/connector"
CONFIG_PATH="${AGENT_CONNECTOR_CONFIG:-${HOME}/.agents-anywhere/connector.json}"
SERVICE_NAME="agents-anywhere-connector.service"
DESKTOP_NAME="agents-anywhere.desktop"
DEFAULT_SERVER="https://web.agents-anywhere.com"
VENV_PYTHON="${CONNECTOR_DIR}/.venv/bin/python"
CLI="${CONNECTOR_DIR}/.venv/bin/anywhere-cli"

log() { printf '%s\n' "$*"; }
fail() { printf '错误：%s\n' "$*" >&2; exit 1; }

ensure_venv() {
  if [[ -x "$CLI" ]]; then
    return
  fi
  log "首次运行：准备 Connector 运行环境（需要 uv，一次性）..."
  local uv_bin
  uv_bin="$(command -v uv || true)"
  if [[ -z "$uv_bin" ]]; then
    fail "未找到 uv。请先安装 uv（https://docs.astral.sh/uv/）后重试。"
  fi
  (cd "$CONNECTOR_DIR" && "$uv_bin" sync)
  [[ -x "$CLI" ]] || fail "Connector 环境准备失败，请检查上方输出。"
}

clean_embedder_env() {
  # 从 IDE/沙箱终端启动时可能带有嵌入器的库路径，去掉以免污染 Agent 子进程。
  unset LD_PRELOAD || true
  if [[ -n "${LD_LIBRARY_PATH:-}" && "${LD_LIBRARY_PATH}" == *"box-agent-runtime"* ]]; then
    unset LD_LIBRARY_PATH
  fi
}

run_foreground() {
  ensure_venv
  clean_embedder_env
  # 双击入口：确保后台服务已安装；配对后交给 systemd 常驻，窗口可以关掉。
  if [[ ! -f "${HOME}/.config/systemd/user/${SERVICE_NAME}" ]]; then
    install_desktop
  fi
  if [[ ! -f "$CONFIG_PATH" ]]; then
    log "尚未配对。正在向 ${AA_SERVER_URL:-$DEFAULT_SERVER} 请求配对码..."
    log "请在手机 App 的「添加设备」中输入下面显示的配对码。"
    "$CLI" pair "${AA_SERVER_URL:-$DEFAULT_SERVER}" --config "$CONFIG_PATH" --no-start
  fi
  if [[ -f "$CONFIG_PATH" ]]; then
    systemctl --user start "$SERVICE_NAME"
    sleep 2
    if systemctl --user is-active --quiet "$SERVICE_NAME"; then
      log "后台已在运行（开机自启）。可以关闭这个窗口。"
    else
      log "后台启动失败，运行 --status 查看详情。"
    fi
  else
    log "配对未完成，后台未启动。再次双击图标可重试。"
  fi
  read -r -p "按回车关闭..." _ || true
}

run_debug() {
  ensure_venv
  clean_embedder_env
  [[ -f "$CONFIG_PATH" ]] || fail "尚未配对，请先双击图标完成配对。"
  log "前台调试模式（Ctrl-C 停止）..."
  exec "$CLI" start --config "$CONFIG_PATH"
}

install_desktop() {
  ensure_venv
  local apps_dir="${HOME}/.local/share/applications"
  local icons_dir="${HOME}/.local/share/icons/hicolor/256x256/apps"
  local systemd_dir="${HOME}/.config/systemd/user"
  mkdir -p "$apps_dir" "$icons_dir" "$systemd_dir"

  if [[ -f "${ROOT_DIR}/logo/icon-light.png" ]]; then
    cp "${ROOT_DIR}/logo/icon-light.png" "${icons_dir}/agents-anywhere.png"
  fi

  cat > "${apps_dir}/${DESKTOP_NAME}" <<EOF
[Desktop Entry]
Type=Application
Name=Agents Anywhere
Name[zh_CN]=Agents Anywhere
Comment=Lightweight background connector for phone/remote access
Comment[zh_CN]=轻量后台连接：让手机远程使用本机 Agent
Exec=${ROOT_DIR}/agents-anywhere-start.sh
Icon=agents-anywhere
Terminal=true
Categories=Development;
StartupNotify=true
EOF

  cat > "${systemd_dir}/${SERVICE_NAME}" <<EOF
[Unit]
Description=Agents Anywhere Connector (lightweight background)
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
WorkingDirectory=${CONNECTOR_DIR}
ExecStart=${CLI} start --config ${CONFIG_PATH}
Environment=PYTHONUNBUFFERED=1
Restart=always
RestartSec=5
TimeoutStopSec=20

[Install]
WantedBy=default.target
EOF

  systemctl --user daemon-reload
  if [[ -f "$CONFIG_PATH" ]]; then
    systemctl --user enable --now "$SERVICE_NAME"
    log "已安装桌面图标，并启动开机自启后台。"
  else
    systemctl --user enable "$SERVICE_NAME"
    log "已安装桌面图标。尚未配对：先双击图标完成配对，后台会自动接管。"
  fi
  log "手机连接官方云 ${DEFAULT_SERVER} 即可看到这台设备。"
}

uninstall_desktop() {
  systemctl --user disable --now "$SERVICE_NAME" 2>/dev/null || true
  rm -f "${HOME}/.config/systemd/user/${SERVICE_NAME}"
  rm -f "${HOME}/.local/share/applications/${DESKTOP_NAME}"
  rm -f "${HOME}/.local/share/icons/hicolor/256x256/apps/agents-anywhere.png"
  systemctl --user daemon-reload
  log "已移除桌面图标与开机自启（凭据保留在 ${CONFIG_PATH}）。"
}

case "${1:-}" in
  --install) install_desktop ;;
  --uninstall) uninstall_desktop ;;
  --status) systemctl --user status "$SERVICE_NAME" --no-pager || true ;;
  --stop) systemctl --user stop "$SERVICE_NAME" ;;
  --debug) run_debug ;;
  --help|-h) sed -n '2,18p' "${BASH_SOURCE[0]}" ;;
  "") run_foreground ;;
  *) fail "未知参数：$1（--help 查看用法）" ;;
esac