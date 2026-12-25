# INDEX — 给 agent 的仓库入口

> 自动生成，勿手改：`./scripts/gen-repo-index.sh`。
> 用法：接到「某接口/某模块坏了」时先在本页找到 `入口:行`，再 `Read(file, offset=行号)`；
> 不要全仓库 grep（会扫到 target/build）。用 `git grep -n <符号>` 或 `./scripts/find-related.sh <符号>`。

## 先选层

| 层 | 入口文件 | 说明 |
|---|---|---|
| Server API | `rust/aa-server/src/lib.rs:33` (`build_router`) | `/api/v2` 路由表（见 ROUTES.md）；handler 在 `routes/*.rs` |
| Server 数据层 | `rust/aa-server/src/repo/mod.rs` | 每个 repo 文件对应一张表/一类读 |
| Server 实时 | `rust/aa-server/src/routes/realtime_v3.rs` | `/api/v2/realtime/v3` 控制 socket（多路复用） |
| Connector 采集 | `rust/aa-connector/src/ingest.rs` | 会话时间线 ingest 到 Server |
| Connector 运行时 | `rust/aa-connector/src/runtime/mod.rs` | 适配器注册 + runtime RPC 分发 |
| Connector 传输 | `rust/aa-connector/src/transport.rs` | WebSocket/HTTP 到 Server，断线重连 |
| Connector 队列 | `rust/aa-connector/src/queue.rs` | SQLite outbox，字节预算背压 |
| 模型网关 | `rust/aa-gateway/src/server.rs` | 本机 /v1/* 网关（OpenAI/Anthropic 兼容） |
| 桌面宿主 | `desktop/src/main.rs:872` | Tauri 命令表（48 个 invoke） |
| 桌面前端 | `desktop/charts/src/App.tsx` | React 页面入口（Vite → desktop/ui/charts） |
| Android 入口 | `android/app/src/main/java/com/agentary/app/app/AgentaryNavHost.kt` | Compose 导航 |
| Android 状态 | `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionDetailController.kt` | 会话详情控制器 |

## 按能力找代码

| 能力 | 入口文件 | 测试/文档 |
|---|---|---|
| 会话创建/发送/中断 | `rust/aa-server/src/routes/sessions.rs` (`create_and_start_session` L1157, `runtime_message` L662, `runtime_interrupt` L773) | `docs/api/namespace.md` |
| 会话时间线读 | `rust/aa-server/src/repo/sessions.rs` | `rust/aa-server/tests/postgres_data_plane.rs` |
| 消息幂等与超时 | `rust/aa-server/src/routes/sessions.rs:922`、`repo/session_create.rs` | `docs/api/message-idempotency.md` |
| 运行排队队列 | `rust/aa-server/src/routes/queue.rs:31`、`repo/queue.rs`、`queue_dispatcher.rs` | `docs/api/session-message-queue.md` |
| 实时 v3 | `rust/aa-server/src/routes/realtime_v3.rs:33` | `docs/api/realtime.md` |
| 附件上传/下载 | `rust/aa-server/src/routes/session_files.rs`（upload L378, download L641） | `docs/api/attachments.md` |
| 规划 Plan | `rust/aa-server/src/routes/planning.rs:46` | `docs/api/planning.md` |
| Goal 目标 | `rust/aa-server/src/routes/goals.rs:12` | `docs/api/goals.md` |
| 设备电源/应用/指标 | `rust/aa-server/src/routes/device_tools.rs` | `docs/api/device-power.md`, `device-apps.md`, `device-metrics.md` |
| Connector 会话桥 | `rust/aa-connector/src/runtime/mod.rs`（约 5400 行，函数见 SYMBOLS） | `docs/connector-network.md` |
| DSH 运行时 | `rust/aa-connector/src/runtime/dsh.rs` | `docs/api/README.md` |
| Codex 运行时 | `rust/aa-connector/src/runtime/codex.rs`（6843 行，函数在 SYMBOLS 按行查） | - |
| Claude 运行时 | `rust/aa-connector/src/runtime/claude.rs` | - |
| 用量采集/报表 | `rust/aa-connector/src/usage/`、`rust/aa-server/src/repo/usage_report.rs` | `docs/api/model-usage.md` |
| 模型网关（本机） | `rust/aa-gateway/src/server.rs`、`providers/`、`pool.rs` | `docs/gateway.md`、`docs/api/gateway.md` |
| 桌面网关管理页 | `desktop/charts/src/pages/GatewayPage.tsx` | - |
| Android 网关页 | `android/.../ui/screens/gateway/GatewayScreen.kt` | - |
| 运行时错误码 | `contracts/runtime-errors/1.0/messages.json` | `docs/ERRORS.md` |
| 数据库迁移 | `rust/aa-server/migrations/*.sql`（0000 → 0015） | `docs/history.md` |

## 文件地图（自动汇总）

- **android/java** — 318 文件，71538 行 → `docs/MAP.md` 搜 `## android/java`
- **desktop/charts** — 136 文件，30658 行 → `docs/MAP.md` 搜 `## desktop/charts`
- **desktop/host** — 16 文件，9658 行 → `docs/MAP.md` 搜 `## desktop/host`
- **rust/aa-connector** — 44 文件，43183 行 → `docs/MAP.md` 搜 `## rust/aa-connector`
- **rust/aa-contract** — 5 文件，1165 行 → `docs/MAP.md` 搜 `## rust/aa-contract`
- **rust/aa-core** — 3 文件，308 行 → `docs/MAP.md` 搜 `## rust/aa-core`
- **rust/aa-gateway** — 20 文件，12471 行 → `docs/MAP.md` 搜 `## rust/aa-gateway`
- **rust/aa-server** — 77 文件，41619 行 → `docs/MAP.md` 搜 `## rust/aa-server`

## 统计

- 源码文件（rs/kt/tsx/ts）：619
- HTTP 路由：122 条
- 运行时错误码：96 个
- 索引按当前快照生成；`./scripts/gen-repo-index.sh --check` 可判断是否过期
