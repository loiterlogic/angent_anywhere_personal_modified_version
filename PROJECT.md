# 这个项目现在是什么

> 现状记录（2026-12-19）。只描述当前状态，不是流程约束。历史改造记录见 [docs/history.md](docs/history.md)。

## 一句话

从 [anywhere-labs/Agents-Anywhere](https://github.com/anywhere-labs/Agents-Anywhere) 复制并裁剪的
Apache-2.0 项目，**单人自用的自托管部署**：一台 GCP VM 跑 Server，本机 Connector 由 DSH 插件
启动，手机 App 通过 VM 看会话和下达指令。不是上游开发者，不提 PR、不跟随上游更新。

## 线上服务

| 项 | 值 |
| --- | --- |
| 地址 | `https://34-180-83-53.sslip.io`（Caddy 终止 TLS → 本机 `127.0.0.1:5174`） |
| 管理员邮箱 | `admin@local.test` |
| 管理员密码 | `<已移除，见服务器上的 deploy.env>` |
| 健康检查 | `GET /api/v2/health/ready` → `{"status":"ready"}` |
| 数据库 | PostgreSQL 17（Docker 卷 `agents-anywhere-pg-next`） |
| 缓存 | 无 Redis（3.0 起不依赖；旧卷 `agents-anywhere-redis-next` 仅留作回滚） |

GCP 实例 `origin-tokyo`（`project-dca2fb27-3f4d-439c-882` / `asia-northeast1-a` / `e2-medium`），
静态 IP `34.180.83.53`。SSH：`ssh -i ~/.ssh/google_compute_engine chen@34.180.83.53`。

## 目录与版本

保留：`rust/`（`aa-server`、`aa-connector`、`aa-contract`、`aa-core`）、
`rust/aa-server/web/index.html`（插件登录页，编译时内嵌）、`android/`、`dsh-plugin/`、
`contracts/`、`docker/`、`logo/`、`docs/`。

已删除（不要再找或恢复）：Python `server/`、`connector/`、`web-next/`、`desktop-workbench/`、
`src/`、`ios/`、`web-v3/`、`desktop-v3/`、`connector-v3/`、`desktop-next/`、`dsh-bridge/`、
`vendor/`、`devtools/`、`_deprecated/`、`_reference/`、`.github/`、`antigravity-bridge/`。

Server / Connector / DSH 插件 / Android 版本统一为 `3.0.0`（Android versionCode 21）。

## 三个关键机制

### 1. DSH 依赖插件

DSH 运行时只有一条入口：Connector 的 `rust/aa-connector/src/{mesh,runtime/dsh.rs}` 提供
`aa.dsh.v2.Sync` / `aa.local.v2.Logs`，DSH 插件（`dsh-plugin/src/host/dsh-runtime/`）注册本机
MeshCall Router 上的 `DSH_BRIDGE_SERVICE`。**禁用插件 DSH 运行时即失效**。

小浣熊走 ACP stdio，Antigravity 走本机桌面桥接，Codex 走 `codex app-server` / IPC，都不需要插件。
插件装在 DSH 里，配置在 `~/.dsh/profiles/desktop/desktop-next.cordis.patch.json`。

### 2. Connector 启动方式

```
DSH 插件启动（日常） → 插件调用 aa-connector 二进制（`rpc --config <stateRoot>/connector/connector.json`）
CLI 手动启动          → rust/target/{debug,release}/anywhere-cli start --config <connector.json>
```

两者共用 connector 身份 `conn_-hxrAnWXxP_t9w`，手机端看到同一台设备。

### 3. 凭据分散在四个地方

改服务器地址时四个文件必须一致（细节在 `~/.agents-anywhere/dsh-bridge-next/`）：

| 位置 | 作用 |
| --- | --- |
| `settings.json` | 插件启动读它，与 account 地址比对 |
| `account.json` | 登录账号 |
| `bindings/<hash>.json` | 设备凭据，文件名 `sha256(apiBaseUrl + "\n" + userId)` |
| `connector/connector.json` | 插件启动时用上面三者重写 |

两个坑：`settings.json` 与 `account.json` 的 `apiBaseUrl` 不一致时插件会把 account 置空；
账号一换 `bindings/` 文件名不匹配，改内容也读不到。

## 插件登录页

唯一保留的网页：`rust/aa-server/web/index.html`（`include_str!` 内嵌，`GET /`、`GET /login`）。
只处理服务器初始化、邮箱密码登录、OAuth 授权确认/取消；接受 `#/plugin-oauth` 与
`#/mobile-oauth`，其它路径只显示提示。没有构建步骤，改它就是一个 HTML 文件。改后需重新编译镜像。

## 当前已知问题

- Codex：真机端到端已验证，但 `create-and-start` 后 Codex 适配器会同时产生平台会话（空）与
  inventory 原生会话（承载时间线）；会话详情仍显示「设备已离线，暂时不能聊天。」占位（发送实际可用）。
  后续需让 inventory 与事件复用已绑定的平台会话，并修复手机端实时连接状态。
- Antigravity 桌面桥接已实现并随 Connector 发现；桌面未运行 Bridge 插件时 `available=false`，
  会话闭环待验证。
- Android：`:macrobenchmark` 可编译；未做 Baseline Profile 生成（Gradle 插件网络不可达）与真机
  前后台/杀进程/飞行模式验收。

## 部署与构建

```bash
./sync-to-vm.sh          # 只同步
./sync-to-vm.sh --dev    # 同步 + 重启 VM 上 dev.sh
./sync-to-vm.sh --prod   # 同步 + 重建镜像（改 rust/ 或 Dockerfile 时用）

cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug
# 产物：android/app/build/outputs/apk/debug/app-debug.apk
```

VM 跑 Rust `aa-server` 镜像，无热重载；改 Rust 或登录页需重建镜像。`deploy.env` 含密码，不提交。

## 环境坑

- **compose override 相对路径**：`docker-compose.vm-dev.yml` 挂载必须写绝对路径，相对路径按第一个
  compose 文件目录解析，挂错容器直接崩。
- **登录页地址**：插件打开 `http://<server>/#/plugin-oauth?...`；手工打开 `/` 只看到提示。
- **登录页内嵌**：`AGENT_SERVER_STATIC_DIR` 已不存在，改 `index.html` 必须重新 `cargo build`。
- **插件打包 Connector**：`dsh-plugin/scripts/bundle-connector.ts` 从 `rust/target/release` 复制
  `aa-connector` 到 `lib/connector-bin/<platform>/` 并写 SHA-256 manifest。
- **旧桌面端 AppImage**：若本机还有 `~/Applications/AgentsAnywhere.AppImage`，启动会抢走 connector
  凭据；删掉或只让插件启动 Connector。
- **插件登录面板**：只连接自建服务器，已移除官方云端与桌面端分支；首次打开直接填服务器地址。

## 其它

- `docs/api/` 为当前 API 说明；`docs/connector-network.md` 为行为记录。
- `scripts/sync-runtime-error-messages.py` 是仅剩的 Python 辅助脚本。
- 提交信息惯例：Conventional Commits（如 `fix(connector): ...`）。
