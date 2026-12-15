# 3.0 重构交接说明（2026-12-15 晚）

本文件给下一个对话继续用：当前进度、剩余待办、验证命令与踩过的坑。
路线图见 [REFACTOR_PLAN.md](../../REFACTOR_PLAN.md)，整体状态见 [PROJECT.md](../../PROJECT.md)，
逐切片记录见 [refactor-phase6.md](refactor-phase6.md) 与
[refactor-phase2-4.md](refactor-phase2-4.md)，逐条缺口清单见
[phase3-remaining-checklist.md](phase3-remaining-checklist.md)（该清单正文是旧基线，
开头有一段更新说明，需按最新代码重算）。

## 1. 当前进度

- 分支 `master`，工作区干净，HEAD = `93df52d`（`feat(server): Rust 迁移用量报表、会话明细、导出与管理员用量`）。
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

## 2. 剩余待办（Phase 3，按建议顺序）

按 `(方法, 路径)` 与 `server/agent_server/api/*.py` 逐条对比，仍缺 **55 个方法**：

1. **文件与附件（16 条，最大缺口）**：`/sessions/{id}/attachments`（上传/下载/open/thumb）、
   `GET /sessions/local/{sessionId}/{fileId}`、`/public/shares/{id}/attachments/{fileId}`、
   `/connector/sessions/{id}/attachments/{fileId}/content`、`/connectors/{id}/fs/*`
   （list/read/readText/write/preview-token/transfers、`fs/preview-session|read|readText`）。
   前置：Rust 侧需自建文件存储（本地 blob + sidecar，sha256 校验、流式写、原子替换），
   以及附件 MIME 策略与签名 URL。
2. **终端与 Shell（25 条）**：`/connectors/{id}/terminals[-v2]`、`/sessions/{id}/terminals`
   与 4 条 WS（relay/stream）。**先决策**：Android 已无终端入口，只需 Connector relay WS；
   建议按“删除优先”在 Python/Rust 两端一起删，而不是迁 25 条路由与 Redis `terminal:*` 状态。
3. **runtime-workflows 剩余 5 条**：`POST /runtime-workflows/preparations`、`/creations`、
   `GET /{kind}/{identifier}`、`POST /{kind}/{identifier}/responses|cancel`（`runtime_workflows`
   表已有，`session_action` 已迁移，工作流预约/应答部分未做）。
4. **OAuth userinfo 与邮件（5 条）**：`GET /oauth/userinfo`（资料 token，仅 `tokens-anywhere`
   用）、`POST /auth/email-code`、`GET /auth/oauth/start|callback` + `POST /auth/oauth/finalize`
   （外部 IdP）、`PATCH /admin/settings` 的 email/oauth 写入。Resend 发送器见
   `server/agent_server/services/email_delivery.py`（118 行）。
5. **用量 1 条**：`POST /usage/import/{format}`（dsh-ledger/splitrail/synthetic 三个解析器，
   `server/agent_server/services/model_usage_import.py` 507 行）+ 首次定价历史回填
   （`_fill_unpriced_usage`）。
6. **其他 3 条**：`GET /api/v2`、`PUT /api/v2`（根路由）、`UsageRecorder`（`usage_events` /
   `usage_hourly_*` 写入路径，非路由但是 Phase 3 退场前置）。
7. **删除 Python 前收尾**：静态登录页 `server/agent_server/web/index.html` 需 Rust 或 Caddy 托管；
   Alembic 迁移器替换（Rust 目前要求 `v2_64` 基线）；Redis 退场（队列租约/即时唤醒、报文事件、
   终端状态）；Connector Python worker（Phase 6）。

## 3. 其他阶段剩余

- **Phase 4/6（Connector）**：Rust 尚未原生迁移 DSH/Codex/Antigravity/小浣熊 运行时适配器与
  session/local RPC，仍靠受管 Python worker（`connector/connector/worker.py`）；配对/代理、
  跨平台预编译清单、真实 DSH GUI 端到端验收未做。
- **Phase 5（Android）**：已有进程级 `SessionRealtimeBroker` + `SessionRealtimeRunner`（同会话共享
  一条 WS、引用计数、晚到重放、账号隔离），但协议仍是 v2（每连接一个会话），未实现 v3 多路复用
  与跨会话单 WS；未接入 Room；`SessionMonitorService` 未接共享层；离线发件箱不覆盖
  queue/interrupt 与未上传附件；Compose 拆分、Macrobenchmark/Baseline Profile、真机验收未做。
- **Phase 7/8**：全局搜索、可靠性中心/备份恢复、收件箱 2.0、用量预算、设备与运行时中心等体验
  模块均未开始；发布收口（文档最终化、备份恢复演练、灰度回滚、凭据检查）未开始。

## 4. 环境与命令

```bash
# Rust（测试库为一次性 PostgreSQL 17）
export PATH="$HOME/.cargo/bin:$PATH"
cd rust && cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings
AA_TEST_DATABASE_URL='postgres://agents_anywhere:agents_anywhere_dev_password@127.0.0.1:55432/aa_rust_test' \
  cargo test -p aa-server -- --test-threads=1

# Server
cd server && AGENT_SERVER_TEST_DB_URL='postgresql+asyncpg://agents_anywhere:agents_anywhere_dev_password@127.0.0.1:55432/agents_anywhere_test' \
  uv run pytest -q

# Connector
cd connector && uv run ruff check connector tests --exclude .venv && uv run pytest -q

# Android
cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew :app:testDebugUnitTest --offline
cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew :app:assembleDebug --offline

# 契约漂移
bash scripts/check-contract-drift.sh
cd server && uv run python -m scripts.export_protocol_schemas --output /tmp/out   # protocol 1.0 产物
```

测试库容器：`docker exec -it aa-test-pg psql -U agents_anywhere -d aa_rust_test`。
**不要**指向生产库，也不要跑 `./local-up.sh --reset-data`。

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
- **Python 契约测试**：改 `core/models.py` 的运行时枚举后必须重新生成
  `contracts/protocol/1.0`，否则 `test_protocol_contracts.py` 会因 manifest 校验和不通而失败。

## 6. 已知差异（Rust vs Python）

- 队列：Rust 为单进程 30s 轮询调度，无 Redis 跨进程租约与“会话离开 busy 即刻唤醒”。
- 报表：无 Redis/内存缓存与预热；管理员用量统计依赖的 `usage_events`/`usage_hourly_*`
  只有 Python 在写，纯 Rust 部署下这些统计为空。
- 会话：runtime state 无共享缓存（每次实时读或读库）；catalog 未持久化到
  `connector_runtime_catalogs`（快照 `catalogs` 仍为空）。
- OAuth：`/oauth/userinfo` 与机密客户端 `tokens-anywhere` 未实现（返回 404）；
  `GET /oauth/authorize` 返回 302（Python 为 307）。