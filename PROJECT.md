# 这个项目现在是什么

> 现状记录（2026-12-20）。只描述当前状态，不是流程约束。历史改造记录见 [docs/history.md](docs/history.md)。

## 一句话

从 [anywhere-labs/Agents-Anywhere](https://github.com/anywhere-labs/Agents-Anywhere) 复制并裁剪的
Apache-2.0 项目，**单人自用的自托管部署**：一台 GCP VM 跑 Server，本机 Connector 由轻量桌面应用
（daemon）托管，手机 App 通过 VM 看会话和下达指令。不是上游开发者，不提 PR、不跟随上游更新。

## 线上服务

| 项 | 值 |
| --- | --- |
| 地址 | `https://34-180-83-53.sslip.io`（Caddy 终止 TLS → 本机 `127.0.0.1:5174`） |
| 管理员邮箱 | `admin@local.test` |
| 管理员密码 | `<已移除，见服务器上的 deploy.env>` |
| 健康检查 | `GET /api/v2/health/ready` → `{"status":"ready"}` |
| 数据库 | PostgreSQL 17（Docker 卷 `agentary-pg-next`） |
| 缓存 | 无 Redis（3.0 起不依赖；旧卷 `agentary-redis-next` 仅留作回滚） |

GCP 实例 `origin-tokyo`（`project-dca2fb27-3f4d-439c-882` / `asia-northeast1-a` / `e2-medium`），
静态 IP `34.180.83.53`。SSH：`ssh -i ~/.ssh/google_compute_engine chen@34.180.83.53`。

## 目录与版本

保留：`rust/`（`aa-server`、`aa-connector`、`aa-contract`、`aa-core`）、
`rust/aa-server/web/index.html`（桌面端 OAuth 登录页，编译时内嵌）、`desktop/`（Linux only 的
Tauri 2 桌面宿主：GUI + daemon，版本 `3.1.0`）、`android/`、`contracts/`、`docker/`、`docs/`。

已删除（不要再找或恢复）：Python `server/`、`connector/`、`web-next/`、`desktop-workbench/`、
`src/`、`ios/`、`web-v3/`、`desktop-v3/`、`connector-v3/`、`desktop-next/`、`dsh-bridge/`、
`vendor/`、`devtools/`、`_deprecated/`、`_reference/`、`.github/`、`antigravity-bridge/`、
`dsh-plugin/`。

Server / Connector / 桌面应用（GUI 与 daemon）/ Android 版本统一为 `3.1.0`（Android versionCode 22）。

## 三个关键机制

### 1. DSH 运行时走官方 ACP

Connector 的 `rust/aa-connector/src/runtime/dsh.rs` 不再依赖 DSH 插件或 MeshCall，而是直接拉起
官方 `dsh --profile acp`（Electron `dsh-desktop-next` + app.asar 内
`@deepseek-ai/dsh/lib/bin.js --profile acp`，`ELECTRON_RUN_AS_NODE=1`，`DSH_HOME` 默认 `~/.dsh`），
配置字段为 `cliPath` / `cliJsPath` / `dshHome` / `environment`。

- **懒启动**：`runtime.start` 只探测并扫描本地日志；真正执行 `session.create` / `send_message` /
  `selections.update` 时才启动 ACP 进程，空闲约 30s 回收；`interrupt` / `close` 不主动启动进程。
- **会话发现与时间线**：本地扫描 `~/.dsh/sessions/**/session.v4.jsonl.zstd`，忽略
  `~/.dsh/storages/workspace.json` 的 `archivedSessionIds`、`session-archive/` 与
  `origin=subagent`；历史时间线只投影人类 user 与 assistant 文本消息。沿用旧命名空间与平台 ID
  规则，外部↔平台映射持久化在 `dsh-session-map.json`（默认 `<statePath 父目录>/dsh-session-map.json`）。
- **限制**：ACP 不支持 transcript 回放、计划/命令/提问表单等富交互，`session/request_permission`
  自动允许；没有 token 级流式，回合结束后发布历史时间线；会话恢复可能受 DSH 活跃占用限制。

小浣熊走 ACP stdio，Antigravity 走本机桌面桥接，Codex 走 `codex app-server` / IPC。

### 2. 桌面应用双进程

`desktop/` 是 Linux only 的 Tauri 2 桌面宿主（AppImage 约 9.4MB），由两个二进制组成：

- **`agentary`（GUI，Tauri/WebKit）**：整个桌面前端已迁移为 `desktop/charts/` 下的 React 应用
  （Vite 构建到 `desktop/ui/charts/`，`desktop/ui/index.html` 仅挂载 `#root`），布局采用 Vibra UI
  组件（PageHeader、SectionHeader、StatCardGroup、ChartCard、Widget、DashboardGrid、SettingsLayout），
  并保留原有暖羊皮纸设计 Token 与图表配色。打开即用量统计，支持 今日 / 7 天 / 30 天 / 90 天 / 全部
  周期；总 Token / 总费用 / 缓存命中率 / 调用次数为 4 等列 KPI 卡，Token 分布为独立环形饼图卡片；
  按天趋势使用 bklit 图表组件（5 个 Agent 各一条折线、浅色柱表示当日总量，带 Token/费用切换与悬停
  十字线提示，取 Server `/usage/report` 的 `dayTools` 明细，筛选后只显示有数据的 Agent 线），附工具/模型
  占比（数据含 DSH；没有对话/会话界面，也没有预算与会话明细）；新增「Codex 账号」页（ChatGPT 账号
  列表与一键切换、浏览器 OAuth 添加账号、5 小时/周额度进度条与重置倒计时、重命名/删除、整库 JSON
  导入导出，每 60 秒刷新额度）；新增「模型定价」页（模型列表/搜索/新增、
  谷价与可选峰价编辑、定价历史，调用 `/usage/settings` 与 `/usage/price`），以及状态页（设备/Connector
  状态、日志诊断、运行时检测与配置）与设置页（账号：浏览器 OAuth 登录/退出登录；设备：重新绑定设备、
  服务迁移；另有 Connector 设置、开机自启、退出）。服务器地址固定保存在本地 `settings.json`，
  不提供日常切换界面。关闭窗口后 GUI/WebKit 进程完全退出。
- **`agentary-daemon`（常驻守护，纯 Rust + ksni DBus 托盘，无 GTK/WebKit）**：唯一托管内置
  `aa-connector`（物化到 `~/.agentary/desktop/connector-bin/3.1.0/aa-connector`、写
  `connector.json`、`rpc --config` 启动/守护/退避重启/日志/退出停止）、托盘菜单（打开窗口 / 切换账号
  子菜单 / 退出；当前账号打勾并显示额度摘要，点击即切换）、
  开机自启静默启动。通过 Unix socket `~/.agentary/desktop/daemon.sock` 与 GUI 通信。
  常驻 PSS 约 3MB（加 Connector 约 25MB），关闭窗口后无 WebKit 进程。

启动方式：

```
GUI 打开窗口（日常；GUI 自动拉起 daemon）
开机自启（~/.config/autostart/agentary.desktop → AppImage `--autostart`，只启动 daemon 到托盘）
CLI 手动启动 → rust/target/{debug,release}/aa-connector start --config <connector.json>
```

均共用 connector 身份 `conn_-hxrAnWXxP_t9w`，手机端看到同一台设备。Connector 启动时带
`AA_CONNECTOR_OWNER_KIND=desktop-app`、`AA_CONNECTOR_LOG_DIR`、`AA_CONNECTOR_TRACE_LOG`。

### 3. 凭据目录 `~/.agentary/desktop/`

`~/.agentary/desktop/` 是唯一权威目录（绑定、Connector 身份与 Codex 账号库都在此处）。
旧 `~/.agentary/dsh-bridge-next/` 与 `~/.codex-switcher/` 保留不删，启动时不再读取或迁移。当前使用的文件：

| 位置 | 作用 |
| --- | --- |
| `settings.json` | `apiBaseUrl` |
| `account.json` | 登录账号：`userId` / `displayName` / `email` / `apiBaseUrl` / `accessToken` / `expiresAt`（旧 `avatar` 字段保留但不再读取） |
| `bindings/<hash>.json` | 设备凭据，文件名 `sha256(apiBaseUrl + "\n" + userId)` |
| `connector-settings.json` | `connectorProxy` / `syncIntervalSeconds` |
| `connector/connector.json` | Connector 配置：`serverUrl` / `connectorId` / `connectorToken` / `statePath` / `heartbeatSeconds` / `reconnectSeconds` / `syncIntervalSeconds` / `syncExistingOnConnect` |
| `connector/dsh-session-map.json` | DSH 原生会话 ↔ 平台会话映射 |
| `connector-bin/3.1.0/aa-connector` | 内置 Connector 二进制 |
| `codex-accounts.json` | Codex ChatGPT OAuth 账号库（0600；手动导入/导出；切换直接写 `~/.codex/auth.json`） |
| `codex-usage-cache.json` | Codex 账号额度缓存（0600，GUI 与 daemon 共享合并写入） |
| `codex-accounts.lock` | Codex 账号库与 `auth.json` 读改写的跨进程 `flock` 锁 |
| `logs/`、`daemon.sock`、`daemon.lock`、`desktop.json` | 日志、daemon IPC/锁与运行状态（旧 `migration.json` 保留但不再读写） |

改服务器地址时 `settings.json`、`account.json`、`bindings/<hash>.json` 与 `connector/connector.json`
必须一致：`apiBaseUrl` 不一致会读不到账号；账号一换 `bindings/` 文件名不匹配，改内容也读不到。
设置页「服务迁移」是唯一入口：校验新地址后同时重写 `settings.json` 并清空 `account.json`、
`bindings/*.json` 与 `connector/connector.json`，随后重新登录。

桌面端登录使用 OAuth 公共客户端 id `agentary-desktop-app` 与登录页 `#/desktop-oauth`
（PKCE + `127.0.0.1` loopback 回调）；旧 `agentary-dsh-plugin` / `#/plugin-oauth` 标识已移除。

## 桌面端登录页

唯一保留的网页：`rust/aa-server/web/index.html`（`include_str!` 内嵌，`GET /`、`GET /login`）。
只处理服务器初始化、邮箱密码登录、OAuth 授权确认/取消；接受 `#/desktop-oauth`（桌面应用）
与 `#/mobile-oauth`，其它路径只显示提示。没有构建步骤，改它就是一个 HTML 文件。改后需重新编译镜像。

## P3 数据库清理（2026-12-22）

- 新增迁移 `0014_drop_unused_budget_registration`：删除已无读写的 `usage_budgets`（原
  `/usage/budget`）和 `instance_settings`（原 `registration_open`），其余 `user_id`、外键与
  Goal/Plan/工作流投影表保留。
- 升级/恢复演练脚本 `scripts/p3-schema-drill.sh`（一次性 `aa-rust-test-pg` 容器）：备份
  `aa_rust_test` → 隔离库 `aa_p3_drill` 升 0014 → 校验行计数与删表 → `pg_restore` 到
  `aa_p3_restore` 并校验恢复。生产迁移仍走 `sync-to-vm.sh --prod` 重建镜像后的 `aa-server migrate`。

## 当前已知问题

- Claude（P1 常驻 stream-json）：真机端到端已对 `claude 2.1.354` 验证——同一会话两轮只起一个进程、
  流式文本/思考/工具卡片、`can_use_tool` 审批允许与拒绝、运行中改模型（`set_model`）、中断
  （`interrupt` 返回 `aborted_streaming`，按 interrupted 收尾）、空闲 30s 回收、历史刷新 item id
  一致。CLI 走桌面同款本地桥接（`ANTHROPIC_BASE_URL=http://127.0.0.1:18765`、
  `ANTHROPIC_AUTH_TOKEN=claude-desktop-local-key`、`CLAUDE_CODE_ENTRYPOINT=claude-desktop-3p`）；
  `claudeHome` 非默认时会同时作为 CLI 的 `CLAUDE_CONFIG_DIR`。`supported_models` 控制请求在
  2.1.354 不支持（`unsupported_request`），模型列表取自 `initialize` 的 `models`。审批能力靠
  `initialize` 响应是否带 `models`/`commands` 判定，无 `can_use_tool` 时 capability 标
  `approval: unsupported`。`permissionMode = "auto"` 是唯一本地自动放行的档位。
- 本机模型网关（`aa-gateway`）的 workbuddy 渠道新增对 Claude Agent SDK 开场白
  （`You are a Claude agent, built on Anthropic's Claude Agent SDK.`）的中和，否则 2.1.354 CLI
  经桌面桥接的所有请求都会被上游 11128 拒绝（429 重试）。修改在
  `rust/aa-gateway/src/providers/workbuddy.rs` 的 `UNAPPROVED_OPENINGS`。
- Codex：真机端到端已验证，但 `create-and-start` 后 Codex 适配器会同时产生平台会话（空）与
  inventory 原生会话（承载时间线）；会话详情仍显示「设备已离线，暂时不能聊天。」占位（发送实际可用）。
  后续需让 inventory 与事件复用已绑定的平台会话，并修复手机端实时连接状态。
- Antigravity 桌面桥接已实现并随 Connector 发现；桌面未运行 Bridge 插件时 `available=false`，
  会话闭环待验证。
- Android：`:macrobenchmark` 可编译；未做 Baseline Profile 生成（Gradle 插件网络不可达）与真机
  前后台/杀进程/飞行模式验收。
- DSH ACP：仅投影 user/assistant 文本消息（工具调用/推理未投影），无 token 级流式（回合结束后
  发布历史时间线），不支持 transcript 回放与计划/命令/提问表单等富交互；`session/request_permission`
  由 `runtime/acp.rs` 读循环自动回包，优先选 `allow_once`/`allow_always`，没有允许选项时回复
  `cancelled`，不会挂起请求（P3 已核查并补单测）；会话恢复可能受 DSH 活跃占用限制。
- 桌面应用：OAuth 完整浏览器登录与运行时配置保存尚未做人工点击验收。

## 部署与构建

```bash
./sync-to-vm.sh          # 只同步
./sync-to-vm.sh --dev    # 同步 + 重启 VM 上 dev.sh
./sync-to-vm.sh --prod   # 同步 + 重建镜像（改 rust/ 或 Dockerfile 时用）

cd desktop && cargo build --release
./desktop/build-appimage.sh   # 可加 --connector <path>，默认嵌入 rust/target/release/aa-connector
./desktop/install.sh          # 安装 ~/Applications/Agentary.AppImage 并更新桌面项/图标/自启
# 产物：desktop/dist/Agentary.AppImage

cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug
# 产物：android/app/build/outputs/apk/debug/app-debug.apk
```

桌面应用构建依赖系统包：`libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev
librsvg2-dev libsoup-3.0-dev`。`install.sh` 更新 `~/.local/share/applications/agentary.desktop`、
图标、`~/.agentary/connector-runtime.json` 与已有自启条目
`~/.config/autostart/agentary.desktop`（指向 AppImage `--autostart`，只启动 daemon 到托盘）。

VM 跑 Rust `aa-server` 镜像，无热重载；改 Rust 或登录页需重建镜像。`deploy.env` 含密码，不提交。

## 环境坑

- **compose override 相对路径**：`docker-compose.vm-dev.yml` 挂载必须写绝对路径，相对路径按第一个
  compose 文件目录解析，挂错容器直接崩。
- **登录页地址**：桌面应用打开 `http://<server>/#/desktop-oauth?...`（OAuth 客户端 id 为
  `agentary-desktop-app`）；手工打开 `/` 只看到提示。
- **登录页内嵌**：`AGENT_SERVER_STATIC_DIR` 已不存在，改 `index.html` 必须重新 `cargo build`。
- **桌面依赖与打包**：缺 WebKitGTK/GTK/AppIndicator 开发包无法编译；`build-appimage.sh` 缺少
  `appimagetool`/runtime 时会下载到 `/tmp/aa-build`，需网络。
- **关闭窗口**：GUI/WebKit 进程完全退出，daemon 与 Connector 继续常驻（PSS 约 3MB + 25MB）；
  退出 daemon 用托盘菜单或设置页。
- **旧目录**：`~/.agentary/dsh-bridge-next/`、`~/.codex-switcher/` 与
  `~/Applications/Agentary.AppImage.old` 仅为历史遗留保留，启动流程不再读取；实际读写的是
  `~/.agentary/desktop/`。

## 其它

- `docs/api/` 为当前 API 说明；`docs/connector-network.md` 为行为记录。
- `scripts/sync-runtime-error-messages.py` 是仅剩的 Python 辅助脚本。
- 提交信息惯例：Conventional Commits（如 `fix(connector): ...`）。
- Connector 用量采集：`AA_CONNECTOR_USAGE_SCAN_INTERVAL_SECS` 控制用量日志扫描间隔（秒，默认 300，
  0 或非法值告警并回退默认）；`AA_CONNECTOR_USAGE_SOURCES` 为逗号分隔的启用来源（`dsh`、`codex`、
  `raccoon`、`antigravity`、`trae`，默认全部，`none` 关闭扫描）。`trae` 有两路数据：点数来自
  `~/.config/Trae CN/logs/*/window*/renderer*.log` 的 `usage_summary`，按 1 点 = ¥0.025 折算费用；token 来自 harness 的 turn checkpoint
  （`HARNESS_CHECKPOINT_DIR`，默认 `<tmp>/ai-agent-<user>/harness/stable/*/<turn>.events.jsonl`），
  文件在 turn 持久化后会消失，因此每 2 秒轮询一次，按 `token_usage` 事件逐次调用记录。每个 Connector 的用量 SQLite
  （`~/.agentary/.../usage/*.sqlite3`）在启动时及之后每 24 小时维护一次：确认上传时记录
  `acknowledged_at`，删除超过 30 天的已确认记录，删除过记录或存在空闲页时执行 `VACUUM` 与 WAL checkpoint。

## 本机模型网关（aa-gateway）

- `rust/aa-gateway`：独立本机进程，`127.0.0.1:18832`，由 systemd 用户单元 `aa-gateway.service` 托管（唯一托管方：`install.sh` 写入并 `enable`，daemon 启动时 `ensure_started` 校对二进制/单元并拉起，桌面端「启动/停止/重启」走 `systemctl --user`，不再自己 spawn 子进程）。
- 共享配置 `~/.agentary/desktop/gateway.json`（白名单/账号顺序/冷却/API key），凭据 `gateway-credentials.json`（0600）。
- 渠道仅 `trae` / `raccoon` / `workbuddy`（含国际版）/ `minimax`；`/v1/models` 只列白名单模型。
- 桌面端「模型网关」页（`GatewayPage.tsx`）可勾选模型、拖拽账号顺序、JSON 导入/网页登录、刷新清单、查看冷却；Android 通过 `GET /api/v2/gateway/config` 只读同一份配置。
- 迁移：`aa-gateway migrate` 幂等导入 DSH 插件现有文件；DSH 接入用 `scripts/dsh-gateway-profile.sh`，Claude 桌面端仅换 managed-settings 的 `inferenceGatewayBaseUrl`。
- 文档见 [docs/gateway.md](docs/gateway.md) 与 [docs/api/gateway.md](docs/api/gateway.md)。
