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

## Antigravity ACP 运行：审批、提问、表单、计划与用量

Antigravity 运行时（`runtime = "antigravity-acp"`，显示名 Antigravity）驱动官方 `agy acp`；
旧的 `antigravity-desktop` 桌面桥接已删除，Server 侧历史会话只读保留。客户端按既有
notice / timeline 契约消费：

### 审批 notice（`session/request_permission`）

- `noticeId = "notice_approval_agy_<hash>"`，`interactionType = "approval"`，
  `context.approvalSource = {requestId, method:"session/request_permission", toolName, toolUseId}`；
- 选项的 `_meta["agy.security.warning"]`（`{title, message}`）原样写入
  `context.securityWarning` 与 `message`；
- `actions` 保留 ACP option 的 `optionId` 与标准 `actionId`（`approve` / `approve_for_session` /
  `reject` / `reject_always`）；
- 回复走 `POST /api/v2/sessions/{id}/runtime/notices/{noticeId}/respond`
  （`interaction.respond`），Connector 写回 ACP `session/request_permission` 的响应；不接受时
  返回 `notice_not_found`。

只有运行时配置 `permissionMode = "auto"` 时 Connector 才本地自动放行审批；其余档位全部上行。

### 提问（`interaction_*`）与问题表单（form elicitation）

- `toolCallId` 以 `interaction_` 开头的 `session/request_permission` 是**提问不是审批**：
  `interactionType = "input_request"`，`context.requestKind = "question"`，选项只允许单选给出的
  offered option，`allowFreeText = false`，绝不自动允许；
- `elicitation/create`（或 `elicitation/message`）`mode = "form"` 且 `message` 完全匹配
  `The agent has (a question|\d+ questions).` 时为问题表单：字段 `title` 才是真问题，字段类型
  `string`/`enum`/`boolean`/`array` 映射为 inputRequest 表单；answers 由 Connector 转为 elicitation
  的 `content`（`{"action":"accept","content":{...}}`）。其它 form 返回空（非问题）。

### 计划与工具字段

- `session/update` 的 `plan` / `plan_update` / `plan_removed` → `type = "plan"` 时间线条目
  （`content.kind = "plan"`，steps `{id,title,status}`）；
- 工具更新字段归一化：`CommandLine/command_line/commandLine` → `command`；
  `Cwd/WorkingDirectory/working_dir/workingDir` → `cwd`；`combinedOutput/exit_code` →
  `rawOutput {stdout, exitCode}`；agy 的大写工具入参键（`Path`/`Content`/`Edits` 等）映射为
  `file_path`/`content`/`edits`。

### 错误与用量

- quota 文本（单行 ≤ 2048 且匹配 agy quota notice lead，例如
  `⚠ Individual quota reached … Resets in 2h30m0s`）→ `quota_exceeded` notice，相对重置时间换算为
  `context.resetsAt`；
- 模型下线/未知模型/placeholder 模型 → `model_unavailable`；鉴权/网络 → `auth_required` /
  `rate_limit`；
- `usage_update` → `session.usage.updated`（`contextTokens`/`contextWindow`）；
- 历史与发现：`session.discover` 从 `agy` 本地会话存储（`<geminiDir>/antigravity-cli/brain/<id>`
  与每会话槽位）扫描，`session.sync` 投影 `timeline.sync`（item id 与实时一致）。

## Codex 运行：审批字段、项目信任与帧保护（P3）

Codex 运行时（`runtime = "codex"`）继续复用常驻 `codex app-server` 连接。P3 补充以下契约；错误码
`project_untrusted`、`frame_too_large`、`question_required` 文案均已内置在
`contracts/runtime-errors/1.0/messages.json` 与 Android `RuntimeErrorText.kt` / `runtime_error_strings.xml`。

### 审批 notice 展示字段（`interactionType = "approval"`）

`item/commandExecution/requestApproval`、`item/fileChange/requestApproval`、
`item/permissions/requestApproval` 的 `notice.upsert` 保持 `interactionType = "approval"`，与 P1 Claude、
P2 Antigravity 审批卡共享同一套客户端可读字段：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `context.command` | `string?` | 原始命令文本（与 Claude `context.command` 一致）；`parsedCmd`/`actions` 有内容但没有 `command` 时按动作拼接 |
| `context.args` | `string[]?` | 解析后的 argv；支持单双引号、反斜杠转义与 `--flag="value"` |
| `context.commandParsed` | `bool?` | 不含 `\|`/`&&`/`;`/`>`/`$()`/反引号等 shell 复合算子时为 `true`，否则为 `false`（客户端以 `command` 原文为准展示） |
| `context.commandActions` | `array?` | Codex `parsedCmd` / `actions`（`CommandAction`）归一化后的 `{type, cmd, path?, args[]}` |
| `context.toolInput` | `object?` | `{command?, args?, changes?}`，与 Claude `toolInput` 对齐 |
| `context.cwd` / `context.reason` | `string?` | 命令工作目录 / Codex 给出的审批理由 |
| `context.changes` | `array?` | fileChange 归一化变更列表 `{path, kind, additions, deletions, diff?}` |
| `context.diff` | `string?` | unified diff 文本（截断到 64 KiB） |
| `context.diffSummary` | `object?` | `{filesChanged, additions, deletions, source, message, files:[{path,kind,additions,deletions}]}`，`source` 为 `"request"` 或 `"cached_item"` |

> fileChange 审批请求（`item/fileChange/requestApproval`）原生只带 `itemId`/`threadId`/`turnId`/`reason`，
> 不带 diff 正文。Connector 会从该会话已缓存的 `item/started` `fileChange` 条目（`changes`/`patch`）提取 diff；
> 若客户端只拿到 `item/completed` 之前的缓存，可点击时间线对应工具卡片查看完整 patch。
> Antigravity 的安全提示仍在 `context.securityWarning`（P2），与 Codex 的 `command`/`args` 互不冲突。

回复方式不变：`POST /api/v2/sessions/{id}/runtime/notices/{noticeId}/respond`（`actionId`:
`approve` / `approve_for_session` / `reject` / `cancel`）。

### 项目信任预检与 `project_untrusted`

Codex 的信任存储位置是 **`$CODEX_HOME/config.toml`** 的：

```toml
[projects."/canonical/absolute/path"]
trust_level = "trusted"   # 或 "untrusted"
```

（已在 codex-cli 0.172.0 实测核对：`state_*.sqlite` 的 `projects` / `project_roots` 表只存项目名与根路径，
不存 `trust_level`。`$CODEX_HOME` 优先取运行时配置 `codexHome`，其次环境变量 `CODEX_HOME`，最后 `~/.codex`。）

**信任判定规则（0.172.0 实测）**：cwd 先做 realpath 归一化。若 cwd 位于某个 git 仓库内（向上存在 `.git`），
git root 的显式 `trust_level` 覆盖整个仓库子目录（root `trusted` → 子目录受信任；root `untrusted` → 子目录不受信任，
即使子目录另写了 `trusted`）；root 未显式设置或非 git 目录时，看 cwd 精确条目的 `trust_level`。目录不在配置中
（`unset`）同样视为尚未信任。

**三种触发路径**：

1. **Connector 交互预检（默认路径）**：`session.create`（`thread/start` 前）与本地 `session.send_message`
   （`turn/start` 前）检查目标 cwd。未信任时**不发 `thread/start`**，而是发 `notice.upsert` 信任问题卡：
   - `type = "interaction"`，`kind = "question"`，`interactionType = "input_request"`（三端现有表单卡直接渲染）；
   - `title = "信任此项目目录"`，`message` 为「是否信任目录 …」；`context.requestKind = "project_trust"`，
     `context.trust = {cwd, canonicalPath, trustLevel, options:["trust","reject"]}`；
   - `actions = [{actionId:"approve", label:"允许信任"}, {actionId:"reject", label:"拒绝"}]`（也可选卡片内单选项 `trust`）。
   - 客户端点「允许信任」（`approve`，或表单 `optionIds:["trust"]`）后，Connector 按原格式把
     `trust_level = "trusted"` 原子写回 `config.toml`（保留注释与其他所有配置键），再自动继续该次挂起的
     `thread/start` + 首轮 `turn/start` / `session.send_message`，返回原 RPC 成功结果。
   - 点「拒绝」、取消或 **40s 超时未答**：卡片关闭（`status="cancelled"`, `responseRequired=false`），
     **不重试** `thread/start`，原 `session.create` / `session.send_message` 返回错误码 **`project_untrusted`**。
   - 已信任的目录直接通过（包括 trust 写入后的后续新会话与 Connector 重启后）。
2. **无交互调用**：当请求带 `interactive: false`、`headless: true`、`trustPrompt: "never"` 或 `trustInteraction: false`
   时（Server 队列派发 `queue_dispatcher.rs` 已显式传 `interactive: false`），Connector **不发问题卡**，立即返回
   `project_untrusted`（`thread/start` 不执行）。`trustGrant: true` 是 Server 内部重试参数（先落盘信任再执行）。
3. **Server 一次性问题卡（`project_untrusted` 兜底）**：当 Server 收到非交互来源（队列派发）或 RPC 返回的
   `project_untrusted` 时，会把该错误转换为持久化的一次性问题卡写入 `session_runtime_notices`（通过
   `GET /sessions/{id}/runtime/notices`、实时 `runtime.notice` 与 `GET /sessions/{id}` 可见）：
   - 形状与 Connector 信任卡一致（`kind="question"`、`context.requestKind="project_trust"`、`approve`/`reject`），
     但 `metadata.source = "server.project_untrusted"`、`context.trust.serverOwned = true`，
     `context.trust.retry` 保存原始请求（`{kind:"send"|"create", content, clientMessageId, cwd}`）。
   - 对该卡片调用 `POST /api/v2/sessions/{id}/runtime/notices/{noticeId}/respond`（body `{"actionId": "approve"|"reject", "input": {...}}`）：
     点击后先在事务内原子认领（`status` 改为 `resolving`），并发重复点击返回 `{"ok": false, "error": {"code": "interaction_stale"}}` 而不重复重试。
     `approve` → Server 以 `interactive: false` + `trustGrant: true` 调 Connector 写入信任并重发
     `session.send_message`（或 `session.create`）成功后将卡片标为 `resolved`；`reject` → 卡片标为 `cancelled`、不重试；
     若重试仍返回 `project_untrusted`（例如权限不足写不进去），卡片恢复 `open` 并回传
     `{"ok": false, "error": {"code": "project_untrusted", ...}}`；其它错误将卡片标为 `failed` 并回传
     `{"ok": false, "error": {"code": ..., "message": ...}}`。

HTTP 状态与错误码：RPC 直接因信任失败时，`create-and-start` / `messages` 返回 **HTTP 409** 且
`detail.code = "project_untrusted"`（Android `RuntimeErrorText` 已映射 `project_untrusted` 文案「该项目目录尚未被信任。」）。
因为 Server 写回 `trustGrant` 属于服务端代写 `$CODEX_HOME/config.toml`，只有在用户点击确认卡片后才会发生；
Connector 的预检永不自动写入信任。

### 单帧超限保护（`frame_too_large`）

- 默认单帧上限 `16 MiB`（`DEFAULT_MAX_FRAME_BYTES`，可在运行时配置 `maxFrameBytes` 覆盖，最小 1024 字节）。
- stdout 按字节边界读行：单帧超限后只保留有限前缀做 JSON-RPC 分类，丢弃该行剩余字节直到下一个换行，**连接不断**。
- 若是某请求的 response：只把该请求的 promise 以错误码 **`frame_too_large`** reject（不影响其他在途请求与后续事件）。
- 若是 server request：回 JSON-RPC 错误 `-32600`（message 为 `frame_too_large`），不上卡。
- 若是 notification 或无法归类：发一张非交互通知卡（不落中断）：
  - `type = "notification"`，`kind = "frame_too_large"`，`interactionType = null`，`responseRequired = false`；
  - `context = {kind:"frame_too_large", code:"frame_too_large", method, frameKind, observedBytes, maxBytes, truncated:true, preview}`，
    其中 `preview` 是前 4 KiB 前缀（截断展示）；
  - 若能从帧前缀解析出 `threadId` 且该会话已加载，再追加一条时间线条目，`content.code = "frame_too_large"`、`content.text`
    携带截断说明与预览文本。后续正常 delta 与 `turn/completed` 继续到达并正常渲染。

### configured model 与模型目录默认项

Connector 每次返回 `runtime.modelCatalog`（及解析模型选择时）只读 `$CODEX_HOME/config.toml`（不回写、不覆盖）：

- 读取顶层 `model`、`model_reasoning_effort`、`profile`，以及 `[profiles.<name>]` 的同名键与
  `[features]` / `[profiles.<name>.features]` 布尔 feature flags（profile 覆盖同名顶层值）。
- 解析用 `toml_edit` 完整解析 + 行扫描容错兜底（支持注释、多行字符串、单/双引号 key、点路径 key、内联表；
  无关段落的局部语法错误不会遮蔽其他段落）。文件不存在时返回空默认。
- `catalog.defaultModel` 为有效默认模型，`catalog.profile` / `catalog.featureFlags` 一并返回；模型目录中
  `models[].default = true` 只标在这个 configured model 上（不再用 `model/list` 自带的 `isDefault` 覆盖它），
  对应 `metadata.configured = true`；若 `model/list` 未返回该模型，目录会自动补一条 `default: true` 项。
  configured `model_reasoning_effort` 同时作为该模型 `reasoningItems` 的默认项。

## P4 会话展示契约（三家共用）

契约定义在 `rust/aa-contract/src/display.rs`，Connector 产出、Server 存储/推送、Android/桌面消费都引用同一组常量。

### 时间线条目 `content` 字段

| 条目 | `type` | `content.kind` | 关键字段 |
|---|---|---|---|
| 正文 | `message` | `markdown` | `text`、`format` |
| 思考 | `message` / `system` | `thinking` / `reasoning` | `text`（或 `summaries[]`）、`collapsed = true` |
| 计划 | `system` | `plan` | `planId`、`steps[{id,title,status}]`（`pending`/`in_progress`/`completed`）；item id = `plan_<sha256(external\0plan\0planId)[..32]>`，原地更新 |
| 工具 | `tool` / `artifact` | `tool` / `command` / `file_change` / `web_search` / `mcp` / `agent_call` | `name`、`tool`、`toolKind`（Provider 原始类别，如 ACP `execute`/`read`/`edit`）、`category`、`status`、`input`、`target?`、`command?`、`output?`、`error?`、`exitCode?`、`diff?`、`changes?`、`callId`、`provider` |
| 压缩 | `system` / `marker` | `compact` | `state`（`started`/`completed`/`failed`） |

三家来源：Claude `claude_translate.rs`（`tool_use`/`tool_result`、`thinking`、`TodoWrite`）、Codex `codex.rs`（`commandExecution`/`fileChange`/`webSearch`/`mcpToolCall`/`collabAgentToolCall`、`turn/plan/updated`、`plan/delta` 合并）、Agy `antigravity_acp.rs`（`tool_call`/`tool_call_update`，ACP `kind` 进 `toolKind`，`rawInput`/`rawOutput` 进 `command`/`input`/`output`/`target`/`exitCode`；`plan`/`plan_update`/`plan_removed`）。工具完成态与流式更新共用同一 item id 并提升 `revision`。

### notice `context` 字段表

顶层 `kind` 为主判别字段；`context.kind` 重复类别（approval 为工具类别）；`metadata.kind` 仅历史兼容。

| `kind` | `type` / `interactionType` | `context` 字段 |
|---|---|---|
| `approval` | `interaction` / `approval` | `approvalSource{requestId,method,toolName,toolUseId}`、`command`、`args`、`cwd`、`reason`、`diffSummary{filesChanged,additions,deletions,files[{path,kind,additions,deletions,diff?}],message?}`、`diff`、`changes`、`securityWarning`（string 或 `{title,message}`）、`toolInput`、`permissions`、`kind`（工具类别） |
| `question` | `interaction` / `input_request` 或 `null` | `requestKind`（如 `project_trust`）、`trust{...}`、`schema?` |
| `form` | `interaction` / `input_request` | `kind:"form"`、`inputStatus`、`requestKind:"questionnaire"`、`requestId`、`method`、`schema`；`actions[].input.uiSchema = {component:"inputRequest", version:1, questions:[{id,field,prompt,header,multiple,allowCustom,required,options:[{id,label,description}]}]}`；答案 `{answers:{<qid>:{optionIds:[...], customText?}}}` |
| `usage_limit` | `notification` / `null` | `kind:"usage_limit"`、`message`、`resetsAt`（ISO-8601 UTC 毫秒，可选） |
| `compact` | `notification` / `null` | `kind:"compact"`、`state`（`started`/`completed`/`failed`）、`tokensBefore?`；同一 `noticeId` 原地更新 |
| `auth_error` | `notification` / `null` | `kind:"auth_error"`、`code`（`auth_required`）、`message` |
| `retry` | `notification` / `null` | `kind:"retry"`、`attempt`、`maxRetries`、`error`、`status?` |

非交互通知 `actions: []`、`responseRequired: false`、`interactionType: null`。Android 对非交互通知只提供本地关闭（`RuntimeNoticeDraftStore` dismissed 集合），不发 respond RPC。

### usage 快照

`UsageSnapshot` 字段：`inputTokens`、`cacheCreationInputTokens`、`cacheReadInputTokens`、`outputTokens`、`contextTokens`、`contextWindow?`、`model?`。
- `session.usage.updated`（Connector → Server）→ `session_runtime_usage` → `runtime.usage.updated`（Hub，payload `{sessionId, usage, updatedAt}`）。
- `GET /api/v2/sessions/{id}/runtime/usage` → `{sessionId, usage: <snapshot>|null, updatedAt, serverTime}`；他人会话 404；本人未上报 200 + `usage: null`。
- Codex `thread/tokenUsage/updated` → `contextTokens`（last 用量）、`contextWindow`（`modelContextWindow`）；Claude `result`/`assistant` usage + `system/init` 的 `context_window`；Agy `usage_update`（`used`/`size`）。无来源时 `contextWindow` 为 `null`。

### 运行中改模型 / 权限的真实行为

selection key：`model`、`permission`（值为目录 `selectionId`）。`PATCH /api/v2/sessions/{id}/runtime/selections` → `session.selections.update`。

| 运行时 | 运行中改模型 | 运行中改权限 | 备注 |
|---|---|---|---|
| Claude | `set_model` 控制请求，立即生效 | `set_permission_mode`，立即生效 | 思考强度走 `apply_flag_settings{effortLevel}`（CLI ≥ 2.1.50；不支持时返回 `capability_unavailable`，不会假成功） |
| Codex | `thread-follower-update-thread-settings`（带 `activeTurnId`）；活动 turn 上 `applied=false` 时记 `pendingSelectionScopes`，下一轮 `turn/start` 生效 | 同左（`approvalPolicy`/`approvalsReviewer`/`permissions`） | 空闲时 `thread/settings/update` 直接生效 |
| Antigravity | ACP `session/set_config_option` `configId:"model"` | 同左 `configId:"mode"`，值映射 `default`/`auto_edit`/`yolo` | 进程未启动（空闲回收）时选择暂存，下次 `session/prompt` 前应用；ACP 忙时拒绝会作为错误返回 |

`runtime.modelCatalog` 对 Agy 取自活连接的 `configOptions`（`model` + `thought_level`）；无连接时返回空目录。

### 共享 server 池（E：本轮不做）

Agentary 对单个 `$CODEX_HOME` 已用一个常驻 `codex app-server` 服务全部本地线程，P3 不做 orca 那种多账号
共享 server 池。orca 的设计要点（为什么需要 1.5 GiB 内存上限与 60s 空闲回收租约机制）记录在
`docs/design/adapters-and-orchestration.md` §2.3。

