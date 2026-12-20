# Agentary — 仓库速览

单人自用的自托管工具，从 [anywhere-labs/Agents-Anywhere](https://github.com/anywhere-labs/Agents-Anywhere)
裁剪而来（Apache-2.0）。**文档只记录现状，不是流程约束**；改法、验证范围按任务需要自行决定。

## 目录

| 目录 | 内容 |
| --- | --- |
| `rust/` | `aa-server`（Server，Axum + sqlx + PostgreSQL）与 `aa-connector`（Connector，Rust 单二进制）；`aa-contract` / `aa-core` 为契约与纯核心 |
| `rust/aa-server/web/index.html` | 桌面端 OAuth 登录/授权页（兼容 `#/plugin-oauth`），`include_str!` 内嵌进 `aa-server`（`GET /`、`GET /login`） |
| `desktop/` | Linux only 的 Tauri 2 桌面宿主（3.1.0）：`agentary` GUI（用量/Codex 账号/模型定价/状态/设置）+ `agentary-daemon`（托盘守护，托管内置 Connector）；`desktop/charts/` 为整个桌面前端的 React 源码（Vibra UI 布局 + bklit 图表，Vite 构建到 `desktop/ui/charts/`） |
| `android/` | Android 客户端（Kotlin / Compose），日常主入口 |
| `contracts/` | 黄金 fixtures 与 runtime-errors 文案 |
| `docker/` | Server 镜像与 compose |
| `docs/` | API 说明与历史记录（`docs/history.md` 为改造历史） |

`PROJECT.md` 记录线上服务、部署方式、环境坑和已知问题。已删除的目录（Python `server/`、
`connector/`、`web-next/`、`desktop-workbench/`、`src/`、`ios/`、`dsh-plugin/` 等）不在仓库里，
也不用去找。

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
  或 `anywhere-cli start --config <connector.json>` 手动启动，共用 connector 身份 `conn_-hxrAnWXxP_t9w`。
- 状态与凭据在 `~/.agentary/desktop/`；改服务器地址涉及 `settings.json`、`account.json`、
  `bindings/<hash>.json` 与 `connector/connector.json`，必须一致（细节见 `PROJECT.md`）。旧目录
  `~/.agentary/dsh-bridge-next/` 只在首次启动时迁移，保留不删。
- `scripts/run-aa-server-tests.sh` 会清空测试数据库，不要指向生产库。
- 桌面端新增「Codex 账号」页签与托盘子菜单：账号库/额度缓存位于
  `~/.agentary/desktop/codex-accounts.json` 与 `codex-usage-cache.json`，首次启动兼容迁移
  `~/.codex-switcher/accounts.json`（只保留 ChatGPT OAuth 账号），切换账号直接原子写入 `~/.codex/auth.json`。
- 不提交凭据、签名证书、`deploy.env`、构建产物；当前版本号统一 `3.1.0`。
- 改动后按需同步 `contracts/`、Server、Connector、桌面应用、Android 与文档；没有强制的检查门禁。
