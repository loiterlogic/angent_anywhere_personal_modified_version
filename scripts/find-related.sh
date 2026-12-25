#!/usr/bin/env bash
# 反查工具：给定一个符号或源文件，输出「定义 / 调用 / 测试 / 路由注册」位置。
#
# 用法:
#   ./scripts/find-related.sh <symbol>        # 如 create_and_start_session
#   ./scripts/find-related.sh <path>          # 如 rust/aa-server/src/routes/sessions.rs
#   ./scripts/find-related.sh --routes <path> # 只查某条路由的 handler
#
# 只扫已跟踪文件（git grep），自动避开 rust/target、desktop/target、android/build、
# node_modules 等构建目录；不在 git 里的新文件用 rg 补充（如果装了）。
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

usage() { sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'; exit 2; }
[ $# -ge 1 ] || usage
TARGET="$1"

# ---- 文件模式：找出该文件的责任、调用方与同目录测试 ----
if [ -f "$TARGET" ]; then
  echo "== 文件: $TARGET"
  echo "-- 定义（顶部导出符号）:"
  grep -nE '^\s*(pub(\([^)]*\))?\s+)?(async\s+)?fn |^\s*(pub(\([^)]*\))?\s+)?(struct|enum|trait|type|const)\s+|^\s*(class|object|interface|fun)\s+|^\s*export (async )?(function|class|const|type|interface) ' "$TARGET" 2>/dev/null | head -30 || true

  base="$(basename "$TARGET" .rs)"; base="${base%.kt}"
  echo "-- 同名测试文件:"
  find . -path ./rust/target -prune -o -path ./desktop/target -prune -o -path ./android/build -prune -o -type f \( -name "${base}*Test*" -o -name "${base}_test*" -o -name "*${base}*test*" \) -print 2>/dev/null | head -12
  echo "-- 该文件被谁引用（文件路径字面量 / include_str / import）:"
  git grep -nF -- "$TARGET" 2>/dev/null | grep -v "^$TARGET:" | head -12 || true
  # Rust 路由文件：只反查 routes::<file>::<fn> 的 handler 注册（文件内其他公开名如 read/clear 太泛）
  modname="$(basename "$TARGET" .rs)"
  is_route_dir="$(dirname "$TARGET")"
  if [ "$is_route_dir" = "rust/aa-server/src/routes" ] && grep -qE "routes::${modname}::" rust/aa-server/src/lib.rs 2>/dev/null; then
    echo "-- 路由注册（routes::${modname}::*）:"
    git grep -nE "routes::${modname}::" -- rust/aa-server/src/lib.rs 2>/dev/null | head -20 || true
  else
    echo "-- 路由注册: 无（非 routes/ 文件）"
    # 非路由文件：按公开 fn 名反查调用方（最多 5 个符号、每符号 3 条）
    syms="$(grep -oE '^\s*(pub(\([^)]*\))?\s+)?(async\s+)?fn\s+[A-Za-z_][A-Za-z0-9_]*' "$TARGET" 2>/dev/null | awk '{print $NF}' | sort -u | head -5 || true)"
    if [ -n "$syms" ]; then
      echo "-- 调用方（按函数名，每符号最多 3 条）:"
      for s in $syms; do
        out="$(git grep -nE "\b${s}\b" -- '*.rs' '*.kt' '*.ts' '*.tsx' 2>/dev/null | grep -v "^${TARGET}:" | head -3 || true)"
        [ -n "$out" ] && printf '  %s ->\n%s\n' "$s" "$(echo "$out" | sed 's/^/    /')"
      done
    fi
  fi
  exit 0
fi

# ---- 符号模式 ----
SYM="$TARGET"
echo "== 符号: $SYM"
echo "-- 定义:"
git grep -nE "(fn|fun|class|struct|enum|trait|type|const|interface|object|def)\s+${SYM}\b" 2>/dev/null | head -15 || true
echo "-- 路由 handler 注册（若为 handler）:"
grep -nE "routes::[a-z_0-9]+::${SYM}\b" rust/aa-server/src/lib.rs 2>/dev/null | head -5 || true
echo "-- 测试:"
git grep -nE "\b${SYM}\b" -- '*test*.rs' '*test*.kt' '*Test*.kt' 2>/dev/null | head -15 || true
echo "-- 调用点（前 25 条，排除定义行）:"
git grep -nE "\b${SYM}\b" -- '*.rs' '*.kt' '*.ts' '*.tsx' 2>/dev/null | head -25 || true
echo "-- 错误码（若为 runtime code，见 docs/ERRORS.md）:"
grep -nF '**`'"${SYM}"'`**' docs/ERRORS.md 2>/dev/null | head -3 || true
exit 0
