#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SRC="${1:-$HERE/dist/Agentary.AppImage}"
HOME_DIR="${HOME:-/home/$(id -un)}"

if [ ! -f "$SRC" ]; then
  echo "AppImage not found: $SRC (run desktop/build-appimage.sh first)" >&2
  exit 1
fi

APPS_DIR="$HOME_DIR/Applications"
DEST="$APPS_DIR/Agentary.AppImage"
mkdir -p "$APPS_DIR"
if [ -f "$DEST" ] && [ ! -f "$DEST.old" ]; then
  cp -f "$DEST" "$DEST.old"
fi
install -m 755 "$SRC" "$DEST"
echo "==> Installed $DEST"

# Desktop entry
DESKTOP_DIR="$HOME_DIR/.local/share/applications"
mkdir -p "$DESKTOP_DIR"
cat > "$DESKTOP_DIR/agentary.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Agentary
Name[zh_CN]=Agentary
Comment=Agentary desktop host (self-hosted)
Comment[zh_CN]=Agentary 桌面宿主（自托管）
Exec=$DEST %U
Icon=agentary
Terminal=false
Categories=Development;
StartupNotify=true
EOF
chmod +x "$DESKTOP_DIR/agentary.desktop"
echo "==> Updated $DESKTOP_DIR/agentary.desktop"

# Icons
for size in 32 128 256 512; do
  icon_src="$HERE/icons/${size}x${size}.png"
  if [ ! -f "$icon_src" ]; then
    icon_src="$HERE/icons/icon.png"
  fi
  icon_dir="$HOME_DIR/.local/share/icons/hicolor/${size}x${size}/apps"
  mkdir -p "$icon_dir"
  cp "$icon_src" "$icon_dir/agentary.png"
done
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$HOME_DIR/.local/share/icons/hicolor" >/dev/null 2>&1 || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$DESKTOP_DIR" >/dev/null 2>&1 || true
fi
touch "$DESKTOP_DIR/agentary.desktop"
echo "==> Installed icons"

# Update connector-runtime.json desktop fields, keeping every other key intact.
RUNTIME_JSON="$HOME_DIR/.agentary/connector-runtime.json"
python3 - "$RUNTIME_JSON" "$DEST" "$APPS_DIR" <<'PY'
import json, os, sys
path, dest, app_dir = sys.argv[1], sys.argv[2], sys.argv[3]
data = {}
if os.path.exists(path):
    with open(path, 'r', encoding='utf-8') as f:
        data = json.load(f)
desktop = data.get('desktop') if isinstance(data.get('desktop'), dict) else {}
desktop.update({
    'executablePath': dest,
    'appPath': app_dir,
    'packaged': True,
    'platform': 'linux',
    'launchArgs': [],
})
data['desktop'] = desktop
os.makedirs(os.path.dirname(path), exist_ok=True)
with open(path, 'w', encoding='utf-8') as f:
    json.dump(data, f, ensure_ascii=False, indent=2)
    f.write('\n')
PY
echo "==> Updated $RUNTIME_JSON"

# Refresh an existing autostart entry to point at the installed AppImage.
AUTOSTART="$HOME_DIR/.config/autostart/agentary.desktop"
if [ -f "$AUTOSTART" ]; then
  python3 - "$AUTOSTART" "$DEST" <<'PY'
import re, sys
path, dest = sys.argv[1], sys.argv[2]
with open(path, 'r', encoding='utf-8') as f:
    text = f.read()
exec_line = f'Exec="{dest}" --autostart' if ' ' in dest else f'Exec={dest} --autostart'
if re.search(r'^Exec=.*$', text, flags=re.M):
    text = re.sub(r'^Exec=.*$', exec_line, text, flags=re.M)
else:
    text = text.rstrip('\n') + '\n' + exec_line + '\n'
with open(path, 'w', encoding='utf-8') as f:
    f.write(text)
PY
  echo "==> Updated $AUTOSTART"
fi

# Install/refresh the aa-gateway systemd user unit (the single owner of the
# gateway process). The binary itself is materialized from this AppImage by
# the daemon/app on first run; the unit only needs the stable path.
GATEWAY_BIN_DIR="$HOME_DIR/.agentary/desktop/gateway-bin/3.1.0"
GATEWAY_BIN="$GATEWAY_BIN_DIR/aa-gateway"
UNIT_DIR="$HOME_DIR/.config/systemd/user"
UNIT_FILE="$UNIT_DIR/aa-gateway.service"
mkdir -p "$UNIT_DIR"
cat > "$UNIT_FILE" <<EOF
[Unit]
Description=Agentary local model gateway (aa-gateway, 127.0.0.1:18832)
After=network.target

[Service]
Type=simple
ExecStart="$GATEWAY_BIN" --data-dir "$HOME_DIR/.agentary/desktop" serve
Restart=always
RestartSec=2
StandardOutput=append:$HOME_DIR/.agentary/desktop/logs/gateway-service.log
StandardError=append:$HOME_DIR/.agentary/desktop/logs/gateway-service.log

[Install]
WantedBy=default.target
EOF
chmod 644 "$UNIT_FILE"
if command -v systemctl >/dev/null 2>&1 && systemctl --user daemon-reload >/dev/null 2>&1; then
  systemctl --user enable aa-gateway.service >/dev/null 2>&1 || true
  echo "==> Installed $UNIT_FILE"
else
  echo "==> Wrote $UNIT_FILE (systemd user bus not reachable; enable later with: systemctl --user enable --now aa-gateway.service)"
fi

echo "Done."
