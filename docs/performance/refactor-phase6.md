# Phase 6 续：Rust Connector 切换与二进制下载/回滚（2026-12-15）

> **历史文档说明（2026-12-17 Phase 8）**：Python 参考实现 `server/`、`connector/` 已从仓库删除；
> 下文中的 `server/...`、`connector/...`、`uv run`、`pytest` 等路径与命令仅作历史记录，
> 当前生产实现是 `rust/aa-server`、`rust/aa-connector` 与 `dsh-plugin/`（见 PROJECT.md）。

本轮将 DSH 插件的默认启动路径从 `uv + Python 源码物化 + MeshCall` 切到
Rust `aa-connector` 二进制 + stdio JSON 控制协议，并补齐后端认证 WebSocket/RPC 与
二进制下载/校验/回滚链路。**运行时适配器尚未迁移，因此完整 Phase 6 退出标准仍未达成。**

## 本轮完成

### Rust `aa-connector`（`rust/aa-connector`，版本 2.6.0，控制契约 1）

- **后端认证与 WebSocket JSON-RPC**（`src/transport.rs`）：
  - `POST /api/v2/connector/auth`，请求头 `Authorization: Connector <id>:<token>`，
    解析 `accessToken`；401/403 映射为凭据失效（expired credential），网络/5xx 进入重连；
  - `ws(s)://<server>/api/v2/connector/ws`，携带 `Authorization: Bearer <accessToken>` 与
    `X-Device-OS`；每 `heartbeatSeconds` 发送 `connector.heartbeat` 通知；
  - 接收 `{type:"request", id, method, params}` 并回 `{type:"response", id, ok, result/error}`；
    处理 Ping/Pong、Close 帧（4001 + connector 失效/撤销原因视为凭据失效）与指数退避重连；
  - 当前 RPC 分发实现 `runtime.discover`（返回空 `runtimeTypes` 与 `features`）以及
    `connector.deviceSettings.apply`（规范化并回传状态事件）；未实现方法明确返回
    `unsupported_method`。
- **本地控制协议**（`src/control.rs`）：
  - CLI 新增 `aa-connector start --config` 与 `aa-connector rpc --config`；
  - `rpc` 在 stdout 输出 `connector.ready`（`version: 2`、`protocol: "stdio-json-v1"`），
    之后 stdin/stdout 按行收发 JSON 请求/响应，并推送 `state` 事件；
  - 支持 `getState/getPaths/getConfig/saveConfig/acquireOwnership/start/stop/restart/readLogs/events/shutdown`；
  - 状态字段与 Python 的 `ControlService.getState` 对齐，包含 `running/authFailed/lastError/
    configPath/runtimePath/hasConfig/deviceSettings`；文件锁/runtime 租约防止同目录重复运行；
  - 持久 JSONL 运行日志（上限 5000 条）并提供分页读取；状态变化通过 `event` 实时推送。
- **验证**：
  - `cargo test -p aa-connector --test transport_control`：2 项通过（mock Server 验证认证头、
    WebSocket 帧、`runtime.discover` 响应、心跳、设备设置 RPC 与状态更新；401 凭据失效上报）；
  - `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings` 通过；
  - `cargo test --workspace -j 1`：**63 passed, 1 ignored**（PostgreSQL 相关测试未设置测试库时跳过）。

### DSH 插件（`dsh-plugin`）

- **启动路径切换**：
  - 新增 `src/host/connector/rust-control.ts`：stdio 行分隔 JSON 客户端，校验
    `connector.ready` 协议、请求超时、错误码、事件分发与历史回放；
  - `src/host/connector/process.ts` 重写：`SourceConnector` 不再解析/启动 uv、不再物化
    Python 项目副本或连接 MeshCall Router；`prepare()` 校验/安装二进制，`start()` 通过
    `aa-connector rpc --config connector.json` 启动并完成 `getState`/`start`；
    `stop()` 发送 `shutdown` 并等待退出；`readRuntimeLogs()` 经 `readLogs` 返回日志页；
  - `src/host/config.ts` 增加 `connectorBinaryRoot`（默认插件 `lib/`）与
    `connectorBinaryManifestUrl`（或环境变量 `AA_CONNECTOR_BINARY_MANIFEST_URL`）。
- **二进制下载/校验/回滚**：
  - `src/host/connector/binary.ts` 扩展远端清单下载（超时、大小上限、HTTP 状态、清单校验）、
    相对/绝对 URL 解析、SHA-256 与大小校验、原子版本目录发布、`current/previous` 指针、
    契约/主次版本兼容检查与 `ensureConnectorBinary`（已安装 → 随包 → 下载）；
  - `scripts/bundle-connector.ts` 改为打包当前平台 Rust 二进制并生成
    `lib/connector-binary-manifest.json`（不再复制 Python 源码）；`scripts/check-build.ts`
    校验清单、平台条目与二进制 SHA-256；
  - Host 增加 `rollbackConnectorBinary` RPC，设置页“维护”区新增“回滚 Connector 二进制”，
    并显示当前二进制版本/路径；操作时停止 Connector、校验上一版后回滚并刷新快照。
- **验证**：
  - 插件单测 **31 passed, 0 failed**（新增下载/校验/回滚 4 项、Rust 控制协议 3 项、
    SourceConnector 驱动打包二进制 1 项）；
  - host/client/scripts 三套 `tsc` 通过；`tsdown` 重建 `lib/`；
  - `check-build`（含 Rust 二进制 SHA-256 校验）、`check-client`、`test-locale`、依赖去重检查通过；
  - 已用 `cargo build --release -p aa-connector -j 1` 构建当前平台发布二进制（8.0 MB），打包进
    `lib/connector-bin/<platform>/` 并校验清单 SHA-256。

## 未完成与风险

- Rust `aa-connector` 尚未实现 DSH/Codex/Claude/Antigravity 运行时适配器与
  `runtime.config*/start/stop/capabilities`、`session.*`、`interaction.respond`、文件/终端/指标/
  电源/应用 RPC；当前 `runtime.discover` 返回空列表，Connector 可上线但没有可用 Runtime。
  因此还不能认为插件功能完整替代 Python Connector。
- Connector 配对（`startPairing/cancelPairing`）未实现；代理配置字段被接受但尚未用于 HTTP/WS。
- 没有真实跨平台预编译二进制/CDN 发布清单；下载地址需通过配置
  `connectorBinaryManifestUrl` 或 `AA_CONNECTOR_BINARY_MANIFEST_URL` 提供。
- 插件仍保留历史 uv 配置字段的校验/存储与 `@dataiku/uv` 依赖以兼容旧配置，但 UI 已不再编辑、
  启动路径也不再使用；`project.ts` 已退役为空桩，旧 `lib/bundled-connector` 生成目录需由
  clean 构建清除。
- 未在真实 DSH GUI 中完成登录—启动—同步—诊断验收，也未做无网络/磁盘满/升级回滚的端到端演练。

## 续：Rust 连接器受管 Python 运行时 worker（2026-12-15）

Rust `aa-connector` 现在通过 `connector.json` 的 `worker` 字段（或环境变量
`AA_CONNECTOR_WORKER_PROGRAM` / `AA_CONNECTOR_WORKER_ARGS` / `AA_CONNECTOR_WORKER_CWD`）
启动受管的 Python runtime worker（`python -m connector.worker`），由它承载运行时适配器、
本地操作和 MeshCall 本地 Router。

- 协议（`aa-worker-v1`，行分隔 JSON over stdio）：
  - Rust → worker：`runtime.call`（转发任一连接器 RPC 方法）、`sync.reconnect`（重连后
    重建事件运行时订阅与后台同步）、`ping`、`shutdown`；
  - worker → Rust：`ready`（握手）、以及每条请求一条 `response`（`ok/result` 或
    `code/message`）。
  - Rust 仍持有认证 WebSocket、心跳与 `connector.deviceSettings.apply`；未配置 worker 时
    保持原来的空 `runtime.discover` 行为。
- `connector/connector/worker.py` 直接复用 `BackendRpcClient` 的运行时适配器、dispatcher、
  HTTP ingest 队列、用量扫描和本地 Router（挂载 DSH Sync 与 Logs 服务）；它把 `statePath`
  的 SQLite 路径改写成同目录的 `<connectorId>-sync-state.json`，不覆盖 Rust 的 `state.db`。
- 插件：`src/host/connector/python-worker.ts` 在 `prepare()` 时解析 worker 源码目录与解释器
  （优先 `stateRoot/connector-worker-venv`、`connector-venv`，再 `/usr/bin/python3`；
  存在 `uv` 时按 `pyproject.toml` 建 venv），并把 `worker` 配置写进 `connector.json`；
  `scripts/bundle-connector.ts` 重新把 `connector/connector/` 与 `pyproject.toml` 复制进
  `lib/bundled-connector/`，`scripts/check-build.ts` 校验 `worker.py` 存在。
- 验证：
  - Rust `cargo test -p aa-connector --test transport_control`：4 passed（新增 mock worker
    转发测试与真实 Python worker 端到端测试）；
  - Rust `cargo test -p aa-connector --lib`：23 passed；
  - 插件三套 `tsc` 通过、`tsdown` 与 `bundle-connector.ts` 构建通过、31 项单测通过、
    `check-build` / `check-dependency-dedupe` / `test-locale` 通过；
  - Python worker 本地冒烟：`start` → `connect` → `runtime.discover` 返回 13 个 runtime
    （codex/dsh/antigravity/raccoon；2026-12-15 起仅保留这四个），`shutdown` 正常退出。
- 未完成：Rust 原生运行时适配器仍未迁移（仍依赖 Python worker 与 Python 环境）；
  插件尚未在有真实 DSH 的机器上完成登录—启动—同步—诊断端到端验收；配对/代理/跨平台
  预编译清单未做。

## Phase 3 切片：Rust Server Connector WebSocket 与运行时发现（2026-12-15）

- 新增 `rust/aa-server/src/repo/connector_rpc.rs`：进程内 Connector 连接注册表，单连接互斥
  （重复连接返回 4409）、ready 状态、心跳超时清理、请求/响应 future 配对、请求超时与离线
  错误码；`state.connectors` 挂在 `AppState`。
- 新增 `rust/aa-server/src/routes/connector_ws.rs`：`GET /api/v2/connector/ws` 复用现有连接器
  访问令牌校验，记录 `device_os`/`presence_connection_id`，连接后即发 `runtime.discover`，
  把返回的 runtime 类型持久化到 `connector_runtime_types`；之后接收 `response` 帧回填等待方，
  `notification` 帧走与 HTTP ingest 相同的通知处理（含 `runtime.statusChanged`）。
- 新增 `rust/aa-server/src/repo/runtime_types.rs` 与 `routes/runtime_types.rs`：
  `connector_runtime_types` 的发现结果写入/读取（`__runtimeControlV2Descriptor` 信封、present
  标记、排序），提供 `GET /api/v2/connectors/{id}/runtime-types` 与 `POST .../runtime-types/discover`。
- `repo/ingest.rs` 新增 `runtime.statusChanged` 处理：校验 runtimeId/status，更新
  `device_runtimes` 的 status/error/phase。
- 验证：`cargo clippy --workspace --all-targets -- -D warnings` 通过；
  `AA_TEST_DATABASE_URL=... cargo test -p aa-server --test postgres_data_plane -- --test-threads=1`
  **8 passed**（新增 Connector WS 发现持久化、runtime-types HTTP 读取、runtime status 持久化
  3 项）。基准测试库为一次性 `aa_rust_test`（Docker `aa-test-pg`），未连接生产库。
- 仍未完成：Python Server 的其余控制面路由（OAuth/配对/设备/队列/目标/规划/任务/分享/公告/
  用量报表/管理接口）尚未迁移到 Rust，Python Server 与 Redis 还不能删除；Rust Server 的
  `runtime.statusChanged` 未做 connection_id 绑定校验（Python 侧有）；Connector WS 不处理
  `connector.deviceSettings.apply` 下发与 `session.*` 通知的完整校验（仅交由现有 ingest）。

## Phase 3 切片：设备（connectors）控制面（2026-12-15）

- `repo/connectors.rs`：`connectors` 列表/读取/创建（含 `installationId` 派生稳定 connector id 与
  重复注册重发凭证）/改名/令牌轮换/删除（先删 sessions、projects、pairing_codes 再删 connector，
  单事务）/偏好/设备设置读写；token 形如 `cxt_<base64url(32B)>`，存 SHA-256。
- `routes/connectors.rs`：`GET/POST /api/v2/connectors`、`GET/PATCH/DELETE /api/v2/connectors/{id}`、
  `POST .../revoke`、`GET .../preferences`、`GET/PATCH .../device-settings`；状态按 Connector WS
  注册表返回 online/offline；删除/撤销时注销本进程里的连接；设备设置变更后向在线 Connector
  发 `connector.deviceSettings.apply`（5 秒超时，失败返回 `delivered=false`）。
- 验证：`cargo clippy --workspace --all-targets -- -D warnings` 通过；
  `cargo test -p aa-server --test postgres_data_plane -- --test-threads=1` **9 passed**（新增
  设备 CRUD/撤销/设备设置往返 1 项）。一次性 `aa_rust_test` 库，未连接生产。

- 仍未完成：删除时未清理文件存储（留给 Python 侧 `files.delete_session`）；撤销后未像 Python
  那样等待旧连接 drain 通知；`connector_kind` 仅做 cli/desktop 校验；其余控制面（OAuth、配对、
  队列、目标、规划、任务、分享、公告、用量、管理 API）仍未迁移。

## Phase 3 切片：认证控制面（2026-12-15）

- 新增 `rust/aa-server/src/setup_token.rs`：首次启动引导令牌（15 分钟 TTL，过期自动重生成并
  输出到 stderr、一次性消费、常量时间校验）；`/auth/config` 在 `needsBootstrap=true` 时返回
  `setupTokenExpiresAt`。
- 新增 `rust/aa-server/src/repo/accounts.rs`：邮箱规范化后的用户创建（首个用户走
  `pg_advisory_xact_lock` 串行并自动关闭 `registration_open`）、显示名/头像/密码/邮箱绑定、
  PBKDF2 verifier 与随机 salt 两种口令路径、带 `kind`/`exp` 的签名 token 与 Android 移动扫码登录
  令牌（`qr`→`request`→`confirm`→`exchange`→`refresh`；token 表只存 SHA-256）。
- `routes/auth.rs` 新增并注册：`POST /auth/register`（bootstrap 需 setupToken；已存在用户时受
  `registration_open` 门控，重复邮箱 409）、`PUT /auth/me/profile`、`PUT|DELETE /auth/me/avatar`、
  `PUT /auth/me/email`、`POST /auth/change-password`、`POST /auth/mobile-login/{qr,request,status,
  confirm,exchange,refresh}`。
- 验证：`cargo clippy --workspace --all-targets -- -D warnings` 通过；
  `cargo test -p aa-server -- --test-threads=1` 单元 25 passed、PostgreSQL 集成 **12 passed**
  （新增 profile/avatar/密码/邮箱绑定/移动登录全流程、注册门控与 verifier 哈希、setup token
  单元测试 3 项）。一次性 `aa_rust_test` 库，未连接生产。

- 仍未完成：`/auth/email-code`（依赖 Resend 出站邮件）与 `/auth/me/email` 的验证码校验未迁移，
  当前绑定邮箱不要求验证码；`/auth/oauth/*` 与 `/oauth/*` 未迁移；Rust 侧 `role`/`disabled`
  的 admin 接口未迁移；删除用户/禁用后的在线 token 失效仍靠每次请求查库。

## Phase 3 切片：项目（projects）控制面（2026-12-15）

- 新增 `repo/projects.rs`：工作区路径规范化（POSIX normpath、Windows 反斜杠/大小写 key、拒绝
  Connector 静态状态目录 `.agents-anywhere`/`.agent-server`）、项目列表/读取/创建（同工作区
  自动复用已有项目、重名返回 `project_name_conflict` 409、自动创建不改名）、改名/置顶与
  取消置顶、删除（仍有会话时 409）；列表带 `active_session_count` 与
  `sidebarSessionCounts{active,archived}` 与最近活动时间。
- 新增 `routes/projects.rs` 并注册 `GET/POST /api/v2/projects`、`PATCH/DELETE
  /api/v2/projects/{project_id}`；Dashboard 快照改用新项目查询，删除 `repo/auth.rs` 里旧的
  简化版 `list_projects`。
- 验证：`cargo clippy --workspace --all-targets -- -D warnings` 通过；
  `cargo test -p aa-server -- --test-threads=1` 单元 25 passed、PostgreSQL 集成 **13 passed**
  （新增项目创建/同工作区复用/重名冲突/置顶/删除 1 项）。一次性 `aa_rust_test` 库。

- 仍未完成：项目下的会话分页列表、项目级归档会话路由（`/projects/{id}/sessions`、archive-all）
  尚未迁移；项目创建/更新后未向 Dashboard WebSocket 发布 `project.*` 变更事件（客户端靠重连
  刷新）；`GET /projects/{project_id}` 单条读取未提供。

## Phase 3 切片：会话元信息与批量归档/已读（2026-12-15）

- `repo/sessions.rs` 新增 `rename_session`（写 `title_source='user'`，空标题 422）、
  `set_session_pinned`、`set_session_archived`（subagent 按不存在处理，手动归档清
  `dsh_archive_legacy`、取消归档清 `archived_at`）、`bulk_set_archived` 与 `bulk_mark_read`
  （去重保序、过滤 subagent/已撤销 Connector/他人会话，返回 `notFound`）。
- `routes/sessions.rs` 新增 `PATCH /api/v2/sessions/{id}/meta` 与 `POST /api/v2/sessions/{archive,
  unarchive,read}`（直接 session id 数组，1–200 条校验）；变更后沿用现有 Hub 的
  `SessionCommitted` 提示唤醒 Dashboard/Session 订阅者。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **14 passed**（新增会话改名/置顶/归档/取消归档/已读与 notFound/空数组/404 1 项）。

- 仍未完成：Dashboard 目前用 `sessionsUpsert` 复用重连增量，不发送单独的 `project.*`/`sessions.*`
  语义事件；批量归档/已读未做 Python 的 `timeline_write_buffer` 写栅栏；`/sessions` 详情中的
  `connectorStatus` 仍按库内状态返回，未接 Connector 在线表。

## Phase 3 切片：管理接口与邮箱验证码校验（2026-12-15）

- 新增 `routes/admin.rs`：`GET/PATCH /api/v2/admin/settings`（`registration_open`、
  `oauth_registration_open`、`password_reset_enabled`；返回脱敏后的 `oauth` 与 `email` 视图）、
  `GET/POST /api/v2/admin/users`、`PATCH/DELETE /api/v2/admin/users/{id}`；仅 admin 可访问，
  禁止改自己角色/禁用/删除自己，禁止降级、禁用或删除最后一个活跃 admin。
- `repo/accounts.rs` 扩展：用户列表/角色/禁用/删除（删除时先清理该用户名下的 sessions、
  projects、pairing_codes、connectors，并注销本进程连接）、邮箱验证码消费
  （`email_verification_codes` 行锁、失败计数、过期与一次性消费，HMAC-SHA256 与 Python 同构）。
  `/auth/register`、`PUT /auth/me/email` 在 `email_verification.enabled=true` 时要求有效验证码，
  admin 创建用户可用 `skipEmailVerification` 跳过。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **15 passed**（新增 admin settings/users 创建/禁用/自保护/删除 1 项）。

- 仍未完成：`/auth/email-code` 与 `PATCH /admin/settings` 的 email/oauth 配置写入尚未迁移
  （无 Resend HTTP 客户端、无 OAuth provider 流程）；`DELETE /admin/users/{id}` 未做 Python
  的文件存储清理与 503 待重试语义；用户创建/更新/删除未发布 Dashboard 失效事件。

## Phase 3 切片：公告（announcement）（2026-12-15）

- 新增 `routes/announcements.rs`：`GET /api/v2/announcement`（公开，`Cache-Control: no-store`，
  未启用或无 publishedAt 时返回 `{"announcement": null}`）与 `GET/PUT
  /api/v2/admin/announcement`（仅 admin；启用时 Markdown 不能为空白、最多 20,000 字符；
  仅当 enabled/markdown 变化时更新，启用时 publishedAt 单调递增毫秒精度，与 Python 的
  `next_publication_time` 一致）。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **16 passed**（新增公告公开/管理读写与校验 1 项）。

- 仍未完成：公告没有 Redis 跨进程锁（Rust 侧单进程 + PostgreSQL 原子写）；管理端写公告后
  不广播客户端刷新提示。

## Phase 3 切片：设备配对（pairing）（2026-12-15）

- `repo/connectors.rs` 新增 `create_pairing`（6 位数字码冲突重试、TTL 60–86400 秒）、
  `claim_pairing`（校验 pending + 未过期；可带已有 connectorId/token 校验归属，否则新建 cli
  connector 并签发 token；单事务写入 claimed 状态）与 `poll_pairing`（pending 过期置 expired；
  claimed 时一次性返回 `serverUrl`/`connectorId`/`connectorToken` 配置包并置 consumed；
  缺配置返回 409）。
- 新增 `routes/pairing.rs` 并注册 `POST /api/v2/pairing/{start,claim,poll}`；claim 需要用户
  Bearer，start/poll 保持公开与 Python 一致。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **17 passed**（新增配对 start/claim/poll/一次性消费/重复领取 1 项）。

- 仍未完成：没有 Redis 锁/跨进程协调；claim 中的新建 Connector + 配对状态写入不是同一个
  数据库事务（与 Python 实现一致）；配对码历史清理未做。

## Phase 3 切片：Connector 通知扩展（2026-12-15）

- `repo/ingest.rs` 新增两种通知处理：
  - `connector.preferencesUpdated`：把 params 作为 JSON 对象写入
    `connectors.user_preferences`（与 Python 的 `update_connector_preferences` 一致）；
  - `protocol.capabilitiesUpdated`：校验 `revision` 为非负整数，写入
    `connector_protocol_capabilities`，仅当新 revision 不小于已存 revision 时覆盖（旧 revision
    返回 accepted 但不覆盖，与 Python 的 `update_protocol_capabilities` 一致）。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **18 passed**（新增偏好 + capabilities 合并/旧版本忽略 1 项）。

- 仍未完成：`runtime.capability.updated`（runtime 级能力合并）、`session.inventory.begin`、
  `notice.upsert`、`approval.requested` 等通知仍返回 `not_implemented_v3`；接入这些需要先迁移
  对应的 Runtime Control 数据表与 RPC 入口。

## Phase 3 切片：任务（tasks）控制面（2026-12-15）

- 新增 `repo/tasks.rs`：任务列表（按 `state` 过滤）、单条读取、创建（校验 Connector 与项目归属、
  runtime/runtimeId/title/prompt/priority 文本与长度）、更新（title/priority/state 至少一项，
  枚举校验 422）、删除，以及 `link_task_session`（会话须属于同一 Connector，重复链接幂等）。
  `TaskView` 带 `projectName`/`deviceName` 与按链接时间排序的 `sessionIds`。
- 新增 `routes/tasks.rs`：`GET/POST /api/v2/tasks`、`GET/PATCH/DELETE /api/v2/tasks/{id}`、
  `POST /api/v2/tasks/{id}/sessions`。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **19 passed**（新增任务创建/列表/更新/关联会话/校验/删除 1 项）。

- 仍未完成：未提供 `unlink` 路由（Python 只有内部 `unlink_task_session`）；任务变更不发布
  Dashboard 事件；任务与项目的 `DELETE` 清理依赖外键级联，未测试并发删除。

## Phase 3 切片：会话 Runtime 消息/打断/Steer 转发（2026-12-15）

- `repo/sessions.rs` 新增 `send_runtime_message` / `steer_runtime_session` /
  `interrupt_runtime_session`：校验会话归属、归档态与 Connector 在线；steer 额外要求会话处于
  `running`/`waiting_approval`；按协议拼装 `sessionId/runtime/runtimeId/content/cwd/
  externalSessionId/clientMessageId/attachments` 参数，经 Connector WebSocket registry 以 30s
  超时调用 `session.send_message` / `session.steer` / `session.interrupt`，提交后唤醒会话订阅。
  错误映射：离线 409、超时 504、Connector 错误 502。
- `routes/sessions.rs` 新增 `POST /api/v2/sessions/{id}/runtime/{messages,steer,interrupt}`，
  返回 `{ok, result, error}`。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **20 passed**（新增真实 Connector WS 收到 `session.send_message` 并回包的
  端到端测试 1 项）。

- 仍未完成：未做 `active_runs` 占位/清理、运行能力校验、队列（auto/interrupt）与附件参数；
  `session.send_message` 以 Connector 的 `{ok:false}` 结果时当前直接透传为 200/`ok:true`，
  未像 Python 那样提升为 409；`steer` 的 runtime 状态来自会话缓存而非实时读取，可能滞后。

## Phase 3 切片：Runtime 实例（device_runtimes）控制面（2026-12-15）

- `repo/runtime_types.rs` 扩展：`list_runtimes`（仅返回类型 present、已配置或非默认 runtimeId
  的实例，按 name_key/runtime_id 排序）、`get_runtime`、`create_runtime`（类型必须存在且
  present，名称规范化+用户内唯一，生成 `rti_<hex>`，同类型单实例/多实例策略未在服务层强制）、
  `rename_runtime`、`set_runtime_config`、`set_runtime_active`、`clear_runtime_config`
  （单事务删除该 runtime 的 sessions、catalogs、runtime 行并写 `retired_device_runtimes`）。
  实例视图按 Python `DeviceRuntimeView` 字段返回（含 typeDisplayName/configured/available=
  configured 且 running/phase/error/discovery 等）。
- 新增 `routes/runtimes.rs` 并注册：`GET/POST /connectors/{id}/runtimes`、
  `POST .../runtimes/discover`（复用 runtime-types 的发现刷新）、`GET/PATCH
  .../runtimes/{runtime_id}`、`PUT|DELETE .../runtimes/{runtime_id}/config`、
  `PUT .../runtimes/{runtime_id}/active`（激活前要求已配置且 Connector 在线）。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **21 passed**（新增 runtime 实例创建/列表/改名/配置/离线激活拒绝/删除 1 项）。

- 仍未完成：配置 JSON Schema 校验、secret 脱敏/合并、`active` 变更时向 Connector 发
  runtime.start/stop 与 `active_runs` 栅栏未迁移；`sample`/`capabilities`/`catalogs`/`commands`
  子路由、runtime 实例事件发布和 `maxInstances` 并发限制未迁移。

## Phase 3 切片：项目/设备会话分页与归档全部（2026-12-15）

- `repo/sessions.rs` 新增 `list_sessions_page(..., project_id)`（复用现有游标分页，追加
  `project_id` 过滤）与 `archive_scope`（按 project/connector 与 scope=active|archived|all 批量
  归档/取消归档，校验归属；归档项目会话时把项目 `manually_created` 置 false；取消归档清
  `archived_at`）。
- `routes/projects.rs` 新增 `GET /api/v2/projects/{id}/sessions`（游标分页）与
  `POST .../sessions/archive-all`；`routes/connectors.rs` 新增
  `POST /api/v2/connectors/{id}/sessions/archive-all`；变更后发布 Hub
  `SessionCommitted` 唤醒订阅者。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **22 passed**（新增项目会话分页/项目归档/设备取消归档/非法 scope 1 项）。

- 仍未完成：分页结果未加入 Connector 在线状态与 runtime state 缓存字段；项目归档未校验
  session 权限外的 capability；`archive-all` 没有 Python 侧的 project 会话按 scope 过滤后
  的完整 `sessionIds` 返回顺序保证（当前按 `list_sessions_by_ids` 无序返回）。

## Phase 3 切片：会话分享（shares）创建与公开读取（2026-12-15）

- 新增 `repo/shares.rs` 与 `routes/shares.rs`：
  - `POST /api/v2/sessions/{id}/shares`：校验 scope（session/message）、itemIds（≤100、不重复、
    message 必填且 session 必须为空）、会话归属；message 分享只允许 assistant 的 message 条目，
    缺失条目 404，无内容 422；生成含会话头与选中条目的快照，并收集 `file_*` 附件白名单，
    写入 `session_shares`（`shr_<hex>`，201，返回 sharePath/shareUrl）；
  - `GET /api/v2/public/shares/{share_id}`：公开读取快照（shareId/scope/session/items/
    createdAt/serverTime），缺失 404。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **23 passed**（新增 message/session 分享创建、公开读取、非 assistant 拒绝、
  缺失分享 404 1 项）。

- 仍未完成：`GET /api/v2/public/shares/{share_id}/attachments/{file_id}` 未迁移（依赖附件存储/
  Connector 读取与 Range 支持）；分享未做删除/撤销；`shareUrl` 沿用 `AGENT_SERVER_PUBLIC_ORIGIN`
  或请求 Host 推导。

## Phase 3 切片：子智能体列表与 Runtime 只读状态（2026-12-15）

- `repo/sessions.rs` 新增：
  - `list_subagents`：按父会话 external_session_id、connector_id、runtime_id 匹配 `kind='subagent'`
    会话，按最近活动倒序返回；
  - `runtime_state`：返回 `sessionId/status/runtime/runtimeId/updatedAt/state`（未接实时 runtime，
    `state` 为 null，状态取库内 session.status）；
  - `runtime_capabilities`：返回空 capabilitySet（revision 0），未接 runtime 级能力快照。
- `routes/sessions.rs` 新增 `GET /api/v2/sessions/{id}/subagents`、`GET
  /api/v2/sessions/{id}/runtime/state`、`GET /api/v2/sessions/{id}/runtime/capabilities`。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **24 passed**（新增子智能体列表与 runtime state/capabilities 读取 1 项）。

- 仍未完成：runtime_state/capabilities 只是占位兼容响应，尚未读取 Connector 实时状态或
  `session_runtime_state`/capability 快照；subagent 列表没有分页与 archived 过滤；父会话
  缺 externalSessionId 时返回空列表（与 Python 用 parent 关系推断的逻辑不完全一致）。

## Phase 3 切片：会话 Runtime 命令、Notices、交互响应与同步（2026-12-15）

- `repo/sessions.rs` 新增 `forward_session_rpc(state, user_id, session_id, method, extra, timeout)`：
  统一校验会话归属与 Connector 在线，拼装 `sessionId/runtime/runtimeId/externalSessionId` 并把
  方法特有参数合并后转发；错误映射离线 409、超时 504、Connector 错误 502；另导出
  `runtime_conflict` 供路由构造 409。
- `routes/sessions.rs` 新增并注册：
  - `GET /sessions/{id}/runtime/commands`（`session.commands`，limit 1–1000、query ≤4096；
    返回非数组时 502 `invalid_command_catalog`）；
  - `POST /sessions/{id}/runtime/commands`（`session.command.execute`，校验返回 command/ok/result
    形状，离线/超时/畸形结果按 Python 返回 `command_outcome_unknown`）；
  - `GET /sessions/{id}/runtime/notices`（`session.notices`，非数组 502 `invalid_runtime_notices`）；
  - `POST /sessions/{id}/runtime/notices/{notice_id}/respond`（`interaction.respond`，参数
    noticeId/actionId/inputData，结果 `{ok:false}` 提升为错误 payload）；
  - `POST /sessions/{id}/sync`（要求会话有 externalSessionId 且 Connector 在线，`session.sync`
    60 秒超时）。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **25 passed**（新增 commands 列表/执行、notices 列表、notice 响应、session.sync
  经真实 Connector WS 往返 1 项）。

- 仍未完成：未做会话能力（capability）前置校验、runtime 未运行时自动启动（ensure_active_running）、
  交互响应前补齐 notice 上下文的 `interaction_input_with_runtime_notice_context`，以及命令 `plan`
  的规划服务分支；`sync` 失败统一映射 502。

## Phase 3 切片：会话消息队列（queue）控制面（2026-12-15）

- 新增 `repo/queue.rs`：
  - `read_queue`/`clear_queue`/`resume_queue`/`delete_item`/`retry_item`/`send_item_now`/
    `reorder_queue`/`update_item`/`enqueue`/`has_items`；所有变更在单事务中锁
    `session_queue_state` 行并递增 revision，返回完整队列快照（items 按 position 排序、1-based
    `position`、`error`、`interruptRequested` 等字段与 Python `SessionQueueState` 一致）；
  - `enqueue` 按 `(session_id, client_message_id)` 幂等、上限 20 条（`queue_full`）、
    `head=true` 用发送中行之后的位置算法（含 `.5` 位置冲突时的重排分支，简化为整数步进）；
  - 错误码：`queue_item_not_found` 404、`queue_item_sending` 409、`queue_order_mismatch` 422、
    `queue_full` 409。
- 新增 `routes/queue.rs` 并注册 `GET/DELETE .../runtime/queue`、
  `POST .../queue/resume`、`PUT .../queue/order`、`DELETE/PATCH .../queue/{message_id}`、
  `POST .../queue/{message_id}/retry`、`POST .../queue/{message_id}/send-now`。
- `routes/sessions.rs` 的 `POST .../runtime/messages` 支持 `queue: auto|interrupt|never`：
  会话处于 busy 状态或队列非空时，`auto` 尾部入队、`interrupt` 头部入队并标记
  `interruptRequested`，返回 `{delivery:"queued", item, queuePosition, queue}`；无 queue 或
  `never` 时 busy 返回 409 `session_busy`。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **27 passed**（新增队列路由全流程与 busy 时入队 2 项）。

- 仍未完成：后台队列调度器（`MessageQueueDispatcher`：idle 时取队首 `queued`→`sending` 并调用
  `session.send_message`、失败标记、stale sweep、Resume/interrupt 语义）尚未迁移，排队消息需由
  Python Server 或后续 Rust 调度器发出；`update_item` 的附件只写占位元数据，未校验上传文件
  归属；`reorder` 未处理发送中行与稠密位置的完整重排。

## Phase 3 切片：队列调度器（2026-12-15）

- `repo/queue.rs` 扩展 dispatcher 持久化：`list_sessions_with_queue`、`head`（队首行）、
  `claim_head`（仅当前队首 `queued`→`sending` 并写 claim_owner/claimed_at）、`finish_item`、
  `release_claim`、`fail_item`、`mark_interrupt_attempted`、`cancel_interrupt`、`fail_stale_sends`
  （超过 120s 仍为 sending 的消息标为 `queue_dispatch_unknown` 失败，不重发）、
  `clear_queue_unowned`。
- 新增 `rust/aa-server/src/queue_dispatcher.rs`：每 30s 后台循环执行 stale sweep 并尝试所有含
  队列的会话；`drain_once` 在会话 `idle`/`error`（error 需 resumeRequested）时领取队首并经
  Connector WS 调用 `session.send_message`，成功删除、离线回退 claim、其他错误标记 failed；
  若队首 `interruptRequested` 先调用 `session.interrupt`（失败则取消失去中断标记）；
  每次状态变化通过 Hub `SessionCommitted` 唤醒订阅者。`main.rs` 启动时 spawn。
- `POST /sessions/{id}/runtime/messages` 在队列非空时即使用户空闲也按 `queue` 模式入队；
  会话快照的 `queue` 字段改为读取真实队列（未迁移时返回空快照）。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **28 passed**（新增调度器把 idle 会话队首发出并清空队列的真实 Connector WS
  集成测试 1 项）。

- 仍未完成：调度器只在 30s 周期触发，未在会话离开 busy/Connector 就绪时立即 wake；未实现
  跨进程 Redis 租约（当前单进程实现）；未实现发送中 claim 的续租与并发上限；`interrupt` 只发
  `session.interrupt`，不保证与 Python 完全一致的 retry 语义。

## Phase 3 切片：用量设置（usage settings）（2026-12-15）

- 新增 `repo/usage_settings.rs` 与 `routes/usage.rs`：
  - `GET /api/v2/usage/settings`：返回 `display`（缺省为 Asia/Shanghai/standard/三 widget/启用的
    reminders）、`prices`（按 model 分组、版本倒序，并补上已用于记录但无价格的 model 空版本）、
    `channels`/`groups`（含 deleted 标记）；
  - `PUT /api/v2/usage/price`：按用户行锁校验账号可用，同 model 且 rates/peak 未变时返回上一版本，
    否则以 `clock_timestamp` 插入新版本（`effective_at::text` 读取）；
  - `PUT /api/v2/usage/display`：字段白名单、widgets 必须恰为 today/models/peak 各一次、
    reminders.minutesBefore 1–120、position 枚举校验后 upsert；
  - `PUT /api/v2/usage/group` 与 `PUT /api/v2/usage/channel`：upsert，deleted 时保留首次删除时间，
    channel 引用未删除 group 才允许（冲突 409 `usage_group_unavailable`）。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **29 passed**（新增 settings 读取/display 校验/group/channel 冲突/price 幂等
  1 项）。

- 仍未完成：`/usage/report`、`/usage/session`、`/usage/export`（聚合/时区/价格计算/CSV/JSON）、
  `/usage/import/{format}`、`/connector/usage` 用量上报、价格峰值时段计算与首次定价后的历史记录
  回填（`_fill_unpriced_usage`）均未迁移；display 的 IANA 时区未做实际时区存在性校验（只检查
  长度和非空）。

## Phase 3 切片：会话 Goal 控制（2026-12-15）

- 新增 `repo/goals.rs` 与 `routes/goals.rs`，并注册 `GET /api/v2/sessions/{id}/goal`、
  `POST /api/v2/sessions/{id}/goal`、`GET /api/v2/sessions/{id}/goal/operations/{operation_id}`：
  - `read`：Connector 在线时调用 `session.goal.get` 取实时状态，有 goal/lastOutcome 时把状态快照写入
    `session_goal_state`（删除 `_` 私有键、补 `sessionId/runtime/runtimeId`）；离线或失败回退到
    库内快照并标 `freshness=stale`、`capabilities.reason=goal_state_unavailable`；有
    reserved/dispatched/unknown 操作或会话归档时清空 `capabilities.actions`；
  - `execute`：校验 operationId/expectedRevision/action/objective，先按 `(session, operationId)` 重放
    （同请求返回既有结果，异请求 409 `goal_operation_identity_conflict`），归档会话 409；
    在 `sessions` 行锁下校验绑定未变、revision 匹配（否则 409 `goal_revision_conflict`）、无挂起
    操作（409 `goal_operation_pending`），插入 `goal_operations(reserved)` 后读取/保存状态并标记
    `dispatched`，调用 `session.goal.execute`；回包 operationId 不匹配或 RPC 失败时记录
    `goal_outcome_unknown`；有 state 时保存快照并写回执（confirmed/rejected/unknown）；
  - `operation`：查回执；pending/unknown 且 Connector 在线时调用 `session.goal.operation` 刷新并保存。
  - `save_state_snapshot` 同时 upsert `session_goals` 历史行以满足状态表外键约束。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **30 passed**（新增 goal 读取/设置/重放/同 ID 异请求冲突/操作回执查询 1 项）。

- 仍未完成：goal 控制前的 `session.goal`/`runtime.attachment` 能力校验、附件解析与上传文件校验、
  goal 历史切换（replaced/cleared 结束旧目标）、时间线 goal 标记条目、`goal_event_outbox`
  事件发布、`session.create-and-start` 的 goalIntent 分支尚未迁移。

## Phase 3 切片：设备指标 / 电源 / 应用转发（2026-12-15）

- `repo/connector_rpc.rs` 的 `ConnectorRpcError::Remote` 改为保留 Connector 回包的
  `code` 与 `message`（此前只保留 message，导致服务端无法按错误码映射状态）；其它调用点仍按
  `connector_error` 处理，不改变既有路由的状态码。
- 新增 `routes/device_tools.rs`，注册：
  - `GET /api/v2/connectors/{connector_id}/metrics`：转发 `system.metrics`，回包必须为对象，
    合并 `connectorId` 与 `serverTime`；
  - `GET /api/v2/connectors/{connector_id}/power`、`POST .../power/inhibit`、
    `POST .../power/display`、`POST .../power/profile`：分别转发 `system.power.state`、
    `system.power.inhibit`、`system.power.displayOff` + 再读 `system.power.state`、
    `system.power.profile`；profile 只允许 `performance`/`balanced`/`power-saver`，其余 422；
  - `GET /api/v2/connectors/{connector_id}/apps` 与
    `POST .../apps/{app_id}/launch`：转发 `apps.list` / `apps.launch`，校验 `apps` 为数组、
    `launched` 为 true。
- 每个路由都先校验 Connector 归属与在线状态；错误映射保持 Python 语义：
  `offline`→409 `connector_offline`，`unsupported_method`（metrics/power）→501，
  `unsupported_platform`/`no_graphical_session`→409，`invalid_argument`→422，
  `app_not_found`→404，其余 Remote 错误→502 并保留原始 code。
- 验证：`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings` 通过；
  `cargo test -p aa-server -- --test-threads=1` 单元 25 passed、PostgreSQL 集成 **31 passed**
  （新增真实 Connector WS 覆蓋 metrics 成功/不支持、power 状态/抑制/关屏/档位/平台不支持、
  apps 列表/启动/app 不存在 1 项）。

- 仍未完成：Runtime 能力校验/自动启动与 config 校验/脱敏子路由、OAuth、Resend 邮件、规划、
  用量报表与 Connector 用量上报、分享附件下载以及队列的 Redis 租约/即时唤醒（详见本文件前文
  各切片与 `docs/performance/phase3-remaining-checklist.md`）。

## Phase 3 切片：会话规划（planning）（2026-12-15）

- 新增 `repo/capabilities.rs`：按 Python `_require_session_action_capability` 语义读取实时
  `session.capabilities`（离线→409 `connector_offline`、超时→504
  `runtime_capabilities_timeout`、其它 Remote 错误→502 原 code），能力需同时
  supported/available/allowed，否则 409 `session capability is unavailable: {id}`。
- 新增 `repo/planning.rs`（`PlanningService`/`PlanningRepository` 的迁移）与
  `routes/planning.rs`，注册：
  - `GET /api/v2/sessions/{id}/planning`：在线调 `session.planning.get`（10s），校验状态键与
    枚举后保存 `session_planning` 快照并保持 `plan_documents` 修订不可变（同
    planId/revision 不同 contentHash → 409「An immutable plan revision cannot change」），
    epoch 相同且 revision 回退时不覆盖；离线/失败回退保存的快照并标 `freshness=stale`、
    `capabilities.supported=false`；归档会话清空 actions；响应总是附带 `proposals`；
  - `POST /api/v2/sessions/{id}/planning`：字段白名单与长度校验（审批类命令必须绑定
    reviewId/planId/planRevision/sha256 contentHash/epoch；submit_task 必须非空；
    request_revision 必须带 feedback；非 submit_task 不接受附件；附件内联
    contentBase64 拒绝）；归档 409；能力校验 `session.planning`（审阅命令再加
    `session.plan_review`）；在会话行锁下插入 `planning_operations(reserved,unknown)`，
    重放同 operationId+同指纹返回既有回执、异指纹 409「同一操作身份不能用于不同请求。」；
    调 `session.planning.execute`（30s），operationId 不匹配或 RPC 失败记录
    `outcome=unknown, code=command_outcome_unknown, execution=unknown` 并保存回执；
  - `GET .../planning/operations/{operation_id}`：查回执；`unknown` 且 Connector 在线时调
    `session.planning.operation` 刷新并保存（operationId 匹配且 outcome 非 unknown）；
  - `GET .../plans`、`GET .../plans/{plan_id}/{revision}`（404「plan not found」）、
    `GET .../plans/{plan_id}/{revision}/markdown`（`text/markdown` +
    `Content-Disposition: attachment; filename="PLAN.md"`）。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **32 passed**（新增真实 Connector WS 覆盖 live/stale 读取、计划文档与
  markdown 下载、能力校验拒绝、submit_task 转发/回执/同请求重放/异请求冲突、未知结果刷新
  1 项）。

- 仍未完成：规划附件（依赖本地文件存储，当前明确 422 拒绝）；`planning_creations`
  与 `runtime-workflows`（`/runtime-workflows/*`）的会话创建分支；`session.create-and-start`
  的 `planningIntent` 分支。

## Phase 3 切片：实例诊断 `/admin/service`（2026-12-15）

- `AppState` 增加进程启动时间 `started_at`（UTC）与 `instance_id`
  （`AGENT_SERVER_INSTANCE_ID`，缺省 `srv_` + 随机 base64url），供诊断接口使用。
- 新增 `GET /api/v2/admin/service`（仅管理员，403 `admin role required`）：返回
  `endpoint`（`AGENT_SERVER_PUBLIC_ORIGIN` 优先，否则 forwarded/host）、`version`
  （`CARGO_PKG_VERSION`）、`database`=PostgreSQL、`databasePath`（去掉凭据的
  `host:port/db`，解析不到则为 null）、`databaseSchemaVersion`（Alembic 状态投影）、
  `coordination`=memory（无 Redis）、`instanceId`、`startedAt`、`uptimeSeconds`、
  `serverTime`。
- 分享链接与诊断接口共用一个来源解析函数（`routes::shares::public_origin_for`），
  管理员校验复用 `routes::admin::require_admin`。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **33 passed**（新增 member 403/admin 200、endpoint/版本/库版本/时区字段
  断言 1 项；fixture 配置无库名时 `databasePath` 为 null）。

- 仍未完成：`/admin/usage/report`、`/admin/usage/live` 与 `/usage/report|session|export`
  用量报表族；`/admin/settings` 尚未返回完整的 OAuth/邮件配置写接口。

## Phase 3 切片：已移除的旧目录路由（agents）（2026-12-15）

- 新增 `routes/agents.rs`，注册 `GET /api/v2/agents/{runtime}/model-catalog` 与
  `GET /api/v2/agents/{runtime}/permission-catalog`：始终先鉴权，只接受
  codex/acp/dsh 三个 runtime（其余 422；2026-12-15 起 claude/opencode 已删除），返回 410
  `agent_catalog_route_removed`，`use` 指向
  `/connectors/{connectorId}/runtimes/{runtime}/catalogs/{model|permission}`，
  与 Python 行为一致（不启动 Runtime、不发 Connector RPC）。
- 验证：clippy 通过；新增 PostgreSQL 集成 1 项（未鉴权 401、两个目录 410 及 `use` 字段、
  未知 runtime 422），`cargo test -p aa-server -- --test-threads=1` 总数为单元 25 passed、
  PostgreSQL 集成 **34 passed**。

- 仍未完成：Runtime 级目录子路由
  `/connectors/{connectorId}/runtimes/{runtime_id}/catalogs/{model,permission}` 尚未迁移，
  当前 410 中给出的替代路径在 Rust Server 侧还不存在。

## Phase 3 切片：Runtime 能力 / 目录 / 命令与自动启动（2026-12-15）

- 新增 `routes/runtime_control.rs`，注册：
  - `GET /api/v2/connectors/{id}/runtimes/{runtime_id}/capabilities`：
    转发 `runtime.capabilities`（无 limit，30s），回包必须有对象 `capabilitySet`，
    否则 502 `invalid_runtime_capabilities`；响应 `{connectorId, capabilitySet, serverTime}`；
  - `GET .../runtimes/{runtime_id}/catalogs/model` 与 `.../catalogs/permission`：
    分别转发 `runtime.modelCatalog` / `runtime.permissionCatalog`（`limit=200`），
    回包必须有对象 `catalog`，否则 502 `invalid_runtime_catalog`；响应
    `{catalog, serverTime}`；
  - `GET .../runtimes/{runtime_id}/commands`：转发 `runtime.commands`（`limit=100`），
    回包必须有数组 `commands`，否则 502 `invalid_runtime_commands`；响应
    `{commands, serverTime}`。
- 四个路由共用 `ensure_active_running`，对齐 Python `DeviceRuntimeService`：归属/不存在→404
  `runtime_not_found`；未激活→409 `runtime_not_started`；未配置→409
  `runtime_not_configured`；Connector 离线→503 `connector_offline`；`running` 直接使用；
  `starting` 且带合法 phase（code+message）→409 `runtime_starting`（retryable，不重发 start）；
  其余状态调用 `runtime.start`（`{runtime,runtimeId,name,config,configRevision}`
  ，90s），成功按回包 status/error/phase 落库（缺省 running），Remote 错误标记 `error`
  并回 409 `runtime_conflict` 或 502 `runtime_upstream_error`，离线标记 `unknown` 并回 503。
  `configRevision` 由 `updatedAt` 毫秒时间戳取 `[1, 2^53-1]`。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **35 passed**（新增真实 Connector WS 覆盖 capabilities/两份目录/commands 转发、
  非法响应 502、未激活与未配置 409、stopped 自动 start 后转发、start 冲突落库 error 1 项）。

- 仍未完成：运行时 config 的 JSON Schema 校验、敏感字段脱敏（`secretFields`/`schema` 输出）、
  创建/改配置前的 `runtime.validateConfig` 往返；`runtime.stop` 的会话结算与
  `PUT active=false` 停服链路；运行中 Runtime 的会话路由/`ensure_session_routable`。

## Phase 3 切片：Runtime 启停与会话结算（2026-12-15）

- `routes/runtime_control.rs` 新增 `settle_runtime_sessions` 与 `stop_runtime`：
  - 结算：将该 runtime 下处于 waiting/pending/running/stopping/waiting_approval/error/blocked
    的会话在单事务内清空 `session_active_runs` 并改回 `idle`，提交后按会话 owner 与当前
    `updated_seq` 发布 `HubEvent::SessionCommitted`（Dashboard 会重取页面）；
  - 停服：`stopped` 直接结算；否则先标记 `stopping` 并调用 `runtime.stop`
    （`{runtime,runtimeId}`，90s）；成功结算并标记 `stopped`；Remote 错误落库 `error` 并回
    502 `runtime_upstream_error`；离线时 `allow_offline=true` 标 `unknown` 且成功返回，
    `allow_offline=false` 回 503 `connector_offline`。
- `PUT .../runtimes/{id}/active` 对齐 Python `set_active`：`active=true` 先落库 active 再走
  `runtime.start`（失败按返回映射 409/502/503）；`active=false` 先落库 active=false 再停服
  （允许离线，状态落为 unknown）。
- `DELETE .../runtimes/{id}/config`：实例 active 或处于 running/starting/stopping/error/unknown
  时先要求 Connector 在线，再取消 active 并 `runtime.stop`（不允许离线，否则 503「connector
  must be online before deleting a running runtime」），停服成功后重新读取，若仍 active 或
  处于 starting/running/stopping/unknown 则 409 `runtime_conflict`；之后再执行原有的删除与
  retire 流程。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **36 passed**（新增真实 Connector WS 覆盖 active=true→runtime.start、
  active=false→runtime.stop 且 running 会话恢复 idle、活动运行记录清空、重复 stop 幂等、
  stop 失败落 error 且 active=0、离线删除运行中实例 503 共 1 项；既有 runtimes CRUD 测试仍通过）。

- 仍未完成：停服时对 `session_active_runs` 之外的 per-session 缓存清理（Rust 侧无 runtime
  state cache）；停服期间对队列调度器/通知订阅者的显式唤醒；`runtime.validateConfig` 与 config
  的 schema/secret 处理（下一片）。

## Phase 3 切片：Runtime 配置 schema 校验、敏感字段脱敏与 validateConfig（2026-12-15）

- 新增 `repo/secret_fields.rs`（Python `core/secret_fields.py` 的迁移）：按运行时类型自身的
  config schema 识别 `writeOnly` 字段（顶层或对象内一层），计算
  `{set, hint}`（≥16 字符时 `前7…后4`，≥8 时 `…后2`，否则 `…`），
  支持 `redact_config` / `merge_secrets`（保存时未提交的 secret 沿用旧值）/
  `secret_values`（长度 ≥4 才参与错误脱敏）/`scrub`（按长度倒序替换为 `***`）。
- 新增 `repo/runtime_config.rs`：引入 `jsonschema 0.18`（`default-features = false` +
  `draft202012`，无联网解析器），实现：
  - `validate_config_schema`（256 KiB 上限、根类型 object、拒绝远程 `$ref`/`$dynamicRef`、Draft 2020-12 编译）；
  - `config_schema_for_instance`（把 uiSchema 的 `requiredForNamedInstance` 并入 required）；
  - `validate_config` 产出 Python 形状的 `issues`（`path`/`message`/`validator`，message 已脱敏，
    按 path 排序）；
  - `public_view`（响应去掉 secret 值、写入 `secretFields`、错误信息里的 secret 替换为 `***`）；
  - `validate_for_runtime`（422 `invalid_runtime_config` + `issues`）。
- `routes/runtimes.rs`：
  - 所有响应（list/discover/create/get/patch/put_config/active/delete）过滤 `public_view`；
  - `POST /runtimes` 与 `PUT /runtimes/{id}/config`：提交值先经服务端 schema 校验（422 不落库、
    不发 RPC），再在 Connector 在线时调 `runtime.validateConfig`
    （`{runtime,runtimeId,name,config,configRevision}`，90s），Connector 返回
    `invalid_config`/`runtime_config_invalid` → 422 且不保存配置，其它错误 → 502
    `runtime_upstream_error`，离线 → 503 `connector_offline`；成功后落库/启动，失败时实例状态标
    `error` 并保存错误。`PUT config` 会 merge 旧 secret、按 `runtimeId != runtimeType` 决定是否
    使用 named 实例的 required；active 实例保存后先 stop 再 start 重启；非 active 且状态非
    stopped 时收敛为 `stopped`。
  - `POST /runtimes` 新建后若 `active=true` 直接 `runtime.start`；已存在同名实例沿用幂等返回。
- 验证：`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings` 通过；
  `cargo test -p aa-server -- --test-threads=1` 单元 25 passed、PostgreSQL 集成 **37 passed**
  （重写原 runtimes CRUD 测试为 mock Connector WS 全链路：schema 拒绝 422 含 issues、
  validateConfig 往返、Connector 拒绝不落库、active→start、delete→stop→retire；新增 secret 测试：
  创建响应无 secret 值 + `secretFields{auth.apiKey:{set,hint}}`、list/get 不泄露、PUT 缺省保留旧
  secret、validateConfig 错误信息脱敏为 `***` 共 2 项）。

- 仍未完成：运行时类型的 `configSchema` 校验（发现阶段目前只做 `valid_descriptor` 结构检查，
  未调用 `validate_config_schema`）；`runtime.stop` 后的 per-session 缓存清理；`/runtime-workflows`
  全族；`session.create-and-start`；见 `docs/performance/phase3-remaining-checklist.md`。

## Phase 3 切片：Connector 用量上报与计费（2026-12-15）

- 新增 `repo/usage_ingest.rs`，注册 `POST /api/v2/connector/usage`
  （Connector 访问令牌鉴权，复用 `require_connector`；用户令牌 401）：
  - 报文校验对齐 `UsageIngest`：仅 `records` 字段、1–250 条、未知字段拒绝、每条仅
    native origin、工具限 codex/antigravity/dsh/raccoon、精度限 call/bucket/day、
    `at` 必须带时区且年份 2000–2200、文本 key 1–256/4096 且无控制字符、11 个计数为
    严格非负整数（≤1e15）、至少一个计数存在；`effort` 仍静默忽略以兼容旧 Connector；
  - 计费：按事件时刻在 `model_usage_prices` 版本中取最近生效版本（早于首个版本时由首个版本
    承接，与 Python 的 `bisect_right` 语义一致），`day` 精度固定 base 价，其余按
    peak 窗口（`chrono-tz` 解析 IANA 时区，含跨周窗口）选 peak/base 费率；金额 =
    各 token 数 × 费率 / 1e6，`rust_decimal` 计算后以字符串绑定 numeric；
  - 会话键：native 为 `sha256(sessionId)`，splitrail 去掉 `<Tool Name>:` 前缀且 64 位十六进制时
    直接用该摘要（与 `usage_session_key` 一致）；
  - 幂等：`(user_id, tool, origin, event_id)` 冲突忽略并只统计新插入行；未知 channel/group
    自动建档；已删除（`deleted_at <= at`）的 channel/group 记录被丢弃；
  - 账号被删除/禁用返回 403 `account unavailable`；连接器被撤销返回 401。
- 依赖：`chrono-tz 0.10`、`rust_decimal 1.43`（新增，用于时区窗口与十进制计费）。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **38 passed**（新增覆盖：用户令牌 401、定价后上报计费与重复批幂等、
  后续改价不改历史记录、peak 窗口内/外分别计费与 `price_period`、channels/groups 自动建档、
  删除后迟到记录丢弃、9 类非法报文 422，共 1 项）。

- 仍未完成：`/usage/report`、`/usage/session`、`/usage/export`（汇总/时区/价格/CSV/JSON）、
  `/usage/import/{format}`、`/admin/usage/report|live`；首次定价后的历史未定价记录回填
  （Python `_fill_unpriced_usage`）尚未实现，从未定价时上报的记录会保持 `cost=0`；
  `used_models` 的 settings 空版本行为未变。

## Phase 3 切片：会话 Runtime 状态 / 目录 / 选择（2026-12-15）

- 新增 `repo/session_runtime.rs`，注册：
  - `GET /api/v2/sessions/{id}/runtime/state`：Connector 在线时调用 `session.state`
    （10s），校验回包 `sessionId/runtime/runtimeId` 绑定一致（否则 502 与 Python 相同文案），
    成功后按返回状态回写 `sessions.status` 并回填 `updatedSeq`；离线或 RPC 失败回退为 DB
    状态（`selections={}`），响应 `{state, serverTime}`；快照（`GET /snapshot`）改为用同一
    状态模型但不发 RPC；
  - `GET /api/v2/sessions/{id}/runtime/capabilities`：改为实时 `session.capabilities`
    调用，返回 `{connectorId, capabilitySet, serverTime}`；离线 409 `connector_offline`、
    超时 504 `runtime_capabilities_timeout`、其它 Remote 错误 502 原 code（此前为占位空集）；
  - `GET /api/v2/sessions/{id}/runtime/catalogs/model` 与 `.../catalogs/permission`：
    先 `ensure_session_runtime_running`（命名实例需按 runtime 类型匹配并自动 start，类型不符
    409「runtime instance type mismatch」），再用会话绑定 + `limit=200` 调
    `runtime.modelCatalog` / `runtime.permissionCatalog`（30s），非法回包 502
    `invalid_runtime_catalog`；
  - `PATCH /api/v2/sessions/{id}/runtime/selections`：体仅允许 `selections`（1–32 项，键
    非空 ≤64、值字符串或 null，其它 422）；离线 409；按键做 `catalog.model` /
    `catalog.permission` 实时能力校验（409 `session capability is unavailable: ...`）；
    `ensure_session_runtime_running`；转发 `session.selections.update`
    （`sessionId/runtime/runtimeId/selections/externalSessionId?`，30s）；回包 `ok=false`
    或绑定不符 → 502；成功返回 `{ok, state, connectorResult, serverTime}` 并发布
    `SessionCommitted`。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **39 passed**（新增真实 Connector WS 覆盖 runtime.state 落库与绑定校验、
  实时 capabilities、两份目录与非法回包、selections 能力校验/转发/拒绝/422 1 项；既有
  subagents/runtime 读取测试改为断言新响应结构与离线 409）。

- 仍未完成：`session.state` 的共享状态缓存（Python 用 Redis 缓存最新 runtime state，Rust 当前
  每次读实时/DB）；catalog 的持久化（`connector_runtime_catalogs` 仅在 Connector 通知入库，
  会话快照仍返回空 `catalogs`）；`runtime.selections` 后的 protocol 更新广播仅在会话事件中体现；
  `section.create-and-start` 与 `runtime-workflows` 仍缺。

## Phase 3 切片：OAuth 元数据与已移除的协议能力路由（2026-12-15）

- 新增 `routes/oauth.rs` 并注册 `GET /api/v2/.well-known/oauth-authorization-server`
  （无鉴权）：按 `AGENT_SERVER_PUBLIC_ORIGIN` 或 forwarded/host 头生成 `issuer`，
  `authorization_endpoint`/`token_endpoint` 为 `/api/v2/oauth/authorize|token`，
  `response_types_supported=["code"]`、`grant_types_supported=["authorization_code"]`、
  `code_challenge_methods_supported=["S256"]`；授权/换取/用户信息流程仍未迁移。
- 新增 `GET /api/v2/connectors/{id}/protocol/capabilities` 的移除占位（`routes/connectors.rs`）：
  未鉴权 401、未知或他人 Connector 404，已存在则 410
  `connector_protocol_capabilities_route_removed`，`use` 指向
  `/connectors/{connectorId}/runtimes/{runtimeId}/capabilities`。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **40 passed**（新增 metadata 字段与 forwarded 头推导、410 占位与 401/404
  1 项）。

- 仍未完成：OAuth 授权码全流程（`/oauth/authorize` GET/POST、`/oauth/token`、
  `/oauth/userinfo`、PKCE 与第一方客户端注册表）、`/auth/oauth/start|callback|finalize`、
  `POST /auth/email-code` 与 Resend 发送。

## Phase 3 切片：runtime-workflows 会话动作（2026-12-15）

- 新增 `repo/workflows.rs` 与 `routes/runtime_workflows.rs`，注册 6 条会话侧路由（7 个方法）：
  - `GET/POST /api/v2/runtime-workflows/sessions/{id}/configuration`：分别转发
    `session.configuration.get`（需 `session.configuration.read`）与
    `session.configuration.update`（需 `session.configuration.update`；体校验
    expectedRevision 0..2^53-1、operationId 1–160、values ≤128 且仅字符串/布尔）；
  - `GET .../sessions/{id}/tree`：`limit=500` + 可选 `cursor`，需
    `session.execution_position.read`；
  - `POST .../sessions/{id}/position`：校验 fileEntriesDigest/sourceEpoch/positionRevision/leafId
    后转发 `session.position.select`，需 `session.execution_position.select`；
  - `POST .../sessions/{id}/close`：校验 ownerGeneration/closeOperationId，需 `session.close`；
  - `POST .../sessions/{id}/operations`（202）：operationId/expectedGeneration/values 校验，
    按 operation 名映射能力（authentication.status→session.authentication.read、
    resources.get→session.resources.read、resources.reload→session.resources.update、
    queue.get→session.queue.read、queue.clear→session.queue.update、
    message.follow_up→session.follow_up、session.rename→session.rename、
    session.fork→session.fork、directories.add→session.directories.update、
    tools.set→session.tools.update），转发 `session.agent.operate`；
  - `POST .../sessions/{id}/recover`（202）：校验 operationId/expectedGeneration/cliExited/
    sourceRevision，需 `session.recover`。
- 公共语义对齐 Python：会话不存在 → 404「操作不存在。」；先确认 runtime 实例存在（否则
  404 `runtime_not_found`），再实时读 `session.capabilities` 并检查 supported/allowed
  （`session.close`/`session.recover` 允许 available=false），不满足 → 409
  `capability_unavailable`「该会话当前不能执行此操作。」；动作 RPC 以 `runtime/runtimeId/sessionId`
  + 校验后的字段转发（20s），非对象回包 → 502 `invalid_runtime_response`；Connector
  离线/超时/Remote 错误 → 503 `{code,message,queryBeforeRetry:true}`。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **41 passed**（新增真实 Connector WS 覆盖 configuration 读写、能力缺失 409、
  tree/position/close(available=false 仍放行)/agent.operate 能力映射/ recover 202 与 503
  `queryBeforeRetry`、422 校验与 404 会话 1 项）。

- 仍未完成：`POST /runtime-workflows/preparations`、`/creations`（workflow 预约、附件与
  planningIntent/goalIntent 分支）、`GET /runtime-workflows/{kind}/{identifier}`、
  `/{kind}/{identifier}/responses|cancel` 与 `runtime_workflows` 表。

## Phase 3 切片：会话创建（`POST /sessions` 与 `/sessions/create-and-start`）（2026-12-15）

- 新增 `repo/session_create.rs`，注册 `POST /api/v2/sessions`（与 `GET` 同路由）与
  `POST /api/v2/sessions/create-and-start`：
  - `POST /sessions`：字段白名单（connectorId/projectId/runtime/runtimeId/externalSessionId/
    title/cwd/selections，未知字段 422）；Connector 归属 404；项目归属 404「project not found」；
    项目 connector 不匹配或 cwd 归一化不匹配 → 422 `project_workspace_mismatch`；cwd 缺省取项目
    workspace；`runtimeId` 必须等于 runtime 或 `rti_*` 格式；命名实例需先 ensure running；
    无 `externalSessionId` → 422「new sessions must use /sessions/create-and-start」；插入
    `origin='platform'` 会话行（标题按空白折叠并截断 48 字符）并返回
    `{session, connectorResult:null}`、发布 Dashboard 事件。
  - `POST /sessions/create-and-start`：额外校验 content 必填；`/goal` 前缀（未显式 goalIntent 时）
    生成 goalIntent 并剥离前缀，goal 必须有非空目标（422 `goal_objective_required`）；
    `/plan` 前缀解析（裸 `/plan` → 422，`/plan off` → 422，带任务内容 → planningIntent）；
    goalIntent 与 planningIntent 同时存在 422 `goal_and_plan_creation_conflict`，
    goalIntent.operationId 与 clientMessageId 不一致 422 `goal_creation_identity_mismatch`；
    attachments 当前 422 明确拒绝，runtimeOptions 非空 422 拒绝；Connector 离线 409；
    goalIntent → 实时 `runtime.capabilities` 需 `session.goal`，planningIntent 需
    `session.planning`（否则 409 `runtime capability is unavailable: ...`）；
    `runtime_workflows(kind=goal_creation)` / `planning_creations` 预留按
    `(connector, runtime, operationId)` 幂等（同指纹返回既有结果，异指纹 409）；会话行插入后
    转发 `session.create`（`runtime/runtimeId/sessionId/content/title/cwd/selections/
    goalIntent/planningIntent/clientMessageId`，60s）；成功写入 `session_active_runs` 并更新
    `external_session_id`/`last_synced_at`；失败按 Connector 离线/超时/Remote/非对象/绑定不符/
    业务拒绝分别返回 409/502 与 Python 相同的 `platformSessionCreated/resultUnknown/
    retryable` 字段；业务拒绝且证明平台未创建（created=false、messageAccepted=false、同 id）
    时删除空会话行。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 25 passed、
  PostgreSQL 集成 **42 passed**（新增真实 Connector WS 覆盖校验失败不建行、cwd 不匹配 422、
  正常创建转发/标题折叠/活动运行落库、明确拒绝删除空行、绑定不符 502、`POST /sessions`
  缺 externalSessionId 422 与指定 external 200 1 项）。

- 仍未完成：`create-and-start` 的内联附件（fileId/name/mediaType/size/sha256/contentBase64）
  与文件落盘、`runtime.attachment` 能力校验；`runtimeOptions`；goal creation 的
  `reserve_goal_operation`/`mark_goal_dispatched`/`save_goal_operation` 回执与 connector
  回包 `goal` 字段处理；`usage_events` 记录（session_created/message_sent）；创建后的
  protocol 更新广播。

## Phase 3 切片：第一方 OAuth 授权码流程（2026-12-15）

- 新增 `repo/oauth.rs`（第一方客户端注册表与授权码仓储）与 `routes/oauth_flows.rs`，注册
  `GET|POST /api/v2/oauth/authorize`、`POST /api/v2/oauth/token`；未改动已有
  `routes/oauth.rs` 的元数据路由语义。
  - 仅保留两个公开第一方客户端：`agents-anywhere-mobile`（精确匹配
    `agents-anywhere://oauth/callback`）与 `agents-anywhere-dsh-plugin`（仅允许
    `http://127.0.0.1:<port>/oauth/callback`，port 1024–65535）；`agents-anywhere-desktop`
    已删除，`tokens-anywhere` 可选机密客户端本轮不迁移，两者均返回 404。
  - `GET /oauth/authorize`：必填 query（`response_type=code`、`client_id`、`redirect_uri`、
    `code_challenge` `[A-Za-z0-9_-]{43}`、`code_challenge_method=S256`、`scope`、`state`），
    Bearer 用户令牌必需（缺失/无效 401，禁用 403）；dsh-plugin 要求 `state` 1–512 字符；
    成功返回 302 到 `redirect_uri?code=...&state=...`，响应头 `Cache-Control: no-store`、
    `Pragma: no-cache`、`Referrer-Policy: no-referrer`。
  - `POST /oauth/authorize`：Bearer 必需，JSON 白名单字段（未知字段/类型错误 422）；
    `approved=false` → `{redirectUrl:"<uri>?error=access_denied&state=..."}`；
    `approved=true` → 生成授权码并返回 `{redirectUrl, serverTime}`；`redirectUrl` 使用
    `urlencode`（`quote_plus`）语义，JSON 响应头同上。
  - `POST /oauth/token`：`application/x-www-form-urlencoded`，`grant_type` 非
    `authorization_code` 422；未知客户端 404；`redirect_uri` 必须符合客户端规则（否则 400
    "redirect uri is not allowed"）；`code_verifier` 必须 `[A-Za-z0-9._~-]{43,128}`（否则 400）；
    授权码 SHA-256 哈希存 `oauth_authorization_codes`，5 分钟过期、一次性消费、同 client 精确
    redirect 匹配与 PKCE S256 校验，失败/过期/重放统一 400 "invalid or expired authorization
    code"（公开客户端重放不删除已消费行）；用户禁用 403 "account disabled"；成功返回
    `{access_token, token_type:"Bearer", expires_in:604800, scope, refresh_token:null}`，响应头
    no-store。`oauth_clients` 在首次生成授权码时按 `(id, name, redirect_uris_json)` 插入
    （`ON CONFLICT DO NOTHING`）。
- 未迁移：`/api/v2/oauth/userinfo`（资料 token 与 `tokens-anywhere` 签发路径未实现）；可选机密
  客户端 `tokens-anywhere`（`AGENT_SERVER_TOKENS_ANYWHERE_CLIENT_SECRET` /
  `AGENT_SERVER_TOKENS_ANYWHERE_REDIRECT_URI` / `AGENT_SERVER_SECRET` 配置与 503 行为）。
- 验证：clippy 通过；`cargo test -p aa-server -- --test-threads=1` 单元 33 passed、
  PostgreSQL 集成 44 passed（新增 2 项 OAuth 集成：dsh-plugin GET 授权→错误 verifier 400→
  redirect 不匹配 400→成功交换→`/auth/me`→重放 400；mobile POST 授权/拒绝、未知字段 422、
  过期码 400、非法 challenge 422、未认证 401、tokens-anywhere/desktop 404、端口边界 422、清理
  oauth 行）。

## Phase 3 切片：用量报表 / 会话明细 / 导出 / 管理员用量（2026-12-15）

- 新增 `repo/usage_report.rs`（约 2,380 行，由子代理实现后主代理复核）与
  `routes/usage_reports.rs`，注册：
  - `GET /api/v2/usage/report`：严格解析 query（32 KiB/128 字段上限、非可重复标量重复 422、
    字段白名单、每组筛选 ≤32 值、`period` today/7d/30d/90d/all/custom、自定义日期仅 custom、
    IANA 时区校验并回退到用户 display 时区）；按 Python 语义做有效事实过滤（同
    tool+session_key+source_day 的 native/ledger 隐藏低优先级 origin）、按用户时区投影
    report_day/weekday/hour、GROUPING SETS 单扫描产出 totals/days/hours/dayHours/dayOnly/
    rankings/largestSessions/options/peak；`tokens` = 四类 token 之和，`costCny` 去尾零，
    `averageCostCny` 12 位四舍五入，`cacheHitRate` 排除 splitrail 与缺 input 的事实；
    `period=all` 的 `fromDate/toDate` 回退为首末有数据的日期（与 Python 一致）。
  - `GET /api/v2/usage/session`：`tool` 恰好出现一次（多个 422）、`sessionId` 1–256 无控制
    字符；兼容 native 与 splitrail 前缀别名会话键；返回 `{display, totals, cacheHitRate,
    turns}`，turns 按首个事件时间排序。
  - `GET /api/v2/usage/export`：`format=summary-csv|calls-csv|json`，无 format 422；
    CSV 表头与 14/25 列字段、CRLF、按需引号、以 `= + - @`（含全角）或制表符/换行开头加 `'`
    防表格注入；JSON 为 `{report, records}`；事实上限 100,000（超出 422）；
    `Content-Disposition: attachment; filename="usage-summary.csv"/"usage-calls.csv"/"usage.json"`。
  - `GET /api/v2/admin/usage/report`（仅管理员，`from`/`to`/`tz` 日期范围 ≤366 天）与
    `GET /api/v2/admin/usage/live`（仅管理员；`onlineConnectors`/`totalConnectors`/
    `runningTurns`/`activeUsers15m`/`serverTime`）。
- 已知差异：报表未实现 Redis/内存缓存与预热；`/admin/usage/report` 的统计口径依赖
  `usage_events`/`usage_hourly_*` 表，但 Rust 侧尚未写入这些事件（只有 Python 写入），
  Rust 服务独立运行时该接口返回空统计。
- 验证：`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings` 通过；
  `cargo test -p aa-server -- --test-threads=1` 单元 33 passed、PostgreSQL 集成 **45 passed**
  （新增用量报表/会话/导出/管理员 1 项，覆盖有效事实去重、成本与 cacheHitRate、custom 范围、
  6 类 query 422、session 双 tool 422、三种导出格式与防注入、管理员 403/200 与 live 字段）。

- 仍未完成：`POST /usage/import/{format}`（dsh-ledger/splitrail/synthetic 解析与
  `historical` 入库）、首次定价后的历史记录回填（`_fill_unpriced_usage`）、用量报表缓存/预热；
  `usage_events` 与 `usage_hourly_*` 写入路径（`UsageRecorder`）仍未迁移，导致管理员用量统计
  在纯 Rust 部署下为空。

## Phase 3 切片：文件与附件存储、上传下载、缩略图与 fs 预览/传输（2026-12-16）

- 新增 `files.rs`（本地 blob 存储，镜像 `infra/files/local.py`）：每会话一目录，
  `<file_id>.bin` + `<file_id>.json` sidecar；流式写 `<file_id>.bin.part` 边写边算 sha256，
  完成后 rename 原子替换；`UploadTooLarge`/`UploadEmpty` 语义与 Python 一致。
  `AGENT_SERVER_FILES_LOCAL_ROOT`（缺省 `agent-server-<db>.files`，与 Python 一致）、
  `AGENT_SERVER_FILES_BACKEND` 仅支持 local（其它值启动报错）。`AppState.files` 注入存储。
- 新增 `thumbnails.rs`（`image` crate 纯 Rust 解码 JPEG/PNG/WebP/GIF/BMP，16 MP 像素预算，
  WebP 编码，宽度吸附 256/512/1024、默认 512，`<file_id>.thumb-<w>.webp` 缓存）。
- 新增 `routes/session_files.rs`：
  - `POST /sessions/{id}/attachments`（multipart，1–5 文件、单文件 ≤25 MiB；空文件 422、
    超限 413、超数量 422；流式写盘 + 后台预热 512 缩略图；返回 UploadedAttachment 列表）；
  - `GET /sessions/{id}/attachments/{file_id}`（sha256/size 校验 + base64 JSON）；
  - `GET .../attachments/{file_id}/open`（Bearer 或 `?token=` 用户访问令牌；流式 +
    ETag/If-None-Match 304 + immutable Cache-Control + Content-Disposition/X-File-*）；
  - `GET .../attachments/{file_id}/thumb`（`w` 吸附 256/512/1024；`<sha>-w<w>` ETag 304）；
  - `GET /sessions/local/{sid}/{file_id}?token=`（`local_file` 签名令牌 5 min，校验
    sessionId/fileId；损坏 blob 500）。
- `routes/shares.rs` 新增 `GET /public/shares/{share_id}/attachments/{file_id}`（按
  `allowed_file_ids_json` 限制，ETag + `private, max-age=3600`）；`routes/connector.rs`
  新增 `GET /connector/sessions/{sid}/attachments/{fid}/content`（Connector Bearer，
  session 归属该 Connector，X-File-Name/X-File-Sha256/ETag）。
- 新增 `fs_transfers.rs`（单进程有界 channel 中继，8 块背压，300 s TTL）与
  `routes/connector_files.rs`：`/connectors/{id}/fs/list|read|preview-token|readText|write`、
  `GET /connectors/{id}/fs/transfers/{tid}`（`fs.uploadPreparedDownload` 触发 + 流式响应）、
  `POST /connectors/fs/preview-session`（单次消费 `fs_preview_tokens`，签发 15 min
  `fs_preview_access`）、`fs/preview/readText|read`、`PUT /connector/fs/transfers/{tid}`
  （Connector 上传侧）；`resolve_workspace_path` 兼容 POSIX 与 Windows 路径
  （`~`、`/C:/...`、盘符、`..` 归一）。预览打开令牌落库 `fs_preview_tokens`，消费使用
  条件 UPDATE（`consumed_at IS NULL AND expires_at >= now`）。
- 已知差异/未完成：S3 后端未迁移（仅 local）；`open` 未实现多段 Range 响应（完整流 + 304）；
  `create-and-start` 的内联附件与 `runtime.attachment` MIME 策略校验仍未迁移；
  MIME 猜测只覆盖常见扩展名；缩略图为无损 WebP（Python 为 quality=76 有损，字节数不同）。
- 验证：`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings` 通过；
  `cargo test -p aa-server -- --test-threads=1` 单元 **46 passed**、PostgreSQL 集成
  **48 passed**（新增 3 项：上传/下载/open/thumb/签名本地 URL/篡改 500/空文件 422；
  分享附件与 Connector 内容下载；fs 路由转发/预览令牌单次消费/transfer 中继）。

## Phase 3 切片：runtime-workflows 准备/创建/应答/取消（2026-12-16）

- 新增 `repo/runtime_workflows.rs` 与 `routes/runtime_workflows.rs` 的 5 条路由：
  `POST /runtime-workflows/preparations`（202）、`POST /runtime-workflows/creations`（202）、
  `GET /runtime-workflows/{kind}/{identifier}`、`POST .../responses`、`POST .../cancel`。
  - request 校验镜像 pydantic：extra=forbid 白名单、字段长度/整数范围、`selections` 仅
    model/permission、`configuration` ≤128 项 str|bool、`planningIntent{mode:"plan",operationId}`、
    附件 ≤10 且 `size`/`sha256` 一致性（base64 解码失败 422 `invalid_attachment`，总量 >32 MiB
    422 `attachments_too_large`）、空消息且无附件 422。
  - `runtime_workflows` 表读写：`put_row` 同 `(user_id,kind,id)` 冲突按 `input_digest`
    （Python `json.dumps(sort_keys,separators=(",",":"),ensure_ascii=False)` 的 sha256）判定
    同请求重放或 409 `operation_conflict`，creation 非拒绝态时校验并占用 preparation
    `consumed_by`（`准备已绑定另一创建操作。` 409）；`reject_unreserved_creation` 在事务里
    回写拒绝结果并释放 preparation；`reservation_rejection` 形状与 Python 一致。
  - `prepare`：runtime 不存在/未 running（409 `runtime_not_running`）、实时
    `runtime.capabilities` 需 `runtime.workspace.prepare`（否则 422 `workflow_unsupported`）、
    项目归属（422 `project_workspace_mismatch`）、`prep_`+fingerprint[:40] 幂等 ID、
    `workspace.prepare`（20s）→ 存结果 → `WorkflowView`（protocolVersion 1.1/1.2 规则一致）。
  - `begin`：`workspace.preparation.reserve`；`reserved:false` 需 failure.code/message 否则
    502 `invalid_runtime_response`，拒绝则 `reject_unreserved_creation`；`reserved:true` 时插入
    platform 会话行（`model_selection_id`/`permission_selection_id`、标题折叠截断、cwd 取
    preparation.request.cwd），持久化内联附件（`file_`+fingerprint[:40]，同 ID 幂等），转发
    `session.creation.begin`（含 `attachments`/`timelineAttachments`）；无 beginning 时
    `session.creation.get`。
  - `respond` 对 rejection 返回 409 `not_pending` 并转发 `workspace.preparation.respond` /
    `session.creation.respond`；`cancel` 对 rejection 直接返回视图，否则转发
    `workspace.preparation.cancel` / `session.creation.cancel` 并保存结果。
  - Connector 离线/超时/Remote → 503 `{code,message,queryBeforeRetry:true}`；非对象回包 502
    `invalid_runtime_response`。
- 已知差异：Rust 未对回包中的 `catalog` 做 ProtocolModelCatalog schema 校验（Python 会校验并
  返回 502 `invalid_runtime_response`）；`begin` 的 `save_user_uploaded_file` 未做 session 级
  写围栏（依赖单文件原子替换）。
- 验证：`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings` 通过；
  `cargo test -p aa-server -- --test-threads=1` 单元 **46 passed**、PostgreSQL 集成
  **49 passed**（新增 1 项：prepare → get → creation reserve/附件落盘/session 行 → respond →
  cancel，以及 reserve 拒绝 202、拒绝后 responses 409 `not_pending`、同 ID 异体 409
  `operation_conflict`、未知字段/kind 422）。

## Phase 3 切片：用量导入、历史定价回填与 tokens-anywhere profile（2026-12-16）

- 新增 `repo/usage_import.rs`：按 Python `services/model_usage_import.py` 移植
  dsh-ledger / splitrail / synthetic 三解析器；确定性记录 ID（Python 同口径排序紧凑 JSON +
  ASCII 转义 sha256 + 出现序号）；严格计数/日期/时区/时间戳校验与通知文本；单元测试断言
  与 Python 实算 ID 完全一致。
- `routes/usage.rs` 新增 `POST /usage/import/{format}`：Bearer 用户鉴权、32 MiB JSON 上限、
  Content-Type 415、format/时区/解析错误 422、重复导入幂等；`repo/usage_ingest.rs` 抽出
  `ingest_for_user(historical)`，历史导入取最新价格版本；`usage_settings.rs` 首次定价时
  回填无价格的既有事实（`price_id`/`price_period`/`cost_cny`），并修正价格生效时间文本解析。
- OAuth：`repo/oauth.rs` 支持 env 配置的 `tokens-anywhere` 机密客户端（强密钥 + 精确 HTTPS
  回调校验）、授权码不建公开客户端行、重放删除授权码撤销 profile token；`routes/oauth_flows.rs`
  支持同意页跳转、scope/state 校验、client_secret 常量时间校验与 5 分钟 `oauth_userinfo`
  资料 token 签发；新增 `GET /oauth/userinfo`（401 + `WWW-Authenticate`）。
- 个人自用范围决定：终端/Shell 25 条、邮件/外部 IdP 4 条、S3 后端、多段 Range、
  `create-and-start` 内联附件/MIME 策略、`UsageRecorder` 等未继续迁移。
- 验证：`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings` 通过；
  `cargo test -p aa-server -- --test-threads=1` 单元 **53 passed**、PostgreSQL 集成
  **51 passed**（新增 2 项：用量导入/回填/历史定价；tokens-anywhere 授权→token→userinfo→
  重放撤销）。

## 个人自用精简：删除冗余功能与 Rust 对齐（2026-12-16）

- **终端/Shell 整体删除**：Python `api/{connector_terminal,sessions_terminal,connector_shell}.py`、
  terminal/shell 服务与 broker、Connector 本地终端/Shell 后端与 relay、相关测试与 Redis 状态；
  释放 `connector_terminal_roots` 写入逻辑（表定义保留避免迁移变更）。
- **邮件/外部 IdP/tokens-anywhere 删除**：删除 `/auth/email-code`、`/auth/oauth/*`、
  `/oauth/userinfo`、Resend 与外部 OAuth 服务、tokens-anywhere 客户端与 profile token；Rust 同步
  移除对应实现；Android 删除发码/验证码绑定 UI，仅保留邮箱绑定。
- **管理员用量与 UsageRecorder 删除**：删除 `/admin/usage/*`、`UsageRecorder`、usage_events/hourly
  写入与清理；用户模型用量报表/导出/导入保留；Rust 删除 admin usage 路由与聚合代码。
- **Rust 静态登录页**：复制单文件登录页到 `rust/aa-server/web/index.html`，新增 `GET /`、`GET /login`，
  单元测试校验 plugin-oauth/mobile-oauth 入口；Rust auth/admin 同步去掉邮件验证码与外部 OAuth 设置。
- **仓库清理**：删除根目录 AI Studio React 原型、`DESIGN.md`、Vite/TS/package 配置、`CHANGELOG.md`、
  空的 `antigravity-bridge/`；更新 AGENTS/PROJECT/API 文档并刷新插件打包 Connector 快照。
- 验证：Rust 单元 54、PostgreSQL 集成 50；Connector 1440 passed/2 skipped；Android 单测与 Debug 构建
  通过；Server 测试分组全量通过（1158 条收集，backend-mvp 219 passed/14 skipped）。
