#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/.." && pwd)"
CONNECTOR="$ROOT/rust/target/release/aa-connector"
GATEWAY="$ROOT/rust/target/release/aa-gateway"

while [ $# -gt 0 ]; do
  case "$1" in
    --connector)
      CONNECTOR="$2"
      shift 2
      ;;
    --connector=*)
      CONNECTOR="${1#*=}"
      shift
      ;;
    --gateway)
      GATEWAY="$2"
      shift 2
      ;;
    --gateway=*)
      GATEWAY="${1#*=}"
      shift
      ;;
    -h|--help)
      echo "Usage: $0 [--connector <path-to-aa-connector>]"
      exit 0
      ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 1
      ;;
  esac
done

export PATH="$HOME/.cargo/bin:$PATH"

if [ ! -f "$CONNECTOR" ]; then
  echo "aa-connector release binary not found: $CONNECTOR" >&2
  echo "Build it first (cargo build --release -p aa-connector) or pass --connector <path>." >&2
  exit 1
fi
if [ ! -f "$GATEWAY" ]; then
  echo "aa-gateway release binary not found: $GATEWAY" >&2
  echo "Build it first (cargo build --release -p aa-gateway) or pass --gateway <path>." >&2
  exit 1
fi
CONNECTOR="$(readlink -f "$CONNECTOR")"
echo "==> Embedding connector: $CONNECTOR ($(du -h "$CONNECTOR" | cut -f1))"
echo "==> Embedding gateway: $GATEWAY ($(du -h "$GATEWAY" | cut -f1))"

echo "==> Building desktop release binaries"
AA_CONNECTOR_BIN="$CONNECTOR" AA_GATEWAY_BIN="$GATEWAY" cargo build --release --bins --manifest-path "$HERE/Cargo.toml" --target-dir "$HERE/target"
BIN="$HERE/target/release/agentary"
DAEMON_BIN="$HERE/target/release/agentary-daemon"
if [ ! -x "$BIN" ] || [ ! -x "$DAEMON_BIN" ]; then
  echo "desktop binaries missing after build: $BIN / $DAEMON_BIN" >&2
  exit 1
fi

DIST="$HERE/dist"
APPDIR="$DIST/Agentary.AppDir"
rm -rf "$APPDIR"
mkdir -p "$APPDIR/usr/bin"
install -m 755 "$BIN" "$APPDIR/usr/bin/agentary"
install -m 755 "$DAEMON_BIN" "$APPDIR/usr/bin/agentary-daemon"
cp "$HERE/icons/256x256.png" "$APPDIR/agentary.png"
cp "$HERE/icons/256x256.png" "$APPDIR/.DirIcon"
cat > "$APPDIR/agentary.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Agentary
Name[zh_CN]=Agentary
Comment=Agentary desktop host (self-hosted)
Comment[zh_CN]=Agentary 桌面宿主（自托管）
Exec=agentary %U
Icon=agentary
Terminal=false
Categories=Development;
StartupNotify=true
EOF
cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
export PATH="$HERE/usr/bin:$PATH"
case "${1:-}" in
  --daemon|--autostart)
    shift || true
    exec "$HERE/usr/bin/agentary-daemon" --daemon "$@"
    ;;
esac
exec "$HERE/usr/bin/agentary" "$@"
EOF
chmod +x "$APPDIR/AppRun"

TOOL="${APPIMAGETOOL:-/tmp/aa-build/appimagetool-x86_64.AppImage}"
if [ ! -x "$TOOL" ]; then
  mkdir -p "$(dirname "$TOOL")"
  echo "==> Downloading appimagetool to $TOOL"
  for attempt in 1 2 3 4 5; do
    if curl -fsSL -C - --retry 3 --retry-delay 2 -o "$TOOL" \
      "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage"; then
      break
    fi
    if [ "$attempt" = 5 ]; then
      echo "Failed to download appimagetool" >&2
      exit 1
    fi
    sleep 2
  done
  chmod +x "$TOOL"
fi

RUNTIME_FILE="${APPIMAGE_RUNTIME_FILE:-/tmp/aa-build/runtime-x86_64}"
if [ ! -s "$RUNTIME_FILE" ]; then
  mkdir -p "$(dirname "$RUNTIME_FILE")"
  echo "==> Downloading AppImage runtime to $RUNTIME_FILE"
  for attempt in 1 2 3 4 5 6; do
    if curl -fsSL -C - --connect-timeout 20 --retry 3 --retry-delay 2 -o "$RUNTIME_FILE" \
      "https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64"; then
      break
    fi
    if [ "$attempt" = 6 ]; then
      echo "Failed to download AppImage runtime" >&2
      exit 1
    fi
    sleep 2
  done
fi
if [ ! -s "$RUNTIME_FILE" ]; then
  echo "AppImage runtime is empty: $RUNTIME_FILE" >&2
  exit 1
fi

OUT="$DIST/Agentary.AppImage"
rm -f "$OUT"
echo "==> Packaging AppImage"
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$TOOL" --runtime-file "$RUNTIME_FILE" "$APPDIR" "$OUT"
chmod +x "$OUT"
echo "==> Built $OUT ($(du -h "$OUT" | cut -f1))"
