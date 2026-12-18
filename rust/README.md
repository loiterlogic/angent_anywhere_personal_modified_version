# Rust workspace（3.0 重构）

Cargo workspace 包含四个 crate：

| Crate | 状态 | 说明 |
| --- | --- | --- |
| `aa-contract` | Phase 1 | 线类型、规范化 JSON、域分离哈希、JSON Schema / TS / Kotlin 生成 |
| `aa-core` | Phase 1 | 时间线排序/去重/修订号、标题投影、内容哈希 |
| `aa-server` | Phase 2 数据面切片 + Phase 3 部分 | Axum + sqlx 数据面；见下方覆盖范围 |
| `aa-connector` | Phase 4 本地核心切片 | SQLite 状态库、旧文件迁移、发件箱、用量扫描、适配器 supervisor |

## 常用命令

```bash
cd rust
cargo test --workspace                    # 单元测试 + 黄金向量（PostgreSQL 测试会跳过）
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
../scripts/check-contract-drift.sh        # 生成物漂移检查
../scripts/run-aa-server-tests.sh         # 一次性 PostgreSQL 17 + 集成测试
```

PostgreSQL 集成测试需要一次性数据库，绝不能指向生产库。脚本会启动
`postgres:17-alpine` 容器、清空测试库 schema，再运行 `aa-server migrate`（内嵌
`0000_baseline_v2_64` 基线）与 `cargo test -p aa-server --test postgres_data_plane`。

## `aa-server` 覆盖范围（Phase 2/3）

已实现并测试：

- 认证兼容：用户 JWT（HS256，排序键 payload）、Connector 访问令牌
  （`connectorId.expiresAt.sig`，凭证哈希来自 `connectors.token_hash`）、
  `pbkdf2_sha256` 口令与浏览器 verifier 校验。已有 Python 生成的固定令牌向量。
- REST：`/api/v2/health`、`/health/live`、`/health/ready`、`/metrics`、
  `/auth/config`、`/auth/password-salt`、`/auth/login`、`/auth/me`、
  `/ws-ticket`、`/sessions`、`/sessions/list`、`/sessions/{id}/meta`、
  `/timeline`、`/events`、`/snapshot`（history 与最小数据面快照）、
  `/connector/auth`、`/connector/ingest`。
- 时间线：`timeline.itemUpsert`、`timeline.sync`（增量与 `complete` 快照）；
  每个会话一个事务（advisory lock + `sessions` 行锁），连续修订号、写入时
  标题投影、`latest_item_*` 摘要投影、提交后进程内广播。
- 幂等：`Idempotency-Key` + PostgreSQL advisory lock + `aa_request_idempotency`，
  同键同体重放，同键异体返回 409。
- 实时：`/dashboard/ws`（`mode=delta-v1` 时 snapshot + 增量 revision）、
  `/sessions/{id}/ws`（订阅、事件增量、lag/超大窗口时 `session.snapshotRequired`），
  单条消息字节上限与慢消费者兜底。
- schema：`aa-server migrate` 内嵌 `migrations/0000_baseline_v2_64.sql`（空库直接建全量）+
  `0001_v3_expand.sql` + `0002_v3_experience.sql` + `0003_v3_search_messages.sql`，已有 Alembic `v2_64` 库无重放接管；
  启动与 ready 只校验版本，不在请求路径跑 DDL。

当前状态（个人自用精简后）：

- 全部业务 API 方法已由 `aa-server` 覆盖或与 Python 一起删除（终端/Shell、邮件外部 IdP、
  tokens-anywhere/userinfo、管理员用量与 `UsageRecorder` 已整体删除）；`GET /`、`GET /login`
  由 Rust 内嵌登录页（`web/index.html`，`include_str!`）提供。
- 已不再依赖 Python 或 Redis：内嵌迁移从 `0000_baseline_v2_64` 起，空库直接建全量 schema，
  已有 Alembic `v2_64` 库无重放接管；队列用 PostgreSQL advisory 领导锁 + 即时唤醒；
  Connector 为原生 Rust（无 Python worker）。历史 Python `server/`、`connector/` 已于
  2026-12-17 Phase 8 从仓库删除。

## `aa-connector` 覆盖范围（Phase 4）

已实现并测试：

- `state.db`：SQLite WAL、schema 版本、事务检查点，权限 0600。
- 旧数据迁移：`settings.json`、`account.json`、`bindings/*.json`、
  `connector/connector.json`、`connector-state.json`、`connector-kv.json`
  一次性导入；先备份后单事务提交，坏 JSON 不改库。
- 同步发件箱：幂等键去重、字节预算背压、租约过期回收、ack + checkpoint
  同事务提交。
- 用量扫描：DSH / 小浣熊 JSONL 流式解析、文件指纹跳过、事务内游标、ack 后
  才推进 `acknowledged`；与历史 Python 实现逐字段一致（黄金记录在
  `contracts/v3/fixtures/`）；65,500 行扫描已单独测量。
- 适配器 supervisor：行分隔 JSON stdio 协议、每个适配器独立进程/任务、
  崩溃仅影响自身、指数退避重启、stop/shutdown。
- 本地 CLI：`status`、`migrate-state`、`scan-usage`、`supervise`、`config`、`start`、
  `rpc`、`version`（输出二进制版本、`schemaVersion` 与本地控制 `contractVersion`）；
  `aa-connector` 与 `anywhere-cli` 同一实现。
- 后端传输（Phase 6 续）：`POST /api/v2/connector/auth` 获取 Connector access token，
  Bearer WebSocket `/api/v2/connector/ws` JSON-RPC、心跳与重连；`connector.deviceSettings.apply`
  在 Rust 内处理；本地 `rpc` 走 stdio `stdio-json-v1`，支持 getState/getPaths/getConfig/
  saveConfig/acquireOwnership/start/stop/restart/readLogs/events/shutdown。
- 原生 runtime（无 Python worker，`worker.rs` 已删）：`runtime/mod.rs`、`runtime/codex.rs` +
  `runtime/codex_ipc.rs`（Codex 原生 adapter，app-server JSON-RPC / IPC，已实现会话执行）、
  `runtime/acp.rs`（小浣熊 ACP stdio）、`runtime/antigravity_desktop.rs`（Antigravity 桌面桥接
  `antigravity-desktop`，通过本机 sidecar 驱动正在运行的 Antigravity 桌面）、`runtime/dsh.rs`
  （DSH MeshCall 桥、`aa.dsh.v2.Sync` / `aa.local.v2.Logs` 服务、会话代理与能力/目录上报）、
  `mesh/`（本机 MeshCall Router + 客户端 keepalive）。
  插件构建只打包 `aa-connector` 二进制（`lib/connector-bin/` + `connector-binary-manifest.json`），
  不再复制 Python 源码（`lib/bundled-connector` 不存在）。
- 本机操作：`local.rs`（文件、系统指标、电源、应用）与 `ingest.rs`（transfer 后台上传）。

尚未迁移：

- 真实 DSH GUI 端到端验收与 72h soak。
