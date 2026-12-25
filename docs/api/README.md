# API Documentation

API documentation index for the v2 mainline. Check active routes and contracts
when implementing a client; this repository only keeps current documentation.

All Server HTTP, SSE, and WebSocket API documentation should live under this directory. Older API notes outside `docs/api/` should be moved here or marked deprecated when touched.

## Documents

- [运行中排队消息](session-message-queue.md)：会话运行中继续发送、Server 排队与派发、打断并发送、队列管理接口。
- [消息发送幂等与超时预算](message-idempotency.md)：普通发送/Steer 的 `clientMessageId` 去重、结果回放与三层超时预算。
- [统一目标模式](goals.md)：Codex 的目标栏、操作回执、原生续跑和数据库恢复（Claude Code 运行时已删除）。
- [统一原生 Plan](planning.md)：规划命令、流式卡片、不可变版本、审阅和回执 API。
- [API v2 namespace](./namespace.md): `/api/v2` namespace and client/connector URL rules.
- [Effective capability API](./capabilities.md): global and session-scoped effective capability semantics, paths, and realtime events.
- [设备电源](device-power.md)：保持唤醒、关闭显示器、切换电源方案（`/connectors/{connectorId}/power*`）。
- [设备应用](device-apps.md)：列出工作设备上可启动的桌面应用并从客户端远程拉起（`/connectors/{connectorId}/apps`）。
- [模型渠道网关](gateway.md)：`/api/v2/gateway/*` 只读配置（桌面与 Android 共享的 `gateway.json` 视图）。
- [Realtime API](./realtime.md): session, dashboard, and connector realtime channel semantics.
- [用量与费用](model-usage.md)：桌面用量采集、报表与人民币定价接口。
- [子智能体会话](subagents.md)：子对话的父链接、列表排除与 `/sessions/{id}/subagents` 接口。
- [会话运行实例与中断目标](session-run-targets.md)：`runId`、`expectedRunId`、`run_mismatch` 与兼容语义。
- [会话附件](attachments.md)：附件上传、新会话临时上传、消息转发、Connector 下载与运行时投递。

## Current API groups

All product endpoints are mounted under `/api/v2`.

### Stable or mostly unrelated to runtime protocol

```text
/auth/*
/oauth/*
/admin/*
/pairing/*
/connector/auth
/connector/ingest
/connector/ws
```

The connector channel endpoints are intentionally stable. Runtime protocol refactors should happen behind this channel, not by renaming these endpoints.

OAuth first-party clients are `agentary-mobile` (Android, `agentary://oauth/callback`) and
`agentary-desktop-app` (desktop, loopback `http://127.0.0.1:<port>/oauth/callback`). `POST /oauth/token`
supports `authorization_code` (returns `refresh_token` and `refresh_expires_in`) and
`grant_type=refresh_token`; `POST /oauth/revoke` revokes a refresh token. Desktop login opens
`#/desktop-oauth`; Android opens `#/mobile-oauth`. The old `/auth/mobile-login/*` QR routes and
`#/plugin-oauth` client were removed.

### Connector and runtime management

```text
/connectors
/connectors/{connectorId}
/connectors/{connectorId}/preferences
/connectors/{connectorId}/device-settings
/connectors/{connectorId}/runtimes
/connectors/{connectorId}/runtimes/discover
/connectors/{connectorId}/runtimes/{runtimeId}/capabilities
/connectors/{connectorId}/runtimes/{runtimeId}/config
/connectors/{connectorId}/runtimes/{runtimeId}/active
/connectors/{connectorId}/runtimes/{runtimeId}/catalogs/model
/connectors/{connectorId}/runtimes/{runtimeId}/catalogs/permission
```

Runtime-scoped capability and catalog reads live under runtime resources. If a
specific connector must be selected, the connector is part of the path, not a
query parameter.

Generic runtime routes may exist only when the server can select the runtime
unambiguously:

```text
/runtimes/{runtimeId}/capabilities
/runtimes/{runtimeId}/catalogs/model
/runtimes/{runtimeId}/catalogs/permission
```

### Session API

Session API is the main area that needs redesign. The current target splits
durable Server facts from live Runtime facts:

```text
SessionMeta      -> durable Server DB
SessionTimeline  -> durable Server DB, written by Runtime updates
RuntimeLive      -> non-durable Runtime state/notices/catalogs/capabilities
```

See [Session history snapshot](./session-history-snapshot.md) for the current
snapshot read model and [Realtime API](./realtime.md) for live updates.

### Realtime API

Realtime API is split by lifecycle:

```text
client dashboard+session lifecycle -> /realtime/v3 (multiplexed control socket)
client session HTTP recovery       -> /sessions/{sessionId}/events and /sessions/{sessionId}/snapshot
connector lifecycle                -> /connector/ws
```

See [Realtime API](./realtime.md).

## Removed legacy API areas

The old legacy API list is intentionally removed from the target docs.
If a migration build still exposes those routes, they are compatibility shims
only. Old agent catalog query routes and connector protocol capability reads
should return a migration error instead of starting runtimes, forwarding RPC, or
serving UI facts. Other temporary shims should point callers to the scoped APIs
documented here.

Migration guide:

- Agent catalog routes with `connectorId` query parameters move to connector
  runtime catalog paths.
- Connector protocol capability routes move to runtime-scoped or session-scoped
  effective capability paths.
- Session state routes move to `/sessions/{sessionId}/runtime/state`.
- Session selection routes move to `/sessions/{sessionId}/runtime/selections`.
- Session message and command routes move under
  `/sessions/{sessionId}/runtime/*`.
- Session read/archive bulk aliases move to `POST /sessions/read`,
  `POST /sessions/archive`, and `POST /sessions/unarchive`. Each accepts a
  direct JSON array of session ids.
- `snapshot.catalogs` is not a primary catalog source.
- Server-persisted notices, catalogs, and capabilities are not runtime truth.
- Hardcoded session commands are removed; command lists come from runtime live
  reads.

`snapshot.catalogs` is now a compatibility shell and should be empty in the
target flow. Model and permission catalogs are read from live runtime catalog
endpoints when the selector is opened.

### Runtime selection state

`SessionRuntimeState.selections` is a Runtime-owned snapshot, not a saved user
preference. A present scope contains the value the Runtime has confirmed for
the next turn. An absent scope is unknown and clients must display an
unsynchronized state rather than choosing a catalog fallback. A present
`null` value means the Runtime explicitly uses its own default.

After a selection update is accepted, the Runtime may expose its scope in
`metadata.pendingSelectionScopes` until the next turn starts. Clients should
label those values as applying on the next turn. Existing-session message
sends never derive or attach selection updates from the composer display.
The Server may cache this state briefly for fan-out, but does not persist
selection preferences in the session database.

`POST /api/v2/sessions` is bind-only during the migration: callers must provide
an existing `externalSessionId` and pass selections through `selections`.
New user tasks must use
`POST /api/v2/sessions/create-and-start`.

### 创建失败与恢复

`create-and-start` 只有在 Runtime 接收成功后才返回成功、记录使用量并发布成功更新。
Runtime 的 `ok:false` / `accepted:false` / `messageAccepted:false` 是业务拒绝，不能因为
RPC 正常返回或包含外部会话 ID 而当作成功。拒绝响应使用 HTTP 409，`detail` 包含
`code`、`message`、已分配的 `sessionId`、`platformSessionCreated`、`created`、
`messageAccepted`、`resultUnknown` 和 `retryable:false`。未知的原生创建/接收状态为 null。

仅当 Runtime 明确报告 `created:false` 且 `messageAccepted:false`，Server 才尝试撤销
本次尚无外部绑定、没有 Timeline 的空平台记录并清理暂存文件；撤销成功后返回
`platformSessionCreated:false`、`resultUnknown:false`，允许保留草稿回到编辑器重新提交。
若平台记录已有更新而不能撤销，或原生端可能已创建/接收，则保留记录、返回
`resultUnknown:true`，客户端通过 `sessionId` 查询，不直接重新创建。RPC 超时同样保守处理。
业务拒绝会清理本次 active run，且不计入成功创建或消息发送。

启动阶段的 409 `runtime_starting` 可手动重试，但重试前必须用最新能力、模型和权限目录、
Agent 模式配置验证原请求；缺失/失效时回到编辑器明确补选，不自动替换用户选择。
DSH 模型目录未就绪时禁止首次提交。Android 通过现有 HTTP 非成功分支处理拒绝，
未升级的 Bridge 缺少确定的接收证据时按结果未知处理。
