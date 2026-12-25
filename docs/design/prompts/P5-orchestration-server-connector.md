# P5 提示词：Server 编排（DAG 调度）+ Connector `orchestration/`

把下面整段贴进新对话（在 `/mnt/shared/20_Study/project/agentanywhere` 下开新会话）。

---

你要在 `/mnt/shared/20_Study/project/agentanywhere` 仓库里实施 **P5：多 Agent 协同编排的 Server 侧（表 / API / 调度 / 实时事件）与 Connector 侧（`orchestration/`：派发、监视、结案、超时、重启恢复、本地状态）**。

动手前先读：
- `docs/design/adapters-and-orchestration.md`：「已拍板」（1–4 条）、「3. 多 Agent 协同（DAG 任务派发）」（§3.1 模型/状态机、§3.2 状态机放哪、§3.3 Server API、§3.4 Connector 侧结构、§3.6 边界）、「4. 分阶段实施」的 P5 一行、「6. 重构纪律」。
- 现有 Server 写法（照抄结构，不要另起一套）：
  - 迁移目录 `rust/aa-server/migrations/`（当前最新 `0016_session_runtime_usage.sql`；P5 新建 `0017_orchestration.sql`）。
  - `rust/aa-server/src/repo/connector_rpc.rs`（`ConnectorRegistry::send_request`、`connection_for`、`is_online`、`ConnectorRpcError::{Offline,Timeout,Remote}`）。
  - `rust/aa-server/src/routes/connector_ws.rs` + `rust/aa-server/src/repo/ingest.rs`（Connector→Server 通知走 `notification {method, params}`；Server→Connector 请求走 `send_request`；连接注册/断开点：`handle_connector_socket` 的 `register` 与退出处的 `unregister`）。
  - `rust/aa-server/src/repo/session_create.rs::create_and_start`（§3.2 说 Connector 用「和 Server `create-and-start` 一样的 `session.create` + 发送」路径建 worker 会话——读它确认 session 落库、active run、`externalSessionId`、`runtimeId`、`selections` 怎么传）。
  - `rust/aa-server/src/repo/sessions.rs::list_sessions_page`（`AND s.kind <> 'subagent'`，worker 会话必须出现在普通列表里，`kind` 保持 `chat`）、`rust/aa-server/src/repo/session_runtime.rs`（`ensure_runtime_running`、selections、`runtime_*` 路由）。
  - `rust/aa-server/src/hub.rs`、`rust/aa-server/src/routes/realtime_v3.rs`、`rust/aa-server/src/repo/events.rs`（会话实时事件怎么发；dashboard / control 通道怎么广播非会话事件——`orchestration.event` 走哪条通道要按现有代码定，并写进 `docs/api/realtime.md`）。
  - `rust/aa-server/src/state.rs`（`queue_wake: Notify`、`queue_dispatcher` 的定时节拍写法，P5 的 30s 复核照这个模式做）。
  - 错误响应：`rust/aa-server/src/error.rs::ApiError::{coded, unprocessable, conflict, not_found}`。
  - 集成测试：`rust/aa-server/tests/postgres_data_plane.rs`（`Fixture::new`、`send_json`、`CONNECTOR_WS` 假 Connector 的用法，看 `session_create_and_start_forwards_and_tracks_active_run`、`session_runtime_message_forwards_to_connector_websocket`、`session_queue_*`）。
- 现有 Connector 写法：
  - `rust/aa-connector/src/transport.rs`（`dispatch_request` 方法表——新增 `orchestration.*` 请求；`is_priority_request` / `is_session_write` / `session_lock_key` 要覆盖新方法；`IngestReporter::notify` 上报通知）。
  - `rust/aa-connector/src/runtime/mod.rs`（`RuntimeManager::dispatch("session.create" | "session.send_message" | ...)`、`session.close`、`session.interrupt`、运行中事件：turnEnded / status / `timeline.itemUpsert` 的最后一条助手文本——看 `driver_host.rs` 与 `runtime/mod.rs` 怎么把 `DriverEvent::TurnEnd` / `Item` 变成 `session.state.updated` 与 `timeline.itemUpsert`；监视 worker 应订阅已有的 `RuntimeManager` 事件/查询 `session.state`，**不要**为编排新写一套 runtime 适配器）。
  - `rust/aa-connector/src/state.rs`（`StateStore` rusqlite：`kv_*`、`operation_*`、`meta_*`；新增表 `orchestration_state` 写在 `StateStore::open` 的建表里）。
  - `rust/aa-connector/src/cli.rs`（`aa-connector` 子命令结构与 `rpc --config` 入口；P5 只要求能起编排模块，CLI 的 `orchestration` 子命令是 P6）。
  - `rust/aa-connector/src/ingest.rs`（通知方法名怎么被 Server 的 `ingest_notifications` 接收）。
- 参考实现 `vendor/integrations/orca/src/main/runtime/orchestration/`：只借语义（任务 DAG、dispatch 尝试、升级、完成判定），**不要**抄它的 SQLite 编排库/联邦/relay；派发提示词参考 `workers/launch/worker-dispatch-preamble.ts`（按 §3.2 简化版，不要它的完整汇报协议）。

总规则（违反任意一条算没做完）：
1. 全面重构，不打补丁：不留 `if legacy { … } else { … }`；一个概念只在一个字段表达。Server 只记账和推进状态机，**不起进程、不碰文件、不调用 RuntimeManager**；Connector 只看真实 runtime 事件，**不重新实现状态机**（状态转换只在 Server 落库，Connector 回事实）。
2. 数据契约先行：新的错误码、状态枚举、通知方法名、`orchestration.event` 事件类型与 payload、`orchestration.dispatch`/`orchestration.cancel`/`orchestration.dispatch.started`/`orchestration.task.finished`/`orchestration.escalation` 的字段，先写进 `rust/aa-contract`（新增 `orchestration.rs` 并在 `lib.rs` 导出：状态常量、`OrchestrationEvent` 构造函数、字段名）和 `contracts/runtime-errors/1.0/messages.json`（新 code：`orchestration_cycle`、`orchestration_deps_unknown`、`orchestration_connector_offline`、`orchestration_too_many_tasks`、`orchestration_task_not_retryable`、`escalation_already_resolved`、`escalation_conflict`，中英文文案齐全），再写 Server / Connector 产出和测试。P5 不改 Android/桌面 UI（那是 P6），但 Android 的 `RuntimeErrorText.kt` 与 `strings`/`runtime_error_strings.xml` 同步新 code 文案（只加映射，不动页面）。
3. 只动 P5 范围内的东西：P1–P4 的代码（`claude.rs`/`antigravity_acp.rs`/`codex*.rs`/`driver_host.rs`/`display.rs`/Server 的 usage·notices·realtime/Android/桌面）不要回退、不要重写其架构；P6（Android/桌面编排页、`aa-connector orchestration` CLI 子命令）不做。当前工作区有大量未提交改动（含 P1–P4 与其他模块），动手前把 `git status --short`、`git diff`（tracked）、未跟踪清单拍快照到 `/tmp/agentary-pre-p5/`，改动过程中保护这些文件。
4. 仓库约定：定位先看 `docs/INDEX.md` / `docs/SYMBOLS.md` / `docs/ROUTES.md`；搜索用 `git grep -n`；shell `cwd` 在 Bash 调用间保留，每次先 `cd /mnt/shared/20_Study/project/agentanywhere`；`grep` 是 ugrep 包装器，以 `-` 开头的 pattern 用 `-e`。改了路由/函数后跑 `./scripts/gen-repo-index.sh` 刷新索引（保留脚本 `EXCLUDE_DIRS` 里的 `vendor`）。
5. 真机与凭据边界（必须先问用户，未问前一律用临时目录/假进程）：
   - 绝不直接写真实 `~/.codex`（尤其 `config.toml`）或删除/篡改 `~/.claude`、`~/.gemini` 下的用户数据。
   - 任何会写真实 `~/.codex`、需要复制/软链 `~/.codex/auth.json` 到临时 `CODEX_HOME`、或真实运行 `claude`（消耗额度并写 `~/.claude`）的真机测试，**跑之前必须先问用户**，未获准的写「未执行」。P5 的单测 / 集成测试用假 Connector WS、假 CLI 脚本和临时目录即可，不要起真实 `claude`/`codex`/`agy`。
   - 真机验证跑在哪套环境（本地 `./local-up.sh` 起的 Server、现有线上 Server 还是其它）也先问用户，不要擅自重启/覆盖用户正在用的 daemon、桌面 App 或线上库。`scripts/run-aa-server-tests.sh` 会清空测试库 schema，只能用默认测试容器，不能指向生产库。
   - 本机 `agy` 未安装（P2 已知边界）；P5 的「Connector 杀进程重启后 worker 仍被监视并结案」用假 Connector / 假 runtime 事件在集成测试或单测里模拟，不要真起 agent。

先核实的基础（动手前再快速复核行号）：
- Server 迁移最新是 `0016_session_runtime_usage.sql`（`0016_orchestration.sql` 这个号已被 P4 占掉，P5 用 `0017_orchestration.sql`；§3.1 写的 `0016_orchestration.sql` 是设计文档旧号，按实际顺延，报告里写明）。
- `ConnectorRegistry::send_request(connector_id, method, params, timeout)` 已是现成的 Server→Connector 请求通道；Connector 侧 `transport.rs::dispatch_request` 的 `match method` 是唯一新增请求的入口。
- Connector→Server 通知（`connector_ws.rs` `{"type":"notification","method":...,"params":...}` → `ingest_notifications_with_wake`）是唯一上报入口：`orchestration.task.finished` / `orchestration.escalation` / `orchestration.dispatch.started` 应作为通知进入 `ingest.rs` 的新分支（或走 HTTP ingest，看 `delivery` 队列现状决定，二选一并写进 `docs/api/realtime.md`）。
- `session_create.rs::create_and_start` 是 Server 建会话的现状实现；Connector 直接调 `RuntimeManager::dispatch("session.create")` 建 worker 时用同样的字段（`runtime`、`runtimeId`、`sessionId`、`cwd`、`selections`、`content`、`clientMessageId`），读清它怎么分配 `sessionId`、怎么写连接器 `connector_id` / runtime 绑定，worker 会话必须能被 `GET /api/v2/sessions`（`kind <> 'subagent'`）列出、能 `GET /api/v2/sessions/{id}` 打开、能拿到 `runtime/notices` 与 `runtime/usage`。
- 现有 `kind` 只有 `chat` / `subagent`；worker 会话 `kind = "chat"`，编排归属写 `sessions.metadata.orchestration = {runId, taskId, dispatchId}`（读 `repo/sessions.rs` 看 `metadata` 字段现状与可写路径，没有就用 `session.meta.upsert` 或新迁移列，选一种写死并写进文档）。

交付物（按 契约 → Server → Connector 的顺序）：

A. 契约（`rust/aa-contract` + `contracts/`）
   - 新增 `rust/aa-contract/src/orchestration.rs`：任务/派发/升级/run 状态常量（`pending|ready|dispatched|completed|failed|blocked|skipped|cancelled`、`running|waiting_user|completed|failed|cancelled`、`running|succeeded|failed|cancelled|lost`、`open|resolved`、`retry|skip|cancel|answered`）与升级 kind（`failed|timeout|needs_input|stale_dependency`）；RPC/通知方法名常量（`orchestration.dispatch`、`orchestration.cancel`、`orchestration.dispatch.started`、`orchestration.task.finished`、`orchestration.escalation`、`orchestration.event`）；`orchestration.event` payload 构造函数（`{runId, seq, kind, taskId?, escalationId?, message?, at}`）；派发提示词模板函数 `dispatch_prompt(task_id, spec)`（§3.2 原文）。
   - `contracts/runtime-errors/1.0/messages.json` 加 7 个 code（上面列出）中英文文案；Android `RuntimeErrorText.kt` + `values/runtime_error_strings.xml` + `values-zh-rCN/runtime_error_strings.xml` + `RuntimeErrorTextTest.kt` 同步。

B. Server（`rust/aa-server`）
   - 迁移 `0017_orchestration.sql`：按 §3.1 建四张表（`orchestration_runs`、`orchestration_tasks`、`orchestration_dispatches`、`orchestration_escalations`），补上 §3.1 文字里提到但 SQL 没列的列（`orchestration_runs.task_timeout_seconds int NOT NULL DEFAULT 1800`、`run.partial`/`waiting` 之类需要的字段；`orchestration_tasks.timeout_seconds` 可选覆盖），并加事件序号列（每 run 单调递增 `event_seq`，用于 `orchestration.event` 与 `GET /events?after=`）；索引按查询需要加（`run_id`、`status`）。
   - 新模块 `rust/aa-server/src/repo/orchestration.rs`（或按现有 repo 习惯拆 `orchestration/`）：建 run + 任务（deps 用数组下标回填 id、Kahn 判环 → `orchestration_cycle`、未知 dep → `orchestration_deps_unknown`、单 run 任务上限 100 默认 → `orchestration_too_many_tasks`、校验 connector 属于该 user、runtime/cwd 校验）；状态机：`pending→ready`（所有 dep completed）、`→blocked`（dep failed/cancelled/skipped）、`ready→dispatched`（并发空位 `dispatched < max_concurrent`）、`dispatched→completed/failed`、升级创建与 `retry/skip/cancel`、run 终态计算（`completed` / `partial: true` / `failed` / `cancelled`）、run `waiting_user` 置位与恢复（解决最后一个 open escalation 后回到 `running` 并继续调度）。
   - 调度节拍：状态变化时 `dispatch_ready(&state, run_id)` 选下一个 ready 任务 → `send_request(connector_id, "orchestration.dispatch", {runId, taskId, dispatchId, sessionSeed:{title, runtime, runtimeId, cwd, model, prompt}}, 30s)`；Connector 回 `started{sessionId}` 则记录 `dispatches.session_id`/任务 `dispatched`，`rejected{code}` 或 RPC 失败（Offline/Timeout）按 §3.3 处理：Connector 离线时 run 保持 `running` 并给三端标 `connector_offline`（视图字段，不落成任务失败）；`30s` 复核用 `state.queue_wake` 同款定时任务（照 `queue_dispatcher.rs` 的写法，不要在 handler 里 spawn 裸循环），跑同一套 `dispatch_ready` 幂等（同 task 已有 running dispatch 不重复派）。
   - 接收 Connector 上报（`ingest.rs` 新分支 / `repo/orchestration.rs`）：`orchestration.task.finished {runId, taskId, dispatchId, sessionId, outcome, result, errorCode?, finishedAt}` → 记 `dispatches.status(succeeded/failed)`、任务 `completed/failed`、`result` 截断 8KB、`attempt`、推进依赖（`ready`/`blocked`）、必要时建 escalation(`failed`) 并把 run 置 `waiting_user`；`orchestration.escalation {runId, taskId, dispatchId, kind: timeout|needs_input|stale_dependency, message}` → 建 escalation；`orchestration.dispatch.started {runId, taskId, dispatchId, sessionId}` 幂等更新。所有事件写 `orchestration.events` 表并发 Hub。
   - `POST /api/v2/orchestration/runs/{id}/cancel` → 给 Connector 发 `orchestration.cancel {runId}`（Connector 对在跑 worker `session.interrupt`），run 置 `cancelled`，仍在跑/未完成的任务置 `cancelled`；`POST /tasks/{id}/retry`（`blocked` 且依赖已满足 → `ready`；`failed` → attempt+1 新 dispatch；不可重试 → `orchestration_task_not_retryable`）；`POST /escalations/{id}/resolve {resolution: "retry"|"skip"|"cancel", note?}`（重复/并发 → `escalation_already_resolved` / `escalation_conflict`；`retry` → 新 attempt；`skip` → `skipped`，依赖它的 `blocked`；`cancel` → 整个 run `cancelled` + `orchestration.cancel`）。
   - 路由（全部走现有登录鉴权 `require_user`）：§3.3 表格里 8 个接口全部实现，路径给 `/api/v2/orchestration/...`；响应形状与三端视图（run 列表 `{id,title,status,progress:{completed,total},waiting,partial?,connectorOffline,updatedAt}`；详情 `{run, tasks:[{id,title,spec,deps,status,attempt,result,sessionId,dispatches:[...],runtime,model,cwd,timeoutSeconds}], escalations:[...]}`）写进 `docs/api/orchestration.md`（新文档）；连接器离线时各接口仍 200，并给 `connectorOffline: true`（或 `orchestration_connector_offline` 只在需要副作用且离线时返回，写清）。
   - 实时：`orchestration.event` 推送。看现有 `Hub`/`realtime_v3` 的 dashboard 或 control 通道怎么广播非会话事件，选一条并实现订阅→推送→`after=seq` 补拉（`GET /orchestration/runs/{id}/events?after=<seq>`）；`docs/api/realtime.md` 写事件名、payload 示例、订阅频道名、游标规则。
   - 视图/权限：非本 user 的 run/task/escalation 一律 404；任务 `deps` 返回 id 数组。
   - 集成测试（`rust/aa-server/tests/postgres_data_plane.rs`，用现有 `Fixture` + 假 Connector WS）：DAG 判环（`orchestration_cycle` 400/422）、deps 未知、任务上限；依赖流转（A→B→C：A 完成才派 B）；并发上限（`maxConcurrent=2` 时第 3 个 ready 不派，完成一个后立刻派）；失败 → escalation → retry / skip / cancel 三条路径各自的任务/run 状态；重复 resolve 冲突；取消 run 后发 `orchestration.cancel`；Connector 离线时 run 保持 running 且视图 `connectorOffline: true`，上线后复核补派；`orchestration.event` 实时推送与 `after=seq` 补拉；`create-and-start` 建 run 时校验 connector 归属。

C. Connector（`rust/aa-connector`）
   - 新目录 `rust/aa-connector/src/orchestration/`：`mod.rs`（`OrchestrationManager`：挂在 `ConnectorShared` 或 `transport.rs` 可访问的位置，处理 `orchestration.dispatch` / `orchestration.cancel` 两个请求，暴露 `on_runtime_event` 给 runtime 事件回调）、`scheduler.rs`（本机并行上限：run 级 `max_concurrent` 只能由 Server 控制，Connector 只管「同 run 同时派发不超过 `dispatch` 次数」，派发前 `runtime.discover` 检查 runtime 可用 → 否则 `rejected{code}`；本机 cwd 不存在 → `rejected`；开始前在 `StateStore` 写 `orchestration_state`：`run_id, task_id, dispatch_id, session_id, runtime, runtime_id, started_at, timeout_seconds, prompt`）、`monitor.rs`（订阅 runtime 事件：某 `session_id` 的 `session.state.updated` 从 running → idle 且对应 `turnEnded outcome` 非错，且该会话最后一条助手文本非空 → `completed` + `result`（取最后一条 `message`/`role=assistant` 的文本，截断 8KB）；`status == "error"` 或 outcome 异常 → `failed` + `errorCode`；worker 在回合中出提问/审批时**不**结案、不建升级，等用户答完继续；超时计时器（`timeout_seconds`，默认 1800）：超时 → `orchestration.escalation{kind:"timeout"}` 并把 dispatch 标 `lost`（不 interrupt，交由用户决定 retry/skip/cancel）；`orchestration.cancel` → 对在跑 worker 调 `session.interrupt` 并把未完成 dispatch 标 `cancelled`）、`prompt.rs`（调 `aa_contract::orchestration::dispatch_prompt`）、`store.rs`（`StateStore` 新表 `orchestration_state` + 重启恢复：`Connector` 启动时读未结案的 dispatch，按 `session_id` 调 `runtime.session.state` / 订阅事件继续监视；记录找不到会话 → `failed`/`stale_dependency` 升级上报；`orchestration_state` 行在结案后删除）。
   - `transport.rs`：`dispatch_request` 加 `"orchestration.dispatch" | "orchestration.cancel"` 分支；`is_priority_request` 加 `orchestration.cancel`（取消要快）；`is_session_write`/`session_lock_key` 覆盖 `orchestration.dispatch`（按 runId 串行，避免同一 run 并发调度竞态）。
   - 上报：`orchestration.dispatch.started` / `orchestration.task.finished` / `orchestration.escalation` 经 `IngestReporter::notify` 进 Server（与 B 里定的入口一致）；worker 会话 `session.create` 后把 `sessionId` 记进 `orchestration_state` 与 `dispatch.started`。
   - 单测（`rust/aa-connector/tests/` 或模块内 `#[cfg(test)]`，照 `codex_p3.rs`/`claude.rs` 假对象写法）：派发 → 假 runtime 事件（turnEnded idle + 最后助手文本）→ 上报 `completed` 且 payload 含 `result`；turnEnded 错误 → `failed`；回合中提问不结案；超时 → `escalation(timeout)`；`orchestration.cancel` → 调 interrupt；`StateStore` 重启恢复：未结案 dispatch 重新挂上监视并能结案；`rejected` 分支（未知 runtime / cwd 缺失）。

D. 文档与索引
   - 新 `docs/api/orchestration.md`：表结构字段、8 个接口请求/响应示例、错误码表、状态机、事件流 `orchestration.event` payload 与 `after=seq`、Connector 通知/RPC 方法字段表。
   - `docs/api/realtime.md`：`orchestration.event` 事件类型、payload、订阅频道、补拉规则。
   - `docs/design/adapters-and-orchestration.md` §3.1 的迁移号改为 `0017`（或注明实际号），§4 P5 行标「已落地」，偏差写清（如本机并发由 Server 控、Connector 只做同 run 串行 + 重启恢复、`orchestration.events` 表与 `event_seq` 是新增）。
   - `PROJECT.md` 现状/已知问题：P5 完成内容与残余边界（如 worker 完成判定依赖 run 级 turnEnded、超时不自动中断、重启恢复依赖 Server 可在 Connector 上线后补查会话状态、`orchestration.event` 走哪条通道、`/api/v2/orchestration` 未被三端 UI 消费是 P6）。
   - 跑 `./scripts/gen-repo-index.sh` 并 `--check`；核对 `docs/ROUTES.md` 含 8 条 orchestration 路由、`docs/ERRORS.md` 含 7 个新 code。

验证要求（全部真实执行，跑不了的在最终报告写「未执行」+ 原因，不许编造输出）：
1. Rust 门禁：`cd /mnt/shared/20_Study/project/agentanywhere/rust && cargo fmt --all && cargo clippy -p aa-connector -p aa-server -p aa-contract --all-targets -- -D warnings && cargo test -p aa-connector -p aa-contract`（离线加 `--offline` 要注明；P4/P1-P3 遗留告警与本阶段告警分开报）。
2. Server 集成测试：`bash ./scripts/run-aa-server-tests.sh`，必须包含上面 B 点新增的所有编排用例。
3. Android：`cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew testDebugUnitTest assembleDebug`（只为 `RuntimeErrorTextTest` 新 code 改动，必须全绿；不跑 `connectedDebugAndroidTest`，写「未执行」）。
4. 桌面不改；若 `desktop/` 因契约 crate 变动需要重编译，`cd desktop && cargo build` 确认通过。
5. 真机端到端（编排节点 3 任务链）属 P6 验收，本阶段写「未执行」；说明用假 Connector WS + 假 runtime 单测替代了什么、没覆盖什么。
6. `./scripts/gen-repo-index.sh` 与 `--check`；`git status` / `git diff --stat` 自查（未回退 P1–P4，无 `target/`/构建垃圾进源码，无无关大段 fmt diff）。

最终交付报告格式（中文）：
- 按契约 / Server / Connector / 文档列出改动文件（`文件路径:行号`）与关键设计选择（表结构最终字段、事件序号与通道、调度幂等、超时与取消语义、重启恢复流程、`orchestration.task.finished` 与 `orchestration.event` 的字段）。
- 逐条列出验证命令的真实结果（通过/失败数、耗时或报错摘要），未执行写「未执行」及原因。
- 列出 P5 已知边界与留给 P6 的事项。
- 全程简短进度播报（每完成一块一句「已完成 / 下一步」）。
