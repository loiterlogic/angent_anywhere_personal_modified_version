#!/usr/bin/env bash
# 生成给 agent 用的仓库索引：docs/INDEX.md MAP.md SYMBOLS.md ROUTES.md ERRORS.md
#
# 用法:
#   ./scripts/gen-repo-index.sh            # 原地覆盖 docs/ 下 5 个索引
#   ./scripts/gen-repo-index.sh --check    # 不写文件，只报是否过期（退出码 1 = 过期）
#   ./scripts/gen-repo-index.sh --stdout   # 打到 stdout，不落盘
#
# 依赖：python3（标准库），无第三方包。
# 索引都是"当前快照"的产物：新增/删除文件、路由或函数后重跑一次即可。
# 排除构建目录：rust/target、desktop/target、android/build、android/.gradle、
# android/.kotlin、desktop/charts/node_modules、desktop/dist、.git、.box-agent*、
# .trae*、.claude、.screenshots。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

MODE="${1:-write}"
case "$MODE" in
  write|--check|--stdout) ;;
  *) echo "usage: $0 [--check|--stdout]" >&2; exit 2 ;;
esac

export ROOT MODE
exec python3 - <<'PY'
import os, re, subprocess, sys
from pathlib import Path

ROOT = Path(os.environ["ROOT"])
MODE = os.environ["MODE"]

EXCLUDE_DIRS = {
    ".git", "target", "node_modules", "build", ".gradle", ".kotlin",
    "dist", ".box-agent", ".box-agent-scratch", ".trae", ".trae-html-share-packages",
    ".claude", ".worktrees", ".codex-run", "gen",
    ".idea", "out", ".kotlin", "gradle", "icons", "assets", "vendor",
}
# 源码后缀：MAP/SYMBOLS 只扫这些
SRC_EXTS = {".rs", ".kt", ".tsx", ".ts"}
SKIP_NAME_RE = re.compile(r"(^\.|test$|\.d\.ts$|\.g\.kt$)")

def walk_files():
    """仓库内源码文件（已排除构建/缓存目录）。"""
    out = []
    for dirpath, dirnames, filenames in os.walk(ROOT):
        rel = os.path.relpath(dirpath, ROOT)
        parts = set() if rel == "." else set(Path(rel).parts)
        dirnames[:] = sorted(d for d in dirnames if d not in EXCLUDE_DIRS and not (parts | {d}) & {".box-agent", ".box-agent-scratch", ".trae", ".trae-html-share-packages"})
        for name in sorted(filenames):
            p = Path(dirpath) / name
            if p.suffix not in SRC_EXTS:
                continue
            if "android/app/src/main/res" in str(p.relative_to(ROOT)):
                continue
            if "desktop/ui/charts" in str(p.relative_to(ROOT)):
                continue  # 构建产物，源码在 desktop/charts
            out.append(p.relative_to(ROOT).as_posix())
    return out

def short_doc(path):
    """取文件级说明：Rust //! 首段 / Kotlin 首条 KDoc / TS 首条注释；没有则空。"""
    try:
        text = Path(path).read_text(encoding="utf-8", errors="ignore")
    except OSError:
        return ""
    lines = text.splitlines()
    # Rust 模块文档 //!
    buf = []
    for ln in lines:
        s = ln.strip()
        if s.startswith("//!"):
            buf.append(s[3:].strip())
        elif buf:
            break
        elif s and not s.startswith("//"):
            break
    if buf:
        return " ".join(buf).strip().strip("-")
    # Kotlin KDoc /** ... */ 或首行 // 注释
    m = re.search(r"^\s*/\*\*\s*\n?\s*\*?\s*(.+)", text, re.M)
    if m and not text.lstrip().startswith("// Generated"):
        return m.group(1).strip().strip("*/ ").rstrip("*").strip()
    for ln in lines[:30]:
        s = ln.strip()
        if s.startswith("//") and not s.startswith("// Generated") and len(s) > 4:
            body = s.lstrip("/").strip()
            if body and not body.startswith("package") and "Generated" not in body:
                return body
    return ""

def first_kdoc(path, lineno):
    """给定行号，向上找相邻 KDoc / /// 注释的第一行（没有则空）。"""
    lines = Path(path).read_text(encoding="utf-8", errors="ignore").splitlines()
    i = lineno - 2
    # Rust /// 连续
    docs = []
    if i >= 0 and lines[i].strip().startswith("///"):
        while i >= 0 and lines[i].strip().startswith("///"):
            docs.append(lines[i].strip()[3:].strip()); i -= 1
        return " ".join(reversed(docs))[:120]
    # KDoc 结束于上一行 */
    if i >= 0 and lines[i].strip().endswith("*/"):
        while i >= 0 and not lines[i].strip().startswith("/**"):
            i -= 1
        if i >= 0:
            raw = "\n".join(lines[i:lineno - 1])
            raw = re.sub(r"/\*\*|\*/", "", raw)
            raw = re.sub(r"^\s*\*\s?", "", raw, flags=re.M)
            one = " ".join(x.strip() for x in raw.splitlines() if x.strip())
            return one[:120]
    return ""

FILES = walk_files()
print(f"扫描源码文件：{len(FILES)}", file=sys.stderr)

def rust_symbols(path):
    """Rust 符号：fn / struct / enum / trait / type / const / static；impl 内 fn 归到 impl 类型。
    用大括号深度区分"impl 块内方法"与块外函数；同时扫描测试模块内的 fn。"""
    res = []
    lines = Path(path).read_text(encoding="utf-8", errors="ignore").splitlines()
    fn_re = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)")
    impl_open = re.compile(r"^\s*impl(?:<[^>]*>)?\s+(?:[^\s{]*\s+for\s+)?([A-Za-z_][A-Za-z0-9_]*)")
    ty_re = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(struct|enum|trait|type|const|static)\s+([A-Za-z_][A-Za-z0-9_]*)")
    pending_impl = None
    stack = []          # 每个未闭合 '{' 对应的 impl 类型（或 None）
    for n, line in enumerate(lines, 1):
        stripped = line.strip()
        if stripped.startswith("impl") and (stripped.startswith("impl<") or stripped.startswith("impl ")):
            m = impl_open.match(line)
            pending_impl = m.group(1) if m else None
        m = fn_re.match(line)
        if m:
            owner = pending_impl if pending_impl and True else (stack[-1] if stack else None)
            res.append((f"{owner}::fn" if owner else "fn", m.group(1), n))
            pending_impl = None
        else:
            m = ty_re.match(line)
            if m:
                res.append((m.group(1), m.group(2), n))
                pending_impl = None
        # 更新深度栈：'{' 记录当前 pending_impl 归属；'}' 弹栈
        seen_open = False
        for ch in line:
            if ch == "{":
                stack.append(pending_impl if not seen_open else None)
                seen_open = True
                pending_impl = None
            elif ch == "}":
                if stack:
                    stack.pop()
        # 行尾仍是 pending_impl 的跨行签名：下一行继续用（保持 pending_impl）
        if line.rstrip().endswith("{") and pending_impl is not None:
            pending_impl = None
    return res

def kt_symbols(path):
    res = []
    lines = Path(path).read_text(encoding="utf-8", errors="ignore").splitlines()
    cls_re = re.compile(r"^\s*(?:public\s+|internal\s+|private\s+)?(?:data\s+|sealed\s+|open\s+|abstract\s+|inner\s+)?(class|object|interface|enum class|data class)\s+([A-Za-z_][A-Za-z0-9_]*)")
    fun_re = re.compile(r"^\s*(?:(?:public|internal|private|override|open|suspend|inline|operator|infix|tailrec|external|actual|expect)\s+)*fun\s+(?:<[^>]*>\s*)?(?:([A-Za-z_][A-Za-z0-9_.]*)\s*\.\s*)?([A-Za-z_][A-Za-z0-9_]*)")
    cur = None
    for n, line in enumerate(lines, 1):
        if m := cls_re.match(line):
            cur = m.group(2)
            res.append((m.group(1).replace("data ", "").replace("enum ", "").strip() or "class", m.group(2), n))
            continue
        if m := fun_re.match(line):
            name = m.group(2)
            owner = m.group(1) or cur
            if owner and owner[0].isupper():
                res.append((f"{owner}.{name}", name, n))
            continue
    return res

def ts_symbols(path):
    res = []
    lines = Path(path).read_text(encoding="utf-8", errors="ignore").splitlines()
    fn_re = re.compile(r"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*\(")
    comp_re = re.compile(r"^\s*(?:export\s+)?(?:default\s+)?(?:const|let)\s+([A-Z][A-Za-z0-9_$]*)\s*(?::[^=]+)?=\s*(?:\(|function|async\s*\(|memo|forwardRef)")
    class_re = re.compile(r"^\s*(?:export\s+)?(?:abstract\s+)?class\s+([A-Za-z_$][A-Za-z0-9_$]*)")
    type_re = re.compile(r"^\s*(?:export\s+)?(?:type|interface)\s+([A-Za-z_$][A-Za-z0-9_$]*)")
    for n, line in enumerate(lines, 1):
        for rx, kind in ((fn_re, "fn"), (comp_re, "component"), (class_re, "class"), (type_re, "type")):
            if m := rx.match(line):
                res.append((kind, m.group(1), n))
                break
    return res

def symbols_for(path):
    if path.endswith(".rs"):
        return rust_symbols(path)
    if path.endswith(".kt"):
        return kt_symbols(path)
    if path.endswith((".tsx", ".ts")):
        return ts_symbols(path)
    return []

# ---------- 收集 ----------
meta = {}
for p in FILES:
    text = Path(p).read_text(encoding="utf-8", errors="ignore")
    meta[p] = {
        "lines": text.count("\n") + (0 if text.endswith("\n") or not text else 1),
        "doc": short_doc(p),
        "text": text,
    }
    meta[p]["symbols"] = symbols_for(p) if p.endswith((".rs", ".kt")) else []

# ---------- MAP.md ----------
def group_of(p):
    parts = p.split("/")
    if parts[0] == "rust":
        return "rust/" + parts[1]
    if parts[0] == "desktop":
        if parts[1] == "charts":
            return "desktop/charts"
        return "desktop/host"
    if parts[0] == "android":
        seg = parts[4] if len(parts) > 4 else "android"
        return "android/" + seg
    return parts[0]

by_group = {}
for p in FILES:
    by_group.setdefault(group_of(p), []).append(p)

def _md_escape(s):
    return s.replace("|", "\\|")

map_lines = ["# MAP — 源文件地图", "",
             "> 自动生成，勿手改：`./scripts/gen-repo-index.sh`。按目录分组；行数可取整。",
             "> 列：`文件 | 行 | 一句话（文件头注释 / KDoc 首行）`。无注释的写出其最大符号。", ""]
for g in sorted(by_group):
    map_lines.append(f"## {g}  ({len(by_group[g])})")
    map_lines.append("")
    map_lines.append("| 文件 | 行 | 说明 |")
    map_lines.append("|---|---:|---|")
    for p in sorted(by_group[g]):
        m = meta[p]
        doc = m["doc"] or ("符号: " + ", ".join(f"{n}" for _, n, _ in m["symbols"][:4]) if m["symbols"] else "")
        map_lines.append(f"| `{p}` | {m['lines']} | {_md_escape(doc)[:160]} |")
    map_lines.append("")
MAP = "\n".join(map_lines)

# ---------- SYMBOLS.md ----------
# 只列 > 120 行的文件，和全部 route 文件
symbol_groups = {"rust": [], "desktop": [], "android": []}
for p in FILES:
    m = meta[p]
    syms = m["symbols"]
    if not syms:
        continue
    big = m["lines"] > 120 or "/routes/" in p
    if not big:
        continue
    kind = "rust" if p.startswith("rust/") else ("desktop" if p.startswith("desktop/") else "android")
    symbol_groups[kind].append((p, m, syms))

sym_lines = ["# SYMBOLS — 文件内函数/类型索引", "",
             "> 自动生成，勿手改：`./scripts/gen-repo-index.sh`。只收 ≥120 行的文件与全部 route 文件。",
             "> 行号可配合 `Read(file, offset=行号)` 直接跳。", ""]
for kind in ("rust", "desktop", "android"):
    arr = symbol_groups[kind]
    sym_lines.append(f"## {kind}  ({len(arr)} 文件)")
    sym_lines.append("")
    for p, m, syms in sorted(arr):
        sym_lines.append(f"### `{p}`  ({m['lines']} 行)")
        for k, name, n in syms:
            sym_lines.append(f"- L{n} `{k}` {name}")
        sym_lines.append("")
SYMBOLS = "\n".join(sym_lines)

# ---------- ROUTES.md ----------
server_lib = (ROOT / "rust/aa-server/src/lib.rs").read_text(encoding="utf-8", errors="ignore")
# handler 定义位置
fnmap = {}
for f in (ROOT / "rust/aa-server/src/routes").glob("*.rs"):
    for ln, line in enumerate(f.read_text(encoding="utf-8", errors="ignore").splitlines(), 1):
        m = re.match(r"\s*pub(?:\(crate\))?\s+(?:async\s+)?fn\s+([a-z_0-9]+)", line)
        if m:
            fnmap.setdefault(m.group(1), []).append((f.relative_to(ROOT).as_posix(), ln))

def balanced(s, start):
    """s[start] == '('，返回匹配的 ')' 下标+1。"""
    d = 0
    i = start
    while i < len(s):
        if s[i] == "(": d += 1
        elif s[i] == ")":
            d -= 1
            if d == 0: return i + 1
        i += 1
    return len(s)

routes = []
i = 0
while True:
    j = server_lib.find(".route(", i)
    if j < 0: break
    k = j + len(".route(")
    end = balanced(server_lib, k - 1)
    body = server_lib[k:end - 1]
    m = re.match(r'\s*"([^"]+)"', body)
    if not m:
        i = end; continue
    path = m.group(1)
    rest = body[m.end():].strip().lstrip(",")
    for mm in re.finditer(r"\b(get|post|put|patch|delete|head|options)\s*\(", rest):
        pe = balanced(rest, mm.end() - 1)
        arg = rest[mm.end():pe - 1]
        fns = re.findall(r"routes::([a-z_0-9]+)::([a-z_0-9]+)", arg)
        method = mm.group(1).upper()
        fref = None
        for mod, fn in fns:
            if fn in fnmap:
                cand = fnmap[fn]
                # handlers 同名可能（get/delete）— 优先取模块同名
                pick = next((c for c in cand if Path(c[0]).stem == mod), cand[0]) if cand else None
                if pick:
                    fref = (fn, pick[0], pick[1])
                    break
        routes.append((method, path, fref))
    i = end

# route -> docs/api 关联：路径主词匹配
api_docs = {}
for md in (ROOT / "docs/api").glob("*.md"):
    if md.name == "README.md":
        continue
    txt = md.read_text(encoding="utf-8", errors="ignore")
    # 文档中出现的 /api/v2/xxx 字面路径
    paths = set(re.findall(r"/api/v2/[a-zA-Z0-9_\-/{}.]+", txt))
    api_docs[md.relative_to(ROOT).as_posix()] = paths

def doc_for(route_path):
    out = set()
    # 用去掉参数后的前缀找包含该路径段的文档
    seg = [s for s in route_path.split("/") if s and not s.startswith("{")]
    for doc, paths in api_docs.items():
        for dp in paths:
            dseg = [s for s in dp.split("/") if s and not s.startswith("{") and not s.startswith("<?")]
            if seg and dseg and (route_path == dp or route_path.startswith(dp.rstrip("/") + "/") or dp.startswith(route_path.rstrip("/") + "/")):
                out.add(doc)
    return sorted(out)

route_lines = ["# ROUTES — /api/v2 路由 → handler → 文档", "",
               "> 自动生成，勿手改：`./scripts/gen-repo-index.sh`。来源：`rust/aa-server/src/lib.rs:build_router`。",
               "> handler 格式为 `file:行`；文档来自 `docs/api/*.md` 中字面出现的路径。", ""]
route_lines.append(f"共 {len(routes)} 条。")
route_lines.append("")
route_lines.append("| Method | Path | handler (file:line) | 文档 |")
route_lines.append("|---|---|---|---|")
by_path = {}
for method, path, fref in routes:
    by_path.setdefault((method, path), fref)

# 按 prefix 分组排序
def route_key(item):
    method, path, fref = item
    return (path, method)
for (method, path), fref in sorted(by_path.items(), key=lambda x: (x[0][1], x[0][0])):
    if fref:
        h = f"`{fref[0]}` `{fref[1]}:{fref[2]}`"
    else:
        h = "-"
    docs = ", ".join(f"`{d}`" for d in doc_for(path)) or "-"
    route_lines.append(f"| {method} | `{path}` | {h} | {docs} |")
route_lines.append("")
ROUTES = "\n".join(route_lines)

# ---------- ERRORS.md ----------
import json as _json
msgs = _json.loads((ROOT / "contracts/runtime-errors/1.0/messages.json").read_text(encoding="utf-8"))["messages"]
code_hits = {}
for p in FILES:
    txt = meta[p]["text"]
    if p.endswith((".rs", ".kt")):
        for c in msgs:
            if f'"{c}"' in txt:
                for m in re.finditer(r'"' + re.escape(c) + r'"', txt):
                    ln = txt.count("\n", 0, m.start()) + 1
                    code_hits.setdefault(c, []).append(f"{p}:{ln}")
err_lines = ["# ERRORS — 运行时错误码 → 产出位置", "",
             "> 自动生成，勿手改：`./scripts/gen-repo-index.sh`。",
             "> 错误码来源：`contracts/runtime-errors/1.0/messages.json`（Server/Connector 返回 code，客户端按 code 取文案）。",
             "> 命中为源码里出现的字面量，排除 `.*/tests/` 之外的测试文件也可能含。", ""]
err_lines.append(f"共 {len(msgs)} 个 code。")
err_lines.append("")
for c in sorted(msgs):
    hits = code_hits.get(c, [])
    h = ", ".join(dict.fromkeys(hits))
    err_lines.append(f"- **`{c}`** — {h or '（无字面量命中）'}")
err_lines.append("")
# 补充：源码里 RuntimeFailure::new("...") / coded(..., "...") 出现、但不在 messages.json 的 code
declared = set(msgs)
extra = {}
for p in FILES:
    if not p.endswith((".rs", ".kt")):
        continue
    txt = meta[p]["text"]
    for m in re.finditer(r'(?:RuntimeFailure::new\(|ApiError::coded\([^,]+,|coded\([^,]+,)\s*"([a-z][a-z0-9_]*)"', txt):
        code = m.group(1)
        if code not in declared:
            extra.setdefault(code, set()).add(f"{p}:{txt.count(chr(10), 0, m.start()) + 1}")
# 再补：JSON 里 "code": "..." 字面量（structured error 手写处）
for p in FILES:
    if not p.endswith((".rs", ".kt", ".ts", ".tsx")):
        continue
    txt = meta[p]["text"]
    for m in re.finditer(r'"code":\s*"([a-z][a-z0-9_]*)"', txt):
        code = m.group(1)
        if "/tests/" in f"/{p}" or p.endswith("_test.rs"):
            continue
        if code not in declared:
            extra.setdefault(code, set()).add(f"{p}:{txt.count(chr(10), 0, m.start()) + 1}")
if extra:
    err_lines.append("## 源码出现但不在 contracts/runtime-errors 的 code")
    err_lines.append("")
    err_lines.append("> 这些是 `RuntimeFailure::new(..)` / `coded(..)` / `\"code\": \"...\"` 里的字面量，客户端 `runtimeErrorRes` 拿到会走未知码兜底。")
    err_lines.append("")
    for c in sorted(extra):
        hits = sorted(extra[c])
        shown = ", ".join(hits[:6])
        more = f" …（+{len(hits) - 6}）" if len(hits) > 6 else ""
        err_lines.append(f"- **`{c}`** — {shown}{more}")
    err_lines.append("")
ERRORS = "\n".join(err_lines)

# ---------- INDEX.md ----------
def count_files(prefix):
    return sum(1 for p in FILES if p.startswith(prefix))

# 按"故障/能力"组织：给 agent 的入口页
index_lines = ["# INDEX — 给 agent 的仓库入口", "",
               "> 自动生成，勿手改：`./scripts/gen-repo-index.sh`。",
               "> 用法：接到「某接口/某模块坏了」时先在本页找到 `入口:行`，再 `Read(file, offset=行号)`；",
               "> 不要全仓库 grep（会扫到 target/build）。用 `git grep -n <符号>` 或 `./scripts/find-related.sh <符号>`。", ""]

index_lines += ["## 先选层", "",
 "| 层 | 入口文件 | 说明 |", "|---|---|---|",
 "| Server API | `rust/aa-server/src/lib.rs:33` (`build_router`) | `/api/v2` 路由表（见 ROUTES.md）；handler 在 `routes/*.rs` |",
 "| Server 数据层 | `rust/aa-server/src/repo/mod.rs` | 每个 repo 文件对应一张表/一类读 |",
 "| Server 实时 | `rust/aa-server/src/routes/realtime_v3.rs` | `/api/v2/realtime/v3` 控制 socket（多路复用） |",
 "| Connector 采集 | `rust/aa-connector/src/ingest.rs` | 会话时间线 ingest 到 Server |",
 "| Connector 运行时 | `rust/aa-connector/src/runtime/mod.rs` | 适配器注册 + runtime RPC 分发 |",
 "| Connector 传输 | `rust/aa-connector/src/transport.rs` | WebSocket/HTTP 到 Server，断线重连 |",
 "| Connector 队列 | `rust/aa-connector/src/queue.rs` | SQLite outbox，字节预算背压 |",
 "| 模型网关 | `rust/aa-gateway/src/server.rs` | 本机 /v1/* 网关（OpenAI/Anthropic 兼容） |",
 "| 桌面宿主 | `desktop/src/main.rs:872` | Tauri 命令表（48 个 invoke） |",
 "| 桌面前端 | `desktop/charts/src/App.tsx` | React 页面入口（Vite → desktop/ui/charts） |",
 "| Android 入口 | `android/app/src/main/java/com/agentary/app/app/AgentaryNavHost.kt` | Compose 导航 |",
 "| Android 状态 | `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionDetailController.kt` | 会话详情控制器 |",
 ""]

index_lines += ["## 按能力找代码", "",
 "| 能力 | 入口文件 | 测试/文档 |", "|---|---|---|",
 "| 会话创建/发送/中断 | `rust/aa-server/src/routes/sessions.rs` (`create_and_start_session` L1157, `runtime_message` L662, `runtime_interrupt` L773) | `docs/api/namespace.md` |",
 "| 会话时间线读 | `rust/aa-server/src/repo/sessions.rs` | `rust/aa-server/tests/postgres_data_plane.rs` |",
 "| 消息幂等与超时 | `rust/aa-server/src/routes/sessions.rs:922`、`repo/session_create.rs` | `docs/api/message-idempotency.md` |",
 "| 运行排队队列 | `rust/aa-server/src/routes/queue.rs:31`、`repo/queue.rs`、`queue_dispatcher.rs` | `docs/api/session-message-queue.md` |",
 "| 实时 v3 | `rust/aa-server/src/routes/realtime_v3.rs:33` | `docs/api/realtime.md` |",
 "| 附件上传/下载 | `rust/aa-server/src/routes/session_files.rs`（upload L378, download L641） | `docs/api/attachments.md` |",
 "| 规划 Plan | `rust/aa-server/src/routes/planning.rs:46` | `docs/api/planning.md` |",
 "| Goal 目标 | `rust/aa-server/src/routes/goals.rs:12` | `docs/api/goals.md` |",
 "| 设备电源/应用/指标 | `rust/aa-server/src/routes/device_tools.rs` | `docs/api/device-power.md`, `device-apps.md`, `device-metrics.md` |",
 "| Connector 会话桥 | `rust/aa-connector/src/runtime/mod.rs`（约 5400 行，函数见 SYMBOLS） | `docs/connector-network.md` |",
 "| DSH 运行时 | `rust/aa-connector/src/runtime/dsh.rs` | `docs/api/README.md` |",
 "| Codex 运行时 | `rust/aa-connector/src/runtime/codex.rs`（6843 行，函数在 SYMBOLS 按行查） | - |",
 "| Claude 运行时 | `rust/aa-connector/src/runtime/claude.rs` | - |",
 "| 用量采集/报表 | `rust/aa-connector/src/usage/`、`rust/aa-server/src/repo/usage_report.rs` | `docs/api/model-usage.md` |",
 "| 模型网关（本机） | `rust/aa-gateway/src/server.rs`、`providers/`、`pool.rs` | `docs/gateway.md`、`docs/api/gateway.md` |",
 "| 桌面网关管理页 | `desktop/charts/src/pages/GatewayPage.tsx` | - |",
 "| Android 网关页 | `android/.../ui/screens/gateway/GatewayScreen.kt` | - |",
 "| 运行时错误码 | `contracts/runtime-errors/1.0/messages.json` | `docs/ERRORS.md` |",
 "| 数据库迁移 | `rust/aa-server/migrations/*.sql`（0000 → 0015） | `docs/history.md` |",
 ""]

index_lines += ["## 文件地图（自动汇总）", ""]
for g in sorted(by_group):
    arr = sorted(by_group[g])
    index_lines.append(f"- **{g}** — {len(arr)} 文件，{sum(meta[p]['lines'] for p in arr)} 行 → `docs/MAP.md` 搜 `## {g}`")
index_lines.append("")
index_lines += [f"## 统计", "",
                f"- 源码文件（rs/kt/tsx/ts）：{len(FILES)}",
                f"- HTTP 路由：{len(routes)} 条",
                f"- 运行时错误码：{len(msgs)} 个",
                f"- 索引按当前快照生成；`./scripts/gen-repo-index.sh --check` 可判断是否过期", ""]
INDEX = "\n".join(index_lines)

docs = {
    "docs/INDEX.md": INDEX,
    "docs/MAP.md": MAP,
    "docs/SYMBOLS.md": SYMBOLS,
    "docs/ROUTES.md": ROUTES,
    "docs/ERRORS.md": ERRORS,
}

if MODE == "--stdout":
    for name, content in docs.items():
        print(f"===== {name} =====")
        print(content)
    sys.exit(0)

if MODE == "--check":
    stale = []
    for name, content in docs.items():
        p = ROOT / name
        cur = p.read_text(encoding="utf-8", errors="ignore") if p.exists() else None
        if cur != content:
            stale.append(name)
    if stale:
        print("索引已过期，请重跑 ./scripts/gen-repo-index.sh：", ", ".join(stale), file=sys.stderr)
        sys.exit(1)
    print("索引是最新的。", file=sys.stderr)
    sys.exit(0)

# write mode：先写 .tmp 再原子替换
for name, content in docs.items():
    p = ROOT / name
    p.parent.mkdir(parents=True, exist_ok=True)
    tmp = p.with_suffix(p.suffix + ".tmp")
    tmp.write_text(content, encoding="utf-8")
    os.replace(tmp, p)
    print(f"写入 {name} ({len(content)} 字节)", file=sys.stderr)
print(f"完成：{len(FILES)} 文件 / {len(routes)} 路由 / {len(msgs)} 错误码", file=sys.stderr)
PY
