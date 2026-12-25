# Realtime API

Status: current behavior (2026-12-22).

Agentary uses realtime channels for three lifecycles:

- dashboard and session detail updates share one multiplexed control socket;
- HTTP `GET /sessions/{sessionId}/events?after=seq:...` remains the cursor recovery API;
- connector RPC/ingest presence stays on `/api/v2/connector/ws`.

```text
SessionMeta and SessionTimeline are durable Server facts.
Runtime state, notices, catalogs, capabilities, commands, and selections are
non-durable RuntimeLive facts.
```

## Control WebSocket (v3)

```text
WS /api/v2/realtime/v3?ticket=...&clientId=...
```

The ticket comes from `POST /api/v2/ws-ticket` with `{"clientId":"...","scope":{"control":true}}`.
Without a ticket the endpoint also accepts `Authorization: Bearer <user token>`.
The legacy `/api/v2/dashboard/ws` and `/api/v2/sessions/{sessionId}/ws` endpoints and the
`dashboard`/`sessionId` ticket scopes were removed. Clients must not create separate
dashboard and per-session sockets.

Client frames:

```json
{"type":"subscribe","channel":"dashboard","clientId":"android-..."}
{"type":"subscribe","channel":"session:<sessionId>","clientId":"android-...","cursor":"seq:123"}
{"type":"unsubscribe","channel":"session:<sessionId>"}
{"type":"ping"}
```

Server frames are wrapped as `{type, channel, payload}`:

- `realtime.ready` — connection greeting with `protocol: "v3"` and `connectionId`;
- `keepalive` / `pong` — connection liveness;
- `snapshot` / `delta` on `channel: "dashboard"` — the delta-v1 dashboard inventory;
- `event` on `channel: "session:<id>"` — one durable or live session event payload;
- `error` — channel-scoped error such as `session_not_found` or `unavailable`.

One physical socket carries the dashboard channel plus any number of session channels.
Each session `subscribe` and its cursor replay run in a per-channel task, while a dedicated
writer serializes every outbound frame, so a slow replay does not delay other channels,
dashboard frames or keepalive. When replay finishes the channel cursor is registered and
the loop immediately catches up any commit that landed during the read.

### Session realtime

```text
GET /api/v2/sessions/{sessionId}/events?after=seq:123
GET /api/v2/sessions/{sessionId}/snapshot
POST /api/v2/ws-ticket {"clientId":"...","scope":{"control":true}}
WS /api/v2/realtime/v3?ticket=...
  -> subscribe session:<sessionId> with cursor
  -> receive session.subscribed
  -> receive recovered incremental events
  -> receive live events
```

Returning to a cached session reuses its applied event cursor before subscribing and
reconciling. Cache lifetime, reading restoration and invalidation rules for Android are
defined in `android/app/src/main/java/com/agentary/app/feature/realtime/`.

`/events` is not snapshot polling. It is a cursor recovery API. If the WebSocket is healthy,
the client should not call `/events` on a fixed interval. The v3 `session:` subscription
performs the same recovery inline from its `cursor` field; the HTTP endpoint remains available
for compensation and diagnostics.

### Event types

```text
session.subscribed
session.snapshotRequired
session.refetch_required
session.meta.updated
timeline.item_created
timeline.item_updated
timeline.snapshot
runtime.state.updated
runtime.notice.snapshot
runtime.notice.updated
runtime.capability.updated
runtime.catalog.updated
runtime.queue.updated
runtime.usage.updated
runtime.refetch_required
planning.state.updated
goal.state.updated
```

Persisted live projections pushed by the Connector (`session.capability.updated`,
`runtime.capability.updated`, `runtime.catalog.updated`, `catalog.model.update`,
`catalog.permission.update`, `session.planning.updated`, `planning.observed`,
`session.goal.updated`) are stored per `(session, kind)` and forwarded to v3
subscribers as `runtime.capability.updated`, `runtime.catalog.updated`,
`planning.state.updated` and `goal.state.updated`. They carry a live
projection and do not advance the durable session sequence. `/events` recovery
and a fresh v3 `session:` subscribe replay the latest projection of each kind,
so a reconnecting client sees pushed facts it missed. Stored projections are
pruned after 24 hours without updates.

While the connector is online, stored `runtime.capability.updated` projections are omitted
from recovery/replay: their revision is a connector clock and can be older than a live push.
The client re-reads live capabilities over HTTP after subscribing. When the connector is
offline, the stored capability projection is replayed because no live read can succeed.

Removed compatibility event types:

- `session.status_changed`
- `notice.created`
- `notice.updated`
- `notice.snapshot`
- embedded `effectiveCapabilities` aliases in session realtime events

`runtime.queue.updated` carries the whole server-owned message queue
(`{queue: SessionQueueState}`); clients keep the highest `queue.revision`. It is
a live projection without its own sequence, and `/events` recovery resends the
current queue. See [运行中排队消息](session-message-queue.md).

Use `runtime.state.updated`, `runtime.capability.updated`,
`runtime.notice.updated`, and `runtime.notice.snapshot` for live Runtime facts.

`runtime.usage.updated` is the live context-usage projection (`aa-contract::display`,
`USAGE_EVENT_TYPE`). It is a non-durable live event (does not advance the durable
session sequence); a fresh v3 `session:` subscribe replays the stored snapshot once
after the notice snapshot. Payload:

```json
{
  "sessionId": "sess_...",
  "usage": {
    "inputTokens": 1000,
    "cacheCreationInputTokens": 20,
    "cacheReadInputTokens": 3000,
    "outputTokens": 400,
    "contextTokens": 45200,
    "contextWindow": 200000,
    "model": "claude-sonnet-5-6"
  },
  "updatedAt": "2026-01-01T00:00:00Z"
}
```

`usage` is the normalized `UsageSnapshot` (`contextWindow`/`model` may be `null` when the
provider did not report them). The Server writes `session.usage.updated` (Connector ingest)
into `session_runtime_usage`, dedupes on the snapshot value (everything except `updatedAt`;
an unchanged value produces no write and no push), and pushes `runtime.usage.updated` to
every subscriber of that session. `GET /api/v2/sessions/{id}/runtime/usage` returns the
same snapshot shape: `{sessionId, usage: <snapshot>|null, updatedAt, serverTime}` (owned
session with no report → `200` + `usage: null`; another user's session → `404`).

### Recovery rules

- Event cursor format is `seq:{number}`.
- Timeline items are upsert-only.
- A sequence gap does not automatically require snapshot.
- Server returns `snapshotRequired=true` (or a `session.snapshotRequired` event) only when
  durable meta/timeline recovery is explicitly impossible.
- Client pulls snapshot only for initial load or `snapshotRequired=true`. A failed snapshot
  request is retained across reconnects even when live events move the cursor in between.
- Runtime state and catalogs are not recovered from Server DB. After the
  initial session subscription and reconnect, the Android client reads
  `GET /sessions/{sessionId}/runtime/state` after successful event recovery.
  This read also runs when the connector is offline, using the endpoint's
  cached/persisted fallback. Older runtime-state revisions are ignored; events
  received before the live read participate in its version check, while events
  received during the read are applied afterwards. Failed live reads retain
  the existing state and buffered events. Catalogs use their runtime live
  endpoints when needed.
- Runtime notices are recovered when Server has a sequence-backed projection.
  Session meta is also returned when recovery starts at the current cursor,
  because presence can change without advancing the durable session sequence.
- `runtime.capability.updated` carries effective capabilities. On a session
  channel, it is session-scoped and controls current session actions. On the
  dashboard/runtime side, it is runtime-scoped and controls setup,
  create-session, catalog, and feature entry points.
- Android should not derive action availability from `runtime.state.updated` when a
  matching effective capability exists.
- A transient control-socket disconnect only changes realtime transport state; it does
  not clear HTTP-observed live facts or show a false device-offline placeholder.

## Dashboard realtime

The dashboard channel is subscribed on the same v3 control socket:

```json
{"type":"subscribe","channel":"dashboard","clientId":"android-..."}
```

A snapshot contains the owned `connectors`, `projects`, `runtimes`, and the first pages of
the `sessions` inventory (initially 50 active and 25 archived rows, excluding subagents).
The Server halves those page sizes until the encoded frame fits `max_ws_message_bytes`, and
`sessionPages` reports the real `hasMore`/`nextCursor` values. The remaining rows stay
reachable through the existing cursor pages on `GET /api/v2/sessions`; Android keeps
already-loaded pages when a new snapshot or delta arrives. Concurrent same-account
connections share the first snapshot build through a short-lived cache keyed by the hub
epoch: every published hint bumps the epoch, so a cached snapshot cannot hide a commit.

Every snapshot and delta carries `dashboardProtocol: "delta-v1"` and a positive consecutive
`revision` within one connection:

```json
{
  "type": "dashboard.delta",
  "dashboardProtocol": "delta-v1",
  "revision": 2,
  "sessionsUpsert": [{"id": "session-id", "...": "same fields as snapshot sessions"}],
  "sessionIdsRemoved": ["another-session-id"],
  "serverTime": "2026-12-11T00:00:00Z"
}
```

Revisions are consecutive within one WebSocket, not global DB revisions or resume tokens.
`keepalive` does not advance the revision. Upserts replace rows by ID; removals delete IDs.
An ID cannot be in both arrays. A delta can be empty for hidden subagents; the revision still
advances. Clients apply a frame atomically and discard the delta baseline and reconnect on a
gap, invalid frame, local queue overflow or disconnect. Do not apply a frame to a previous
socket's baseline or another account's inventory.

Only committed session timeline writes use delta scope initially. Hints that arrive while a
batch is being processed are drained and unioned by session ID, so a streaming burst
produces one timeline push and one dashboard delta per batch. The Server reads the latest
authorized session metadata once; when that session is also subscribed, the metadata row
read for the timeline push is reused for the dashboard delta, and a short-lived shared
session-view cache may serve other same-account connections when its `updatedSeq` covers the
commit. It never sends item bodies or event-time copies. Changes to devices, runtime
state/lifecycle, projects, grants/revocations, and unknown invalidations fall back to a
complete snapshot. More than 64 IDs, oversized deltas or unread queue overflow also fall
back to a snapshot. A lagged hub subscription sends a fresh dashboard snapshot and
`session.snapshotRequired` to session subscribers.

The session inventory uses the newest timeline item's summary stored on the session row in
the same transaction. `lastItemAt`, `lastItemOrderSeq` and `sortAt` retain their meaning.
Client project/grouping and explicit HTTP refresh behavior do not change.

## Connector realtime

Stable connector channel:

```text
WS /api/v2/connector/ws
```

Stable connector HTTP endpoints:

```text
POST /api/v2/connector/auth
POST /api/v2/connector/ingest
```

These endpoint names should not change as part of the runtime protocol refactor.

### Connector runtime RPC methods

The runtime protocol refactor evolves payload semantics behind
`WS /api/v2/connector/ws`. Runtime configuration is provider-managed and
read-only once a runtime instance is running:

```text
runtime.discover
runtime.configSchema
runtime.config
runtime.validateConfig
runtime.start
runtime.stop
runtime.modelCatalog
runtime.permissionCatalog
session.discover
session.create
session.sync
session.state
session.selections.update
session.commands
session.command.execute
interaction.respond
turn.start
turn.steer
turn.interrupt
```

`interaction.respond` also answers Codex P3 notices:
approval notices keep `interactionType = "approval"` and carry `context.command`,
`context.args`, `context.toolInput` plus file-change `context.diffSummary` /
`context.diff` / `context.changes`; project-trust questions use
`kind = "question"` with `interactionType = "input_request"`
(`context.requestKind = "project_trust"`, actions `approve`/`reject`). Non-interactive
oversized frames surface as non-interactive notifications with
`kind = "frame_too_large"` and `context.code = "frame_too_large"`. When a non-interactive
caller gets `project_untrusted`, Server stores a one-shot `project_untrusted` trust
question (`metadata.source = "server.project_untrusted"`) in `session_runtime_notices`;
clients resolve it through HTTP `POST /api/v2/sessions/{id}/runtime/notices/{noticeId}/respond`
with `{"actionId": "approve"|"reject", "input": {...}}` (Server answers it locally instead of
forwarding to the Connector, retrying once with `trustGrant: true` on `approve`). Full client
conventions are in `docs/api/session-run-targets.md` § Codex 运行（P3）.

`interaction.respond` also answers Runtime questionnaires projected as
`input_request` notices. Codex synchronous questions reply to the pending
app-server request. Codex asynchronous questions use the same Notice/Form
contract, while Connector converts the submitted answers into the native
question-reply message and sends it to the active turn or starts a new turn.
No separate client endpoint is required.

`runtime.configSchema` performs a live provider read for UI/CLI configuration
forms. `runtime.config` returns saved raw values when the runtime is stopped,
and the running runtime's read-only effective `RuntimeConfig` projection when
it is running. Config mutation still flows through `runtime.validateConfig` and
`runtime.start`; running `AgentRuntime` instances do not accept direct config
updates.

The `runtime.start` reply and the `runtime.statusChanged` notification carry
the instance lifecycle `status` plus an optional `error` (only meaningful for
`error`) and an optional `phase` (`{code, message, retryable?}`) that names the
step a non-error status is in, for example `waiting_bridge` while a DSH
instance is `starting`, or `syncing` / `sync_interrupted` while a `running` DSH
instance rebuilds its session baseline (session operations already work then).
A phase is progress, not a fault: the Server stores it on the runtime instance
(`phase` in `RuntimeInstanceStatus`), does not re-issue `runtime.start` while
an instance reports a starting phase (session operations get a retryable
`409 runtime_starting` instead), and clients render it as progress text next to
the `starting` or `running` badge.

`runtime.discover` includes runtime-native capability inputs. They are not the
primary frontend contract. The frontend contract is effective capability:

```text
GET /connectors/{connectorId}/runtimes/{runtime}/capabilities
GET /sessions/{sessionId}/runtime/capabilities
runtime.capability.updated
```

The Server may apply authorization, connector reachability, and
feature policy. It must not infer runtime-owned action availability from
durable session data.

Runtime host live events are sent as connector WebSocket notifications on
`WS /api/v2/connector/ws`. `POST /api/v2/connector/ingest` is reserved for
explicit bulk sync and disconnected WebSocket fallback; it must still compute
changed timeline items and publish session WebSocket events for frontend
convergence.

`timeline.sync` with `complete: true` replaces the whole session timeline: the
Server writes only changed items and deletes items the snapshot no longer holds.
A snapshot too large for one request is sent as pages, each carrying the optional
`snapshotRange: {afterOrderSeq?, throughOrderSeq?}`. A page with a range holds every
snapshot item with `afterOrderSeq < orderSeq <= throughOrderSeq` (a missing or null
bound is unbounded), and the Server replaces only that range regardless of
`complete`. Such a page never resets clients to its items: changed items are
published incrementally, and a page that deletes or moves stored rows raises the
timeline reset fence and asks clients to refetch. An inverted or out-of-range
bound is rejected with `invalid_snapshot_range`.

`POST /api/v2/connector/ingest` isolates notification failures inside a batch.
One malformed or conflicting notification must not produce HTTP 500 or prevent
later notifications in the same request from being applied. The response
includes:

```json
{
  "accepted": 2,
  "rejected": [
    {
      "index": 1,
      "method": "timeline.itemUpsert",
      "code": "notification_failed",
      "message": "...",
      "errorType": "ValidationError",
      "retryable": false
    }
  ],
  "serverTime": "..."
}
```

`accepted` counts successfully applied notifications. `rejected` reports
per-notification failures using the original zero-based batch index. Explicit
protocol violations that are intentionally unsupported may still return HTTP
400; unexpected processing failures should be logged and reported through
`rejected` instead of surfacing as HTTP 500.

`retryable` is `true` when the same notification can be sent again unchanged
after a short backoff, because it was refused by contention that clears on its
own: a bounded lock wait (the Redis `session-revision` lock, or the PostgreSQL
timeline writer lock under `lock_timeout`), an exhausted database connection
pool, a deadlock or a serialization failure. Connectors must not treat such a
rejection as a permanent validation or size failure. A Connector retries a
response only when every rejected notification is retryable, and it resends the
whole batch in order, so notifications the Server already accepted may arrive
again (delivery is at least once). A mixed batch keeps the permanent failure
visible. Servers older than 2.2.0 omit the field; a missing `retryable` means
`false`.

时间线通知中的 `orderSeq` 必须在 PostgreSQL `integer` 范围内
（−2147483648–2147483647）。单条通知请求中的越界值返回 HTTP 400
`invalid_order_seq`；混合批次通过 `rejected` 返回该通知的原始索引和
`invalid_order_seq`，继续处理同一批次的其他通知。`timeline.sync` 的任一条目
越界时拒绝整条同步通知，避免部分应用完整快照。

旧版本遗留在缓冲中的越界条目会按原顺序移到持久时间线末尾；接收新条目前
先完成修复，滚动升级时已缓存的会话也遵循这一顺序。修复会在同一数据库
事务中推进会话游标并记录时间线重置边界。客户端收到 `session.refetch_required`
后，使用修复前游标请求 `/events` 将得到 `snapshotRequired: true`，随后读取
快照获得新排序；断线重连也通过同一边界恢复。

The target semantic connector notification methods are:

```text
session.meta.upsert
timeline.sync
timeline.itemUpsert
runtime.state.updated
runtime.notice.snapshot
runtime.notice.updated
runtime.capability.updated
runtime.catalog.updated
runtime.error
```

Compatibility connector notification names may remain during migration:

```text
session.state.updated
notice.upsert
protocol.capabilitiesUpdated
```

The Server should translate compatibility names into RuntimeLive events without
treating them as durable session truth.

The connector application layer bridges `RuntimeHostClient` calls to these
server-facing notification payloads. Runtime adapters should never call
connector HTTP/WS transports directly.
