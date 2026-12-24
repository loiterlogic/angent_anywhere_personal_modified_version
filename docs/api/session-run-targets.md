# 会话运行实例与中断目标

会话上的 `runId` 标识 **Connector 当前正在执行的那一次运行**。它由 Connector 在
接受新任务时生成，和 Codex 自己的 turn id 无关；ACP/DSH 没有逐轮取消协议，因此统一用
这一层标识。它只在运行期间存在，结束后从运行状态中清除。

## 读取

`GET /api/v2/sessions/{id}/runtime/state` 的 `state.runId` 是当前运行的标识：

- Connector 在线时优先使用 `session.state` 的返回值；
- Connector 不知道 run id（旧版本）时，Server 返回上次通过通知持久化的值；
- 没有运行或 Connector 未上报时字段为 `null`。

Server 从 `session.state.updated` 通知的 `runId` 字段保存当前运行。`waiting`、
`waiting_approval` 等状态仍属于同一次运行，保留该值；`idle`、`error` 和
`session.turnEnded` 清除它。

状态与结束通知必须携带 `runId`。Server 丢弃 `runId` 已不匹配当前运行的迟到
`idle`/`error`/`turnEnded` 通知，避免旧任务的收尾覆盖新任务；新的 `running` 通知则允许
替换旧标识。

## 中断

`POST /api/v2/sessions/{id}/runtime/interrupt` 请求体可选：

```json
{"expectedRunId": "run-123"}
```

- 不传或传 `null`：保持旧行为，停止会话当前正在运行的任务。旧客户端继续可用。
- 传入：只有当前运行仍等于该值时才停止。服务端先验证会话归属，再比较已保存的
  `runId`；不一致返回 HTTP 409，`detail.code = "run_mismatch"`，并且不会转发给
  Connector。转发时服务端也把目标带给 Connector，由 Connector 在会话运行状态的
  同一互斥范围内完成“核对 → 取消”，避免核对后任务切换。
- Connector 返回不匹配时，Server 返回 HTTP 409、`detail.code = "run_mismatch"`；
  此类停止应视为过期，不应重试。
- 旧 Connector 不认识该字段：服务端能拒绝已明显过期的目标，但任务在核对后切换时
  没有最终保障。三端一起升级即可获得完整保护。

## 客户端约定

Android 在点击停止时优先重新读取运行状态取得 `runId`。只有读取本身遇到临时网络错误时，
才退回最近一次界面观察到的值；两者都没有时不发送。网络错误时把停止以
`interrupt:<sessionId>:<runId>` 为键写入本地队列，有效期 5 分钟；
目标缺失、过期或返回 `run_mismatch` 时丢弃该操作，不重试，也不写入一个无法校验的
停止。一次运行内重复点击仍按同一键去重。

## 兼容性

- `runId` 与 `expectedRunId` 都是可选字段；不提供时的请求/响应与旧版本一致。
- 运行状态中的 `runId` 为 `null` 时，客户端不能发起带目标的停止。
- 旧 Connector 不产生 `runId`，Server 不会为它伪造一个值。

## Claude 运行：审批、用量与历史

Claude 运行时（`runtime = "claude"`）在 P1 换成常驻 `claude --print --input-format
stream-json` 连接后，新增以下运行时事实；客户端按既有 notice / timeline 契约消费。

### 审批 notice（`can_use_tool`）

需要用户批准的调用由 CLI 以 `control_request`（subtype `can_use_tool`）上行，Connector
翻译为 `notice.upsert`：

- `kind = "approval"`，`noticeId = "notice_approval_claude_<hash>"`；
- `context.approvalSource = {method:"can_use_tool", requestId, toolName, toolUseId}`；
- `context.kind` 取 `command` / `file_change` / `tool`；`command`（Bash 命令原文）、
  `blockedPath`、`permissionSuggestions` 供卡片展示；
- `actions`：`approve`（允许）、`approve_for_session`（仅当 CLI 给出 session 级
  suggestion 时出现）、`reject`（拒绝）。

回复走既有 `POST /api/v2/sessions/{id}/runtime/notices/{noticeId}/respond`
（`interaction.respond`）。被接受的 notice 变为 `resolved`（拒绝为 `cancelled`），
`metadata.outcome` 记录动作；工具卡片的 `content.status` 随之为 `completed` 或
`failed`（`content.error = "User denied this action."`）。

只有运行时配置显式 `permissionMode = "auto"` 时 Connector 才本地自动放行，不发 notice。
其余档位全部上行手机/桌面。

### 用量

- `session.usage.updated` 通知与 `GET /api/v2/sessions/{id}/runtime/usage`：
  `{sessionId, usage:{inputTokens, cacheCreationInputTokens, cacheReadInputTokens,
  outputTokens, contextTokens?, contextWindow?, model?}, serverTime}`。
  数据来自 CLI `result` / `assistant` 帧的 `usage`，以及 `get_context_usage` 控制请求。

### 时间线条目

`timeline.itemUpsert` 的 Claude 条目：

- `content.kind = "thinking"`：思考过程，`collapsed = true`；
- `content.kind = "tool"`：工具卡片，`content.toolKind`（`command` / `file_change` /
  `tool`）、`content.name`、`content.input`、`content.output`、`content.status`
  （`running` / `completed` / `failed`）、`content.error`；
- `content.kind = "markdown"`：正文。流式阶段同一 item id 先 `running` 后 `done`，
  不产生重复行。

同一会话的 item id 由 `sha256(externalSessionId + 0 + kind + 0 + key)` 决定
（`claude_<hex>`），实时事件与 `POST /api/v2/sessions/{id}/sync` 从 transcript
重放的历史条目使用同一键，刷新不会产生重复行。
