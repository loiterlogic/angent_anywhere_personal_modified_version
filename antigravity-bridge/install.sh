#!/usr/bin/env bash
# Agents Anywhere ↔ Antigravity 桌面桥接安装器。
#
# 做两件事：
# 1. 把官方 Sidecar 插件装到 ~/.gemini/config/plugins/agents-anywhere/
#    并在 ~/.gemini/config/config.json 启用（原文件自动备份）。
# 2. 把 ACP 适配器入口装到 ~/.agents-anywhere/bin/aa-antigravity-acp，
#    供 AA Connector 的 antigravity-desktop runtime 启动。
#
# 合规说明：插件只走 Antigravity 官方 agentapi 接口，任务由原版桌面运行时
# 执行；不提取 OAuth、不直连模型（2026-12-01 版条款允许类别）。
#
# 用法：./install.sh [--uninstall]

set -Eeuo pipefail
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PLUGIN_SRC="${ROOT_DIR}/plugin"
PLUGIN_DST="${HOME}/.gemini/config/plugins/agents-anywhere"
CONFIG_JSON="${HOME}/.gemini/config/config.json"
BIN_DIR="${HOME}/.agents-anywhere/bin"
PYTHON_BIN="${AA_PYTHON:-}"

log() { printf '%s\n' "$*"; }
fail() { printf '错误：%s\n' "$*" >&2; exit 1; }

find_python() {
  if [[ -n "$PYTHON_BIN" && -x "$PYTHON_BIN" ]]; then return; fi
  # Prefer the AA Connector venv shipped in this checkout.
  local repo_root
  repo_root="$(cd "${ROOT_DIR}/.." && pwd)"
  if [[ -x "${repo_root}/connector/.venv/bin/python" ]]; then
    PYTHON_BIN="${repo_root}/connector/.venv/bin/python"
    return
  fi
  PYTHON_BIN="$(command -v python3 || true)"
  [[ -n "$PYTHON_BIN" ]] || fail "未找到 python3"
}

uninstall() {
  rm -rf "$PLUGIN_DST"
  rm -f "${BIN_DIR}/aa-antigravity-acp" "${BIN_DIR}/aa-antigravity-adapter.path"
  if [[ -f "$CONFIG_JSON" ]]; then
    "$PYTHON_BIN" - "$CONFIG_JSON" <<'EOF'
import json, sys
p = sys.argv[1]
d = json.load(open(p))
d.get("plugins", {}).pop("agents-anywhere", None)
json.dump(d, open(p, "w"), ensure_ascii=False, indent=2)
EOF
  fi
  log "已卸载桥接插件与适配器入口。重启 Antigravity 后生效。"
}

do_install() {
  find_python
  [[ -d "$PLUGIN_SRC" ]] || fail "缺少插件源目录：$PLUGIN_SRC"
  mkdir -p "$(dirname "$PLUGIN_DST")" "$BIN_DIR"
  rm -rf "$PLUGIN_DST"
  mkdir -p "$PLUGIN_DST"
  cp -R "$PLUGIN_SRC"/. "$PLUGIN_DST"/
  log "插件已安装：$PLUGIN_DST"

  if [[ -f "$CONFIG_JSON" ]]; then
    cp "$CONFIG_JSON" "${CONFIG_JSON}.bak-before-aa-bridge"
    "$PYTHON_BIN" - "$CONFIG_JSON" <<'EOF'
import json, sys
p = sys.argv[1]
d = json.load(open(p))
d.setdefault("plugins", {})["agents-anywhere"] = {"enabled": True}
json.dump(d, open(p, "w"), ensure_ascii=False, indent=2)
EOF
    log "已在 config.json 启用插件（原文件已备份）。"
  else
    log "未找到 $CONFIG_JSON；请先运行一次 Antigravity 再重跑本脚本。"
  fi

  cp "${ROOT_DIR}/adapter/aa-antigravity-acp" "${BIN_DIR}/aa-antigravity-acp"
  chmod 0755 "${BIN_DIR}/aa-antigravity-acp"
  printf '%s\n' "${ROOT_DIR}/adapter/aa_antigravity_adapter.py" > "${BIN_DIR}/aa-antigravity-adapter.path"
  log "适配器入口已安装：${BIN_DIR}/aa-antigravity-acp"

  log ""
  log "下一步："
  log "  1. 重启 Antigravity 桌面（插件随桌面启动）。"
  log "  2. 手机 App 设备页 → Agents 管理 → 添加「Antigravity Desktop (Bridge)」。"
  log "  3. 电脑端 Connector 需运行本仓库源码（agents-anywhere-start.sh）。"
}

case "${1:-}" in
  --uninstall) find_python; uninstall ;;
  "") do_install ;;
  *) fail "未知参数：$1" ;;
esac