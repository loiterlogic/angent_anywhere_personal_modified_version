# Phase 2–4 本轮验证记录（2026-12-15）

> **历史文档说明（2026-12-17 Phase 8）**：Python 参考实现 `server/`、`connector/` 已从仓库删除；
> 下文中的 `server/...`、`connector/...`、`uv run`、`pytest` 等路径与命令仅作历史记录，
> 当前生产实现是 `rust/aa-server`、`rust/aa-connector` 与 `dsh-plugin/`（见 PROJECT.md）。

本文件记录本轮 Rust 数据面/Connector 核心切片的可重复验证结果。所有数据来自
本机一次性 PostgreSQL 17 容器（`127.0.0.1:55432/aa_rust_test`，由现有
`agents_anywhere_test` 模板复制并执行 `aa-server migrate`）和本机调试构建，
不代表生产或公网延迟。

## 验证命令

```bash
cd rust
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
AA_TEST_DATABASE_URL=postgres://agents_anywhere:...@127.0.0.1:55432/aa_rust_test \
  cargo test --workspace -j 1
cargo test -p aa-connector --test usage_golden -- --ignored --nocapture
../scripts/check-contract-drift.sh
```

## 结果摘要

| 检查 | 结果 |
| --- | --- |
| `cargo fmt --all --check` | 通过 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 通过 |
| `cargo test --workspace -j 1` | **61 passed, 1 ignored**（见下） |
| 契约生成物漂移检查 | 通过 |
| 65,500 行 DSH JSONL 扫描（`--ignored` 测试） | seen 65,500 / inserted 65,500，2.384 s，最大 RSS 47,372 KiB |

测试分布：

- `aa-server` 单元测试 24 项（认证令牌/口令、时间线投影、游标、事件 ID、幂等哈希等）；
- `aa-server` PostgreSQL 集成测试 5 项：schema 迁移幂等与基线、时间线写入事务+标题投影+
  latest 摘要、16 并发写入修订号连续、HTTP 路由与幂等键（含 409 冲突）、
  Dashboard delta WS 与 Session WS 实时推送；
- `aa-connector` 单元测试 21 项：状态库事务、旧文件迁移成功/回滚、队列背压/
  租约/ack+checkpoint、用量解析、supervisor 请求响应与崩溃隔离；
- `aa-connector` 黄金测试 1 项：DSH/小浣熊记录与 Python 实现逐字段一致；
- 原有 `aa-core` / `aa-contract` 10 项保持通过。

## 已知边界

- 集成测试里的会话实时/Dashboard 测试使用同一进程内状态；跨进程票据共享（Python
  发券、Rust 消费）尚未实现，切流前必须统一票据来源。
- 没有运行 500 会话 Rust 首屏载荷/压缩测量，也没有 `kill -9`/PG 重连故障注入；
  Phase 2 退出标准仍缺这些验证。
- 65,500 行测量使用 debug 测试二进制与内存中 SQLite 状态文件（临时目录），只证明
  记录数一致和当前实现资源占用，不作为与 Python 扫描器的速度对比基线。
- Phase 3 仍依赖 Python Server 提供大部分 API 与 Redis；Phase 4 网络传输与
  Codex/Claude/Antigravity 解析器未迁移。

---

# Phase 5–6 本轮验证记录（2026-12-15，续）

本文件记录 Phase 5（Android 数据/实时层）与 Phase 6（DSH 插件瘦身与本地控制面）
本轮落地的可验证切片。**两个阶段的完整退出标准仍未达成**，下面分别列出已完成项与
剩余缺口。所有数据来自本机无真机环境。

## Phase 5 本轮完成

- **持久离线发件箱**（`android/app/src/main/java/com/agentsanywhere/app/feature/outbox/`）：
  - SQLite WAL/普通数据库 `aa_outbox.db`，按 `(server origin, userId)` 账户作用域隔离；
  - `(scope, kind, idempotency_key)` 唯一约束去重，支持消息发送/steer 与 notice 响应两类动作；
  - 租约领取（防止并发/进程重启后重复投递）、指数退避重试（2 s 起、上限 5 min）、
    永久拒绝标记 failed；
  - `revokeSession` 删除该会话待发送动作并保留有界 tombstone，拒绝迟到的旧页面/广播入队；
  - 退出登录/切换账号时按账户作用域清理待发送队列。
- **发送链路接入**：
  - `SessionDetailController.sendMessage` 在网络/5xx 等瞬时失败时把消息写入发件箱并返回
    `outboxQueued`，页面保留 pending、清空草稿；恢复网络或重新启动后在
    `AgentsAnywhereApp` 按账户 flush；
  - 打开会话时从发件箱回填 pending 乐观消息，进程被杀后草稿/待发消息不丢；
  - `NotificationReplyReceiver` 与 `NotificationApproveReceiver` 复用同一个发件箱与
    `OutboxDispatcher`；通知批准使用 `noticeId:actionId` 稳定键，与页面 `respondNotice`
    成功后的清理共享同一幂等记录；
  - 访问被拒（403/404）触发 `revokeSession`，撤销后不会迟到重发。
- **验证**：
  - 新增 13 项单测：`OutboxStoreTest` 5 项、`OutboxDispatcherTest` 5 项、
    `SessionOutboxIntegrationTest` 3 项（离线发送后同幂等键重试、进程重启回填、
    通知/页面共享 notice 幂等键）；
  - Android `testDebugUnitTest`：**292 passed / 0 failed**（55 个测试类）；
  - `assembleDebug`：通过（APK 为本地构建产物，未安装真机）。
- **Phase 5 未完成（退出标准缺口）**：
  - 未实现进程级 `RealtimeSession` 与多路复用协议 v3；当前页面与
    `SessionMonitorService` 通过 `DashboardConnectionBroker` 共享一条 Dashboard WS，
    但会话 WS 仍是独立连接，尚未合并为一条控制连接；
  - 未引入 Room（使用内置 SQLiteOpenHelper）与统一 `CacheManager`；现有
    `OfflineReadCache`、会话热缓存、Markdown/用量缓存仍由各自作用域清理；
    tombstone 持久化只覆盖发件箱，未覆盖全部缓存；
  - 离线发件箱仅覆盖直接发送/steer；排队/中断（queue/interrupt）仍走原有失败路径，
    附件上传仍要求先联网完成；通知批准在断网时仍需先读到 notice 才能入队；
  - 未完成大文件 Compose 拆分、Baseline Profile/Macrobenchmark、图片降采样与真机
    前后台/杀进程/飞行模式/低内存/字体放大验收；未做 v2/v3 Server 兼容矩阵真机测试。

## Phase 6 本轮完成

- **Connector 二进制打包/校验/原子替换**（`dsh-plugin/src/host/connector/binary.ts`）：
  - 清单（`connector-binary-manifest.json`）校验：平台条目、相对路径安全（拒绝绝对路径与
    `..`）、SHA-256、大小、版本与 `contractVersion`；
  - 安装到 `<stateRoot>/connector-bin/<version>/`：先校验源文件，再暂存复制、fsync、
    chmod 0755、二次校验后同文件系统 rename；写入 `current.json`，保留 `previous.json`；
  - 损坏/缺失二进制返回不可用，`rollbackConnectorBinary` 校验上一版后交换指针；
  - 兼容性规则：同 major、minor 差 ≤ 1、控制契约版本一致，不静默跨版本降级。
- **凭据/状态事务化**（`dsh-plugin/src/host/storage/transaction.ts`）：
  - 写前备份 + 持久 intent journal + 原子写；中途失败立即回滚，进程中断留下的 journal
    在下次 manager 加载时由 `recoverStateTransactions` 回滚；
  - `OnboardingManager` 启动时恢复未完成事务；退出登录/切换服务器用同一事务同时删除
    `account.json` 并写入新 `settings.json`，失败不会留下半套凭据。
- **脱敏诊断包**（`dsh-plugin/src/host/diagnostics/bundle.ts`）：
  - 导出 gzip JSON 到 `<stateRoot>/diagnostics/`，返回路径、SHA-256、字节数；
  - 递归脱敏 password/token/secret/authorization 等字段与 Bearer、URL 凭据、邮箱、
    `mk_` 令牌；状态文件只记录是否存在与大小，不复制内容；日志按条数/行长度截断；
  - 增加 Host RPC `exportDiagnostics` 与设置“维护”区“导出诊断包”按钮及结果展示。
- **Rust 侧契约探针**：`aa-connector version` 输出 `{version, schemaVersion, contractVersion}`
  （`rust/aa-connector/src/lib.rs` 的 `CONNECTOR_CONTRACT_VERSION = 1`）。
- **验证**：
  - 插件 3 套 typecheck（host/client/scripts）通过；
  - 插件单测 **23 passed / 0 failed**（新增 `connector-binary` 4 项、`state-transaction` 4 项、
    `diagnostics-bundle` 2 项，原有子智能体 13 项保持通过）；
  - `tsdown` 重建 `lib/`、`scripts/check-build.ts` 通过、`scripts/test-locale.ts` 与
    `check-dependency-dedupe.ts` 通过；
  - Rust `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`、
    `cargo test --workspace -j 1`（61 passed, 1 ignored）通过；`scripts/check-contract-drift.sh`
    通过。
- **Phase 6 未完成（退出标准缺口）**：
  - Rust `aa-connector` 仍未实现认证 WebSocket 传输、RPC 分发、本机文件/终端/指标/电源
    操作及 Codex/Claude/Antigravity 解析器，无法替代 Python Connector；插件仍启动
    `uv` + Python 运行环境，`lib/bundled-connector` 仍打包 Python 源码；
  - 二进制管理器与清单/回滚逻辑已实现并有测试，但尚未把 `SourceConnector` 启动路径切到
    已安装 Rust 二进制，也未提供跨平台预编译二进制与打包产物；
  - 未接入 WASM 核心统一投影/哈希；未完成同步队列 v3 与统一 `state.db` 的端到端切换；
  - 未做真实 DSH GUI 全新安装—登录—启动—同步—诊断流程，也未覆盖插件升级、磁盘满、
    无网络、二进制损坏等端到端场景。


## Phase 5 续：统一 CacheManager（2026-12-15）

- 新增 `android/app/src/main/java/com/agentsanywhere/app/feature/cache/CacheManager.kt`：
  - 账户作用域缓存统一注册/清理入口，`register(name, clearer)` 按名字替换、`unregister`、
    `onAccountScope` 跟踪当前账户、`clearAccount(scope)` 逐个清理并隔离单个缓存异常、
    `clearActiveAccount`/`clearAccountOffMain` 供退出登录与后台清理使用；
  - `AgentsAnywhereApp` 把 Dashboard 预览缓存、会话历史离线缓存、用量缓存统一注册到
    `CacheManager`，`clearAccountReadCaches(oldScope)` 改走 `cacheManager.clearAccount`，
    账户切换时同步 `cacheManager.onAccountScope`。
- 验证：新增 `CacheManagerTest` 4 项（全量清理、异常隔离、重复注册替换/注销、
  `clearActiveAccount` 仅清当前账户）；`./gradlew :app:testDebugUnitTest --tests
  com.agentsanywhere.app.feature.cache.CacheManagerTest --offline` 通过（BUILD SUCCESSFUL）。

- 仍未完成：内存 `SessionStateCache`、outbox、`OfflineReadCache` 之外的 Markdown/用量等
  仍各有自己的清理路径，尚未全部接入 `CacheManager`；`CacheManager` 未持久化 tombstone；
  `RealtimeSession` 与多路复用协议 v3 仍未实现。

## Phase 5 续：会话实时共享层与统一缓存清理（2026-12-15）

- **进程级会话实时共享**（`android/app/src/main/java/com/agentsanywhere/app/feature/realtime/SessionRealtimeBroker.kt`、
  `SessionRealtimeRunner.kt`、`SessionRealtimeController.kt`）：
  - 同一 `(serverUrl, authSessionId, clientId, sessionId)` 的多个 `SessionRealtimeController`
    共享一条 `/api/v2/sessions/{id}/ws` 连接；`SessionRealtimeController` 保留原 `start` 回调语义
    （cursor/onEvents/onCursorAdvanced/onSnapshotRequired/onRuntimeRefreshRequired/
    onConnectionChanged/onAccessRevoked）与连接/刷新 generation 校验；
  - 连接循环移入内部 `SessionRealtimeRunner`，事件批处理、恢复翻页、`session.subscribed`、
    `session.refetch_required`、403/404 撤销与退避重连行为保持不变；
  - Broker 按连接缓冲最近 256 条事件并记录最新游标；后加入的订阅者在投递锁内重放未见过的事件，
    若其游标早于缓冲起点则先触发 `onSnapshotRequired("events.replayGap")` 而不会跳事件；
    快照失败时保留需求并让 runner 断开重连，重连后再次补齐；
  - 订阅者按引用计数管理：单个离开不关闭连接，最后一个离开才取消 socket；连接失败/撤销/游标断开
    同样清理全部订阅者；serverUrl 或 authSessionId 切换时隔离并取消旧连接的订阅者，新建连接；
  - `requestImmediateReconnect` 按 controller 绑定的 `(server, auth, client, session)` 只重连该连接。
  - 协议仍为现有 v2（每连接一个会话）；未实现 v3 多路复用握手，无法让不同会话共用一条 WS，
    但同会话多消费者（页面/服务/未来恢复任务）已共享同一连接，兼容现有 Server 路径。
- **缓存注册补全**：
  - `CacheManager.clearAccount` 整体切到 `Dispatchers.IO` 执行，按注册顺序清理并隔离单个缓存异常；
  - `AgentsAnywhereApp` 新增注册 `session-state`（`SessionDetailController.clearAccountCache`）与
    `outbox`（`OutboxStore.clearScope`），与既有 dashboard/session-history/usage 一起按账户清理；
    退出登录不再单独调用 `outboxStore.clearScope`，统一走 `CacheManager`；
  - `SessionStateCache` 的账户作用域改为 `offlineAccountScope(server,userId) + "\0" + authSessionId`，
    新增 `clearScope(accountScope)` 清理匹配账户的会话热缓存、Markdown 解析缓存与撤销 tombstone；
  - `SessionOptimisticMessageStore` 新增 `clearAll()`，随 `SessionStateCache` 同账户清理一起清空；
  - 未注册项及理由：文件预览磁盘缓存按 `(connectorId,path,sha256)` 内容寻址、跨账户共享且另有
    `pruneFilePreviewCache` 容量/过期清理，不做账户级清理；`FilesController` 的工作目录 Map、
    `SessionUsageReader`/`UsageReadFlights` 生命周期随页面/控制器实例结束，无需单独注册；
    `SessionComposerDraftStore`/`RuntimeNoticeDraftStore` 为按账户键控的草稿存储，非派生缓存。
- **验证**：
  - 新增 `SessionRealtimeBrokerTest` 4 项（同会话共享连接+晚到重放、引用计数/最后关闭、
    重放缺口触发快照、账号切换隔离）；
  - `CacheManagerTest` 新增 1 项（清理在工作线程执行）；`SessionStateCacheTest` 新增 3 项
    （按账户清理、撤销 tombstone 清理、无作用域访问清理）；`SessionCacheRecoveryTest` 新增 2 项
    （CacheManager 清理会话缓存/Markdown/乐观消息、旧 controller 注册不误清账号状态）；
  - `cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew :app:testDebugUnitTest --offline`：
    **306 passed / 0 failed / 0 skipped（57 个测试类）**；
  - `./gradlew :app:assembleDebug --offline`：通过。
- **仍未完成**：RealtimeSession 多路复用协议 v3 与跨会话单 WS 未实现；Room 状态库、全量 tombstone
  持久化未接入；`SessionMonitorService` 仍只订阅 Dashboard，无会话级后台订阅；Markdown 解析仍在
  主线程触发（缓存仅复用已解析结果）；真机前后台/杀进程/低内存/字体放大与基准未覆盖。
