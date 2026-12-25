# Rust workspace（3.0 重构）

Cargo workspace 包含五个 crate：

| Crate | 状态 | 说明 |
| --- | --- | --- |
| `aa-contract` | Phase 1 | 线类型、规范化 JSON、域分离哈希与 JSON Schema 派生 |
| `aa-core` | Phase 1 | 时间线排序/去重/修订号、标题投影、内容哈希 |
| `aa-server` | Phase 2 数据面切片 + Phase 3 部分 | Axum + sqlx 数据面；见下方覆盖范围 |
| `aa-connector` | Phase 4 本地核心切片 | SQLite 状态库、发件箱、用量扫描、原生运行时适配器 |
| `aa-gateway` | P4 | 本机模型渠道网关（trae / 小浣熊 / WorkBuddy / MiniMax），OpenAI/Anthropic 兼容 |

## 常用命令

```bash
cd rust
cargo test --workspace                    # 单元测试 + 黄金向量（PostgreSQL 测试会跳过）
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
../scripts/run-aa-server-tests.sh         # 一次性 PostgreSQL 17 + 集成测试
```

PostgreSQL 集成测试需要一次性数据库，绝不能指向生产库。脚本会启动
`postgres:17-alpine` 容器、清空测试库 schema，再运行 `aa-server migrate`（内嵌
`0000_baseline_v2_64` 基线）与 `cargo test -p aa-server --test postgres_data_plane`。

### 测试分层

- 日常按改动 crate 运行，例如 `cargo test -p aa-connector`。
- `cargo test --workspace` 可跑单元测试与黄金向量；未设置 `AA_TEST_DATABASE_URL` 时
  PostgreSQL 集成测试会跳过。
- `aa-server/tests/postgres_data_plane.rs`（约 9000 行）只在涉及数据库/路由集成变更时
  按需通过 `../scripts/run-aa-server-tests.sh` 执行；脚本会启动一次性
  `postgres:17-alpine` 并清空测试库 schema，绝不能指向生产库。

### dev profile 与本地缓存

- `[profile.dev]` 默认 `debug = 0`（test profile 继承 dev），普通 `cargo build` /
  `cargo test` 不生成完整 debuginfo，减小 `rust/target` 体积与构建时间；
  `scripts/check-rust.sh` 的原有环境变量仍兼容。
- 需要释放增量编译缓存空间时，可执行 `rm -rf rust/target/debug/incremental`，
  保留 `rust/target/debug/deps` 等依赖编译缓存；当前 incremental 目录已为空，不删除依赖缓存。

## `aa-server` 覆盖范围（Phase 2/3）

已实现并测试：

- 认证兼容：用户 JWT（HS256，排序键 payload）、Connector 访问令牌
  （`connectorId.expiresAt.sig`，凭证哈希来自 `connectors.token_hash`）、
  `pbkdf2_sha256` 口令与浏览器 verifier 校验。已有 Python 生成的固定令牌向量。
- REST：`/api/v2/health`、`/health/live`、`/health/ready`、
  `/auth/config`、`/auth/password-salt`、`/auth/login`、`/auth/me`、
  `/ws-ticket`、`/sessions`、`/sessions/{id}/meta`、
  `/timeline`、`/events`、`/snapshot`（history 与最小数据面快照）、
  `/connector/auth`、`/connector/ingest`。
- 时间线：`timeline.itemUpsert`、`timeline.sync`（增量与 `complete` 快照）；
  每个会话一个事务（advisory lock + `sessions` 行锁），连续修订号、写入时
  标题投影、`latest_item_*` 摘要投影、提交后进程内广播。
- 幂等：`Idempotency-Key` + PostgreSQL advisory lock + `aa_request_idempotency`，
  同键同体重放，同键异体返回 409。
- 实时：`/api/v2/realtime/v3` 多路复用控制 WebSocket（dashboard snapshot/delta-v1 +
  `session:` 订阅与游标补偿、lag/超大窗口时 `session.snapshotRequired`），单条消息字节上限与慢消费者兜底；
  HTTP 补偿保留 `GET /sessions/{id}/events`、`GET /sessions/{id}/snapshot`，旧 `/dashboard/ws` 与
  `/sessions/{id}/ws` 已移除。
- schema：`aa-server migrate` 内嵌 `migrations/0000_baseline_v2_64.sql`（空库直接建全量）+
  `0001_v3_expand.sql` + `0002_v3_experience.sql` + `0003_v3_search_messages.sql` + `0004_drop_search_index.sql` +
  `0005_drop_unused_tables.sql` + `0006_drop_fs_preview_tokens.sql` + 后续 `0013_oauth_refresh_tokens.sql` 等，已有 Alembic `v2_64` 库无重放接管；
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
- 同步发件箱：幂等键去重、字节预算背压、租约过期回收、ack + checkpoint
  同事务提交。
- 用量扫描：DSH / 小浣熊 JSONL 流式解析、文件指纹跳过、事务内游标、ack 后
  才推进 `acknowledged`；与历史 Python 实现逐字段一致（黄金记录在
  `contracts/v3/fixtures/`）；65,500 行扫描已单独测量。
- 本地 CLI：`status`、`start`、`rpc`、`version`（输出二进制版本、`schemaVersion`
  与本地控制 `contractVersion`）；唯一二进制入口为 `aa-connector`。
- 后端传输（Phase 6 续）：`POST /api/v2/connector/auth` 获取 Connector access token，
  Bearer WebSocket `/api/v2/connector/ws` JSON-RPC、心跳与重连；`connector.deviceSettings.apply`
  在 Rust 内处理；本地 `rpc` 走 stdio `stdio-json-v1`，支持 getState/getPaths/getConfig/
  saveConfig/acquireOwnership/start/stop/restart/readLogs/events/shutdown。
- 原生 runtime（无 Python worker，`worker.rs` 已删）：`runtime/mod.rs`、`runtime/codex.rs` +
  `runtime/codex_ipc.rs`（Codex 原生 adapter，app-server JSON-RPC / IPC，已实现会话执行）、
  `runtime/acp.rs`（ACP stdio 客户端；`dsh` 自动放行权限，`antigravity-acp` 权限上行）、
  `runtime/antigravity_acp.rs`（Antigravity 官方 `agy acp` 运行时 `antigravity-acp`：懒启动/空闲回收、
  每会话 `--app-data-dir` 槽位、审批/提问/表单上行、quota/模型/鉴权错误分类、transcript 历史投影）、
  `runtime/dsh.rs`
  （DSH 原生 ACP 实现：直接拉起官方 `dsh --profile acp`，懒启动、空闲约 30s 回收；本地扫描
  `~/.dsh/sessions/**/session.v4.jsonl.zstd` 发现会话并忽略归档/`origin=subagent`，投影 user 与
  assistant 文本时间线，映射持久化在 `dsh-session-map.json`）。
  DSH 插件与 MeshCall 桥（`mesh/`、`aa.dsh.v2.Sync` / `aa.local.v2.Logs`）已移除；
  旧插件附带的 `lib/connector-bin` 打包方式不再存在，Connector 二进制现由 `desktop/` 桌面应用内嵌并在
  运行时物化到 `~/.agentary/desktop/connector-bin/3.1.0/aa-connector`。
- 本机操作：`local.rs`（文件、系统指标、电源、应用）与 `ingest.rs`（transfer 后台上传）。

尚未验证：

- DSH ACP 真机端到端验收与 72h soak（当前仅投影文本消息，不支持 transcript 回放与富交互）。
