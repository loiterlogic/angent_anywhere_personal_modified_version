# Runtime Control 2.1 Contract

> **历史文档说明（2026-12-17 Phase 8）**：Python 参考实现 `server/`、`connector/` 与 `uv` 环境已从仓库删除；
> 下文中的 `cd server`、`uv run ...`、`server/...`、`connector/...` 命令和路径仅作历史记录。
> 这些契约目录仅作历史协议参考；当前生产类型与生成物在 `rust/aa-contract` 与 `contracts/v3/`。

Runtime Control is the Server-to-Connector RPC contract for discovering and
operating runtime types and named runtime instances. Server and Connector are
released together and use one protocol. Runtime requests never negotiate versions
or depend on a persisted compatibility mode.

The files under this directory are the source of truth for Runtime Control 2.1.
It is a revision of `contracts/runtime-control/2.0`. Every 2.0 payload that
does not carry the removed model-connection fields is still valid under 2.1. `contracts/protocol/1.0` is frozen
and must not be changed to implement named runtime instances.

## Identity

Runtime Control 2.1 keeps provider and instance identity separate:

- `runtimeType` is the immutable provider key on type and instance records,
  such as `codex`, `dsh`, `antigravity-desktop`, or `raccoon`.
- `runtime` has the same provider-type meaning in every scoped RPC payload.
- `runtimeId` is the immutable identity of one configured instance.
- `name` is user-editable and is never used as an identity or source key.
- `implementationType` is a nullable implementation category such as
  `local-service`; it is not a substitute for `runtime` or `runtimeType`.

Provider IDs use the canonical lowercase token grammar and must not start with
the reserved `rti_` prefix. A `runtimeId` is either that canonical provider ID
for a legacy compatibility instance or an opaque `rti_` ID containing only
ASCII letters, digits, `_`, and `-` after the prefix. For a legacy instance,
the application layer must verify `runtimeId == runtime`; JSON Schema cannot
express equality between those two fields.

After an instance is created, implementations must reject changes to its
`runtimeId` or `runtimeType`. Renaming an instance does not change its session
namespace and does not, by itself, restart the runtime.

`instancePolicy` is `single` or `multiple`. A single-instance provider has
`maxInstances: 1`. A multiple-instance provider has an integer limit of at
least two, or `null` when the provider does not impose a fixed count. The limit
applies at two layers. Server limits the number of configured instances of a
type to it, so a type at its limit is not addable. Connector limits the number
of simultaneously running instances and does not count a stopped or deleted
configuration; it must release a deleted instance's slot so a replacement can be
configured at once. Resource claims may still prevent two otherwise valid
instances from using the same native source.

Implementation models and generated client types must use the exact
`single`/`multiple` tokens; `singleton` is not a Runtime Control 2.1 value.

## Discovery

The Server calls `runtime.discover` with an empty parameter object:

```json
{}
```

The Connector returns provider descriptors:

```json
{
  "runtimeTypes": [],
  "features": []
}
```

`features` lists Connector-wide protocol features. It is optional; absent means
none, and the Server must ignore entries it does not know. Clients and the
Server decide whether to use a feature from this list, never from the
Connector version.

Discovery refreshes provider metadata. Instance lifecycle and session RPCs can
run immediately after a connection is established, including while discovery
is pending or after a discovery error. All scoped calls carry `runtime` and
`runtimeId`; discovery does not enable or disable those identities.

`RuntimeTypeDescriptor.configSchema` contains its own non-negative safe-integer
revision, JSON configuration schema, optional UI schema, defaults, and open
metadata. `available: false` requires a non-empty `reason`. Capability keys are
extensible strings with boolean availability values. `recommendationRank` is a
nullable non-negative safe integer; lower values are recommended first.

## Independent failures

An invalid request, unavailable provider, or failed discovery affects that
request only. The connection remains usable and later requests can retry.
The Server forwards the explicit instance identity and reports errors returned
by the Connector. It does not infer support from a version field or reject a
snapshot because an earlier discovery did not complete. Read-only snapshots
can still use persisted state when the runtime is unavailable.

## Lifecycle

Every Runtime Control 2.1 lifecycle call carries both fields from
`RuntimeScope`. The Server and Connector must reject a request when `runtime`
does not match the immutable `runtimeType` associated with `runtimeId`.

| Method | Params schema | Additional fields |
| --- | --- | --- |
| `runtime.validateConfig` | `runtime-validate-config-params.schema.json` | `name`, `config`, `configRevision` |
| `runtime.start` | `runtime-start-params.schema.json` | `name`, `config`, `configRevision` |
| `runtime.stop` | `runtime-stop-params.schema.json` | None |

`configRevision` and every revision in this contract are non-negative integers
no greater than `9007199254740991`. Millisecond timestamps fit this range and
remain safe when represented by JavaScript. Implementations must not increase
the bound or replace a timestamp revision with an unbounded content hash.

`RuntimeInstanceStatus.active` is desired state, so it may remain `true` while
`status` is `error`. An error status carries a structured error with a stable
`code` and human-readable `message`; optional provider details are preserved.
A non-error status may carry an optional `phase` (`code`, `message`, optional
`retryable`) describing the step the instance is in, for example
`{"code": "syncing", "message": "正在同步 DSH 会话…"}` while `status` is
`starting`. A phase is informational and never implies a fault; only `status`
decides whether the instance is usable. All timestamps use RFC 3339 date-time
strings.

## Validation

From the repository root, use the Server's locked Python environment:

```bash
cd server
uv run python ../contracts/runtime-control/2.1/validate.py
```

The validator checks every schema as Draft 2020-12, resolves contract-local
references, verifies valid and invalid fixtures, and confirms the SHA-256
digests recorded in `manifest.json`.

### Runtime model setting

The optional `modelField` names a top-level configuration
field holding `{modelId, effortId?}`: the model a new session uses when the
client does not choose one. The adapter writes it into that session's
selections when the session is created, so existing sessions keep their own
model. With a connection, `modelId` must be one of the models in
`modelsField`; without one it names a model from the runtime's own catalog.
A change to this field alone applies without restarting the runtime, and the
runtime publishes a model catalog whose matching item carries `default: true`.
