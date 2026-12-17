# 3.0 重构交接说明（2026-12-15 晚）

本文件给下一个对话继续用：当前进度、剩余待办、验证命令与踩过的坑。
路线图见 [REFACTOR_PLAN.md](../../REFACTOR_PLAN.md)，整体状态见 [PROJECT.md](../../PROJECT.md)，
逐切片记录见 [refactor-phase6.md](refactor-phase6.md) 与
[refactor-phase2-4.md](refactor-phase2-4.md)，逐条缺口清单见
[phase3-remaining-checklist.md](phase3-remaining-checklist.md)（该清单正文是旧基线，
开头有一段更新说明，需按最新代码重算）。

> **2026-12-17 最终更新（Phase 8）**：历史 Python `server/` 与 `connector/` 目录（含 `.venv`）
> 已从仓库整体删除，只服务它们的 `docker/Dockerfile.connector-*`、`docker/connector*-entrypoint.sh`、
> `agents-anywhere-start.sh` 一并删除；`rust/aa-connector/tests/transport_control.rs` 里依赖
> `connector/.venv` 的 Python worker 测试已移除。Python 侧已无待迁移实现。
> **2026-12-17 晚补充**：Android 离线发件箱已迁移到 Room、全局搜索与用量预算 UI 已接入、
> `:macrobenchmark` 模块（冷启动 + BaselineProfileGenerator 源码）已可编译；Android 单测 317 通过。
> Rust Connector 已补回后台用量扫描/上传（zstd DSH 日志 + dsh/codex/antigravity/raccoon 四个解析器），
> 生产用量恢复到实时入库。**剩余工作只有**：Codex 的 Rust native adapter（会话执行 RPC 仍返回
> `runtime_unavailable`）、Baseline Profile 真机生成与真机前后台/杀进程/飞行模式验收、
> 真实 DSH GUI 端到端与 72h soak。工作区准备/创建工作流 RPC（`workspace.prepare`、
> `workspace.preparation.*`、`session.creation.*`）以及 `session.recover`/`session.telemetry`
> 在 Rust Connector 中未实现，已从 `runtime.capabilities` 与运行时描述符中撤下，App 改走直连
> `session.create`；如果以后要恢复准备流程需先实现这组 RPC。
> 下文 §1–§3 中涉及 `server/`、`connector/`、`uv run pytest`、`connector-venv`、`bundled-connector`
> 的记录是当时（2026-12-15/16）状态，路径与命令均已失效，仅作历史。

> **2026-12-16 更新**：文件与附件 17 条、runtime-workflows 5 条、用量导入
> `POST /usage/import/{format}`（首次定价回填/历史版本定价）已迁移。随后按个人自用做删除优先
> 收口：删除终端/Shell 25 条（Python/Connector/Redis 状态）、邮件验证码与外部 OAuth IdP 4 条、
> tokens-anywhere 与 `/oauth/userinfo`、管理员用量路由与 `UsageRecorder`、根目录 React 原型与
> 上游 CHANGELOG；Rust 同步删掉对应实现并内嵌插件登录页（`GET /`、`GET /login`）。
> 按最新代码对比，Python 与 Rust **无缺失 API 方法**（3 条 WebSocket 在 Rust 以 `get()` 注册）。
> 验证基线：Rust 单元 54 passed / PostgreSQL 集成 50 passed；Connector 1440 passed、2 skipped；
> Android 单测与 Debug 构建通过；Server 分组全量通过（1158 条收集）。工作区改动未提交。

## 1. 当前进度

- 分支 `master`，HEAD = `93df52d`；工作区包含 2026-12-16 未提交改动（见上方说明）。
- 本轮（2026-12-15 晚）完成的 20 个提交，按时间正序：

| 提交 | 内容 |
| --- | --- |
| `8cc3f89` | 设备 metrics / power / apps 转发 |
| `60afc0d` | 会话规划读取/执行/计划文档 + `session.capabilities` 动作校验 |
| `257067d` | `/admin/service` 实例诊断 |
| `b5c3fd0` | agents 旧目录路由 410 |
| `9d95d1b` | Runtime 能力/目录/命令读取 + `ensure_active_running` 自动启动 |
| `ffbb305` | Runtime 启停与会话结算（`runtime.start/stop`、active run 清理、事件） |
| `0c21e6a` | Phase 3 剩余路由核对清单（文档） |
| `9082a9f` | Runtime config JSON Schema 校验 + `writeOnly` 敏感字段脱敏 + `runtime.validateConfig` |
| `2f96896` | Connector 用量上报 `POST /connector/usage` + 峰值计费 |
| `b3bcd29` | 会话 Runtime 状态/目录/选择（`session.state`、两份 catalog、`session.selections.update`） |
| `c9ce5bc` | OAuth 元数据 + 已移除 `protocol/capabilities` 410 |
| `aa4954e` | runtime-workflows 会话动作（configuration/tree/position/close/agent.operate/recover） |
| `ea3986b` | 会话创建 `POST /sessions` 与 `/sessions/create-and-start` |
| `a8ca494` | Android 进程级会话实时共享层 + 统一缓存清理（Phase 5） |
| `4e0e756` | 运行时裁剪：仅保留 codex/dsh/agy(antigravity)/小浣熊，删除 claude/opencode/pi/hermes/codebuddy/mimo/minimax/commandcode/antigravity-desktop |
| `1a763ef` | 删除桌面端 OAuth 客户端 |
| `3b92ecf` | 原型运行时同步 |
| `9d6cbc8`、`f40f076` | 文档：历史说明修正 + 运行时裁剪记录 |
| `ddcc6cb`、`a450250` | Docker 入口/镜像移除 Claude |
| `ab53c7e` | API 文档同步（Claude Code 已删除） |
| `63fc57f` | 重新生成 `contracts/protocol/1.0` schema（运行时枚举收缩） |
| `13bbb15`、`150e18a`、`2b56350` | PROJECT/清单文档更新 |
| `8b3c717` | 第一方 OAuth 授权码流程（authorize GET/POST、token） |
| `93df52d` | 用量报表 / 会话明细 / 导出 / 管理员用量 |

- 验证基线（均为本机、一次性测试库）：
  - Rust：`cargo clippy --workspace --all-targets -- -D warnings` 通过；
    `cargo test -p aa-server -- --test-threads=1` → 单元 **33 passed**、PostgreSQL 集成 **45 passed**。
  - Connector：`uv run pytest -q` → **1455 passed, 2 skipped**。
  - Server：全量 `uv run pytest -q` 曾 **1221 passed / 14 skipped / 1 failed**，失败项是
    `test_protocol_contracts.py::test_protocol_contract_artifacts_are_fresh`，已重新生成 schema 并
    单跑该文件 **28 passed**；全量未在修复后重跑（下次可直接跑一遍确认）。
  - Android：`:app:testDebugUnitTest --offline` → **306 passed**；`:app:assembleDebug --offline` 通过。
- 2026-12-16 追加（工作区未提交）：文件与附件 17 条（会话附件上传/下载/open/thumb、local 签名
  URL、公开分享附件、Connector 附件内容、`/connectors/{id}/fs/*` 与 transfer 中继）与
  runtime-workflows 剩余 5 条（preparations/creations/读取/应答/取消，含附件落盘与预留拒绝）。
  验证：Rust 单元 46 passed、PostgreSQL 集成 49 passed。

## 2. 剩余待办（Phase 3）

按 `(方法, 路径)` 对比 Python `api/*.py` 与 Rust `lib.rs`：**无缺失方法**。个人自用已删除而非
迁移的完整集合：

- 终端/Shell：`/connectors/{id}/terminals[-v2]`、`/sessions/{id}/terminals`、`/connectors/{id}/shell/*`
  与 4 条 WS（relay/stream）；Python Server 路由/服务/Redis broker、Connector 本地后端与 relay 均删。
- 邮件与外部 IdP：`POST /auth/email-code`、`GET /auth/oauth/start|callback`、
  `POST /auth/oauth/finalize`、`/admin/settings` 的 email/oauth 写入及 Resend/外部 IdP 服务。
- tokens-anywhere 与 `GET /oauth/userinfo`（Python/Rust 均已删，只保留 mobile/dsh-plugin 两个公开
  OAuth 客户端）。
- 管理员用量：`/api/v2/admin/usage/report|live`、`UsageRecorder`、`usage_events`/hourly 写入与清理；
  用户模型用量报表/导出/会话明细/导入保留。
- 前端与文档：根目录 `src/`、Vite/TS/package 配置、`DESIGN.md`、`CHANGELOG.md`、空
  `antigravity-bridge/`；`docs/api/admin-usage.md` 标记为已移除历史文档。

删除 Python 参考目录的收尾**已完成（2026-12-17 Phase 8）**：`server/`、`connector/`（含 `.venv`）
已从仓库删除；`rust/aa-server` 已改为内嵌迁移（`0000_baseline_v2_64` 起，不再依赖 Alembic）；
队列只用 PostgreSQL advisory 领导锁 + 即时唤醒，不再需要 Redis 退场。

**Connector Python worker 已删除（2026-12-17）**：`worker.rs`、`connector/connector/worker.py` 已删，
Rust Connector 直接内置 DSH MeshCall 桥、`aa.dsh.v2.Sync`/`aa.local.v2.Logs` 服务与 ACP runtime；
插件不再打包或启动 Python 源码（`lib/bundled-connector` 不存在）。
静态登录页已内嵌进 Rust `aa-server`（`rust/aa-server/web/index.html` → `GET /`、`GET /login`）。

## 3. 其他阶段剩余

- **Codex Rust adapter**：DSH 运行时已由 Rust 原生 MeshCall 桥实现（`runtime/dsh.rs`），ACP
  （小浣熊 / Antigravity）已原生；Codex 的 Rust adapter 仅完成发现、配置与生命周期，会话执行
  RPC（`session.create`/`send_message` 等）仍返回 `runtime_unavailable`。历史 Python Connector
  的 `runtimes/codex/` 参考实现已删除，迁移需按 `contracts/` 与 ACP 协议重做。
  跨平台预编译清单、真实 DSH GUI 端到端验收未做。
- **Android**：进程级 `RealtimeV3Broker`（v3 多路复用）、离线发件箱 Room 迁移、全局搜索 UI、
  用量预算 UI 与 `:macrobenchmark` 模块已完成（2026-12-17）；**未做** Baseline Profile 真机生成、
  真机前后台/杀进程/飞行模式验收。详见 `PROJECT.md`「3.0 重构收口状态」。
- **Phase 7/8**：可靠性中心/备份恢复演练、收件箱 2.0、设备与运行时中心、用量预测等体验模块未开始；
  **72h soak**、灰度回滚与凭据检查未做。

## 4. 环境与命令

```bash
# Rust（测试库为一次性 PostgreSQL 17）
export PATH="$HOME/.cargo/bin:$PATH"
cd rust && cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace          # 单测 + 黄金向量；PostgreSQL 测试未设 AA_TEST_DATABASE_URL 时跳过
../scripts/run-aa-server-tests.sh   # 一次性 PostgreSQL 17 + 集成测试
../scripts/check-contract-drift.sh  # 契约漂移
# 也可直接：
AA_TEST_DATABASE_URL='postgres://agents_anywhere:agents_anywhere_dev_password@127.0.0.1:55434/aa_rust_test' \
  cargo test -p aa-server --test postgres_data_plane -- --test-threads=1

# DSH 插件
cd dsh-plugin && node --import tsx --test tests/unit/*.test.ts
cd dsh-plugin && node scripts/check-build.ts     # 需先 yarn build

# Android
cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew :app:testDebugUnitTest --offline
cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew :app:assembleDebug --offline
```

测试库容器：`docker exec -it aa-rust-test-pg psql -U agents_anywhere -d aa_rust_test`。
**不要**指向生产库，也不要跑 `./local-up.sh --reset-data`。
历史 Python 命令（`uv run pytest`、`ruff`、`scripts.export_protocol_schemas`）已随 `server/`、
`connector/` 目录删除而失效。

## 5. 踩过的坑

- **sqlx 类型**：`source_day` 是 `date`（读需 `::text`）；`deleted_at`/`effective_at` 是
  `timestamptz`（绑定 `$n::timestamptz`，读 `::text` 或 `to_char(...)` 成 RFC3339）；
  `rates`/`peak` 是 `jsonb`（绑定 `$n::jsonb`）；`cost_cny` 是 `numeric`（绑定字符串 + `::numeric`）。
- **clippy 常见拦截**：`items_after_test_module`（测试模块必须放文件末尾）、`redundant_closure`、
  `map_identity`、`too_many_arguments`（用 `#[allow(...)]`）、`needless_late_init`、
  `useless_borrows_in_formatting`、`collapsible_if`。
- **serde**：请求结构体必须 `#[serde(rename_all = "camelCase")]`，否则 422。
- **route 计数脚本**：`.route(path, get(a).post(b))` 是复合表达式，用
  `[^)]*?` 截断会把已迁移路由误报成缺失；要按 `.route(` 切块后再逐方法匹配。
- **测试库污染**：`Fixture::cleanup` 只删本 fixture 的用户/connector，`model_usage_*`、
  `oauth_clients`、`projects`、`device_runtimes` 需显式 DELETE；共享库的累计行会影响
  “总连接器数”这类断言（放宽为 `>= 1`）。
- **Android 资源**：删运行时字符串后要同步删 `RuntimeErrorText.kt` 的映射与对应测试断言，
  否则 `:app:compileDebugUnitTestKotlin` 会因 unresolved reference 失败。
- **（历史，Python 已删）Python 契约测试**：改 `core/models.py` 的运行时枚举后必须重新生成
  `contracts/protocol/1.0`，否则 `test_protocol_contracts.py` 会因 manifest 校验和不通而失败。
  现在契约生成走 Rust `aa-contract-gen`，用 `scripts/check-contract-drift.sh` 校验。

## 6. 已知差异（历史：Rust vs Python，Python 已删）

> 以下差异记录于 2026-12-15/16 Python 仍在仓库时；Python `server/`/`connector/` 已于
> 2026-12-17 Phase 8 删除，此节仅供理解 3.0 重构取舍。

- 队列：Rust 为单进程 30s 轮询调度，无 Redis 跨进程租约与“会话离开 busy 即刻唤醒”。
- 报表：无 Redis/内存缓存与预热；管理员用量统计依赖的 `usage_events`/`usage_hourly_*`
  只有 Python 在写，纯 Rust 部署下这些统计为空。
- 会话：runtime state 无共享缓存（每次实时读或读库）；catalog 未持久化到
  `connector_runtime_catalogs`（快照 `catalogs` 仍为空）。
- OAuth：仅保留 mobile/dsh-plugin 两个公开第一方客户端；`tokens-anywhere`/`/oauth/userinfo`
  与邮件/外部 IdP 已整体删除。`GET /oauth/authorize` 返回 302（Python 历史行为为 307）。
- 静态登录页：Rust 内嵌 `GET /`、`GET /login`；Python 仍按原静态目录提供。
- 文件：Rust 仅实现本地 blob 后端（`AGENT_SERVER_FILES_BACKEND` 非 local 时启动报错）；
  `open` 只支持完整流 + If-None-Match 304，没有多段 Range；缩略图为无损 WebP（Python
  为有损 quality=76，字节数不同）；MIME 猜测只覆盖常见扩展名。

## 5. 2026-12-17 DSH 同步修复记录（已验证）

手机端看不到新回复的根因有三层，已逐一修复并验证：

1. **生产 Server 镜像是旧代码**：`aa-server` 缺少 `session.inventory.begin` 处理，ingest 返回
   `not_implemented_v3`，DSH Sync 流每批失败并反复重订阅。把完整 `rust/` 同步到远端、重建
   `agents-anywhere-server:3.0` 并 `up -d server-next` 后解决；生产库 `sessions.max(updated_at)`
   与 `timeline_items` 开始随 DSH 活动更新（`total` 43953 → 45404+）。
   同时上线 `connector_ws.rs` 的 active runtime 自动 reconcile 与 ingest 32MB body limit。
2. **Rust MeshCall 客户端/服务端不发 ping**：Router `-idle-timeout` 默认 45s，空闲连接被断开，
   Sync 流约每 45 秒中断重订阅。已在 `mesh/mod.rs` 为 `MeshClient::connect` 和
   `ServiceHost::serve` 增加 15s keepalive ping，并新增回归测试
   `tests/mesh_roundtrip.rs::quiet_server_stream_survives_router_idle_timeout`（50s 静默流）。
3. **插件仍带 uv/Python 设置**：`connector-settings.json` 的 `uvPath` 等字段已从 contracts/settings/
   UI/locales 清理，旧文件在下次加载时自动迁移为仅 `connectorProxy`/`syncIntervalSeconds`。

验证基线（2026-12-17 本机）：`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、
`cargo test --workspace` 全通过；插件 `tsc`（host/client/scripts）、`check-build`、31 条单测通过。
本机运行二进制 sha256 `afa7c0fb7acf23db...`（`~/.agents-anywhere/dsh-bridge-next/connector-bin/3.0.0/aa-connector`）。
生产 `device_runtimes` DSH 状态 running、`phase_json` 为空（同步完成）、无 error；Sync 流保持
单次订阅超过 80 秒无重连，生产库实时出现当前会话的 tool/message 条目。
