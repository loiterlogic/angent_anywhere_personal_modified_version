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
`postgres:17-alpine` 容器、用现有 Python Alembic 迁移建立 v2_64 基线，再运行
`aa-server migrate` 与 `cargo test -p aa-server --test postgres_data_plane`。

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
- schema：`aa-server migrate` 在 Alembic `v2_64` 基线上执行内嵌 SQL
  (`migrations/0001_v3_expand.sql`)，启动与 ready 只校验版本，不在请求路径跑 DDL。

尚未迁移（仍在 Python 控制面）：

- Connector WebSocket RPC 路由、终端/文件流、运行时状态与能力投影、Dashboard
  runtime 投影、完整 session snapshot 的 capabilities/catalogs/notices/queue。
- 会话 CRUD/队列/目标/规划、任务、分享、公告、配对/设备管理、用量导入/定价/报表、
  管理接口与 OAuth 完整流程。因此还不能删 Python Server 或 Redis。

## `aa-connector` 覆盖范围（Phase 4）

已实现并测试：

- `state.db`：SQLite WAL、schema 版本、事务检查点，权限 0600。
- 旧数据迁移：`settings.json`、`account.json`、`bindings/*.json`、
  `connector/connector.json`、`connector-state.json`、`connector-kv.json`
  一次性导入；先备份后单事务提交，坏 JSON 不改库。
- 同步发件箱：幂等键去重、字节预算背压、租约过期回收、ack + checkpoint
  同事务提交。
- 用量扫描：DSH / 小浣熊 JSONL 流式解析、文件指纹跳过、事务内游标、ack 后
  才推进 `acknowledged`；与 Python `connector/usage/{dsh,raccoon}.py` 的黄金
  记录逐字段一致；65,500 行扫描已单独测量。
- 适配器 supervisor：行分隔 JSON stdio 协议、每个适配器独立进程/任务、
  崩溃仅影响自身、指数退避重启、stop/shutdown。
- 本地 CLI：`status`、`migrate-state`、`scan-usage`、`supervise`、`config`、`start`、
  `rpc`、`version`（输出二进制版本、`schemaVersion` 与本地控制 `contractVersion`）；
  `aa-connector` 与 `anywhere-cli` 同一实现。
- 后端传输（Phase 6 续）：`POST /api/v2/connector/auth` 获取 Connector access token，
  Bearer WebSocket `/api/v2/connector/ws` JSON-RPC、心跳与重连；`connector.deviceSettings.apply`
  在 Rust 内处理，其余运行时/本地 RPC 转发给受管的 Python worker（`src/worker.rs`）。本地 `rpc`
  走 stdio `stdio-json-v1`，支持 getState/getPaths/getConfig/saveConfig/acquireOwnership/
  start/stop/restart/readLogs/events/shutdown。
- Python runtime worker（`worker.rs`）：`connector.json` 的 `worker` 字段（或
  `AA_CONNECTOR_WORKER_PROGRAM` / `AA_CONNECTOR_WORKER_ARGS` / `AA_CONNECTOR_WORKER_CWD` 环境变量）
  指定 `python -m connector.worker`；worker 以行分隔 JSON 在 stdio 上收 `runtime.call`/`sync.reconnect`/
  `shutdown`，返回 runtime 协议结果。未配置 worker 时 `runtime.discover` 返回空列表（旧行为）。
  Python 侧 `connector/worker.py` 复用 `BackendRpcClient` 的运行时适配器、HTTP ingest、用量扫描与
  本地 MeshCall Router（DSH 桥与日志服务），因此 `runtime.discover` 现在返回真实 runtime 列表。
  worker 崩溃由 Rust 侧 `Worker` 检测（请求返回 `worker is not running`），下一次连接重建。

尚未迁移：

- 认证 WebSocket 传输、重连/心跳、RPC 方法分发、同步队列上传协议。
- 文件/终端/指标/电源/应用本机操作与 PTY。
- Codex / Claude / Antigravity 解析器与 zstd/tar 归档读取。
- `anywhere-cli start/pair/configure/rpc/prepare-pi` 兼容命令。
- Phase 6 插件侧已切换为启动 Rust 二进制（stdio 控制），二进制清单校验/下载/原子安装/回滚
  已接入；但 Rust 运行时适配器（DSH/Codex/Claude/Antigravity）与 session/local RPC 尚未迁移，
  `runtime.discover` 目前返回空列表，因此 DSH 会话同步仍不可用，不能删除 Python Connector。
