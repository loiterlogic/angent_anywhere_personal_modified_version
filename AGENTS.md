# Agentary — 仓库速览

单人自用的自托管工具，从 [anywhere-labs/Agents-Anywhere](https://github.com/anywhere-labs/Agents-Anywhere)
裁剪而来（Apache-2.0）。**文档只记录现状，不是流程约束**；改法、验证范围按任务需要自行决定。

## 目录

| 目录 | 内容 |
| --- | --- |
| `rust/` | `aa-server`（Server，Axum + sqlx + PostgreSQL）、`aa-connector`（Connector，Rust 单二进制）与 `aa-gateway`（本机模型网关，Rust 单二进制）；`aa-contract` / `aa-core` 为契约与纯核心 |
| `rust/aa-server/web/index.html` | 桌面端 OAuth 登录/授权页（兼容 `#/desktop-oauth`），`include_str!` 内嵌进 `aa-server`（`GET /`、`GET /login`） |
| `desktop/` | Linux only 的 Tauri 2 桌面宿主（3.1.0）：`agentary` GUI（用量/Codex 账号/模型定价/状态/设置）+ `agentary-daemon`（托盘守护，托管内置 Connector）；`desktop/charts/` 为整个桌面前端的 React 源码（Vibra UI 布局 + bklit 图表，Vite 构建到 `desktop/ui/charts/`） |
| `android/` | Android 客户端（Kotlin / Compose），日常主入口 |
| `contracts/` | 黄金 fixtures 与 runtime-errors 文案 |
| `docker/` | Server 镜像与 compose |
| `docs/` | API 说明与历史记录（`docs/history.md` 为改造历史） |

`PROJECT.md` 记录线上服务、部署方式、环境坑和已知问题。已删除的目录（Python `server/`、
`connector/`、`web-next/`、`desktop-workbench/`、`src/`、`ios/`、`dsh-plugin/` 等）不在仓库里，
也不用去找。

## 定位工具（先看索引，不要全仓库 grep）

- **[`docs/INDEX.md`](docs/INDEX.md)** — 入口页：按「层」和「能力」给到 `文件:行`，接到 bug 先看这里。
- [`docs/ROUTES.md`](docs/ROUTES.md) — 每条 `/api/v2` 路由 → handler `file:line` → 对应 API 文档。
- [`docs/ERRORS.md`](docs/ERRORS.md) — 运行时错误码 → 源码产出位置（84 个 code）。
- [`docs/SYMBOLS.md`](docs/SYMBOLS.md) — 大文件（≥120 行）内函数/类型 → 行号，配合 `Read(offset=)`。
- [`docs/MAP.md`](docs/MAP.md) — 604 个源文件逐行说明（行数 + 文件头注释首句）。
- `./scripts/find-related.sh <符号|文件>` — 反查定义 / 路由注册 / 测试 / 调用点。
- 搜索只用 `git grep -n <符号>`（自动跳过 target/build/node_modules）；改了代码、路由或函数后跑
  `./scripts/gen-repo-index.sh` 刷新索引（`--check` 只校验是否过期）。
- 根目录 `.box-agent*/`、`.trae*/`、`.__wtest` 是本地临时 / 编辑器产物，已进 `.gitignore`，忽略即可。

## 常用命令

```bash
# Rust（按需跑单个 crate 或全量）
cd rust && cargo test -p aa-connector
./scripts/check-rust.sh                 # fmt + clippy + test 全量
./scripts/run-aa-server-tests.sh        # 一次性 PostgreSQL 容器跑集成测试

# 桌面应用（Linux；需 libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libsoup-3.0-dev）
cd desktop && cargo build --release
./desktop/build-appimage.sh            # 可加 --connector <path>，默认嵌入 rust/target/release/aa-connector；产物 desktop/dist/Agentary.AppImage
./desktop/install.sh                   # 安装到 ~/Applications/Agentary.AppImage，更新桌面项/图标/connector-runtime.json/已有自启条目

# Android
cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug
```

本地联调 `./local-up.sh`（可加 `--with-connector`；`--reset-data` 会删本地库）。
部署同步 `./sync-to-vm.sh`（`--prod` 重建镜像）。

## 几个现状事实

- DSH 会话通过 Connector 的 `dsh` 运行时接入：直接拉起官方 `dsh --profile acp`（ACP stdio），
  进程懒启动、空闲约 30s 回收；会话发现靠本地扫描 `~/.dsh/sessions/**/session.v4.jsonl.zstd`，
  忽略归档、`session-archive/` 与 `origin=subagent`。不再有 DSH 插件与 MeshCall 桥。
- Connector 由桌面应用 daemon 唯一托管（内置二进制物化到
  `~/.agentary/desktop/connector-bin/3.1.0/aa-connector`，`rpc --config` 启动并退避重启），
  或 `aa-connector start --config <connector.json>` 手动启动，共用 connector 身份 `conn_-hxrAnWXxP_t9w`。
- 状态与凭据在 `~/.agentary/desktop/`；服务器地址固定保存在 `settings.json`，换服务器用设置页
  「服务迁移」（同时清空 `account.json`、`bindings/*.json`、`connector/connector.json`，细节见 `PROJECT.md`）。
  旧目录 `~/.agentary/dsh-bridge-next/` 保留不删，启动时不再读取或迁移。
- `scripts/run-aa-server-tests.sh` 会清空测试数据库，不要指向生产库。
- 桌面端「Codex 账号」页签与托盘子菜单：账号库/额度缓存位于
  `~/.agentary/desktop/codex-accounts.json` 与 `codex-usage-cache.json`；账号库只在
  `~/.agentary/desktop/` 内读写，不再从 `~/.codex-switcher/` 迁移（保留手动导入/导出），
  切换账号直接原子写入 `~/.codex/auth.json`。
- 不提交凭据、签名证书、`deploy.env`、构建产物；当前版本号统一 `3.1.0`。
- 改动后按需同步 `contracts/`、Server、Connector、桌面应用、Android 与文档；没有强制的检查门禁。
