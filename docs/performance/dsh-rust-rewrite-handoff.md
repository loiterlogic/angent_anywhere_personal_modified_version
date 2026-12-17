# DSH 运行时 Rust 重写交接提示词（2026-12-16 晚）

把下面整段作为新对话的第一条消息。**不要恢复 Python worker**。

---

继续 `/mnt/shared/20_Study/project/agentanywhere` 的 DSH 运行时 Rust 重写。用户原始问题：
“能发消息，发出去之后 DSH 有反应；但是 DSH 回复完了，手机上还是看不到回复，并且手机上的
对话都是一天前的，今天和昨天下午以后的对话都没有显示。”

**硬性约束**：DSH 运行时/桥接必须用 Rust 原生重写，**禁止恢复或重新启用 Python worker**
（`connector/connector/worker.py`、`rust/aa-connector/src/worker.rs`、插件
`python-worker.ts`、`bundled-connector` 都不要再恢复）。Python connector 只作为协议参考。
仓库有大量既有未提交改动（Android/connector/docs/rust），不要回滚；不要提交 lockfile/凭据。
审批提示已禁用，不要设置 `sandbox_permissions`。

## 已验证的现状（2026-12-16 19:00 左右）

- 生产 Server：`https://34-180-83-53.sslip.io`，SSH
  `ssh -i ~/.ssh/google_compute_engine chen@34.180.83.53`；PostgreSQL 容器
  `agents-anywhere-postgres-next-1`（`psql -U agents_anywhere -d agents_anywhere`），
  Server 容器 `agents-anywhere-server-next-1`。远端 `/usr/local/bin/aa-server` 不存在，
  部署路径需进容器确认。
- 生产 DB 仍是旧数据：`sessions` 最大 `updated_at = 2026-12-16T06:44:37Z`，DSH
  `device_runtimes` 状态 `stopped`（`rti_cWZGiDwBQ5Lh96J7`，active=1，config_json={}）。
  问题**没有解决**，之前“已修好/已部署”的说法不可信，先以 DB 和日志为准。
- 生产本机仍在跑 Python worker（违反用户要求）：
  - 进程 `aa-connector rpc --config ~/.agents-anywhere/dsh-bridge-next/connector/connector.json`
    + `connector-venv/bin/python -m connector.worker` + `meshcall-router`；
  - 运行的是旧 worker 版二进制（sha256 `e29abd57...`，在
    `~/.agents-anywhere/dsh-bridge-next/connector-bin/3.0.0/aa-connector` 和
    `dsh-plugin/lib/connector-bin/linux-x64/aa-connector`）；
  - `connector.json` 里仍有 `worker` 字段；`~/.agents-anywhere/dsh-bridge/connector.json`
    是 worker 发布的 rendezvous。
- 已构建的**无 worker** Rust 二进制在 `rust/target/release/aa-connector`
  （sha256 `05dfdc20...`），尚未部署。
- Rust connector 现状：`worker.rs` 已删，`lib.rs`/`config.rs`/`transport.rs` 已回到无 worker；
  新增未跟踪 `ingest.rs`、`local.rs`、`runtime/{mod,acp}.rs`。`RuntimeManager` 只支持
  raccoon/antigravity 的 ACP；`dsh`/`codex` 的 session 操作返回 `runtime_unavailable`；
  没有 MeshCall router/client/server，也没有 DSH Sync 服务。
- 插件现状（源码不可构建）：`dsh-plugin/package.json` 版本 3.0.0，
  `check-build.ts` 已改为断言 `lib/bundled-connector` 不存在，`python-worker.ts` 已删，
  但 `src/host/connector/process.ts` 仍是 HEAD 版、仍 import `./python-worker.js` 并写
  `worker` 字段；`scripts/bundle-connector.ts` 仍复制 `bundled-connector`；`lib/` 里仍是
  旧 worker 产物（含 `bundled-connector`）。`dsh-plugin/tests/unit/rust-connector-process.test.ts`
  还断言版本 `2.6.0` 并测试 worker。
- 插件已启用（`plugin_manager set_plugin include:agents-anywhere-bridge-next enabled:true`
  返回 applied）；`~/.dsh/profiles/desktop/cordis.patch.yml` 目前没有该插件的 disabled 项。
- 怀疑的第二根因：Rust Server 的 `connector_ws.rs` 上线时只做 `runtime.discover`，没有像
  Python `DeviceRuntimeService.mark_reconnecting`/reconcile 那样自动重启 active 的已配置
  runtime；DSH 状态 stopped 时，手机端读会话/列会话不一定触发 `ensure_active_running`，
  因此运行时会一直停着。需要确认并补齐。
- Server 已接受 DSH 通知（未提交修改在 `rust/aa-server/src/repo/ingest.rs`）：
  `session.inventory.begin/complete`、`session.source.updated`、`timeline.sync` 的
  `snapshotRange`，以及 `runtime.catalog.updated`、`runtime.capability.updated`、
  `session.capability.updated`、`catalog.model.update`、`catalog.permission.update`、
  `planning.observed`、`session.planning.updated`、`session.goal.updated`、`notice.upsert`、
  `protocol.capabilitiesUpdated`。`/api/v2/connector/ingest` 没有显式 body limit
  （axum 默认 2MB），快照页大小要注意。

## 需要实现的 Rust DSH 桥（协议事实）

插件 `dsh-plugin/` 只认本机 MeshCall Router 上的服务，Rust connector 必须自己提供：

1. **本地 Router 子进程**：Go 二进制候选：
   `/opt/DSH NEXT/resources/app.asar.unpacked/node_modules/meshcall-router-linux-x64/bin/meshcall-router`、
   `dsh-plugin/node_modules/.pnpm/meshcall-router-linux-x64@0.3.0/node_modules/meshcall-router-linux-x64/bin/meshcall-router`、
   `connector/.venv/lib/python3.12/site-packages/meshcall/bin/meshcall-router`。
   启动参数 `--shutdown-on-stdin-close --max-frame-size 67108864 --unix-socket <path>
   --auth-file <file>`；stdin 必须保持打开；stdout 第一行 JSON 就绪消息
   `{"kind":"router.ready","protocol":"meshcall/1","pid":...,"unix_path":...}`。
   socket 放 `~/.agents-anywhere/router/<instanceId>.sock`；auth 文件启动后删除。
2. **auth 文档**：`{"api_keys":[{"id","key_hash","roles","register","call"}]}`，key 为
   `mk_<role 中 _ 换 ->_<64hex>`，`key_hash = sha256(key)`。角色：
   - connector：register `aa.local.v2.Control`、`aa.local.v2.Logs`、`aa.dsh.v2.Sync`；
     call `aa.dsh.v2.Bridge/*`、`meshcall.router.v1.Registry/*`；roles client+server。
   - dsh-bridge：register `aa.dsh.v2.Bridge`；call `aa.dsh.v2.Sync/*` 和
     `aa.local.v2.Logs` 的 write/read/tail；roles client+server。
   - host：只 call。
3. **rendezvous**：`~/.agents-anywhere/dsh-bridge/connector.json`（固定路径，不随 DSH_HOME），
   0600 原子写：`{version:2, protocol:"meshcall", instanceId, pid, endpoint:{unixPath}, key: mk_dsh-bridge_...}`。
   插件 `BridgeConnection` 监听它，用 key 连 Router 并注册 `aa.dsh.v2.Bridge`；连接后插件日志
   会出现 `bridge.connected`。
4. **MeshCall 协议**（`meshcall/1`，帧字段 snake_case）：`hello`(role client/server,
   peer_id)→`hello.ack`；服务端 `server.register{instance_id,services:[{name,methods:[{name,
   stream,balance}],targeted?,contract?}]}`→`server.register.ack`；调用 `call.open{call_id,
   service,method,payload,timeout_ms?,idle_timeout_ms?,metadata?,idempotency_key?,instance_id?}`
   →`call.result{call_id,payload}` 或 `call.error{call_id,error{code,message,retryable?,details?}}`；
   `call.cancel`；流 `stream.item{call_id,direction,sequence,payload}`、`stream.end{call_id,
   direction}`、`stream.window{call_id,direction,credit}`；`ping`/`pong`。服务端收到
   client_stream 需先发 `stream.window{direction:"client",credit:16}`，每消费一个 item 补
   credit=1；服务端流每消费 item 给客户端 `stream.window{direction:"server",credit:1}`。
   WebSocket 连接用 `Authorization: Bearer mk_...`，Unix socket 上 `ws://localhost/`。
   Rust 可用 `tokio_tungstenite::client_async(request, UnixStream::connect(path))`，
   `server` 端用 `accept_async`。
5. **`aa.dsh.v2.Sync` 服务**（Rust 提供，插件调用）：
   - `ingestBatch(batch: {subscriptionId,batchSeq,projectionVersion,operations:[{kind:
     "notifications", notifications:[{method,params}]}]})` → `{ok:true}`；
   - `loadCheckpoint(subscriptionId, externalSessionId)` → `{checkpoint: object|null}`；
   - `saveCheckpoint(subscriptionId, externalSessionId, checkpoint)`、`deleteCheckpoint(...)`
     → `{ok:true}`；
   - `ingestSnapshot(request:{captureId,subscriptionId,sessionId,meta,throughSeq}, items:
     client_stream of {captureId,items:[...]})` → `{accepted,quarantined,reason?}`。
   批次 seq 规则：`expected_batch` 从 1 开始，重复收到 `batchSeq==expected-1` 要幂等 ack；
   乱序报错；未知 subscription 用 code `subscription_unknown`；后端不可达用
   `backend_unavailable`（retryable=true）让插件重试。每个 notification 补 `runtime:"dsh"`、
   `runtimeId` 后 HTTP POST `/api/v2/connector/ingest`；响应有 `rejected` 时要抛错并带
   method/code。快照要把 meta 和 `timeline.sync` 一起发，第一页 `complete:true`，后续页
   `complete:false` 并带 `snapshotRange`（可参考
   `connector/connector/server/snapshot_body.py` 与 `bridge/sync.py`）。
6. **`aa.dsh.v2.Bridge` 客户端**：所有调用 metadata 带 `aa-session-namespace`。namespace：
   - runtimeId == runtime（"dsh"）时 = connectorId；
   - 否则 `{connectorId}:{runtime}:{runtimeId}:{digest}`，digest =
     `sha256("dsh_bridge_endpoint\0" + canonical_path(legacy endpoint))[:24]`，legacy endpoint =
     `{DSH_HOME}/agents-anywhere/bridge/endpoint.json`（DSH_HOME 默认 `~/.dsh`）。
   已验证：connector `conn_-hxrAnWXxP_t9w`、runtimeId `rti_cWZGiDwBQ5Lh96J7`、
   DSH_HOME=/home/chen/.dsh 时 namespace =
   `conn_-hxrAnWXxP_t9w:dsh:rti_cWZGiDwBQ5Lh96J7:cf77faa020673ce01c4738fb`；external
   `session-9a43ddb6-119d-46f6-abd1-5d34155beb94` 对应平台 id
   `sess_dsh_e0c9b5405b486d4426be6fc6`。算法：external 若以 `aa_<sha256(namespace)[:16]>_`
   开头则去掉前缀；否则 `sess_dsh_<sha256(f"{namespace}:dsh:{externalId}")[:24]>`。
   需要的方法：`initialize`（`{protocolVersion:"2.0",runtime:"dsh",clientInfo:{name,version}}`）、
   `ping`、`getRuntimeConfig`、`getRuntimeCapabilities`、`listWorkspaces`、`listSessions`、
   `getSessionSnapshot`、`getSessionState`、`getSessionNotices`、`getSessionCapabilities`、
   `listCommands`、`executeCommand`、`listModels`、`listPermissions`、`listAgentPresets`、
   `createAndStartSession`、`startTurn`、`interruptSession`、`updateSelections`、
   `respondInteraction`、`refreshSync`、`getPlanning`/`setPlanning`、`sync`（server stream，
   请求 `{subscriptionId,checkpointVersion:1}`，先 yield `{kind:"subscribed",
   projectionVersion:3,checkpointVersion:1}` 并保持打开）。payload 形状见
   `dsh-plugin/src/host/dsh-runtime/router.ts`。
7. **`aa.local.v2.Logs`**：插件会调 `write(entries)`（写连接器日志）和 `read`/`tail`；
   至少实现 write/read，否则插件日志页失败（日志写失败会静默）。
8. **运行时生命周期**：`runtime.start` 后连接 Bridge（initialize→getRuntimeCapabilities→
   listModels/listPermissions→开 sync stream），期间发 `runtime.statusChanged`
   （`{runtime:"dsh",runtimeId,status,error?,phase?}`，走 Server WS notification）；
   `runtime.stop` 关闭 sync、停 Router、删除 rendezvous。`runtime.capabilities`/
   `runtime.modelCatalog`/`runtime.permissionCatalog`/`runtime.commands` 转 Bridge；
   `session.discover` 转 `listSessions` 并分页；`session.create`→`createAndStartSession`；
   `session.send_message`→`startTurn`；`session.steer` 不支持（返回
   `agent_capability_unsupported`）；`session.interrupt`→`interruptSession`；
   `session.selections.update`→`updateSelections`；`session.state`/`session.capabilities`/
   `session.notices`/`session.commands`/`session.command.execute`/`interaction.respond` 映射
   Bridge 方法；`session.sync` 调 `refreshSync`。
   能力集必须按 Bridge `getRuntimeCapabilities` 返回生成，包含 `session.commands`（即使
   不支持也要有条目并带 supported=false）；runtime descriptor 的 capabilities 供 Server 的
   `protocol.capabilitiesUpdated` 使用。
9. 参考实现：`connector/connector/mesh/hub.py`（Router/角色/rendezvous）、
   `connector/connector/mesh/logs.py`、`connector/connector/runtimes/dsh/bridge/{client,host,
   models,sync}.py`、`connector/connector/runtimes/dsh/runtime.py`、
   `connector/connector/server/{runtime_rpc,runtime_session_rpc,runtime_turn_rpc,
   runtime_rpc_payloads,snapshot_body}.py`。Python 的 ingest 会把 turnId/turn_id 递归剥离。

## 接下来按顺序做

1. 修插件源码：`process.ts` 去掉 python-worker 依赖和 `worker` 字段（以及 `config.ts` 的
   `connectorSourceDir`/`uvPath` 若无用也清理）、`bundle-connector.ts` 只打二进制、更新
   `rust-connector-process.test.ts` 到 3.0.0 并删 worker 测试；clean 掉
   `dsh-plugin/lib/bundled-connector`。
2. 在 `rust/aa-connector` 新增 MeshCall 模块（router 启动 + auth + rendezvous + WS
   client/server 帧收发）与 `runtime/dsh.rs`（Bridge 客户端、Sync 服务、relay、生命周期），
   接入 `RuntimeManager` 和 `transport::run_backend`（Router 随 connector 启动，随退出清理）。
3. 检查/补 Rust Server：connector 上线时自动 reconcile active runtime（至少启动已配置且
   active 的 runtime）；必要时提高 `/api/v2/connector/ingest` body limit 或让 Rust 快照分页
   到 2MB 内。
4. 重新构建并部署：`cargo build -p aa-connector --release`，重建插件（Node 在
   `/home/chen/.dsh/dsh-runtimes/dsh-next-primary-runtime/dependencies/node/bin`，PATH 加上它；
   `cd dsh-plugin && node scripts/clean.ts && node_modules/.bin/tsdown && node
   scripts/bundle-connector.ts`），让插件安装无 worker 二进制，重启插件/connector（不要
   恢复 Python）。
5. 验证：`~/.agents-anywhere/dsh-bridge/connector.json` 出现、插件日志 `bridge.connected`、
   DB `sessions/timeline_items` 更新到当前时间、手机端能看到今天的会话和回复；用
   `MESHCALL_ROUTER_URL=unix://<sock>` + `meshcall router inspect` 检查服务。
6. 检查：`cd rust && cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings
   && cargo test --workspace`；插件 `tsc`/build/check-build/测试。更新
   `docs/performance/refactor-handoff.md` 与 `PROJECT.md`，修正此前不实的“已修复”说法。

## 常用命令

```bash
cd /mnt/shared/20_Study/project/agentanywhere
export PATH="$HOME/.cargo/bin:$PATH"
# Rust 构建
cargo build -p aa-connector --release
# 插件构建（注意 PATH）
PATH="/home/chen/.dsh/dsh-runtimes/dsh-next-primary-runtime/dependencies/node/bin:$PATH" \
  bash -lc 'cd dsh-plugin && node scripts/clean.ts && node_modules/.bin/tsdown && node scripts/bundle-connector.ts'
# 生产 DB
ssh -i ~/.ssh/google_compute_engine chen@34.180.83.53 \
  "docker exec agents-anywhere-postgres-next-1 psql -U agents_anywhere -d agents_anywhere -c \"select max(updated_at) from sessions\""
```

当前工作区不要提交；`docs/performance/dsh-rust-rewrite-handoff.md` 保存了本提示。

---

## 2026-12-17 凌晨进展（工作区未提交）

- 插件源码已去掉 Python worker：`process.ts` 不再 import `python-worker.js`、不写 `worker` 字段；
  `config.ts` 删除 `connectorSourceDir`/`uvPath`；`bundle-connector.ts` 只打 Rust 二进制；
  `rust-connector-process.test.ts` 断言 3.0.0；`lib/bundled-connector` 已删。
- Rust connector 新增 `src/mesh/mod.rs`：本地 Router 子进程（Go `meshcall-router`，auth 文档、
  陈旧 socket 清理、`router.ready` 解析、关闭 stdin 退出）、rendezvous 0600 原子写、meshcall/1
  client/server 帧编解码（unary、client_stream、server_stream、stream.window 信用、
  hello/server.register、ping/pong）。
- 新增 `src/runtime/dsh.rs`：`aa.dsh.v2.Sync`（ingestBatch 幂等/乱序/未知订阅校验、checkpoint、
  ingestSnapshot 分页 + snapshotRange + 失败隔离）、`aa.local.v2.Logs`（write/read/clear/tail）、
  `DshRuntime`（初始化、能力/模型/权限目录上报、sync 订阅流、断线重连、runtime.statusChanged）、
  会话命名空间与平台会话 id 推导、turnId 递归剥离。
- `RuntimeManager` 接入 dsh：`runtime.start` 启动新桥；`runtime.*`/`session.*` 分发到 Bridge；
  `transport::run_backend` 启动时拉起 router+mesh 服务，退出时停止。
- aa-server：`connector_ws.rs` 上线自动 `mark_reconnecting` + discover 后 `reconcile_active_runtimes`
  （active+configured 且 config 非 null 则 `runtime.start`，非 active 仍 running 则 `runtime.stop`）；
  `/api/v2/connector/ingest` body limit 提到 32MB。
- 已构建部署到本机插件：`aa-connector` sha256 `bd88b70b...`（`~/.agents-anywhere/dsh-bridge-next/connector-bin/3.0.0/aa-connector`），
  `connector-binary-manifest.json` 与 `current.json` 已同步；插件 `agents-anywhere-bridge-next` 通过
  enable 触发重启后新 connector 已运行（2026-12-16 23:23:47Z 连上后端）。
- 生产 Server 镜像 2026-12-16 的构建不含本次 `connector_ws.rs`/`lib.rs` 修改；已把两文件同步到
  远端 `~/agents-anywhere/rust/aa-server/src/`，待重建镜像并重启 `server-next`。
