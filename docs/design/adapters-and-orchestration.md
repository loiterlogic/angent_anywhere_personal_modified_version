# 三家适配器升级 + 多 Agent 协同（DAG 编排）方案

状态：P1–P4 已落地；**P5/P6（多 Agent 协同）已取消，2026-12 决定不做**，§3 与 P5/P6 行仅作历史存档。最后更新 2026-12-24。
参考实现：`vendor/integrations/orca`（下称 orca，路径均相对该目录）。

## 0. 先说人话

1. **三家适配器**：我们现在的 Claude / Codex / Antigravity 只能「发一句话、等它跑完、拿一段文字」，中途看不到它在干什么，也插不上手。orca 里同样的三家接法能把工具调用、思考过程、用量、权限审批、提问都实时拿出来。我们把这三家改成常驻连接，手机和桌面能看到过程、能点允许/拒绝、能中途改模型和权限、能中断。
2. **Ag y（Antigravity）**：现在是靠桌面里的桥接插件绕一圈，插件不开就不可用，还只能轮询。改成直接起官方 `agy acp`（命令行自带的 ACP 服务，和 `dsh --profile acp` 同一套协议），交互和 Claude 一样，进程由我们管。
3. ~~**多 Agent 协同**：你先建一批带依赖关系的任务（一个 JSON 任务图），Connector 自动把能跑的任务派给独立 worker 会话（可以是 Claude、Codex 或 agy，各自跑），同时最多 N 个。一个任务跑完，依赖它的任务自动放出来；worker 失败、超时或主动求助，就变成「等你处理」的升级项，你在手机/桌面/命令行点「重试 / 跳过 / 取消」。worker 就是普通会话，点开就能看实时过程。~~ **已取消（2026-12）**。

交付范围：只做三家适配器升级（P1–P4），编排（P5/P6）不做。

## 已拍板（2026-12-24）

1. **Antigravity 直接替换桌面桥接**：删除 `antigravity-desktop` 运行时（`runtime/antigravity_desktop.rs`、`runtime/http.rs`、相关测试、运行时发现、三端标签/图标兼容映射、`docs/design/agy-runtime.md` 标为已废弃），只保留 `agy acp` 一个新运行时；不做「桥接回退」分支。`~/.gemini/config/plugins/agents-anywhere/` 下我们改过的桥接插件不再作为依赖（是否卸载由你决定，代码里不再读它）。
2. **审批默认上行手机**：所有需要审批的请求（Claude `can_use_tool`、`PermissionRequest` hook、ACP `session/request_permission`、Antigravity `interaction_*` 与 form elicitation、Codex 审批）都转成 notice 上行，不在 Connector 里自动允许。用户可在运行时设置里显式选「自动允许」档。
3. ~~**编排默认 `maxConcurrent = 2`、任务超时 1800s**~~（**已取消**：多 Agent 协同不做）。阶段交付纪律不变：**阶段内做完再进下一阶段**，阶段末统一跑 fmt / clippy / 单测并指出未过项，不静默跳过。
4. **全面重构，不打补丁**：涉及的文件按目标形态重写（新的 trait 边界、清晰的模块归属），不保留旧的「一条路走不通再分叉」的兼容层；旧行为要么被新行为完全取代，要么明确删除。允许一次性改坏三端再一起修，但每个阶段结束时仓库必须能编译、测试通过、可提交。

## 1. 现状核对（代码依据）

| 项 | 现状 | 位置 |
| --- | --- | --- |
| Claude 执行 | 每回合起一个 `claude --print --output-format stream-json --verbose`，只解析 `system/init`、`assistant` 文本、`result`；只读 `--permission-mode`；无中途流式 | `rust/aa-connector/src/runtime/claude.rs:89-280` |
| Claude 历史 | 投影只保留 `text` 块，工具调用和思考明确丢弃 | `claude.rs:654-655` |
| Claude 用量 | 事后扫本地 transcript（`usage/sources.rs`），无实时上下文用量 | `rust/aa-connector/src/usage/sources.rs:14-17` |
| Codex 连接 | `codex app-server` JSON-RPC，单进程；有 `thread/*`、`turn/*`、审批 notice、`request_user_input` | `rust/aa-connector/src/runtime/codex.rs:1-9, 2751-2888` |
| Codex 归属 | 有「线程被桌面 Codex 持有」分支；无启动前项目信任检查；未读 `config.toml` 的 configured model | `codex.rs:1021`, `322-337` 附近 |
| Antigravity | 走本机 sidecar 桥接插件 `antigravity-bridge.json`，插件不开 `available=false`；无真正中断（本地标志位）；答案靠 500ms 轮询 `/aa/steps` | `rust/aa-connector/src/runtime/antigravity_desktop.rs`，`docs/design/agy-runtime.md` |
| ACP 权限 | `session/request_permission` 一律自动选 allow；其它 agent 发起请求回 method-not-found | `rust/aa-connector/src/runtime/acp.rs:45-79, 132-141` |
| 通知/审批通道 | Server 已有 `runtime/notices`、`interaction.respond`、会话 `status=waiting_approval` | `docs/api/realtime.md:250`，`docs/ROUTES.md` |
| 子会话 | `sessions.kind = subagent`，不进列表，`GET /sessions/{id}/subagents` | `docs/api/subagents.md` |
| 运行标识 | `runId` / `expectedRunId` 中断保护 | `docs/api/session-run-targets.md` |
| 本地存储 | Connector `StateStore`（rusqlite）：`sync_queue`、checkpoints、`runtime_operations`、kv | `rust/aa-connector/src/state.rs:115-180` |
| 编排相关 | Server / Connector 都没有任务、派发、依赖、worker 概念；只有周边：会话排队、steer、goal、planning | `docs/ROUTES.md`，`docs/api/session-message-queue.md` |

## 2. 三家适配器升级

### 2.1 统一抽象：会话驱动 trait（三家共用）

新增 `rust/aa-connector/src/runtime/driver.rs`：

```rust
/// 一个常驻的 agent 会话连接。实现：ClaudeStream、CodexAppServer、AgyAcp。
#[async_trait]
pub trait AgentDriver: Send + Sync {
    /// 起会话（或恢复已有 native id）。返回 native session id 与协商后的能力。
    async fn open(&self, cwd: &Path, opts: OpenOptions) -> Result<OpenOutcome, RuntimeFailure>;
    /// 发一轮。事件通过随后的 poll_events 拉（或 push 到 mpsc）。
    async fn send_turn(&self, prompt: TurnInput) -> Result<(), RuntimeFailure>;
    /// 运行中改模型 / 推理强度 / 权限档位。
    async fn set_options(&self, sel: SelectionPatch) -> Result<(), RuntimeFailure>;
    /// 中断当前回合。带 expected_run_id 时在同一互斥范围内核对再取消。
    async fn interrupt(&self, expected_run_id: Option<&str>) -> Result<(), RuntimeFailure>;
    /// 回答 agent 发起的审批 / 提问 / 表单。
    async fn respond(&self, request_id: &str, answer: Answer) -> Result<(), RuntimeFailure>;
    /// 读历史时间线（源自各自本地 transcript / app-server）。
    async fn history(&self, cursor: Option<&str>) -> Result<HistoryPage, RuntimeFailure>;
    /// 用量：本回合 usage、上下文用量。
    fn usage_snapshot(&self) -> Option<UsageSnapshot>;
    async fn close(&self) -> ();
}
```

事件流统一成内部枚举，再翻译成现有 `session.item.upsert / session.state.updated / notice.*` 通知（Server 契约不变）：

```rust
pub enum DriverEvent {
    State(SessionStatus),                       // running / waiting_approval / idle / error ...
    TextDelta { item: ItemId, text: String },
    ThinkingDelta { item: ItemId, text: String },
    ToolStart { item: ItemId, call_id: String, name: String, kind: String, input: Value },
    ToolUpdate { item: ItemId, call_id: String, status: String, output: Option<String>, exit_code: Option<i32> },
    Plan { steps: Vec<PlanStep> },              // id / title / status
    Notice { kind: NoticeKind, payload: Value },// approval / question / form / quota / auth_error / retry / compact
    TurnEnd { outcome: String, usage: Option<UsageSnapshot>, model: Option<String> },
    ChildSession { native_id: String, parent: String, state: String }, // 子代理
}
```

`RuntimeFailure` 的 code 扩展（`contracts/runtime-errors` 同步文案）：
`auth_required`、`rate_limit`、`usage_limit`（带 `resetsAt`）、`model_unavailable`、`quota_exceeded`、`project_untrusted`、`session_busy`、`question_required`、`frame_too_large`、`resume_failed`、`conversation_not_found`。

### 2.2 Claude Code：换成常驻 stream-json 连接

目标形态（orca `src/main/claude/child-process/claude-agent-sdk-process-spawn.ts`、`sdk-transport/claude-agent-sdk-control-requests.ts`）：

- 长连接子进程，一个 Connector 会话一个进程，空闲 30s 回收（沿用 DSH 的懒启动策略）。
  启动参数固定由 Connector 掌握，用户 extraArgs 里冲突的剔除（`structured/launch/claude-structured-launch-args.ts:1-45`）：

  ```
  claude --print --input-format stream-json --output-format stream-json --verbose \
    --include-partial-messages --session-id <uuid> (首轮) | --resume <uuid> (后续) \
    --model <m> --permission-mode <mode> [--settings <connector 临时 settings 文件>]
  ```
  输入行：`{"type":"user","message":{"role":"user","content":[...]}}`（支持文本、图片、资源引用）。
  控制消息（stdin）：`{"type":"control_request","request_id":"...","request":{"subtype":"set_model","model":"..."}}`；同法 `set_permission_mode`、`interrupt`、`get_context_usage`、`supported_models`；`initialize` 握手后才是常驻态。orca 的完整 subtype 清单见 `claude-agent-sdk-control-requests.ts:34-50`。

- 权限：`--permission-mode` 只做默认档位；需要审批的请求通过控制请求 `can_use_tool`（SDK `canUseTool` 回调对应线上 `control_request` subtype `can_use_tool`）和 hook 里的 `PermissionRequest` 上行，**不再一律自动允许**。Connector 把它转成 `notice.approval` 发给 Server，用户回复走现有 `interaction.respond` → `control_response`。墓碑：如果 CLI 版本不支持 `can_use_tool`（探测 `initialize` 响应里的 `capabilities`），退回当前「档位决定」行为并在 capability 里标 `approval: unsupported`。
- 事件翻译（orca `structured/journal/`）：
  - `stream_event` 的 `message_start` / `content_block_start` / `content_block_delta` / `content_block_stop`：按 `message_id` + `parent_tool_use_id` 把增量归到同一条 item（`claude-streamed-thinking.ts`、`claude-streamed-text-checkpoints.ts`、`claude-streamed-block-identity.ts`）；`text_delta` → `TextDelta`，`thinking_delta` → `ThinkingDelta`，`input_json_delta` → 工具参数拼装。
  - 完整 `assistant` 帧里的 `tool_use` / `user` 帧里的 `tool_result` 配对成工具卡片（`claude-structured-item-translation.ts`：`isClaudeToolUseContent` / `claudeToolResultFailed`），参数和输出按 `[item]` 行存 `content.kind="tool"`。
  - 子代理：`parent_tool_use_id` 非空的事件归到子代理，`task` 工具调用对应一个 `ChildSession`（orca `subagents/`）。
  - 过滤 harness 注入的 user 消息（`claude-internal-message-content.ts` 的 `isClaudeInjectedUserMessage`），否则时间线里会混入系统提示。
  - `usage`（`input_tokens` / `cache_creation_input_tokens` / `cache_read_input_tokens` / `output_tokens`，`claude-context-usage.ts:44-58`）→ 实时用量与上下文条；`rate_limit_event` 和聚合账号 429 文本 → `usage_limit` notice + `resetsAt`（`claude-usage-limits.ts:27-49`、`claude-limit-line.ts`）；`compaction` 事件 → `Notice{kind:"compact"}`。
  - 失败分类：API retry 行、`StopFailure` 的 `rate_limit`、鉴权错误（`claude-assistant-failures.ts`、`claude-auth-error-classification.ts`、`claude-api-retry-row.ts`）。
- 历史：`claude.rs:655` 的 `project_history` 放开 `tool_use`、`tool_result`、`thinking` 三种块，注上 `provider/model/usage`，和实时事件用同一套 item 结构（同一 item 键规则，避免刷新后重复）。

验收：同一会话连续两轮只起一个 `claude` 进程；手机端在模型输出中途能看到文字流、思考折叠、工具卡片「运行中 → 完成/失败」；发一个需要批准的 Bash 命令，手机点允许后继续、点拒绝后 agent 收到拒绝。

### 2.3 Codex：补信任预检、配置模型、delta 合并与帧保护

已有 `codex app-server` 连接不动，补下面几块：

- 项目信任：启动 `thread/start` 前检查目标 cwd 是否已信任（orca `codex/trust/project-trust/`、`trust/grants/`、`trust/identity/`）。不信任时不要直接失败，转成 `notice.question`（「是否信任目录 X」）交用户确认；确认后按 Codex 的信任存储写法写入（先读它现有格式再写，保持原格式），再重试 `thread/start`。无交互设备时返回 `project_untrusted`，由 Server 转成一次性问题。
- configured model：读 `$CODEX_HOME/config.toml`（含 profile）拿默认模型和 feature flags（orca `configuration/settings/codex-config-mirror.ts`、`configuration/toml/config-toml-line-scan.ts`），模型目录里把它标成默认项；不写回、不覆盖用户配置。
- 输出合并：`agentMessage/delta`、`reasoning/delta`、`plan/delta` 按 item id 合并后增量发（orca `app-server/codex-agent-message-delta-merging.ts`、`codex-item-field-readers.ts` 容错 `item/*` 字段变体）；单帧超上限保护（`codex-app-server-frame-size-error.ts`），超限给 `frame_too_large` 并截断展示，不整条连接崩。
- 审批 notice：现有 `approval_notice`（`codex.rs:2831`）补展示字段：`command` 原文 + 解析后的 args（orca `acp-simple-command-tokenizer` 同思路的 tokenizer，Codex 这边照 `codex.rs:2771-2810` 的 actions 结构填），fileChange 的 diff 摘要。
- 共享 server 池：单人单桌面场景收益低，P3 **不做**。orca 的做法记录如下（`src/main/codex/app-server/shared-servers/codex-shared-server-pool.ts` 及同目录 `codex-shared-server*.ts`）：
  - 以 launch key（账号/codexHome、启动参数、二进制版本等组合）为键维护 `Map<key, CodexSharedServer[]>`，同一 key 的多个 chat 复用一个 `codex app-server` 进程（按 `CodexAccountTarget` 匹配 `codexAccountMatches`，不同账号不混用）。
  - 会话与 server 通过 lease（租约）绑定；没有租约的 server 等 `IDLE_SERVER_STOP_MS = 60_000` 后再停止。空闲 0 租约立即回收（`freeUnleased`）。
  - `draining` 状态的 server 不再接新会话，等现有会话全部离开才退出；退出无法确认的进程放入 `stopping`/`unproven` 集合，下次打开会话时重试 stop，避免孤儿进程。
  - 内存上限：`CodexSharedServerMemoryCeiling` 默认 1.5 GiB（按子进程树 RSS 统计），每分钟最多采样一次（`SAMPLE_MIN_AGE_MS = 60_000`）；超上限的 server 标记 draining、不再分配新会话。Windows 用 Job Object 兜住子进程树（`CodexSharedServerWindowsJob`）。
  - `retireAuthForHome(codexHome, accountId)` 在登出/换账号时把同 home 的 server 标记 `authRetired` + `draining`，不让后续会话加入。
  - 当前 Agentary 单人单 `CODEX_HOME` 已是 `CodexRuntime` 单进程 + `thread/start`/`thread/resume` 多线程复用（仅 Codex Desktop 持有的 thread 走 IPC follower），再叠一层池只会增加租约回收与账号隔离复杂度。

### 2.4 Antigravity：从桌面桥接切到 `agy acp`

结论：**删除 `antigravity-desktop`（`runtime/antigravity_desktop.rs`、`runtime/http.rs` 及其测试、发现、三端标签/图标映射），新增唯一的 Antigravity 运行时 `antigravity-acp`**（`runtime_type = "antigravity-acp"`，显示名 Antigravity）。不再有桌面桥接，不再读 `~/.agentary/antigravity-bridge.json`。删除前先 `git grep -n "antigravity-desktop\|antigravity_desktop"` 列出全部引用点（Server 运行时描述、`contracts/runtime-errors`、Android 标签/图标别名、桌面、`ARCHIVE_SYNC_RUNTIMES`、`tests/transport_control.rs` 运行时列表、`docs/`），一次性清理；存量 `antigravity-desktop` 会话在 Server 侧按历史数据保留只读，运行时类型不再出现在 discover 结果里。

- 启动（orca `antigravity/antigravity-acp-launch-spec.ts:113-135`）：
  ```
  agy acp [--dangerously-skip-permissions] [--add-dir <dir>]...
  ```
  恢复历史：`--conversation <id>`（也认 `-conversation`，agy 是 Go flag）。环境变量：`AGY_CLI_DISABLE_AUTO_UPDATE=true`。
- 就绪判定（`antigravity-host-acp.ts:64-78`）：`initialize` 返回的 `agentInfo.name === "Antigravity ACP Server"`、版本 ≥ `1.5.5`、`protocolVersion === 1`、`agentCapabilities.loadSession === true`、`sessionCapabilities.resume` 和 `list` 都在、支持 system prompt。不满足就不注册该运行时，`runtime.discover` 报 `antigravity-acp available:false` 并带原因（未安装 / 版本过低 / 不是 Antigravity ACP Server），没有回退通道。
- 环境清理（`antigravity-acp-environment-sanitizer.ts`）：继承环境里的 `GEMINI_API_KEY`、`GCLOUD_PROJECT`、`CLOUDSDK_CORE_PROJECT`、`GOOGLE_*`、`AGY_ACP_*` 以及 Chromium Crashpad 管道变量删掉；只按所选认证方式保留：api-key 方式保留 `GEMINI_API_KEY`、`GOOGLE_GEMINI_BASE_URL`；Agent Platform 方式保留 `GOOGLE_APPLICATION_CREDENTIALS`、`GOOGLE_CLOUD_PROJECT/LOCATION/QUOTA_PROJECT`、`CLOUDSDK_CORE_PROJECT`。
- 复用 `acp.rs`，但把「权限请求一律自动 allow」改成上行审批；「其他请求回 method-not-found」改成按 dialect 处理：
  - `session/request_permission`：转 `notice.approval`；选项的 `_meta["agy.security.warning"]`（`{title,message}`）原样放 notice 里展示（`antigravity-dialect.ts:46-62`）。若 `toolCallId` 以 `interaction_` 开头，是**提问不是审批**，转 `notice.question`（单选 offered option，不允许自由文本，`antigravity-question-requests.ts:29-58`），**绝不自动允许**。
  - `elicitation/message` 的 form 模式：`message` 完全匹配 `The agent has (a question|\d+ questions)\.` 时是问题表单，字段 title 才是真问题（`antigravity-question-requests.ts:13-27`，表单呈现见 `acp-form-elicitation.ts`）。
  - `session/update` 里的 `plan` / `plan_update` / `plan_removed` → `Plan` 事件（`acp-plan-update.ts`）。
  - `session/update` 的工具更新字段归一化（`antigravity-dialect.ts:64-100` `normalizeToolUpdate`）：`CommandLine/command_line/commandLine` → `command`；`Cwd/WorkingDirectory/working_dir/workingDir` → `cwd`；`combinedOutput/exit_code` → `rawOutput {stdout, exitCode}`。
- 错误分类（写进 `contracts/runtime-errors`）：
  - quota：单行 ≤ 2048 字符且匹配 `antigravity-quota-notice.ts:15` 的 `QUOTA_NOTICE_LEAD`（如 `⚠ Individual quota reached … Resets in 2h30m0s`）→ `quota_exceeded`，把相对重置时间换算成 `resetsAt`（`providerResetWaitMs`）。
  - 模型下线/未知模型/预测拒绝/placeholder 模型 → `model_unavailable` 等（`antigravity-executor-error.ts` 各判定函数）。
  - 鉴权/网络错误（`antigravity-oauth-network-error.ts`、`classifyAntigravityAuthError`）。
- 会话隔离（多会话不抢状态）：每会话 `--app-data-dir` 独立槽位，auth/settings/MCP 凭据用硬链接或软链接共享（`antigravity-session-store.ts` 的 `linkSharedFile` 思路）。本次一次做到位：每会话一个槽位，共享文件按 `linkSharedFile` 的规则建硬链接，建不了（EXDEV/EPERM 等）退回复制并在槽位路径用后清掉；槽位目录在会话关闭或归档后清理（`antigravity-session-slot-cleanup.ts` 的语义）。
- 中断、流式、审批全部来自 ACP 协议本身，不再轮询 `/aa/steps`。

验收：本机有 `agy` 时 `runtime.discover` 只出现 `antigravity-acp available:true`，仓库里不再有 `antigravity-desktop` 运行时；新建会话发一句，中途看到文字与工具卡片；触发一次审批，手机允许/拒绝生效；触发提问表单能填并回传；两个会话并行各自拿到自己的槽位互不干扰。

### 2.5 三端展示（三家共用）— P4 已落地

契约单一来源：`rust/aa-contract/src/display.rs`（`item type` / `content.kind` / plan / tool 信封 / notice 判别 / `UsageSnapshot` / `USAGE_EVENT_TYPE`）。

- **时间线条目**：`type` ∈ `message` / `tool` / `artifact` / `system` / `marker`。
  - `plan`：`type = "system"`、`content.kind = "plan"`、`content = {kind, planId, steps:[{id,title,status}]}`；item id 由 `plan_item_id(externalSessionId, planId)` 派生（与步骤状态无关），同一会话只有一张计划卡，每次 `DriverEvent::Plan` 原地更新 `revision/status/order_seq`。三家（Claude `TodoWrite`、Codex `turn/plan/updated` + `plan/delta`、Agy `plan`/`plan_update`/`plan_removed`）都走 `DriverEvent::Plan`。
  - `tool`：统一信封 `content = {kind, category, toolKind, tool, name, status, input, target?, command?, output?, error?, exitCode?, diff?, changes?, callId, provider}`。`content.kind` 是归一化渲染类别（`tool`/`command`/`file_change`/`web_search`/`mcp`/`agent_call`），Provider 原始类别（ACP `kind` 的 `execute`/`read`/`edit` 等）放 `content.toolKind`。ACP `rawInput`/`rawOutput` 映射到 `input`/`command`/`target`/`output`/`exitCode`。
  - `thinking`（`content.kind = "thinking"` 或 Codex `reasoning`）：Android 统一 `TimelineMessageKind.Reasoning`，默认折叠，文本/分段完整保留。
- **Notice**：顶层 `kind` 是唯一主判别字段（`approval`/`question`/`form`/`usage_limit`/`compact`/`auth_error`/`retry`/`notice`），`context.kind` 重复类别（approval 时是工具类别）；客户端兼容历史持久化行（`context.kind` / `metadata.kind` 回退）。`usage_limit` 带 `context.resetsAt`（ISO-8601 UTC 毫秒）+ `context.message`；`compact` 带 `context.state`（`started`/`completed`/`failed`，同一 `noticeId` 原地更新）；`auth_error` 带 `context.code`；`retry` 带 `context.attempt/maxRetries/error`。非交互通知 `actions: []`、`responseRequired: false`、`interactionType: null`。
- **表单**：Agy form/elicitation 统一产出 `interactionType = "input_request"` + `actions[].input.uiSchema = {component:"inputRequest", version:1, questions:[{id, field, prompt, header, multiple, allowCustom, required, options}]}`；答案 `{answers:{<qid>:{optionIds:[...], customText?}}}`，`question_result_for` 解析同一形状。golden fixture：`contracts/v3/fixtures/agy-form-notice-golden.json`（Connector 产出 → Android 组 payload → Connector 解出 `expectedResult`）。
- **用量**：`UsageSnapshot{inputTokens, cacheCreationInputTokens, cacheReadInputTokens, outputTokens, contextTokens, contextWindow?, model?}`；Connector `session.usage.updated` → Server 存 `session_runtime_usage`、值不变不写不推 → Hub 广播 `runtime.usage.updated`（payload `{sessionId, usage, updatedAt}`）。`GET /api/v2/sessions/{id}/runtime/usage` 返回 `{sessionId, usage: <snapshot>|null, updatedAt, serverTime}`，他人会话 404，本人未上报 200+null。
- **模型/权限选择器**：selection key 统一为 `model` / `permission`（`permission` 的值即 catalog 的 `selectionId`）。运行中热改行为按 Connector 实际实现：Claude `set_options` 真下发 `set_model` / `set_permission_mode` / `apply_flag_settings{effortLevel}`（CLI < 2.1.50 不支持时返回 `capability_unavailable`）；Codex 走 `thread-follower-update-thread-settings`（活动 turn 上 `applied=false` 时 `metadata.pendingSelectionScopes` 标「下一轮生效」）；Agy 走 ACP `session/set_config_option`（`model` / `mode`，值 `default`/`auto_edit`/`yolo`），进程未启动时暂存并在下次 `prompt` 前应用。详见 `docs/api/session-run-targets.md`。
- Server：`routes/sessions.rs::runtime_usage` 归属校验；`repo/notices.rs::apply_usage_notification` 只更新既有会话（未知 sessionId 拒绝，不建孤儿）；`repo/events.rs::runtime_usage_updated_event`；`hub.rs::HubEvent::RuntimeUsageChanged`。
- Android：`SessionTimelineProjection.kt`（tool/thinking/plan 投影，plan 原地更新）、`RuntimeNoticeContent.kt`（notice context 纯解析 + 倒计时 + 上下文阈值）、`SessionNoticeDetails.kt`（approval 命令/参数/diff 摘要/警告条、usage_limit 倒计时、compact/auth/retry 文案）、`SessionRuntimeControls.kt`（notice 卡片、本地 dismissed、inputRequest 表单）、`SessionComposer.kt::ContextUsageCapsule`（上下文胶囊）、`SessionDetailController.kt`（usage REST + 实时 + 缓存失效）。
- 桌面：`StatusPage.tsx`「按会话的实时状态」只读列表（会话 id 截断/悬停全量/点击复制、运行时标签、状态、上下文用量、待处理 notice 数与前 3 条标题）；数据经 Tauri command `get_session_runtime_status`（`desktop/src/api.rs::session_runtime_status`，4s 轮询、页面不可见时停止、单会话失败只空该行）。

偏差说明：桌面列表为轮询而非 WS 实时（StatusPage 无会话订阅通道）；usage 的 HTTP 响应把 snapshot 平铺在 `usage` 下（早先测试断言过嵌套 `usage.usage`，已统一为单一形状）。

## 3. 多 Agent 协同（DAG 任务派发）— 已取消

> 2026-12 决定不做：多 Agent 协同没有实际用途，P5（Server 编排 + Connector `orchestration/`）与 P6（三端编排页 + CLI）不实施。以下 §3.1–3.6 保留为原设计存档，代码库里不存在对应实现。

### 3.1 模型

Server 新表（迁移 `0016_orchestration.sql`；`user_id` 外键沿用现有风格）：

```sql
CREATE TABLE orchestration_runs (          -- 一次编排
  id text PRIMARY KEY,                     -- run_...
  user_id uuid NOT NULL,
  connector_id text NOT NULL UNIQUE,       -- 一个 run 固定落在某台设备上
  title text NOT NULL,
  status text NOT NULL,                    -- running | waiting_user | completed | failed | cancelled
  max_concurrent int NOT NULL DEFAULT 2 CHECK (max_concurrent BETWEEN 1 AND 8),
  default_runtime text,                    -- 未指定 runtime 的任务用它：claude | codex | antigravity-acp
  default_cwd text,
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE orchestration_tasks (
  id text PRIMARY KEY,                     -- task_...
  run_id text NOT NULL REFERENCES orchestration_runs(id) ON DELETE CASCADE,
  title text NOT NULL,
  spec text NOT NULL,                      -- 派给 worker 的任务说明
  deps jsonb NOT NULL DEFAULT '[]',        -- ["task_..."] 同 run 内
  runtime text,                            -- 覆盖 run.default_runtime
  model text,                              -- 可选
  cwd text,                                -- 可选，覆盖 default_cwd
  status text NOT NULL,                    -- pending | ready | dispatched | completed | failed | blocked | skipped | cancelled
  attempt int NOT NULL DEFAULT 0,
  result text,                             -- worker 最后一条助手消息（截断到 8KB）
  error_code text,
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE orchestration_dispatches (   -- 一次任务尝试
  id text PRIMARY KEY,                     -- dsp_...
  task_id text NOT NULL REFERENCES orchestration_tasks(id) ON DELETE CASCADE,
  attempt int NOT NULL,
  session_id text NOT NULL,                -- 平台会话 id（worker 的独立会话）
  status text NOT NULL,                    -- running | succeeded | failed | cancelled | lost
  started_at timestamptz NOT NULL DEFAULT now(),
  ended_at timestamptz,
  UNIQUE (task_id, attempt)
);

CREATE TABLE orchestration_escalations (  -- 等用户处理的事
  id text PRIMARY KEY,                     -- esc_...
  run_id text NOT NULL REFERENCES orchestration_runs(id) ON DELETE CASCADE,
  task_id text NOT NULL REFERENCES orchestration_tasks(id) ON DELETE CASCADE,
  dispatch_id text REFERENCES orchestration_dispatches(id) ON DELETE SET NULL,
  session_id text,
  kind text NOT NULL,                      -- failed | timeout | needs_input | stale_dependency
  message text NOT NULL,
  status text NOT NULL DEFAULT 'open',     -- open | resolved
  resolution text,                         -- retry | skip | cancel | answered
  resolution_note text,
  created_at timestamptz NOT NULL DEFAULT now(),
  resolved_at timestamptz
);
```

状态机：
- 任务创建 `pending`；所有 dep `completed` → `ready`；dep `failed/cancelled/skipped` → `blocked`（自动，不需要升级，run 结束时仍 blocked 的记入终态）。
- `ready` 且 run 有空位（`dispatched` 数 < `max_concurrent`）→ Connector 建 worker 会话 `dispatched`。
- worker 结束：会话 `turnEnded` 且最后一条助手消息非空、会话无 error → `completed`，`result` 写入；会话 `error` 或 turnEnded outcome 异常 → `failed`。**判定由 Connector 做**（它看得到真实事件），结果用通知上报，Server 只记账和推进状态机。
- 升级：`failed` 不自动重试，生成 `escalation(kind=failed)`，run 置 `waiting_user`；超时（worker 超过 run 级 `task_timeout_seconds`，默认 1800s 或按任务覆盖）同类；worker 发出「需要你」的提问/审批时，不走编排层，直接走 2.5 的 notice 卡片（用户在那张卡片回答，worker 继续），**不**生成升级。
- 用户在升级上选：`retry`（task attempt+1，新 worker 会话，旧会话保留可看）、`skip`（task `skipped`，依赖它的任务 `blocked`）、`cancel`（整个 run `cancelled`，在跑的 worker 发 `interrupt`）。
- run 结束：没有 `pending/ready/dispatched/blocked` 的 open 任务且所有 escalation 已处理 → `completed`（有 failed/skipped 时为 `completed` 但带 `partial: true`）；全被取消 → `cancelled`。

依赖校验：创建任务时 deps 只能指向同 run 已存在或同批创建的任务；DAG 判环用 Kahn 算法，环 → 400 `orchestration_cycle`；单 run 任务上限 100（可配置）。

### 3.2 状态机放哪：Server 记账，Connector 执行

- **Server**：存表、校验、算 `ready`、选下一批要派的任务（只是顺序建议）、记升级、给三端出视图。**不起 agent 进程，不碰文件。**
- **Connector**：一个 `orchestration/` 模块（新目录 `rust/aa-connector/src/orchestration/`），从 Server 拿 run 快照（`orchestration.run.sync` 请求/响应或 WebSocket 下发都行——走现有 Connector↔Server 的控制通道，方法是 `orchestration.dispatch` / `orchestration.cancel` 由 Server 推，Connector 回 `orchestration.dispatch.started` / `orchestration.task.finished` / `orchestration.escalation`）。Connector 本地 `StateStore` 添一张 `orchestration_state` 表记「本机正在跑的 dispatch → 会话 id、派发提示词、开始时间」，用于 Connector 重启后恢复监视（按会话 id 找回会话状态）。
- 一次派发 = 创建一个普通会话（runtime = 任务的 runtime、cwd、模型），首条消息是派发提示词，**不是** subagent（用户已选：worker 是独立会话）。会话 `metadata.orchestration = {runId, taskId, dispatchId}`，三端列表里给这类会话打「编排」标签。

派发提示词（借鉴 orca `workers/launch/worker-dispatch-preamble.ts`，但简化；worker 结束只是停止输出，不需要特殊的「汇报」协议）：

```
你在执行一个编排任务，请完成下面的任务并在最后给出一段结果总结（这是给依赖它的后续任务和用户看的）。
任务 ID：task_xxx（调度编号，仅用于标识）
任务说明：
<spec 原文>
完成后直接结束回复，不要问「接下来做什么」。
```

任务「完成」判定：会话空闲的第一条 `turnEnded` 且 outcome 非错、最后一条助手文本非空。注意：worker 可能会在回合中提问——那就等用户回答后继续，直到空闲。为避免「worker 说做完了但其实在等下一句」，派发提示词里写明「完成后直接结束」；超时兜底就是 `timeout` 升级。

### 3.3 Server API（`/api/v2/orchestration/...`，全部走现有登录鉴权）

| 方法 | 路径 | 作用 |
| --- | --- | --- |
| POST | `/orchestration/runs` | 建 run + 任务 DAG（一次请求：`{title, connectorId, maxConcurrent?, defaultRuntime, defaultCwd, tasks:[{title, spec, deps?: [index], runtime?, model?, cwd?, timeoutSeconds?}]}`；deps 用数组下标，服务端生成 id 后回填）。跑 DAG 校验。 |
| GET | `/orchestration/runs` | 列表（id、title、status、进度 `completed/total`、waiting 数） |
| GET | `/orchestration/runs/{id}` | 详情：任务列表（status、attempt、result、sessionId、dispatch 列表）、open escalations |
| POST | `/orchestration/runs/{id}/start` | 开始调度（建完默认就是 running，此接口用于 wait 态继续/恢复） |
| POST | `/orchestration/runs/{id}/cancel` | 取消 run：所有在跑的 worker 发 interrupt |
| POST | `/orchestration/tasks/{id}/retry` | 手动把 `blocked` 任务重新 `ready`（依赖都已满足时）或对 `failed` 重来 |
| POST | `/orchestration/escalations/{id}/resolve` | `{resolution: "retry"|"skip"|"cancel", note?}` |
| GET | `/orchestration/runs/{id}/events?after=<seq>` | 事件流（任务状态变化、升级创建/解决），实时推走现有 realtime（新事件类型 `orchestration.event`），轮询兜底。 |

错误码：`orchestration_cycle`、`orchestration_deps_unknown`、`orchestration_connector_offline`、`orchestration_too_many_tasks`、`orchestration_task_not_retryable`、`escalation_already_resolved`、`escalation_conflict`。

调度节拍：Server 在收到任何状态变化（任务完成/升级解决/start）时重算 `ready` 并给 Connector 发 `orchestration.dispatch {runId, taskId, dispatchId, sessionSeed}`；Connector 回 `started{sessionId}` 或 `rejected{code}`（如 runtime 不可用、cwd 不存在、`maxConcurrent` 本机还有未收尾的）。Server 30s 复核一次（连不上 Connector 时 run 保持 `running`，给三端标 `connector_offline`，不视为失败）。

### 3.4 Connector 侧结构

```
rust/aa-connector/src/orchestration/
├── mod.rs        # 对外：接到 Server 的 dispatch/cancel 请求；持有运行中的 worker 表
├── scheduler.rs  # 本机并行上限、派发、会话创建（复用 runtime 的 session.create / send_message）
├── monitor.rs    # 监听 worker 会话状态：turnEnded / error / idle → 结案并上报；超时计时
├── prompt.rs     # 派发提示词模板
└── store.rs      # StateStore 表 orchestration_state，重启恢复
```

与三端适配器的接口：派发 worker 用的就是现有会话创建路径（和 Server 的 `create-and-start` 一样的 `session.create` + `runtime_message`），不新增特殊运行时调用。worker 的「完成」依赖 2.x 升级后三家统一的 `turnEnded {outcome}` 与 item 文本事件——所以编排排在适配器之后。

### 3.5 三端

- **Android**：新增「编排」入口（个人页/工作区抽屉，和网关页并列）。页面：run 列表 → run 详情（任务列表按状态分组；每个任务可点进其 worker 会话看实时时间线；结果摘要可展开；重试/跳过/取消按钮；升级卡片）。创建页：标题、connector、默认运行时、cwd、并发数、任务列表（标题/说明/依赖多选/runtime/模型）。实时用现有 realtime 订阅 `orchestration.event`，重连后 `after=seq` 补拉。worker 会话在普通会话列表里带「编排 · 任务标题」标签。主要文件：`ui/screens/orchestration/`（新）、`api/OrchestrationApi.kt`（新）、`AgentaryNavHost.kt` 加路由。
- **桌面**：`desktop/charts/src/pages/OrchestrationPage.tsx`（新），`AppContext` 的 `TabId` 加 `orchestration`，`App.tsx` 的 `NAV_GROUPS` 加入口；页面同 Android：run 列表、详情、创建表单、升级处理。API 客户端在 `desktop/charts/src/api.ts`。
- **CLI（Connector 本地）**：`aa-connector orchestration run --spec <json|->` 直接建 run，`aa-connector orchestration status <runId>`，`resolve <escId> retry|skip|cancel`——复用同一 Server API（需要 connector token 对应的账号凭证，已有）。作为脚本入口，不是必须。

### 3.6 边界与不做

- 不做多层嵌套 worker（worker 不能再派 worker）；不做跨设备 run（一个 run 固定一台 Connector）；不做 worktree 隔离（任务共用 cwd，由用户自己决定任务写哪些文件）；不做决策门/邮箱/ask-reply 这类 orca 的完整协议——用到的只是任务完成判定 + 升级处理。
- 不抄 orca 的 SQLite 编排库（它做了 59 个迁移版本、联邦、relay），只借语义：任务 DAG、dispatch 尝试、升级。

## 4. 分阶段实施与验收

| 阶段 | 内容 | 验收（单测 + 真机） |
| --- | --- | --- |
| P1 | 统一 driver 抽象 + 错误码 + Claude 常驻 stream-json（流式文本/思考、工具卡片、control_request 改模型/权限/中断、`can_use_tool` 审批、`project_history` 放开三类块） | `cargo test -p aa-connector`；Claude 会话两轮一个进程；手机端流式中途可见；审批允许/拒绝生效；`./scripts/run-aa-server-tests.sh` |
| P2 | 删除 `antigravity-desktop` 桥接全部引用；新增 `agy acp` 运行时 + 环境清理 + 字段归一化 + `interaction_` 提问 + quota/模型错误分类 + 每会话槽位隔离 | 本机 `agy --version` ≥ 1.5.5 时 discover 显示 `antigravity-acp`；提问、审批、中断真机各一次 |
| P3 | Codex 信任预检、config.toml 模型、delta 合并与帧保护、审批字段补全 | 未信任目录触发问题卡片并可确认；超大输出不崩连接 |
| P4 | 三端会话展示：工具/思考/计划条目、notice 卡片（审批/提问/表单/额度/压缩）、上下文用量接口与状态条 | 手机、桌面真机各过一遍 P1-P3 的流程 |
| P5 | ~~Server 编排表/API/调度 + Connector `orchestration/`（派发、监视、结案、超时、重启恢复）+ 本地状态~~ | **已取消（2026-12）**：多 Agent 协同不做，未实施。 |
| P6 | ~~Android + 桌面编排页 + CLI~~ | **已取消（2026-12）**：同 P5。 |

每个阶段完成即跑：`cargo fmt`、`cargo clippy -p aa-connector --all-targets -- -D warnings`、对应 crate 单测；Server 改动跑 `./scripts/run-aa-server-tests.sh`；端到端真机走 `./local-up.sh`（或用户指定的线上环境）并 `./scripts/gen-repo-index.sh` 刷索引，`docs/ROUTES.md`、`docs/api/` 同步。

## 5. 已确认事项（原拍板点）

1. **Antigravity**：直接替换桌面桥接，只保留 `agy acp`。
2. **审批**：默认全部上行手机；运行时设置里可显式选「自动允许」档（`runtime_settings.permissionMode = "auto"` 时 Connector 才本地放行，并在状态里提示）。
3. ~~**编排默认值**：`maxConcurrent = 2`、任务超时 1800s~~（**已取消**）。
4. **重构方式**：全面重构，不打补丁（见「已拍板」第 4 条）。

## 6. 重构纪律（每个阶段都按这个做）

- 先删后建：被新实现取代的旧路径整文件/整函数删除，不留 `if legacy { … } else { … }`。旧路径如果还被别处引用，把引用方一起改掉。
- 适配器内部以 2.1 的 `AgentDriver` 为唯一入口：`runtime/mod.rs` 里的三家分支收敛为「按 runtime_type 取 driver」，不再在 `mod.rs` 里写 `if runtime_type == "claude" { … }` 的散落逻辑。
- 数据契约先行：新的 item 类型、notice 类型、错误码先写 `rust/aa-contract`（或 `contracts/runtime-errors`），再写 Connector 产出与三端消费。
- 每阶段收尾：`cargo fmt --all`、`cargo clippy -p <改过的 crate> --all-targets -- -D warnings`、`cargo test -p <改过的 crate>`、Server 改动跑 `./scripts/run-aa-server-tests.sh`、Android 改动跑 `gradlew assembleDebug`（测试按 `check-rust.sh` 同级的做法按需跑）、`./scripts/gen-repo-index.sh` 刷新索引并同步 `docs/ROUTES.md` / `docs/api/`。任一未跑或未过都在阶段报告里写清。
