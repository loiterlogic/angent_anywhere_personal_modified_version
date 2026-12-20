# 历史记录（原 PROJECT.md）

> **归档说明（2026-12-19）**：本文件是改造过程与当时状态的记录，仅作历史参考；其中链接可能已失效。
> 当前状态、部署方式与已知问题见 [PROJECT.md](../PROJECT.md)，仓库索引见 [AGENTS.md](../AGENTS.md)。

## 一句话

从 [anywhere-labs/Agents-Anywhere](https://github.com/anywhere-labs/Agents-Anywhere) 复制来的
Apache-2.0 项目，已经裁剪成**单人自用的自托管部署**：一台 GCP VM 跑 Server，
本机 Connector 由 DSH 插件启动，手机 App 通过 VM 看会话和下达指令。

**我们不是上游开发者，不向上游提 PR，也不跟随上游更新。**

## 3.0 重构收口状态（2026-12-17，2026-12-18 更新）

**已完成**

- `aa-server`：内嵌迁移 `0000_baseline_v2_64` + `0001_v3_expand` + `0002_v3_experience` + `0003_v3_search_messages`，空库直接建全量 schema，已有 Alembic `v2_64` 库无重放接管；队列改为 PostgreSQL advisory 领导锁 + 入队/空闲即时唤醒；新增 `aa-server backup|restore|backup-verify`、`/api/v2/search`、`/api/v2/usage/budget`、`/api/v2/admin/diagnostics`、`/api/v2/realtime/v3`。
- 部署：`docker/Dockerfile`、Compose、`local-up.sh`、`scripts/run-aa-server-tests.sh` 均切到 Rust + PostgreSQL，默认不再启动 Redis。
- **Phase 8 删除 Python 参考实现（2026-12-17）**：历史 Python `server/` 与 `connector/` 目录
  （含 `connector/.venv`）整体从仓库删除；只服务 Python 包的 `docker/Dockerfile.connector-*.`、
  `docker/connector*-entrypoint.sh` 和根目录 `agentary-start.sh`（写死 `connector/.venv`）一并删除。
  `rust/aa-connector/tests/transport_control.rs` 里依赖 `connector/.venv` 的 Python worker 测试同时移除。
  `contracts/v3/fixtures` 保留（Rust 黄金测试在用）。文档里出现的 `server/...`、`connector/...`
  路径仅作历史记录。
- `aa-connector`：原生本地 RPC（文件、系统指标、电源、应用；含 transfer 后台上传）、原生运行时适配（Codex 会话执行：`codex app-server` / Codex IPC 的 session.create、send_message、steer、interrupt、state、capabilities、selections.update、close、interaction.respond 与 ingest 通知；小浣熊 ACP stdio 的 session/new、prompt、state、catalog、interrupt 与 ingest 通知；Antigravity 桌面桥接 `antigravity-desktop`，经本机 sidecar bridge 驱动运行中的 Antigravity 桌面）、原生 DSH MeshCall 桥（`aa.dsh.v2.Sync` / `aa.local.v2.Logs` 服务、rendezvous 发布、DSH Bridge 会话代理与能力/目录上报）；Rust 二进制和 DSH 插件不再启动受管 Python worker，插件构建不再打包 Python 源码。
- **2026-12-17 修复用量消失（今天为 0、昨晚也没了）**：Python worker 删除后，Rust Connector 的
  `rpc` 后台循环漏掉了用量扫描与上传（只剩 CLI 手动 `scan-usage`）。已在 `rust/aa-connector/src/usage/`
  补回原生实现：`sources.rs`（DSH/Codex/小浣熊/Antigravity 本地日志发现，含 DSH `.zst`/`.zstd`）、
  `parsers.rs` 新增 Codex 与 Antigravity 解析器、`sync.rs`（60s 扫描 + 分批上传
  `POST /api/v2/connector/usage`，失败保留队列并指数退避）。历史用量库路径沿用 Python 的
  `usage/<sha256(serverUrl,connectorId)>.sqlite3`，旧待发记录不丢。验证：生产
  `model_usage_records` 恢复实时入库，2026-12-17 当天 DSH/Codex 记录均出现。
- **2026-12-17 修复 DSH 同步卡死与用量上传 401**：两个线上问题一起修。① 生产 Caddy 默认
  60 秒上游读超时（`readfrom ... i/o timeout`，返回 504），而 `session.inventory.complete`
  与整份快照本来就要跑一分钟以上，Connector 把超时当 `backend_unavailable` 无限重试，
  同步完全停住；`session.inventory.complete` 原来每个会话查两次、写一次，747 条要几分钟，
  现改为一次读取 + 一条 `UNNEST` 批量更新、未变化行不写。② 线上 158 MB 的
  `idx_timeline_items_text_trgm` 覆盖整个 `payload_json`，DSH 每次工具调用写入大载荷都要
  重写它（单行 225 kB 约 3 秒），把同步批次拖过 60 秒；新增迁移
  `0003_v3_search_messages.sql` 改为只索引 `type='message'` 的文本，搜索仍然命中消息、
  不再命中工具输出。③ Caddy 侧把 `servers.timeouts` 与上游 `transport http` 读写超时调到
  15 分钟；Connector 的 ingest 超时放宽到 180/300 秒，并新增 `TokenSource`（到期前 60 秒
  刷新、401 重试一次），长连接不再用 900 秒后过期的令牌上传用量。验证：生产
  `sessions.max(updated_at)` 持续前进、`sync.inventory_completed` 正常、无 `sync.batch_retry`
  循环、用量 401 消失；Rust 单测/集成测试、插件与 Android 检查全部通过。
- **2026-12-17 修复手机端看不到 DSH 新回复**：原因是生产 Server 镜像缺少 `session.inventory.begin` 处理导致 Sync 批次被拒、Rust MeshCall 客户端没有 keepalive ping 被 Router 45s 空闲断开、以及插件仍带已废弃的 uv/Python 设置；三处均已修复并部署（Rust 全文编译测试通过、生产 DB `sessions`/`timeline_items` 实时更新、DSH runtime 状态 running 且无错误）。
- Android：新增 v3 多路复用进程级连接 `RealtimeV3Broker`（Dashboard、会话、前台服务共享一条控制 WS，v2 自动回退）；离线发件箱扩展到 queue/interrupt、待上传附件的持久化与重试；版本号 3.0.0。
- **Android 收尾（2026-12-17）**：离线发件箱迁移到 Room（`OutboxDatabase`，旧 `SQLiteOpenHelper` 数据库首次打开时事务导入后替换，待发动作不丢）；新增全局搜索 UI（`AppDestination.Search` + `SearchController`/`SearchScreen`，接 `/api/v2/search`）与用量预算 UI（`UsageBudgetCard`/编辑器，接 `GET/PUT /api/v2/usage/budget`）；新增 `:macrobenchmark` 模块（冷启动基准，`./gradlew :macrobenchmark:pixel6Api34BenchmarkAndroidTest` 需真机/模拟器）；Android 单测 317 通过。
- **2026-12-17 修复新建会话卡在准备阶段（小浣熊 / Antigravity）**：Rust Connector 此前在
  `runtime.capabilities` 里声明了未实现的 `runtime.workspace.prepare`、`runtime.session.async_create`、
  `session.recover`、`session.telemetry`，App 因此走 `/runtime-workflows/preparations`，Server 转发
  `workspace.prepare` 时被 Connector 以 `unsupported_method` 拒绝，新建会话停在准备阶段无法提交。
  现在只声明已实现的能力，ACP 运行时描述符的 `workspacePreparation` / `asyncCreation` 改为 false，
  App 回退到直连 `session.create`；新增 `runtime::tests::only_implemented_capabilities_are_advertised`。
  生产实测 raccoon / codex 的 `runtime.capabilities` 已不再包含这四个能力。
- **2026-12-18 原生 Codex 会话执行与 Antigravity 桌面桥接**：Connector 通过 `codex app-server` / Codex IPC 实现原生 Codex 会话执行；Antigravity 从 `agy` CLI 切换为 `antigravity-desktop` 桌面桥接（取代 2026-12-15 的删除决定），Server / Android / 契约 / README 同步；详见「已做的改造」。
- 版本：Server / Connector / Android / DSH 插件统一为 `3.0.0`（Android versionCode 21）。

**仍未完成（如实记录）**

- Codex 原生会话执行已通过生产 Server + 新 Connector 端到端验证，并在真机 UI 上验证闭环（2026-12-19：在 OPPO `PERM00` 上新建 Codex 会话、发送「Reply exactly AA_CODEX_OK」，手机界面收到助手回复 `AA_CODEX_OK`；测试使用隔离的临时 `codexHome`，未污染 `~/.codex`，测试会话已归档、临时目录已删除）。真机测试中发现并修复了权限选择把 `sandboxPolicy` 传成字符串 `workspace-write` 的问题。Antigravity 桌面桥接已实现并随 Connector 发现，但桌面未运行 Bridge 插件时 `available=false`，其会话闭环仍待验证。DSH 运行时已由 Rust 原生 MeshCall 桥完整实现（2026-12-17 生产验证实时同步）。
- Android 已接入 Room、全局搜索与用量预算 UI，`:macrobenchmark` 模块可编译；**未做** Baseline Profile 生成（Gradle 插件在当前网络不可达）与真机/模拟器上的前后台、杀进程、飞行模式验收（本机无设备）。
- 2026-12-16 已先升级东京 VM 的 Server 到 3.0.0（备份 `~/aa-before-3.0-20261216-131105.dump`，旧 Compose 备份 `~/agentary/docker-compose.postgres.yml.pre-3.0-20261216-131105`；Redis 容器已停止但保留卷便于回滚；Connector / DSH 插件未升级）。未做真实 DSH GUI 端到端和 72h soak。


## 线上服务

| 项 | 值 |
| --- | --- |
| 地址 | `https://34-180-83-53.sslip.io`（Caddy 终止 TLS → 本机 `127.0.0.1:5174`） |
| 管理员邮箱 | `admin@local.test` |
| 管理员密码 | `<已移除，见服务器上的 deploy.env>` |
| 健康检查 | `GET /api/v2/health/ready` → `{"status":"ready"}` |
| 数据库 | PostgreSQL 17（Docker 卷 `agentary-pg-next`） |
| 缓存 | 不再使用 Redis（3.0 起无 Redis 依赖；旧卷 `agentary-redis-next` 仅保留用于回滚） |

GCP 实例 `origin-tokyo`（`project-dca2fb27-3f4d-439c-882` / `asia-northeast1-a` / `e2-medium`），
静态 IP `34.180.83.53`。US 原实例 `origin` 与旧静态 IP `aaip` 已删除，
回滚点只剩快照 `aa-pre-tokyo`。
SSH：`ssh -i ~/.ssh/google_compute_engine chen@34.180.83.53`。

## 保留了什么、删了什么

保留（都在用）：

| 目录 | 作用 |
| --- | --- |
| `rust/` | 生产 Server（`aa-server`）与 Connector（`aa-connector`），部署在 VM 上的后端 |
| `rust/aa-server/web/index.html` | 单文件插件登录/授权页（无构建步骤，`include_str!` 编译进 `aa-server`，Server 同源提供） |
| `dsh-plugin/` | DSH 插件源码（登录、Connector 二进制管理与用量）；不随包 Python 源码 |
| `android/` | Android 客户端，日常主入口 |
| `contracts/` | 跨端契约，含 `contracts/v3/fixtures` 黄金记录（Rust 测试使用） |
| `docker/` | 部署用 compose 和 Dockerfile（Rust `aa-server` 镜像） |
| `logo/` | 图标资产 |

已删除：历史 Python `server/`、`connector/`（2026-12-17 Phase 8 整体删除）、`web-next/`（Web 控制台）、
`desktop-workbench/`（Electron 桌面端）、`devtools/`、`desktop-local-up.sh`、`dev-control.sh`，
以及更早的 `ios/`、`web-v3/`、`desktop-v3/`、`connector-v3/`、`desktop-next/`、`dsh-bridge/`、
`vendor/`、`_deprecated/`、`_reference/`、`.github/`、`docs/releases/` 等。

**不要**试图恢复它们，也不要按上游文档去找这些目录。

> `dsh-bridge-next/` 上游源码已删，改由本仓库的 `dsh-plugin/` 承接（2.3.0 起同时管用量）。
> **DSH 插件仍然必须装**，见下一节。

## 三个必须知道的机制

### 1. DSH 必须靠插件，没有替代方案

DSH 运行时只有一条入口：Rust Connector 的 `rust/aa-connector/src/runtime/dsh.rs` 提供
`aa.dsh.v2.Sync` / `aa.local.v2.Logs` 与 MeshCall 桥，DSH 插件（`dsh-plugin/src/host/dsh-runtime/`）
注册并连本机 Router 上的 `DSH_BRIDGE_SERVICE`，**只有 DSH 插件注册这个服务**。

小浣熊由 Connector 直接走 ACP stdio 子进程，Antigravity 由 Connector 走本机桌面桥接，都不需要 DSH 插件；只有 DSH 需要插件。
DSH 是已运行的 GUI，AA 只能作为插件挂进去读它的会话存储。

插件装 DSH 里，配置文件在 `~/.dsh/profiles/desktop/desktop-next.cordis.patch.json`。

### 2. Connector 的启动方式

桌面端已删除，不再有“桌面端和插件互斥接管”那套。现在只有：

```
只开 DSH      → 插件自己起随包/已安装的 aa-connector 二进制（日常）
手动 CLI      → rust/target/debug/anywhere-cli start --config ~/.agentary/connector.json
```

两者共用**同一个 connector 身份** `conn_-hxrAnWXxP_t9w`，所以手机端看到的是同一台设备。

bridge 端点：`~/.agentary/dsh-bridge/connector.json`，记录当前持有者的 pid。

### 3. 凭据分散在四个地方，改地址要一起改

这是最容易踩坑的地方。切换服务器地址时**四个文件都必须一致**：

| 位置 | 作用 |
| --- | --- |
| `~/.agentary/dsh-bridge-next/settings.json` | 插件启动读它，和 account 的地址比对 |
| `~/.agentary/dsh-bridge-next/account.json` | 登录账号 |
| `~/.agentary/dsh-bridge-next/bindings/<hash>.json` | 设备凭据 |
| `~/.agentary/dsh-bridge-next/connector/connector.json` | 插件启动时用上面三者**重写** |

两个陷阱：

- `settings.json` 和 `account.json` 的 `apiBaseUrl` 不一致时，插件会把 account **置空**
  （`manager.ts` 里的 `if (account.apiBaseUrl !== settings.apiBaseUrl) account = null`）。
  表现是「怎么改都没用，重启后登录态又没了」。
- `bindings/` 的文件名是 `sha256(apiBaseUrl + "\n" + userId)` 的十六进制。
  账号一换，文件名就不匹配，内容改对了也读不到。

## 插件登录页

Web 控制台已删除，**唯一保留的网页**是 `rust/aa-server/web/index.html`（编译时内嵌进
`aa-server`，`GET /`、`GET /login` 提供）：

- 插件打开 `http://<server>/#/plugin-oauth?...`（PKCE + loopback 回调
  `http://127.0.0.1:<端口>/oauth/callback`）。
- 页面处理：服务器初始化（首个管理员）、邮箱密码登录、OAuth 授权确认/取消。
- 只接受 `#/plugin-oauth` / `#/mobile-oauth` 授权链接；`#/desktop-oauth` 与其它路径只显示一句提示（桌面端及该 OAuth 客户端已删除）。
- 没有会话界面、没有侧边栏、没有构建步骤；改它就是改一个 HTML 文件。
- 登录后插件会回调本机端口拿 token，然后自己启动 Connector。**不需要 Web 端在线。**

HTTPS/本机来源下用 `crypto.subtle` 算 PBKDF2 verifier。当前部署是 HTTPS（Caddy 终止 TLS），
所以走的是 verifier 路径；只有直接在 `http://` 来源打开时才会退化为一次明文密码提交。

验证方式：浏览器打开 `https://34-180-83-53.sslip.io/` 应看到登录卡片；用管理员账号走完授权，
插件应能拿到 token。

## 已做的改造

> **历史说明**：以下按日期倒序记录当时的改动；2026-12-17 Phase 8 之前提到的 Python `server/`、
> `connector/` 源码路径、`uv run`/`pytest` 命令、`lib/bundled-connector` 快照与 uv/Python 设置
> 都只描述当时状态，相关目录和脚本现已删除（见开头「3.0 重构收口状态」）。

### 桌面宿主融合 Codex Switcher 与版本升级 3.1.0（2026-12-20）

- **共享账号库**：新增 `desktop/src/codex_accounts.rs`（GUI 与 daemon 共用）。账号库迁到
  `~/.agentary/desktop/codex-accounts.json`（0600，结构与 `~/.codex-switcher/accounts.json`
  兼容）；首次启动（GUI 或 daemon 任一先启动）自动从 `~/.codex-switcher/accounts.json` 迁移，仅保留
  ChatGPT OAuth 账号（跳过 API Key），不修改旧文件与 `~/.codex/auth.json`。加载 / 打开页签 / 切换前
  按 `~/.codex/auth.json`（遵守 `CODEX_HOME`）校正当前账号并回存最新 token，未知 ChatGPT 登录态
  自动保存为新账号；切换直接原子写入 `auth.json`（不检测/不终止运行中的 Codex 进程）。
- **浏览器 OAuth 登录**：PKCE S256，优先 `127.0.0.1:1455` 回调（占用回退随机端口），`xdg-open` 打开
  授权页；重复 `account_id` 更新已有账号（保留 `id` 与名称），登录成功不自动切换当前账号。
- **额度与缓存**：调用 ChatGPT `wham/usage`，解析 5 小时 / 周窗口剩余百分比与重置时间并回写
  `plan_type`；`access_token` 60 秒内过期或接口 401 时按需用 `refresh_token` 刷新一次并回存；活跃账号
  检测到 `codex` / `codex app-server` 运行中则跳过刷新与本次拉取；请求复用 Connector 的
  `connector_proxy`（为空/direct 走系统代理环境变量）。共享缓存 `codex-usage-cache.json`（0600），
  GUI 页签打开时每 60 秒拉取全部账号，daemon 每 60 秒只刷新当前活跃账号。
- **账号管理界面**：侧边栏新增「Codex 账号」页签（顺序：用量 / Codex 账号 / 模型定价 / 状态 / 设置），
  账号卡片支持行内重命名、套餐徽章、当前标记、最近使用时间、5 小时/周额度进度条与重置倒计时、
  切换/删除（删当前账号自动切到剩余第一个）；整库明文 JSON 导出与合并导入（原生文件对话框，跳过
  API Key，按 `id` + `account_id` 去重）。
- **托盘子菜单与跨进程锁**：daemon 托盘菜单改为 打开窗口 / 分隔线 /「切换账号」子菜单 / 退出，当前
  账号打勾并显示 `5h xx% / 周 xx%` 额度摘要，其余仅名称，点击即切换；账号库/缓存变化或额度刷新后
  重建菜单。所有敏感文件 0600 原子写入，`codex-accounts.lock` 的 `flock` 串行化账号库、`auth.json`
  与令牌刷新（GUI 与 daemon 并发安全）。
- **依赖**：桌面新增 `tauri-plugin-dialog`、`chrono`；`reqwest` 增加 `socks` feature。
- **版本升级**：全仓库统一到 `3.1.0`——`desktop/Cargo.toml`、`desktop/tauri.conf.json`、
  `desktop/src/state.rs`、前端默认版本与侧栏、`rust/Cargo.toml` workspace（含 server/contract/core）、
  `rust/aa-connector/Cargo.toml`、Android `versionName = "3.1.0"` / `versionCode = 22`，Connector
  物化路径改为 `~/.agentary/desktop/connector-bin/3.1.0/aa-connector`；`AGENTS.md`、`PROJECT.md`、
  `rust/README.md` 同步。
- 明确不做：API Key 账号管理、配额 credits / 每日 token 统计、自动预热、遮罩、会话恢复、切换时进程
  检测、LAN Web、加密导入导出；旧 Codex Switcher 文件保持只读不改。

### Codex 真机 UI 验证与权限选择修复（2026-12-19）

- **真机 UI 验证**：在 OPPO `PERM00` 上安装最新 debug APK 并登录，通过隔离的临时 `codexHome`（`/tmp/aa-codex-ui-test/codex-home`，复制 `auth.json` 与最小 `config.toml`，测试后删除并恢复 runtime 配置为 `{}`）避免污染用户 `~/.codex`；在手机上新建 Codex 会话、发送「Reply exactly AA_CODEX_OK」，手机界面收到并显示助手回复 `AA_CODEX_OK`。测试期间产生的 AA 会话与 Codex 线程均已归档/清理（此前误建的 `01a28980-...` 线程已用 `codex delete --force` 删除）。
- **修复权限选择协议错误**：真机新建会话带默认权限选择时，`codex.rs` 把 `nativeSettings.sandbox` 字符串 `"workspace-write"` 写入 `turn/start` 的 `sandboxPolicy`，Codex app-server 返回 `Invalid request: invalid type: string "workspace-write", expected internally tagged enum SandboxPolicyDeserialize`。现统一改用 Codex 命名权限 profile（`:workspace` / `:danger-full-access` / `:read-only`）写入 `permissions`，覆盖 `thread/start`、`thread/resume`、`turn/start`；新增单测 `permission_protocol_settings_use_named_profiles`。
- **验证与打包**：`cargo fmt -p aa-connector`、`cargo clippy -p aa-connector --all-targets -- -D warnings`、`cargo test -p aa-connector` 通过；release `aa-connector` 重新打包（sha `88aef96598d99e960151371c4a0e3e232f38225c90423161425012b8c5def76b`）并经 DSH 插件加载。
- **真机验证发现的后续问题（未在本轮修复）**：手机端 `create-and-start` 后 Codex 适配器同时产生平台会话（空）与 inventory 原生会话（承载时间线），且会话详情仍显示「设备已离线，暂时不能聊天。」占位（发送实际可用）。后续需让 inventory 与事件复用已绑定的平台会话，并修复手机端实时连接状态。

### 原生 Codex 会话执行与 Antigravity 桌面桥接（2026-12-18）

- **Connector 原生 Codex 会话执行**：`rust/aa-connector/src/runtime/codex.rs` 与 `codex_ipc.rs` 补齐 `session.create`、`session.send_message`、`session.steer`、`session.interrupt`、`session.state`、`session.capabilities`、`session.selections.update`、`session.close`、`interaction.respond` 等会话 RPC；有已安装的 `codex` 时启动 `codex app-server`，线程被 Codex Desktop / IDE 持有时改用 `$CODEX_HOME/ipc/ipc.sock` 的 owner/follower 协议跟随（`thread-follower-start-turn` / `steer-turn` / `interrupt-turn` 等），把回复与轮次事件投影为时间线 ingest；不再固定返回 `runtime_unavailable`（仅未启动或不可用时提示）。
- **Antigravity 改为 `antigravity-desktop` 桌面桥接**：`runtime/antigravity_desktop.rs` 与 `runtime/http.rs` 通过本机 sidecar bridge（`~/.agentary/antigravity-bridge.json`）驱动正在运行的 Antigravity 桌面（`startConversation` / `sendMessage`、官方 transcript 轮询、ingest 与历史会话导入），不启动桌面、不读取 OAuth 凭据；`runtime.discover` 依次上报 `codex`、`dsh`、`antigravity-desktop`、`raccoon`，移除 `antigravity`（`agy` CLI ACP）分支。**取代 2026-12-15「只保留 agy、删除 antigravity-desktop」的决定**（下方 2026-12-15 相关记录已加历史标注）。
- **三端同步**：Server 运行时类型走动态发现（`connector_runtime_types`），补充 `antigravity-desktop` 描述符/会话测试；Android 新增标签「Antigravity Desktop (Bridge)」、Antigravity 图标别名 `antigravitydesktop` 与排序槽位（保留旧 `antigravity` 映射兼容存量数据）；契约与 README 运行时列表同步。
- **质量与交付**：清理 `aa-connector` 22 个编译警告，修复 `rust/aa-connector/tests/transport_control.rs` 运行时列表测试为 `codex, dsh, antigravity-desktop, raccoon`；`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 通过。Codex 与 Antigravity 分两次提交（`feat(connector): 原生 Codex 会话执行`、`feat(connector): Antigravity 桌面桥接与三端同步`）；release `aa-connector` 已通过 `bundle-connector.ts` 打包并由 DSH 插件加载（2026-12-18 22:20 启动 DSH，插件日志 `connector.binary_ready {"version":"3.0.0","source":"installed"}`，Connector 进程为新物化二进制）；生产 Server 已收到新运行时列表（`codex`/`dsh`/`antigravity-desktop`/`raccoon`）。端到端验证：通过生产 Server API 创建 Codex 会话 `sess_CQ_9l_lGT3ixUKr2Sm9AHg`（`rti_8nf1Emp3q-H6XQU8`）并发送消息，收到助手回复 `AA_CODEX_OK`，会话状态 `idle`、`error=null`；首次发送因 Codex 账号额度 `usageLimitExceeded` 失败，22:19 重置后成功。手机端真机 UI 验证见 2026-12-19 记录。
- 版本：无接口版本变化，Server / Connector / DSH 插件 / Android 仍为 `3.0.0`。

### 个人自用精简（2026-12-16）

以单人自用为口径做一次删除优先的收口：

- **删除终端/Shell**：Python Server 的 25 条路由与 `TerminalBroker`/`TerminalStreamHub`/ShellTask
  服务、Connector 本地终端/Shell 后端与 relay、Android 早已删除的入口、相关测试与文档一并移除。
- **删除邮件验证码 / 外部 OAuth IdP / tokens-anywhere**：去掉 `/auth/email-code`、
  `/auth/oauth/start|callback|finalize`、`/oauth/userinfo`、Resend 发送器、外部 IdP 服务与
  tokens-anywhere 客户端；保留 mobile/dsh-plugin 两个公开客户端的 PKCE 流程。Android 移除验证码
  绑定 UI 与 API 调用（仍可绑定邮箱）。
- **删除管理员用量统计**：去掉 `/admin/usage/report|live`、`UsageRecorder` 与 `usage_events`/
  hourly 写入；用户模型用量报表、导出、会话明细与历史导入保留。Python/Rust 同步删除。
- **Rust 补齐**：内嵌插件登录页 `GET /`、`GET /login`（`rust/aa-server/web/index.html`），
  去掉 Rust 侧邮件验证码与 tokens-anywhere/userinfo 实现；移除管理员用量路由。
- **仓库清理**：删除根目录 AI Studio React 原型（`src/`、`index.html`、Vite/TS 配置、`DESIGN.md`、
  `package.json`）、空的 `antigravity-bridge/` 与上游 `CHANGELOG.md`；刷新 DSH 插件打包的
  Connector 快照（无终端/Shell）。
- **验证**：Rust 单元 54 passed / PostgreSQL 集成 50 passed；Connector 1440 passed、2 skipped；
  Android 单元测试与 Debug 构建通过；Server 测试分组全量通过（1158 条收集，含 backend-mvp
  219 passed/14 skipped）。Python → Rust 路由对比无缺失方法（3 条 WebSocket 以 `get()` 注册）。

### 3.0 重构进行中：Phase 0 与 Phase 1 基座（2026-12-15）

- **Phase 0 基线**：在一次性 PostgreSQL 测试库跑通 `bench_dashboard_mixed.py`（500 会话 / 10,000 用量 / 8 并发报表 / 30 轮），原始结果见 `docs/performance/refactor-baseline-server.json`，说明见 `docs/performance/refactor-baseline.md`。这是本机测试值，未部署生产，也不代表公网延迟。
- **Server 标题修复（BUG-03 止血）**：新增 `agent_server/core/session_titles.py`，统一空白标题判定；无首条用户消息的会话写入内部 `TITLE_SOURCE_EMPTY` 标记，后续列表读取不再反复查询时间线；`TimelineRepositoryMixin` 在时间线写入事务里直接投影首条用户消息标题，读取路径不再隐式写库。`tests/test_session_inventory.py` 增加对应回归测试。
- **Android 单连接（BUG-06 止血）**：新增进程级 `DashboardConnectionBroker`，`DashboardRealtimeController` 保留原 API 作为句柄；Activity 与 `SessionMonitorService` 共用一条 Dashboard WebSocket，后加入的订阅者按顺序重放最后一次完整快照。新增 `DashboardConnectionBrokerTest`。
- **Server 能力发布（BUG-04 第一步）**：新增 `get_session_capability_projection`，在保留 session revision fence 的前提下，把能力发布中的会话、seq、能力戳 3 次点查合并为 1 条 SQL；`publish_connector_session_capabilities` 在真实 Store 上使用新投影，测试假仓储继续走兼容回退。40 会话回归测试共 123 条 SQL（含 fence 每次 2 次 seq 校验），上限断言 130；后续 Rust 数据面再消除逐会话 fence。
- **Phase 1 契约与纯核心**：新增 `rust/` Cargo workspace：`aa-contract`（线类型、规范化 JSON、SHA-256/域分离哈希、schemars JSON Schema）、`aa-core`（时间线排序/去重/修订号、首条用户消息标题投影、旧版内容哈希）；`aa-contract-gen` 生成 `contracts/v3/` 下 JSON Schema、TypeScript、Kotlin 类型与 manifest；黄金向量在 `contracts/v3/fixtures/timeline-golden.json` 与 Rust 集成测试中校验。`scripts/check-contract-drift.sh` 检查生成物漂移。
- **验证**：Server 定向测试 `test_session_inventory.py` 等 12 项通过；Android `DashboardConnectionBrokerTest`/`DashboardFrameReducerTest` 4 项通过且 Debug 编译通过；Rust `cargo test --workspace` 10 项通过；生成的 TS 通过 `tsc --noEmit`。Rust 工具链为本地安装（未改仓库运行时配置），未做生产部署。

### 3.0 重构进展：Phase 2 数据面 / Phase 3 迁移器与认证 / Phase 4 Connector 本地核心（2026-12-15，续）

- **Phase 2 `aa-server` 数据面切片**（`rust/aa-server`）：新增 Axum + sqlx 服务，兼容 Python 的
  用户 JWT、Connector 访问令牌与 `pbkdf2_sha256` 口令/verifier；实现 `/health/live|ready`、
  `/metrics`、`/connector/auth`、`/connector/ingest`、`/sessions`、`/sessions/{id}/timeline|events|snapshot`、
  `/dashboard/ws`（`delta-v1` snapshot + 增量 revision）与 `/sessions/{id}/ws`。时间线写入按会话
  合并到单事务（advisory lock + `sessions` 行锁），连续分配修订号、写时投影标题和 `latest_item_*`
  摘要，提交后才通过进程内广播唤醒订阅者；`Idempotency-Key` 经 advisory lock +
  `aa_request_idempotency` 重放同键同体响应，同键异体返回 409。新增 expand 迁移
  `rust/aa-server/migrations/0001_v3_expand.sql` 与 `aa-server migrate`（要求 Alembic 基线 `v2_64`；
  启动与 readiness 只校验版本，不在请求路径跑 DDL）。
- **Phase 3 进展与缺口（未完成）**：在数据面之上补了 Rust 侧 Connector WebSocket
  （`/api/v2/connector/ws`，连接注册/互斥、心跳超时、请求响应配对、`runtime.discover` 下发与
  runtime 类型持久化、`runtime.statusChanged` 状态落库），并迁移了设备（connectors）的
  列表/创建/改名/删除/令牌撤销/偏好/设备设置以及 runtime-types 的读取与发现路由；认证侧迁移
  了 setup token、注册/注册门控、资料/头像/邮箱绑定、改密与 Android 扫码登录全流程；项目
  （projects）的列表/创建（同工作区自动复用、重名 409）/改名/置顶/删除与会话元信息改名/
  置顶/归档、批量归档/取消归档/已读与管理接口（实例设置、用户列表/创建/更新/删除、最后
  一个管理员保护、邮箱验证码校验）、公告、设备配对（start/claim/poll）、任务（tasks）、
  会话 Runtime 消息/打断/steer 转发、Runtime 实例（runtimes）CRUD、项目/设备会话分页与
  归档全部、会话分享创建/公开读取（不含附件下载）与 Connector 偏好/协议能力通知入库也已
  迁移；并迁移了子智能体列表、runtime 只读状态/能力占位响应、会话 runtime
  commands/notices/交互响应与会话 sync；会话消息队列（读写/增删改/重排/重试/send-now、busy
  时入队与后台调度器：idle 后自动发队首、打断、失败标记、stale sweep、30s 轮询单进程）与用量
  设置（settings/display/group/channel/price）与会话 Goal 控制（读取/执行/幂等重放/操作回执）
  也已迁移；设备指标/电源/应用列表与启动转发（metrics、power 的 state/inhibit/display/profile、
  apps 列表与启动，按 Connector 错误码映射 404/409/422/501/502）同样已迁移；会话规划
  （`GET/POST /sessions/{id}/planning`、操作回执刷新、计划文档列表/单版本/markdown 下载与
  实时 `session.capabilities` 动作能力校验，未含附件与 planning_creations）也已迁移；管理员
  实例诊断 `GET /admin/service`（版本、schema、实例 ID、启动时间、uptime、入口来源）与已移除
  旧目录路由的 410 占位（`/agents/{runtime}/{model,permission}-catalog`）同样已迁移；
  Runtime 实例的 `capabilities`、`catalogs/model|permission`、`commands` 读取子路由（含
  `ensure_active_running` 自动 `runtime.start` 与 404/409/503/502 错误映射）也已迁移；
  Runtime 启停（`PUT active`、`DELETE config` 前置的 `runtime.start`/`runtime.stop`、运行中会话
  结算回 idle、活动运行清理与事件发布）同样已迁移；Runtime config 的 JSON Schema 校验
  （422 `invalid_runtime_config` 含 issues）、`runtime.validateConfig` 往返与 `writeOnly` 敏感字段
  的响应脱敏/保存保留也已迁移。剩余 76 个方法与 68 条路径的逐条清单见
  `docs/performance/phase3-remaining-checklist.md`。Connector 用量上报
  `POST /connector/usage`（报文校验、时区峰值计费、幂等去重、channel/group 自动建档与删除后丢弃）
  也已迁移；用量报表/导出/导入与首次定价的历史回填仍未迁移。会话级 Runtime 读取
  （`runtime/state` 实时 `session.state` 与落库、`runtime/capabilities` 实时查询、
  `runtime/catalogs/model|permission` 与 `runtime/selections` 能力校验/转发）也已迁移；
  OAuth 元数据 `/.well-known/oauth-authorization-server` 与已移除的
  `GET /connectors/{id}/protocol/capabilities` 410 占位也已迁移；`/runtime-workflows` 的
  会话动作（configuration 读写、tree、position、close、agent.operate 能力映射、recover）
  也已迁移（preparations/creations 工作流仍缺）；会话创建 `POST /sessions` 与
  `/sessions/create-and-start`（项目绑定、`/goal`/`/plan` 意图解析、goal/planning 创建预留、
  `session.create` 转发与 active run 跟踪，未含内联附件与 runtimeOptions）也已迁移。
  第一方 OAuth 授权码流程（`GET/POST /oauth/authorize`、`POST /oauth/token`，仅
  mobile/dsh-plugin 两个公开客户端；`agentary-desktop` 已删除）也已迁移。
  用量报表/会话明细/导出（`/usage/report|session|export`）与用量导入
  `/usage/import/{format}`（首次定价历史回填、历史版本定价）已迁移；用量报表缓存/预热已接入。
  文件与附件整组 17 条（会话附件上传/下载/open/thumb、本地签名 URL、公开分享附件、
  Connector 附件内容、`/connectors/{id}/fs/*` 预览令牌与 transfer 中继）也已迁移：Rust 新增
  本地 blob 存储（`files.rs`）、WebP 缩略图（`thumbnails.rs`）、内存 transfer 中继
  （`fs_transfers.rs`）与 `routes/connector_files.rs`（仅 local 后端、无多段 Range）。
  runtime-workflows 剩余 5 条（`/preparations`、`/creations`、`GET /{kind}/{identifier}`、
  `/responses`、`/cancel`，含附件落盘与预留拒绝）同样已迁移（`repo/runtime_workflows.rs`）。
  **个人自用精简（2026-12-16）**：按“删除优先”删除终端/Shell 25 条（Python Server、Connector
  本地终端/Shell 与 redis 状态）、邮件验证码/外部 OAuth IdP 4 条、tokens-anywhere/userinfo、
  管理员用量 `/admin/usage/*` 与 `UsageRecorder`、根目录 React 前端原型和上游 `CHANGELOG.md`；
  Rust 侧同步移除对应的无用实现并内嵌登录页（`GET /`、`GET /login`）。按最新代码核对，
  Python 与 Rust 的 API 方法/路径已无缺口（WebSocket 在 Rust 以 `get()` 注册）。验证基线：
  Rust 单元 54 passed、PostgreSQL 集成 50 passed；Connector 1440 passed/2 skipped；Android
  单元测试与 Debug 构建通过；Server 测试按文件分组全量通过。
  剩余不能直接删 Python/Redis 的收尾：Alembic 迁移器替换（Rust 要求 `v2_64` 基线）、Redis
  退场（Python 队列租约/即时唤醒/实时广播仍在用）、Connector Python worker（Phase 4/6）。
- **Phase 4 `aa-connector` 本地核心切片**（`rust/aa-connector`）：SQLite WAL `state.db` 与事务
  检查点；旧四文件（settings/account/bindings/connector.json 及 connector-state/kv）先备份后
  单事务导入、坏 JSON 不改库；持久发件箱支持幂等键、字节预算背压、租约过期回收与
  ack+checkpoint 同事务；DSH/小浣熊 JSONL 用量流式扫描（文件指纹跳过、ack 后推进
  acknowledged），黄金记录与 Python 实现逐字段一致，65,500 行扫描 seen/inserted 均 65,500
  （2.384 s，最大 RSS 47,372 KiB，本机 debug 测试）；runtime 适配器 supervisor 支持行分隔 JSON
  协议、独立进程、崩溃隔离与指数退避重启；`aa-connector` / `anywhere-cli` CLI 提供
  `status`、`migrate-state`、`scan-usage`、`supervise`、`config`。
- **Phase 4 缺口（未完成）**：认证 WebSocket 传输/心跳/重连/RPC 分发、本机文件/终端/指标/电源
  操作、Codex/DSH/Antigravity/小浣熊 解析器与 zstd/tar、`anywhere-cli start/pair/configure/rpc`
  兼容命令。
- **验证**：`cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings` 通过；
  `cargo test --workspace -j 1`（一次性 PostgreSQL 17，`aa_rust_test`）共 **61 passed, 1 ignored**
  （含 5 项 PostgreSQL 集成测试：迁移幂等、事务标题投影、16 并发修订号连续、HTTP 幂等与 409、
  Dashboard delta + Session WebSocket 实时推送）；`scripts/check-contract-drift.sh` 通过。
  记录见 `rust/README.md` 与 `docs/performance/refactor-phase2-4.md`。未部署生产服务。

### 3.0 重构进展：Phase 5 离线发件箱 / Phase 6 插件事务与二进制管理（2026-12-15，续）

- **Phase 5 Android 持久离线发件箱（切片）**：新增 `feature/outbox`（SQLite `aa_outbox.db`）：
  按账户作用域隔离，`(scope, kind, idempotency_key)` 去重，租约领取、指数退避重试、
  永久失败标记、按会话撤销删除与有界 tombstone；页面直接发送/steer 瞬时失败入队并显示
  pending、清空草稿，打开会话时从发件箱回填进程死亡前待发消息；App 启动/网络恢复按账户
  flush；通知批准/回复 Receiver 复用同一发件箱与 `OutboxDispatcher`，批准使用
  `noticeId:actionId` 稳定键，与页面 `respondNotice` 清理共享幂等记录；403/404 撤销会话时
  清除待发动作并拒绝迟到入队；退出登录清理该账户待发队列。验证：新增 13 项单测，
  Android `testDebugUnitTest` **292 passed**、`assembleDebug` 通过。
- **Phase 5 缺口（未完成）**：2026-12-15 新增进程级 `SessionRealtimeBroker` +
  `SessionRealtimeRunner`：同一 `(server,authSession,clientId,sessionId)` 的多消费者共享一条
  会话 WS，后加入订阅者按游标重放、缺口触发快照、账号切换隔离、引用计数管理关闭；但协议仍是
  v2（每连接一个会话），未实现 v3 多路复用握手与跨会话单 WS；`CacheManager` 已补全
  `session-state`（会话热缓存/Markdown 缓存/tombstone/乐观消息）与 `outbox` 的账户清理并统一切到
  IO 线程；未接入 Room（仍用内置 SQLiteOpenHelper，tombstone 未全面持久化）；`SessionMonitorService`
  的会话级后台订阅尚未接到共享层；离线发件箱暂不覆盖 queue/interrupt 与未上传附件；未做
  Compose 拆分、Macrobenchmark/Baseline Profile、真机前后台/杀进程/飞行模式/低电量与 v2/v3
  兼容矩阵验收。验证：Android 单元测试 306 passed，`assembleDebug` 通过；详见
  `docs/performance/refactor-phase2-4.md` 的「Phase 5 续」一节。
- **Phase 6 插件切片**：新增 `connector/binary.ts`：清单校验（平台、相对路径安全、SHA-256、
  大小、版本/契约）、按版本目录暂存复制 + fsync/chmod + 二次校验 + rename 原子安装、
  `current.json`/`previous.json` 指针与校验后回滚、同 major+minor≤1+同契约兼容检查；新增
  `storage/transaction.ts`：多文件状态事务写前备份 + intent journal，中途失败立即回滚，
  manager 启动时恢复中断事务；退出登录/切换服务器在同一事务删除 `account.json` 并写新
  `settings.json`；新增脱敏 gzip 诊断包导出（递归脱敏 token/密码/邮箱/Bearer/URL 凭据、
  状态文件只记存在与大小、日志截断），增加 Host RPC `exportDiagnostics` 与设置页
  “导出诊断包”按钮。`aa-connector version` 新增契约版本探针。验证：插件三套 typecheck、
  `tsdown` 构建、`check-build`、`test-locale`、依赖去重检查通过；插件单测 **23 passed**
  （新增 10 项二进制/事务/诊断测试）；Rust fmt/clippy/test（61 passed, 1 ignored）与契约漂移
  检查通过。
- **Phase 6 缺口（未完成）**：Rust `aa-connector` 仍缺认证 WebSocket/RPC/本机操作与
  Codex/Claude/Antigravity 解析器，插件仍用 `uv` + Python 物化启动，未切换到已安装 Rust
  二进制；未提供跨平台预编译二进制与打包流水线；未接入 WASM 核心；未做同步队列 v3/统一
  `state.db` 切换及真实 DSH GUI 登录—启动—同步—诊断、升级/磁盘满/断网端到端验收。
- 验证记录见 `docs/performance/refactor-phase2-4.md` 的「Phase 5–6 本轮验证记录」一节。未部署生产服务。

### 3.0 重构进展：Phase 6 Rust Connector 传输/控制切换与二进制下载回滚（2026-12-15，续）

- **Rust `aa-connector` 传输与控制面**：新增 `transport.rs`（`POST /api/v2/connector/auth` →
  Bearer WebSocket `/api/v2/connector/ws`，心跳、JSON-RPC 请求/响应、设备设置应用、认证关闭码
  与重连）和 `control.rs`（stdio `connector.ready` v2 / `stdio-json-v1`，`getState/getPaths/
  getConfig/saveConfig/acquireOwnership/start/stop/restart/readLogs/events/shutdown`，状态事件、
  runtime 租约与持久日志）；CLI 新增 `start` / `rpc`，crate 版本 2.6.0、控制契约 1。
- **DSH 插件切换**：`SourceConnector` 默认改由 `aa-connector rpc` 启动并通过 stdio JSON 控制，
  移除 uv 解析、Python 项目物化和 MeshCall 控制通道；二进制准备支持随包/已安装/远端清单下载，
  安装前校验大小与 SHA-256，版本目录原子发布并保留 `previous.json` 回滚；新增 Host RPC
  `rollbackConnectorBinary` 与设置页回滚入口/二进制版本展示；构建脚本打包 Rust 二进制并校验
  SHA-256，不再复制 Python 源码。
- **验证**：Rust `fmt`/`clippy -D warnings`/`cargo test --workspace`（**63 passed, 1 ignored**，
  新增 2 项 mock Server 全链路集成测试）；插件三套 typecheck、`tsdown`、`check-build`、
  `check-client`、`test-locale`、依赖去重检查与 **31 项单测**通过（新增下载/回滚、stdio 控制、
  真实打包二进制驱动测试）。
- **Phase 6 剩余缺口**：Rust 尚未原生迁移 DSH/Codex/Claude/Antigravity 运行时适配器及
  session/local RPC；本轮改为受管的 Python runtime worker（`connector/connector/worker.py`，
  行分隔 JSON over stdio）：Rust 负责认证 WebSocket、心跳与设备设置，其余 RPC 转发给 worker，
  `runtime.discover` 返回真实 runtime 列表并恢复 DSH 同步链路；插件在启动 Connector 时把
  worker 解释器/源码路径写进 `connector.json` 的 `worker` 字段，构建时把 Python 源码复制到
  `lib/bundled-connector/`。配对/代理、跨平台预编译/CDN 清单、真实 DSH GUI 端到端与故障演练
  仍未完成。记录见 `docs/performance/refactor-phase6.md`。未部署生产服务。

### 3.0 重构进展：运行时裁剪为 codex/dsh/agy/小浣熊（2026-12-15）

用户只用 dsh / codex / agy（antigravity）/ 小浣熊，其余运行时整体删除（三端同步）：

- **Connector**：删除 `runtimes/claude/`、`acp/profiles/{pi,hermes,opencode,codebuddy,mimo,minimax,commandcode,antigravity_desktop}/`、
  `default_runtime_providers` 仅保留 Codex/Dsh/Antigravity/Raccoon、能力已知 runtime 集合同步收缩、
  `anywhere-cli` 移除 `prepare-pi`；`goals/service.py` 删除 Claude 专属分支；不再声明
  `claude-agent-sdk` 依赖。
- **Server（Python）**：删除 `infra/runtimes/claude` SDK 驱动；`KNOWN_RUNTIME_TYPES` 与
  `_PROTOCOL_1_RUNTIME_NAMES`/`LegacyRuntimeName` 收缩为 codex/acp/dsh（antigravity/raccoon 仍按
  runtime-control 动态发现）；OAuth 第一方客户端删除 `agentary-desktop`，登录页只接受
  plugin/mobile 授权链接。
- **Android**：删除 Claude/Pi 运行时标签、图标、权限模式与配置字段、错误码资源；设备排序
  改为 codex/dsh/antigravity/raccoon；`RuntimeErrorTextTest`/`DeviceRuntimeTypesTest` 改用保留 runtime。
- **Rust `aa-server`**：legacy agents 目录 410 路由仅接受 codex/acp/dsh；测试同步。
- **原型/契约/文档**：`src/` 原型运行时类型与种子数据同步；`contracts/runtime-errors` 删除
  `pi_*` 与 `claude_resume_no_response` 并重新生成 Android 资源；删除 `docs/api/pi-native-history.md`、
  `antigravity-bridge/`；README 三份同步运行时列表。`antigravity-desktop` 与 `claude` 不再受支持。（2026-12-18 已改为 `antigravity-desktop` 桌面桥接，见上方记录。）
- **验证**：Connector `uv run pytest -q` 1455 passed / 2 skipped；Android
  `:app:testDebugUnitTest --offline` 306 passed；Server 定向测试 `test_runtime_identity.py`、
  `test_session_runtime_identity.py`、`test_runtime_instance_routing.py`、`test_session_archiving.py`、
  `test_connector_lifecycle.py`、`test_backend_mvp.py` 332 passed / 14 skipped，`test_auth.py -k oauth`
  13 passed。未部署生产服务。

### 子智能体入口与运行时图标（2.7.1，仅 Android）

- **子智能体入口从顶栏挪到主对话上方**：顶栏不再有「子智能体」图标按钮；进入一个对话后，
  标题栏与消息流之间多一行 `SessionSubagentEntry`（图标 + `N 个子智能体` + 箭头），
  只有该对话确实拥有子智能体时才出现。数量在进入对话时读一次
  `GET /sessions/{id}/subagents`（原来点开抽屉才读），因此没有子智能体就不占位；
  消息流顶部留白与 Toast 位置随之加一行高度。
- **首页不再出现子代理行**：这是上一轮 Connector 父链接上报的配套验证——`sessions.kind`
  已经由 Server 过滤，但运行中的 Connector 还是旧快照（`connector-source/c206951da880daf5`，
  `list_sessions` 对已绑定行直接 `continue`），Antigravity 的子对话因此仍以
  `kind=chat`、标题 `子代理 · research` 出现在首页。仓库里的 `connector/` 源码早已修好，
  这轮把 `dsh-plugin/lib/bundled-connector` 按 `connector/` 重新打包（`node scripts/bundle-connector.ts`）。
- **Antigravity 与小浣熊有了自己的图标**：新增 `ic_session_agent_antigravity.xml`
  （A 形折线 + 弱化基线，与 `src/components/AgentGlyph.tsx` 一致）和
  `ic_session_agent_raccoon.xml`（带耳、眼罩双目的浣熊头，纯线条几何）。`SessionAgentIcon`
  新增 `antigravity`/`antigravitydesktop`/`agy` 与 `raccoon`/`sensetime` 映射，
  两者不再落到通用 `Lucide.Bot`。
- 版本：Android `2.7.1`（versionCode 20）；Server / Connector / DSH 插件版本不变（无接口与协议改动）。
- 验证：Android `assembleDebug`、`testDebugUnitTest`、`compileDebugAndroidTestKotlin` 通过；
  两个矢量图渲染核对过 16dp 下的可辨识度；Connector 相关定向测试 80 项、DSH 插件 13 项单测与
  host/scripts typecheck 通过。APK 在 `dist/agentary-2.7.1-subagent-entry-icons-debug.apk`，未装真机。
- **还需要重新加载 Connector**：插件「重新加载 Connector」或重启 DSH 之后，新快照才会被物化；
  届时 Connector 会在下一次清单扫描里发现父链接并把那 4 行改成 `kind=subagent`，
  首页就不再显示 `子代理 · research`。**存量行不会自动回正**：需要父对话在
  `conversation_summaries` 里仍带 `parent_conversation_id`，扫描到才会补链接。

### 接管字段删除、子智能体续聊与用量报表（2.7.0，2026-12-12）

- **`takeover` 整体删除**（`v2_64` 丢掉 `sessions.takeover`）：会话一律可控，没有"先接管"这一步。Server、契约、文档与 Android 同步删除，`POST/DELETE /sessions/{id}/takeover` 不再存在。旧 APK 读不到该字段会判为未接管并去调已删除的接口，**先装新 APK 再升 Server**。
- **子智能体不再写 `archived`**：`kind` 是唯一判据。来源状态为 `archived` 不会归档子智能体，批量归档与整设备归档跳过它们，对单个子智能体 id 的归档返回 404；`v2_64` 把存量行回正。
- **可续聊的子智能体**：DSH 目录里 `mode = continuable` 的子智能体可以继续对话。插件走 DSH 自己的控制面 `ctx.subagents.prompt`，并让同步流转发子智能体的实时增量；Server 不加接口，App 走普通发送路径。Connector 侧补上了 ACP 原生行与已绑定行的父链接上报（上一轮 `_publish_native_inventory` 发的是手写 metadata，链接被丢掉）。
- **用量**：删除思考强度维度（列、榜单、筛选、导出、采集器、插件与 App）；`dayHours` 之外新增 `dayOnly`（按天粒度、没有小时的历史），30 天视图多一行"全天"；"今天"改为 24 小时柱状条；30 天热力图滚动时副标题显示可见日期范围。报表缓存键改按解析后的时区归一，Server 后台预热默认报表（`AGENT_SERVER_USAGE_REPORT_WARM_SECONDS`，默认 240，0 关闭），并启用 GZip。
- **DSH 插件**：清单阶段对每个已发布父会话扫一次子智能体目录；新增「重新加载 Connector」按钮（停 → 丢弃已物化快照 → 按新 digest 重新物化 → 启动），不用重启 DSH。
- **Server 杂项**：迁移分类改为比对 SQLAlchemy 元数据，新增迁移不必再改分类器；删掉已删除 Web 控制台留下的静态兜底路由（未知路径一律 404）；`test_v2_42` 不再跨越不可逆的 v2_52/v2_58 降级；删除引用已删契约的 `connector/tests/test_dsh_contracts.py`。
- 版本：Server `2.7.0`、schema `2.64`（`v2_64`）、Connector `2.6.0`、DSH 插件 `2.5.0`、Android `2.7.0`（versionCode 19）。
- 验证：Server 全量 `pytest` 通过（改动前有 12 项失败）；Connector 1679 通过 / 2 跳过（含新增的父链接测试 2 项）；DSH 插件三套 typecheck、13 项单测、`tsdown` 构建与 `check-build` 通过；Android `assembleDebug`、`testDebugUnitTest`、`compileDebugAndroidTestKotlin` 通过。APK 在 `dist/agentary-2.7.0-usage-subagents-debug.apk`，未装真机。
- 部署状态（2026-12-12 15:05）：生产库已备份到 VM `~/aa-before-2.7.0-20261212-070100.dump`（50 MB），`v2_64` 已执行；Server 已按 `--prod` 重建并重启，`/api/v2/health` 返回 `2.7.0`，`ready` 为 200、schema `2.64`。带鉴权的 90 天报表返回 `dayOnly`（46 天），榜单与筛选项已无 `efforts`，会话不再带 `takeover`。APK 已安装到手机。**还需要重启一次 DSH**：插件 Host 侧改动（子智能体续聊、重新加载按钮）只有重启才生效；`dsh-plugin/lib/bundled-connector` 仍是旧的 Connector 源码。
- 遗留：仓库里有四个一次性补丁脚本没删（运行时的保护机制拦住了删除）：`server/_tmp_patch_agent_server.py`、`android/.takeover_patch.py`、`dsh-plugin/scripts/_apply-p1-p5.mjs`、`dsh-plugin/scripts/_apply_copy.mjs`，可以直接删。

### 热力图周期、思考强度与子智能体切换（2.6.0，2026-12-12）

- **热力图按周期换视图**（DSH 插件与 Android 同一套规则）：今天不显示热力图；7 天保持「工作日 × 小时」；30 天改为「每列一天 × 7 个时段」（0–6、6–9、9–12、12–15、15–18、18–21、21–24）；新增 90 天，一格一天、每列一周（周一开头）；全部/自定义也走日历视图。所有视图都能左右拖动，行标签固定，格子最小 14dp/px。
- **90 天周期**：`/usage/report` 与 `/usage/export` 的 `period` 新增 `90d`（今天及之前 89 天）；报表新增 `dayHours`（日期 × 小时），供 30 天时段热力图使用。
- **用量区分思考强度**：用量记录新增可选 `effort`（1–64 字符，原生值小写）；报表新增 `efforts` 榜与筛选维度；Connector 从 DSH `request/header` 的 `reasoningEffort` 和 Codex `turn_context` 的 `effort` 逐事件读取，读不到就留空（小浣熊、Antigravity 当前日志没有逐事件强度，保持为空，不猜）。价目与费用计算不变；思考强度不影响价格。
- **子智能体不再进对话列表**：Server 的 `sessions` 新增 `kind`（`chat|subagent`）与 `parent_external_session_id`，迁移 `v2_63` 回填存量 `source_state_reason='subagent'` 的行；所有会话列表、项目会话、Dashboard 与历史快照一律排除子智能体。`SessionView` 新增 `kind`、`parentSessionId`；新接口 `GET /api/v2/sessions/{id}/subagents`。
- **对话内切换子智能体**：App 会话详情顶栏新增「子智能体」按钮（数量），点开底部抽屉列出子对话并可直接切换；子智能体会话只读，顶部提供「父对话」返回。Antigravity 的原生清单把 `_meta.aa.parentSessionId` 转成 metadata 上报；DSH 插件同步流把父会话的子智能体作为只读会话发布。
- 版本：Server `2.6.0`、schema `2.63`（`v2_62` 加 `effort` 列，`v2_63` 加会话两列）、Connector `2.5.0`、DSH 插件 `2.4.0`、Android `2.6.0`（versionCode 18）。
- 部署状态（2026-12-12 08:20）：生产库已备份到 VM `~/aa-before-2.6.0-20261212-000537.dump`（46 MB），`v2_62`/`v2_63` 已执行；Server 已按 `--prod` 重建并重启，`/api/v2/health` 返回 `2.6.0`，`ready` 为 200、schema `2.63`。`/usage/report?period=90d` 已返回 `dayHours`，`efforts` 榜已出现真实数据（`high`）。APK 在 `dist/agentary-2.6.0-heatmap-subagents-debug.apk`，未安装到真机（adb 设备未授权）。
- **还需要重启一次 DSH**：插件 Host 侧（DSH 子智能体发布、清单指纹带上父链接）只有在 DSH 启动时才会重新物化 Connector 快照。已在 08:06 随 DSH 重启生效的是思考强度采集；在那之后改的"清单指纹包含父链接"必须再重启一次才会重发存量 Antigravity 子代理行，届时它们才会变成 `kind=subagent` 并挂上父对话。热力图与 App 侧不受影响。
- 验证：Server 相关测试（用量报表 3 项、子智能体清单 1 项、迁移 127 项、会话/架构 223 项）通过；`test_backend_mvp.py` 的 5 项失败已确认与本次改动无关（回退 `connector_notifications.py` 后同样失败，是 `/agents/*/modes` 等旧接口断言）；Connector 用量测试 23 项通过；DSH 插件 typecheck、build、`check-build`（含客户端真实渲染）通过；Android `assembleDebug`、`testDebugUnitTest` 通过。已知：`tests/test_database_migrations.py::test_v2_42_replaces_dashboard_tables_with_usage_events` 仍因仓库已删除的 `runtime_channel_sync` 降级链失败，与本轮改动无关；`test_backend_mvp.py` 有 5 项旧接口断言失败（`/agents/*/modes` 仍返回 200），同样是既有状态。

### 子代理展示、小浣熊思考强度与用量实时性（2026-12-11）

- **Antigravity 子代理不再当独立对话**：桌面 `conversation_summaries` 里 `nesting_depth > 0`
  的子对话会在同步时标记为归档，不再出现在活跃对话列表；父对话时间线的 `invoke_subagent`
  改为 Agent 调用条目，按同一步分组显示角色与状态。子代理消耗的 token 仍照常计入用量。
- **小浣熊思考强度可选**：新建会话的模型目录读取 `raccoonThinkingModels.<model>.display_levels`
  （`can_disable` 时补「关闭」），每个模型只显示自己支持的档位；选择随每次
  `session/prompt` 的 `_meta.raccoon_thinking_level` 下发，会话内仍不能换模型。
- **用量近实时**：Connector 的用量扫描间隔由 1 小时改为 60 秒；Android「用量」页每 60 秒
  自动刷新，DSH 插件的今日用量本来就是 60 秒轮询。Antigravity 正在写入的 transcript
  会在下一轮扫描进入报表。

验证：Connector 相关定向测试 74 项通过；Android `assembleDebug`、`testDebugUnitTest`
通过，APK 在 `dist/agentary-2.5.1-subagent-usage-debug.apk`。尚未重启 DSH / Antigravity，
也未安装 APK，因此线上行为要等重启和安装后才生效。

### 移动工作台：任务卡、Now、收件箱与语音（2.5.0）

手机从「会话列表」升级成离机工作队列，新增四块能力：

- **现在（Now）**：首页顶部汇总在跑 / 等你 / 失败三类会话，直接打开最需要处理的一条；「收件箱」集中看待审批、失败和运行中的会话。不新增底部 tab，仍从首页进入。
- **可操作通知**：等待审批的通知带「批准」按钮（锁屏状态直接拒绝，必须解锁），所有等待输入的通知支持 RemoteInput 快捷回复；回复走现有 `/sessions/{id}/runtime/messages`，批准走现有 `RuntimeNotice` 响应接口，不新增权限旁路。
- **任务卡（Tasks）**：Server 新增 `tasks` / `task_sessions`（`v2_61`，schema `2.61`），任务只是元数据和会话链接，不改变 Connector/Runtime 协议；手机端可创建任务、从任务启动新会话、重试、标记完成。任务正文 20k 字符上限，删除任务不删除会话。
- **语音与播报**：会话输入框加按住说话（系统 `SpeechRecognizer`，先转写再发送），会话顶栏加「朗读最新回复」（系统 TTS）；不引入云 STT/TTS，不上传音频。
- **每日晨报**：本机 8:00 的本地通知，读取当前账号的活跃会话并汇总「在跑 / 等你 / 失败」；无账号或关闭通知时不发。

版本：Server / Android `2.5.0`（Android versionCode 16），Connector 不变。新增 `docs/api/tasks.md`；PROJECT.md 此节之前的性能优化仍按 2.4.2 记录。

验证：Server 任务 API 定向 22 项通过，`v2_61` 在一次性 PostgreSQL 上执行并跑通任务 CRUD；Android `testDebugUnitTest`、`assembleDebug`、`compileDebugAndroidTestKotlin` 通过。真机未安装（adb 设备未授权），晨报/通知快捷操作/语音只做了编译和单测层面的验证。

部署状态（2026-12-11 12:00）：生产库已备份到 `~/aa-before-2.5.0-20261211-035833.dump`（40 MB），已执行 `v2_61` 迁移并重启应用容器；`/api/v2/health` 返回 `2.5.0`，`ready` 为 200、schema `2.61`，`tasks` / `task_sessions` 已建，`/api/v2/tasks` 未带 token 返回 401。Android `2.5.0` Debug APK 已构建（`dist/agentary-2.5.0-workbench-debug.apk`），待安装。

### 监听通知不再固定（2.5.1，仅 Android）

- 后台监听仍由前台服务 `SessionMonitorService` 保持 WebSocket（Android 不允许无通知的前台服务，也不允许应用创建被屏蔽的通知渠道）。监听状态改用独立的 `session_monitor_v2` 渠道：最低优先级、静音、无时间戳、可划掉，不再固定常驻。
- 设置 →「会话通知」下方新增「隐藏常驻通知」，点击跳到该渠道的系统设置页；关闭「会话监听」后通知栏不再出现这条通知，服务照常运行，真正的会话消息通知走 `session_updates` 渠道，不受影响。
- 旧版 `session_monitor` 渠道会被删除，避免沿用旧的可见级别。
- 版本：Android `2.5.1`（versionCode 17）；Server / Connector 不变。
- 验证：`assembleDebug`、`testDebugUnitTest`、`compileDebugAndroidTestKotlin` 通过；真机未安装（adb 设备未授权）。


### Android、Connector 和 Server 性能优化（2.4.2）

- **Android**：按普通应用堆和低内存标志分档；高档最多缓存 28 个只读会话快照（32 MiB 预算）和 1,024 份已完成 Markdown 解析结果（12 MiB 预算）。内存压力下缩容或清理，流式内容仍即时解析，缓存不保留旧权限。320 条已完成消息重挂 4 次的测试中，解析次数从 1,280 降到 320；未测真机耗时。
- **Connector**：用量扫描复用写队列连接，大日志去重按需外溢到临时 SQLite，按文件提交记录和游标。归档库存跳过 rollout 和历史 SQLite 探测；事件运行时的周期刷新与断线恢复分开。合成基准（原 `connector/scripts/CONNECTOR_SCAN_BENCHMARKS.md`，已随 Python 目录删除）中 65,500 条用量输出完全一致，进程峰值 RSS 约 195 → 42 MiB，冷扫 5.63 → 6.56 秒；1,000 条库存的文件签名读取 3,000 → 1,000 次。
- **Server**：新版 App 协商 [Dashboard 增量](docs/api/realtime.md#dashboard-wire-modes)，已持久化的时间线更新按会话 ID 查询并推送。首连、撤权及无法确认范围的变更仍走权威快照；旧端不变。同条件用量报表并发合并，每个 Store 最多同时做两个报表聚合，写入后失效。
- **本地混合压测**：PostgreSQL 17 容器限 2 CPU / 1 GiB，500 个会话、1 万条用量、每轮 8 个同条件报表请求，与历史读、时间线写、Dashboard 投影并发，共 30 轮。恢复后正反顺序各跑一遍：SQL 2,100 → 540 条，Dashboard 载荷约 11.84 MB → 27.5 kB，Dashboard P95 122–145 → 4.7–5.3 ms，写入 P95 140–170 → 21–24 ms，报表 P95 203–205 → 43–54 ms。历史读取 P95 未稳定改善。这是本地合成基准（原 `server/scripts/bench_dashboard_mixed.py`，已随 Python 目录删除），不含公网和生产负载；仅可用一次性测试库运行。
- **验证与发布**：恢复后 Android 单测 278、Connector 定向 119、Server 定向 57 项通过，Debug 和仪器测试 APK 均构建成功。三端版本 `2.4.2`（Android versionCode 15），本轮无数据库迁移。未部署、未安装；真机及东京 VM 未做性能测量。建议先更新 Server，再更新 Android；工作机另更新 Connector。
- **部署状态（2026-12-11）**：Server 已同步并只重启应用容器，公网 `/health/live` 返回 `2.4.2`、`ready` 为 200（schema `2.61`）；本机 DSH 的 Connector 已切到 `2.4.2`（materialized `affbd5522bf08df1`），Redis presence `ready:true`。Android `2.4.2` APK 已构建，待安装。Server 回滚源码在 VM `~/aa-server-rollback-2.4.2`（仅应用源码，不含数据库）。

### Android 首屏与后台同步（2.4.1）

- 对话优先读取[只读历史快照](docs/api/session-history-snapshot.md)，无需等待工作机的通知、能力或计划。后续按现有游标补差；发送和审批仍需当前权限与运行状态。旧客户端默认快照不变，旧服务器仍可配合新版客户端，但不会获得新的服务端首屏提速。
- 首页并行读本地快照、活跃列表和实时连接，不等待归档。首页与近期对话仅持久化有界的只读展示数据，按服务器和账号隔离，使用 Android Keystore 加密、不随系统备份；登出或切换账号清理，发现会话撤权时不再显示该会话缓存。
- 用量缓存按筛选和时区隔离；设备 Agent、指标、设置和电源按区加载，电源变更提交前重新核对实时状态。
- Server 与 Android 版本同为 `2.4.1`（Android versionCode 14）；无数据库迁移，Connector 不需要升级。先更新 Server，再安装新版 App，可获得全部改进。

### 商汤小浣熊接入（2026-12-10）

小浣熊桌面版自带一个独立的标准 ACP 运行时
（`/opt/商汤小浣熊/resources/box-agent-runtime/bin/box-agent-acp`，`manifest.json` 里
`mode: standalone`），Electron 主进程也只是 spawn 它。AA 直接当 ACP 客户端驱动它，
**不需要桌面常驻、不需要桥接插件、不接触任何 token**：运行时自己读
`BOX_AGENT_HOME/config` 里的登录态、自己请求自己的服务，AA 只收发 ACP JSON。

- **新 runtime `raccoon`**（显示名「商汤小浣熊」），源码在
  `connector/connector/runtimes/acp/profiles/raccoon/`。和其他 ACP profile 一样只是
  一个 definition，不用改 runtime 模块。
- **只需要一个环境变量**：`BOX_AGENT_HOME`，默认
  `~/.config/office-raccoon/agent`。运行时从它推导 `config/config.yaml`。
- **不能传任何命令行参数**：二进制对 `--version` / `--check` 一律返回
  `Unsupported ACP runtime argument` 且 exit 1，所以 profile 故意不声明
  `check` / `version`，可用性由 ACP 握手本身证明。
- **能力**：`session/new`、`session/prompt`、`resume`、`loadSession`、图片输入可用；
  不能中途中断，没有审批转发，模型只能在 `session/new` 时决定（App 在新建会话时选择，
  见下一节）。
- **用量**：Connector 扫 `agent/sessions/*/session.jsonl`，取 `assistant/message` 里的
  `usage.prompt_tokens` / `completion_tokens`，模型名取自同轮的 `request/header`。
  小浣熊**不报缓存拆分**，`cacheReadTokens` 留空而不是猜。手机「用量」页和 DSH 插件
  都能看到 `raccoon` 这个工具。

### 小浣熊模型选择（2026-12-11）

小浣熊只在 `session/new` 接受模型：`_meta.llm_binding` 里带 `profileId` /
`profileRevision` / `model`，运行时据此用桌面端冻结的档案找登录态和端点。它不发
`configOptions`，也不实现 `session/set_config_option`，所以之前 App 新建会话时既没有
「模型」一行，也拿不到模型列表。

- **模型目录来自本机档案**：`$BOX_AGENT_HOME/config/model-profiles.json` 里最新冻结的
  profile 的 `raccoonThinkingModels` + `defaultModel`。只读模型名和 profile 身份，
  **不读 token、不请求模型 API**。
- **能力**：`raccoon` 声明 runtime 能力 `catalog.model`；新建会话的模型行由工作区准备
  返回的 catalog 填充，模型名就是运行时自己的 id（如 `sn-qwen4-max`）。
- **创建时生效**：若所选模型与准备阶段打开的会话默认模型不同，Connector 在同一个 ACP
  进程里先关掉准备会话、再带 `_meta.llm_binding` 重新 `session/new`，然后才提交首条
  消息；绑定行里的 `agentSessionId` 同步换成新会话。
- **会话内不能换模型**：配置更新会返回 `model_locked`，提示新建会话；不会只改显示、
  实际仍用旧模型。
- **生效前提**：桌面端至少登录并同步过一次模型档案（`model-profiles.json` 存在，且
  不是空的）；文件缺失时仍可新建会话，只是没有模型可选。改动在 Connector 里，需重启
  DSH 让插件重新打包 Connector 快照（同上一节）。

**已知限制**：`config/auth.json` 里只有 `access_token`，没有 refresh_token，
JWT 到期（本机为 2026-12-31）后必须重开桌面端重新登录，AA 这边无法续期。

**部署状态（2026-12-10）**：Server 已同步到 VM 并重启（`schemaVersion 2.60`），
`/api/v2/connector/usage` 实测接受 `raccoon` 记录（`inserted:1`）。

**必须重启 DSH 才生效**：插件只在启动时把 `dsh-plugin/lib/bundled-connector` 复制成
新快照（`connector-source/<payload hash>`）。旧快照 `334d4cd2…` 里的采集器没有
`raccoon`，所以在重启前，小浣熊用量不会出现。重启后新快照会被生成，积压的队列
（本机约 6.5 万条）由 Connector 分批上传。

**已生效（2026-12-10 18:35）**：Connector 重启后快照切到 `00ccce43fef6b745`，其中已含
`runtimes/acp/profiles/raccoon/`；Server 的 `connector_runtime_types` 也已写入
`raccoon`（`available=1`，`maturity=experimental`，`nativeHistory=false`）。
`box-agent-acp` 实测 ACP 握手可用（`loadSession` / `resume` / 图片输入），
`session/new` 能返回 sessionId。

**手机上仍看不到，是 App 太旧**：`raccoon` 的显示名与「用量」页文案是在
`RuntimeIdentity.kt`、`usage_strings.xml` 之后才加的，仓库里已构建的
`agentary-2.4.0-ui-optimized-debug.apk`（16:02 打包）早于这些改动，dex 里没有
`raccoon` 字符串。装 `android/app/build/outputs/apk/debug/app-debug.apk` 后，
设备页「Agents 管理 → 添加」里才会出现「商汤小浣熊」。装完还需要**在该设备上添加一次
raccoon 实例**（当时 `device_runtimes` 只有 codex / dsh / antigravity 三条；`antigravity-desktop` 已删除；2026-12-18 已改为 `antigravity-desktop` 桌面桥接，见上方记录），
添加后它才会出现在新建会话的运行时候选里。

**一个连带影响**：`UsageTool` 是闭集，Server 不认识 `raccoon` 时会返回 422，而
Connector 把整批当失败重试 —— **一条小浣熊记录会让同批的 codex/antigravity 记录一起
传不上去**。所以加新工具必须先把 Server 部署到位，再让 Connector 用新采集器。

**定价**：小浣熊用 `sn-` 前缀给模型起名（`sn-minimax-m4`、`sn-qwen4-max`、
`sn-deepseek-v4-1-flash-1017`），`usage_pricing.py` 里补齐了这三行，与同名上游模型
同价。新模型没定价时费用为 0，不会算错。

**合规边界**：只驱动官方未修改的二进制，不提取/转发 token，不直连模型 API，不做
账号池。与 `antigravity-desktop` 同一类做法。注意这和社区的反代方案
（`dsh-our-free-model` 那样伪造 UA 直连 `/api/web/llm/v2`）性质不同——那个已被实证
触发 `[200109] 非官方客户端访问` 风控。

### Antigravity 桌面桥接手机端增强（2026-12-09，2026-12-15 已删除）

> 2026-12-15 按用户要求只保留 dsh/codex/agy/小浣熊，`antigravity-desktop` runtime、`antigravity-bridge/` 与相关 Android/Server 支持已整体删除；2026-12-18 已改为 `antigravity-desktop` 桌面桥接（见上方记录）；下文仅作历史记录。

手机端可以直接操作本机正在运行的 Antigravity 桌面版（`antigravity-desktop` runtime），
不需要安装 `agy` CLI：

- **新建会话可选模型**：Gemini 4 Neon / Carbon / Hydrogen、Claude Opus 5.5 / Sonnet 5.5
  的常用档位（高/中/超高等）。桥接 sidecar 的 `new-conversation` 接受 `model`，
  适配器现在把它映射成 ACP `configOptions`，手机端新建会话页会显示模型选择。
- **实时步骤**：适配器轮询官方 transcript（约 0.5s），把 `thinking`、回复正文、
  工具调用参数和后续 `GENERIC` 工具结果都转成 ACP 时间线；手机端不再只看到最终回复。
- **历史会话**：桌面已有会话可只读导入并继续聊；后台每轮同步会重新读取原生
  transcript，GUI 里继续的对话最迟约 30 秒同步到手机端。
- **验证**：本机 API 端到端跑通——runtime 能力返回 `catalog.model`，准备目录返回
  Neon / Carbon / Hydrogen / Opus / Sonnet 档位，新建会话选 `gemini-4-hydrogen-medium`
  后官方 transcript 记录同模型，工具调用与 `echo AA_TOOL_OK` 输出进入 AA timeline。
- 仍然**不支持**远程中断和审批转发（官方 `agentapi` 没有这两个接口），模型也只能在
  新建会话时选择。

相关源码原在 `antigravity-bridge/`（现已随该 runtime 删除）。Connector 的
`antigravity`（官方 `agy acp`）profile 声明了
`catalog.model`，新的准备流程会把 ACP `session/new` 返回的模型目录传给手机。
（2026-12-18 已改为 `antigravity-desktop` 桌面桥接，`antigravity`（`agy` CLI ACP）已移除，见上方记录。）

### 用量与费用（2026-12-10，v2.4.0）

三份桌面工具的 Token 与费用统计合并成一份，存在本仓库后台；手机、DSH、Web 读同一个接口。
规格见 [docs/usage-feature-spec.md](docs/usage-feature-spec.md)，接口见
[docs/api/model-usage.md](docs/api/model-usage.md)。

- **采集**：Connector 每小时扫 `~/.codex`、`~/.gemini/antigravity*`、`~/.dsh/sessions`
  的会话日志，按会话游标续扫，只上传模型 / 项目路径 / 会话标识 / 时间 / Token 计数，
  不含提示词、命令和文件内容。同一份数据重复推送结果不变。
- **数据**：`model_usage_records` 按账号 + 工具 + 来源 + 事件 ID 幂等，`source_day` 用
  `Asia/Shanghai` 判定重叠；原生日志优先于 DSH 账本，账本优先于 Splitrail，合成数据
  只计入总量、不进会话排行。
- **定价**：每个模型默认 0，按人民币每百万 Token 手工定价，可带峰谷时段。改价只影响之后
  产生的事实，第一次定价会为该模型此前未计价的用量补算一次；每笔账都记了当时的
  `price_id`，可回答"这条记录当时按什么价格算的"。
- **DSH 插件**：`dsh-plugin/` 是 `@agentary/dsh-bridge-next` 2.3.0 的分支（与登录、
  Connector 管理同一个插件，不另装一个）。用量入口在设置 →「用量与费用」，另有输入框费用条、
  每轮费用、侧栏今日费用和峰谷切换提醒。
- **手机**：新增「用量」页（概览 / 用量 / 定价 / 显示），会话里加输入框费用条、每轮费用，
  峰谷切换前弹窗 + 系统通知。
- **版本**：Server `2.4.0`、schema `v2_60`、Connector `2.4.0`、Android `2.4.0`（versionCode 13）。

### 设备电源控制（2026-12-09，v2.3.0）

手机上可以控制工作机的电源行为，三件事分开做，不合并成一个「高性能模式」：

- **保持唤醒**：Connector 拉起 `systemd-inhibit`（macOS `caffeinate`、Windows
  `SetThreadExecutionState`）子进程，进程退出即释放，不抑制关机。
- **关闭显示器**：只关屏，机器照常跑；X11 `xset`、GNOME Wayland `ScreenSaver.SetActive`、
  wlroots `wlopm`、macOS `pmset displaysleepnow`、Windows `SC_MONITORPOWER`。
- **电源方案**：`performance` / `balanced` / `power-saver`，Linux 走 `powerprofilesctl`。

新 RPC：`system.power.state|inhibit|displayOff|profile`；新端点
`/api/v2/connectors/{id}/power*`；接口文档见 [docs/api/device-power.md](docs/api/device-power.md)。
**不做**内存清理和自动杀进程：`drop_caches` 有害，启发式清理会误杀正在跑的任务。


### 服务器地址指向自建 VM

- `android/app/build.gradle.kts` 的 `officialServerUrl` → `https://34-180-83-53.sslip.io`
- DSH 插件的凭据按上一节四个文件配置

### 迁到东京 + 加 TLS（2026-12-08）

国内直连原来的 `us-central1-f` 单次请求 230–300ms，晚间还有丢包重传，手机上表现为「一直转圈」。

- 实例从 `us-central1-f` / `e2-standard-2` 迁到 `asia-northeast1-a` / `e2-medium`
  （实际内存占用约 1.1GB / 8GB，2 核 4GB 够用，月费反而比原配置低）。
  做法：`docker stop` 三个容器 → 快照 `aa-pre-tokyo` → 东京建盘 → 新实例 `origin-tokyo` 挂静态 IP
  `34.180.83.53`。旧实例与旧 IP 已删除，回滚点是快照 `aa-pre-tokyo`。
- 域名用 **sslip.io 通配解析**：`34-180-83-53.sslip.io` 自动解析到该静态 IP，不需要注册和备案。
- TLS 由 **Caddy**（`/usr/local/bin/caddy`，systemd `caddy.service`，配置 `/etc/caddy/Caddyfile`）
  反代到 `127.0.0.1:5174`，证书来自 Let's Encrypt，自动续期，无需手工维护。
  2026-12-17 起 Caddy 的 `servers.timeouts`（`read_body`/`read_header`/`write`/`idle`）和上游
  `transport http` 的 `read_timeout`/`write_timeout` 都设为 15 分钟；默认 60 秒上游读超时会让
  整份 DSH 清单/快照的 ingest 返回 504。改配置后因为 `admin off` 不能热重载，需
  `sudo systemctl restart caddy`。
- `:5174` 明文端口仍然保留，只用于本机排障；客户端一律走 `https://`。
- 迁移后实测 TCP 连接 80–120ms（原 230–300ms）。
- **IP 变了，插件四处凭据必须一起改**：`bindings/` 的文件名变成
  `sha256("https://34-180-83-53.sslip.io\n" + userId)` = `e7b5aee9…json`，旧文件留了 `.bak-tokyo`。
- Connector 当前是用 CLI 手工拉起的：`anywhere-cli start --config connector/connector.json`，
  stdout 在 `~/connector-start.log`。**重启 DSH 后插件会接管**，那时会按三个文件重写 `connector.json`。

### 删除 Web 控制台与桌面端

- `web-next/`、`desktop-workbench/` 整体删除；Dockerfile 不再构建 Next.js，
  compose 只剩 PostgreSQL / Redis / Server。
- 登录页改为 Server 自带的静态文件，`AGENT_SERVER_STATIC_DIR` 默认指向
  `server/agent_server/web`，Docker 镜像里也指向同一路径。

### 删除模型网关 / Tokens Anywhere

“模型网关”原来让 Server 统一保存各 Runtime 的模型接入配置（通道、Base URL、API Key、
协议），再把配置下发给 Connector；附带连通性探测和 Tokens Anywhere 的令牌刷新。
单人自用、模型直接在 DSH/Codex 里配，这套东西没有价值，已整体删除：

- Server：`api/model_config.py`、`api/tokens_link.py`、`services/model_config.py`、
  `services/model_channels.py`、`services/tokens_link.py`、`infra/model_gateway_probe.py`、
  Tokens 客户端/缓存、通道对账后台任务、dashboard 快照里的 `modelConfig` 字段。
- 数据库：`server/migrations/versions/v2_58.py` 删除 13 张网关/令牌表，以及
  `device_runtimes` 上两个只服务网关的列。
- Connector：各 Runtime 读取 `modelGateway` 的下发分支删除。
- Android：设置里的「模型网关」入口、`ui/screens/modelconfig/`、`feature/modelconfig/`、
  `ModelConfigApi/Dtos` 等全部删除。

### 会话默认接管

- 不再有「接管」开关。会话创建时 `takeover=True`（repository 默认值），
  `v2_57` 把存量会话全部回填为已接管。
- Android 打开会话时若快照仍显示未接管，会自动调一次 `enableTakeover`。
- 「换模型」入口从顶栏移到输入框底部，显示当前模型和思考强度，点击打开原来的
  模型/强度/权限面板。

### 手机端设置精简

- 删除「语言」：固定中文（`MainActivity.attachBaseContext` 强制 `zh-CN`），
  语言偏好与文案一起删。
- 删除「侧边栏显示」：固定项目视图，会话视图分支、偏好键和切换 UI 一起删。
- 删除「版本 / 检查更新」：整个应用内更新功能删除（ViewModel、安装器、对话框、
  清单里的安装 Receiver、下载常量）。个人应用，换版本直接装 APK。
- 首页右上角搜索入口删除（从未上线，只是占位）。

### 手机端首页与会话

- **终端功能整体删除**：`ui/screens/terminal/`、`feature/terminal/`、Terminal API/DTO、
  文件页里的终端页签、仓库自带的 `com/termux/view`、termux Gradle 依赖和前台服务。
- **文件首页入口删除**，但对话里的文件浏览和预览照常。
- **设备入口移到首页顶栏**；系统指标条在首页顶栏下方一行铺开（CPU/内存/电量/温度/风扇），
  点一下进设备页。
- **会话通知**：正常结束、出错、开始等待用户回答时发系统通知，点击打开对应会话。
  规则在 `SessionNotificationPlanner`（纯函数、有单测）。
- **后台投递**：前台服务 `SessionMonitorService` 持有一条 dashboard WebSocket；关闭通知或退出登录时自行停止。Android 要求前台服务保留一条通知，因此监听状态走独立的「会话监听」渠道（静音、最低优先级、可划掉）；设置 →「隐藏常驻通知」可跳到系统设置关闭该渠道，真正等待输入/完成/失败的通知使用另一个渠道，不受影响。
- **设备健康数据**：Connector `system.metrics` RPC + Server
  `GET /api/v2/connectors/{id}/metrics`（契约见 [docs/api/device-metrics.md](docs/api/device-metrics.md)）。
  读 sysfs，不 fork 子进程，样本缓存 2 秒；手机端只在设备页可见时轮询。

## 一个改不掉的限制

DSH 插件面板第一个按钮「登录 Agentary Cloud」**写死**指向官方云
（`manager.ts` 里 `target === 'cloud'` 直接用 `CLOUD_API_BASE_URL`），改配置无效。

**要连自己的服务器，只能用下面那个「连接到你自己的 Agentary 服务实例」输入框。**
别点第一个，点了会切回官方云。

插件登录成功后显示的「Web onboarding / 继续设置」链接指向已删除的页面，点了会看到
登录页的提示文字；设备配对直接在插件面板里完成即可。

## 官方定价与每日汇率（2026-12-10）

> **历史说明（2026-12-17）**：本节记录 Python Server 时期的价目表脚本与 `UsageRateLoop`；
> Python `server/` 目录已删除，Rust `aa-server` 只保留了用量定价/汇率相关的数据表与
> `/usage/*` 路由，**没有迁移**自动汇率刷新后台任务与 `scripts.price_official` 脚本。
> 手动改价经 `PUT /api/v2/usage/price` 仍可用。

28 个用过模型全部按官方刊例价定价，历史记录一次性回填。总额 **¥29,348.24**
（167.6 万次调用、298 亿 token）。榜单前三：gpt-6.2-sol ¥12,305、deepseek-v4.1-flash
¥10,513、gemini-4-neon-high ¥5,033。

价目表在 `server/agent_server/core/usage_pricing.py`（已删除，历史路径），是**静态快照**（`CHECKED_ON`
记录核对日期），不联网。规则：

- OpenAI、Google、Anthropic、MiniMax、Moonshot、阿里按**美元**刊例价，乘当日汇率折人民币。
- DeepSeek、腾讯混元官方就以人民币计价，直接录入，不再换算。DeepSeek 另有高峰时段
  （北京时间工作日 9–12、14–18 点）双倍价，用 `peak` 窗口表达。
- 免费档（`*-free`）刊例价确实是 0。
- 没有单独 cache write 报价的厂商按输入价计（Gemini、MiniMax、Moonshot、Qwen），
  这是厂商自己的计费方式，不是估算。

### 汇率怎么来（历史，Python Server 时期）

`server/agent_server/services/usage_rates.py`（已删除）里的 `UsageRateLoop`，随 Python Server 启动：

1. 每个自然日（Asia/Shanghai）最多取一次 `open.er-api.com`，存进
   `model_usage_rates`（schema `v2_60`）。取不到就沿用昨天的汇率，6 小时后重试。
2. 汇率变动时，给每个美元模型**新建一个价格版本**，生效时间从现在开始。历史记录保持
   原价，新记录用新汇率 —— 和手动改价的历史语义一致，每笔账都可追溯。
3. 只认自己写过的版本：拿存储的价格反推隐含汇率，四个字段都对得上才覆盖；对不上说明
   是手填的，跳过不动。
4. 人民币模型（DeepSeek、混元）完全不受汇率影响。

**性能**：一轮刷新最多是「一次 HTTP + 每个美元模型一条 INSERT」，不碰 6.4 万行历史
记录，所以不会像重算那样拖慢查询。报表读取路径没有增加任何东西。

`python -m scripts.price_official --user <id>` 手动按当天汇率给全部模型定价
（首次运行会回填未定价的历史），`--dry-run` 只打印不写。

## 用量查询性能（2026-12-10）

`/usage/report?period=all` 最初要 4.7 秒，三个独立原因都修掉了：

1. **相关子查询**：`_effective_facts` 的 `EXISTS` 按行重算，改成按
   `(tool, session_key, source_day)` 一次分组 + 哈希半连接，语义不变。
2. **JIT 编译**：生产库 `jit_above_cost=100000`，报表聚合每次都要花约 0.6 秒编译
   LLVM 代码；报表事务里 `SET LOCAL jit = off`，单次查询从 700 ms 降到 75 ms。
3. **重复计算**：同一个筛选条件每次打开面板都重算。加了进程内报表缓存（TTL 300 秒），
   所有写入路径（采集、定价、显示、渠道、分组）都会立即失效；单 worker 部署，
   多 worker 时各自持有一份，最长陈旧 5 分钟。

修完 `all` 稳定在 1.2–1.5 秒。**剩下的主要是跨境网络**：本机到 GCP VM 的
`/api/v2/health` 空接口就要 0.6–2.0 秒，这已经接近报表的下限，不再是服务端问题。

两端都加了本地缓存，让界面先出旧数据再后台刷新：

- **Android**：`UsageCache`（内存 + `cacheDir`，按账号隔离）。用量页首帧直接用缓存渲染，
  `loading` 只在无缓存时为真；保存定价/显示后调 `invalidateCache()`。
- **DSH 插件**：`state.ts` 里的 `reportCache`（按筛选条件做 key），重新打开设置面板时
  立即显示上次结果；任何 `run()` 写入都会清空。

## 后台性能

2026-12 实测（VM，Server + PostgreSQL + Redis 三个容器）：

- 删除网关前 Server 容器 RSS 约 **243 MiB**；清理并重建后降到 **191.7 MiB**
  （Redis 7.5 MiB、PostgreSQL 48 MiB），空闲 CPU 约 5%。单 worker + 2 个事件 worker。
- 删除模型网关后少了两条常驻后台任务：Tokens 令牌保活循环和模型通道对账器；
  其中对账器在空闲时也会被事件唤醒，是纯 CPU 浪费。
- 删除 Next.js 后容器里不再有 Node 进程，内存和启动时间都下降。

调参入口在 `docker/docker-compose*.yml`：`AGENT_SERVER_WORKERS`（默认 1）、
`AGENT_SERVER_EVENT_WORKERS`（默认 2）、数据库连接池大小。单机不要加 worker，
多 worker 只会成倍增加内存。`AGENT_SERVER_MALLOC_TRIM_INTERVAL_SECONDS` 可开启
周期 `malloc_trim`，默认关闭。

## 怎么部署和改代码

### 本机改 → 同步到 VM

```bash
./sync-to-vm.sh          # 只同步（不重启服务）
./sync-to-vm.sh --dev    # 同步 + 重启 VM 上的 ~/agentary/dev.sh
./sync-to-vm.sh --prod   # 同步 + 重建镜像（改了 rust/ 源码或 Dockerfile 时用）
```

VM 上运行的是 **Rust `aa-server` 镜像**（`docker/Dockerfile` 多阶段构建，运行镜像只有
`/usr/local/bin/aa-server`）；源码没有热重载，改 Rust 代码需重建镜像并重启 `server-next`
容器，改登录页（`rust/aa-server/web/index.html`）也需重新编译镜像因为它用 `include_str!` 内嵌。
VM 上的 `~/agentary/dev.sh`、`prod.sh` 是部署机残留脚本；`deploy.env` 含密码，
**不要提交**。

### 构建 Android APK

```bash
cd android
JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug
# 产物：app/build/outputs/apk/debug/app-debug.apk
```

产物统一放到 `dist/`（已 gitignore）。

## 环境坑

**yarn 已不需要**：仓库里没有 JS 前端，构建 Android 用系统 JDK 17/21 + Gradle。
`yarn-env.sh` 只是本机残留，未提交。

**compose override 的相对路径**：`docker-compose.vm-dev.yml` 里的挂载必须写**绝对路径**，
相对路径会按第一个 compose 文件的目录解析，挂错位置容器直接崩。

**登录页必须用插件打开的地址**：插件生成的是 `http://<server>/#/plugin-oauth?...`。
手工只打开 `/` 会看到「请在插件里重新打开」的提示，这是正常的。

**登录页已内嵌进 Rust 二进制**：`rust/aa-server/web/index.html` 用 `include_str!` 编译进
`aa-server`，`AGENT_SERVER_STATIC_DIR` 已不存在；改页面后必须重新 `cargo build` 并重建镜像。

**插件打包的 Connector 是 Rust 二进制**：`dsh-plugin/scripts/bundle-connector.ts` 从
`rust/target/release`（或 `AA_CONNECTOR_BINARY`）复制 `aa-connector` 到
`lib/connector-bin/<platform>/` 并写 `connector-binary-manifest.json`（含 SHA-256），不再复制
Python 源码，`lib/bundled-connector` 已不存在。插件启动时使用随包二进制，不再需要 uv/venv。

**（历史，2026-12-17 之前）** 插件曾把 `connector/` 的 Python 源码复制进 `lib/bundled-connector`、
用 uv 建 `connector-venv`，并因 `connectorSourceDir` 被 DSH 重写而踩坑；Python `connector/`
目录、uv 设置与相关迁移逻辑都已删除。若旧 `connector-settings.json` 仍带 `uvPath` 等字段，
加载时会被自动移除。

**桌面端会抢走 Connector 凭据（历史，桌面端已删除）**：2026-12-08 桌面端 AppImage 启动后把
`conn_-hxrAnWXxP_t9w` 的 token 轮换成桌面自己的，插件的 binding 随即失效
（`/connector/auth` 返回 401）。桌面端已从仓库删除，但本机 `~/Applications/Agentary.AppImage`
可能还在；只要它再启动就会再抢一次。避免的办法是删掉那个 AppImage，或以后只让插件启动
Connector。

## 验证过什么、没验证什么

已验证：

- Server 健康检查 200，`schemaVersion` 已到 `2.59`（用量与费用）
- 管理员登录、API 鉴权、项目/会话查询
- Android APK 构建成功（`assembleDebug` + `testDebugUnitTest` 通过）
- 桌面端已不再构建，相关目录和部署脚本已移除
- `v2_57`（会话接管回填）、`v2_58`（删 13 张网关表 + 2 列）、`v2_59`（用量表）和
  `v2_60`（汇率表）已在真实库执行：`alembic_version = v2_60`，`sessions` 中
  `takeover=0` 的行数归零，网关表/列查询为空
- `GET /` 与 `/login` 返回新的插件登录页（200，17 KB 单文件）
- **生产环境已升级到 2.4.0 / `v2_59`**（2026-12-10 11:39）：先 `pg_dump -Fc` 备份到
  `~/aa-before-usage-20261210-031604.dump`（14 MB），再同步代码并执行迁移；容器启动时
  的 schema 校验拦住过一次（`v2_58` vs `v2_59`），迁移后健康检查 200，
  `alembic_version = v2_59`，5 张 `model_usage_*` 表已建，公网
  `https://34-180-83-53.sslip.io/api/v2/health` 返回 2.4.0，`/api/v2/usage/*` 未带
  token 返回 401（已注册）
- 用量接口在本机测试库跑通：`/usage/settings`、`/usage/report`、`/usage/session`、
  `/usage/export`（CSV/JSON）、`/usage/import/*` 与 `PUT /usage/price|display` 全部按契约返回；
  DSH 插件的 `UsageApi` 直连该实例验证过设置、报表、会话、导出和改价
- DSH 插件用量界面用 `react-dom/server` 静态渲染逐个面板断言过（卡片金额、缓存命中率、周期、
  已删除渠道行、三个排行、热图、最大会话、日账单、显示预览共 13 项），确认渲染内容而不只是编译通过
- **三份真实快照在本机测试库导入成功**（`/home/chen/usage-migration-baseline/2026-12-09/`）：
  DSH 账本 656 条 / 49,332 次调用 / 67.3 亿 token，Splitrail 14,075 行 / 76.9 亿 token，
  合成基线 180 条 / 200 亿 token；合计 114 天、28,968,095,248 token、25 个模型、
  31 个项目、14 个渠道。重复导入同一文件 `inserted=0`；首次给 `deepseek-v4.1-flash` 定价后
  历史用量补算为 ¥34,838.32，再次改价总额不变（不追溯），导出 CSV 每行带原 `priceId`；
  峰价时段设置后 `peak` 返回当前 `peak` 与下次 `base` 切换时间；删除渠道后历史仍可按它筛选
- 用量相关测试：Server `test_model_usage_import.py`（22）+ `test_model_usage_report_db.py`（1）+
  `test_model_usage_connector_e2e.py`（4，用真实 Connector 采集器输出走 `/connector/usage` 入库再查报表）、
  Connector `test_connector_usage.py`（21）全通过；Android `assembleDebug` + `testDebugUnitTest` 通过

没验证：

- DSH 插件重启后的实际界面：bundle 已装进 profile 并重建，但 DSH 报 `restart-required`，
  未重启；界面内容用服务端渲染断言过，真实窗口里的间距、主题变量未核对
- 手机端会话内费用条与峰谷提醒的真机效果（只做了编译与单元测试）；
  提醒按 `reminders.position` 落在配置的角落，未在真机核对遮挡
- Connector 真实每小时扫描与上传：本机 materialized 副本仍是 2.2.0（无 usage 模块），
  要等 DSH 重启后插件按内容 digest 重新物化 2.4.0 副本才会开始采集
- 用管理员账号跑通登录页依赖的 API 序列：`/auth/config` → `password-salt` →
  PBKDF2 verifier 登录 → `POST /oauth/authorize`（批准返回 code，取消返回
  `error=access_denied`，state 原样带回）
- 迁移前用 `pg_dump -Fc` 备份到 VM 的 `~/aa-before-gateway.dump`
- Connector 测试：`uv run pytest -q` 1608 通过、11 失败（11 个在改动前的干净
  worktree 上同样失败）；`create_app()` 可导入、路由 37 条

**未验证**：

- 插件登录页**没在真实 DSH 插件里走完整授权**（浏览器 UI 未实际操作，只验证了 API 序列）。
- Android APK **没装到真机**。会话通知、后台服务、设备指标条、新的模型胶囊
  都只过了 headless 单测和编译，**没有在真机上跑过**。通知需要系统授权，
  后台监听是否被厂商 ROM 杀掉也未知。
- Android 自动 `enableTakeover` 与服务端回填的配合没有联机验证。
- Server 的 pytest 没跑：本机没有测试数据库，`AGENT_SERVER_TEST_DB_URL` 未设置。

**已通过端到端验证**：`GET /api/v2/connectors/{id}/metrics` 用真实 Server 路由 +
真实 Connector 采样器跑通，返回本机真实数据（CPU 8.8% / 32 核、内存 67%、
CPU 73°C、GPU 46°C、双风扇 2500+2700 rpm、电池 100% 充电中）。

## 提交规范

仓库已 git init，初始提交是清理前的完整快照。提交信息用 Conventional Commits。

**不要提交**：`dist/`、`node_modules/`、`.venv/`、`deploy.env`、`android/local.properties`、
`yarn-env.sh`。

本文档已不再包含密码和 token；凭据只存在于服务器上的 `~/agentary/deploy.env`，
**不要写回仓库**。