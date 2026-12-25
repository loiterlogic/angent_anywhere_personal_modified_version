# P1 提示词：统一驱动抽象 + Claude 常驻 stream-json

把下面整段贴进新对话。

---

你要在 `agentanywhere` 仓库里实施 **P1：统一驱动抽象 + Claude 常驻 stream-json 连接**。动手前先读 `docs/design/adapters-and-orchestration.md`（已确认的方案，重点看「已拍板」「重构纪律」「1. 现状核对」「2.1 统一抽象」「2.2 Claude」「2.5 三端展示」「4. 分阶段实施」里的 P1 一行）。

## 总规则

- 全面重构，不打补丁：被新实现取代的旧路径整文件/整函数删除，不留 `if legacy { … } else { … }`。
- 数据契约先行：新的 item 类型、notice 类型、错误码先写到 `rust/aa-contract`（或 `contracts/runtime-errors/1.0/messages.json`），再写 Connector 产出和三端消费。
- 只动 P1 范围内的东西。Antigravity 换 `agy acp` 是 P2，Codex 的信任/配置/delta 合并是 P3，编排是 P5-P6，都不要碰（但 `AgentDriver` 抽象要为它们留好形状）。
- 仓库其它约定（`AGENTS.md`）：定位代码先看 `docs/INDEX.md` / `docs/SYMBOLS.md` / `docs/ROUTES.md`，搜索用 `git grep -n`，别扫 `target/`。改了路由/函数后跑 `./scripts/gen-repo-index.sh` 刷新索引。

## P1 交付内容

### A. 统一驱动抽象（新增）

新增 `rust/aa-connector/src/runtime/driver.rs`：
- `AgentDriver` trait、`DriverEvent` 枚举、`OpenOptions` / `OpenOutcome` / `SelectionPatch` / `TurnInput` / `Answer` / `HistoryPage` / `UsageSnapshot` / `NoticeKind` 等类型，按方案 2.1 节的签名与字段来；字段命名和现有 Server 通知（`session.item.upsert`、`session.state.updated`、notice、`session.turnEnded`、`session.state` 的 `runId`）对齐，必要的映射写映射函数，不散落在各驱动里。
- `RuntimeFailure` 的 code 本阶段先加 Claude 用得到的：`auth_required`、`rate_limit`、`usage_limit`（带 `resetsAt`）、`model_unavailable`、`cancel_not_supported` 等；同步 `contracts/runtime-errors/1.0/messages.json` 文案和 `docs/ERRORS.md`（用生成脚本）。
- `runtime/mod.rs` 里把现有 `claude` 相关分支收敛成「按 runtime_type 取驱动的统一调用」，这是后面 P2/P3 接入 `antigravity-acp`、Codex 驱动的入口。Codex 驱动本阶段可以只是把现有 `codex.rs` 的入口套到 trait 形状上（行为不变，报告里写明哪些方法先透传），但 `mod.rs` 里不要再新增 `if runtime_type == "..."` 分支。

### B. Claude 适配器重构（`rust/aa-connector/src/runtime/claude.rs`）

把「每回合起一个 `claude --print …` 子进程、只读 text/result」重写为常驻连接，参考实现都在 `vendor/integrations/orca` 里，按路径读：
- 启动与协议：`src/main/claude/child-process/claude-agent-sdk-process-spawn.ts`、`src/main/claude/claude-stream-json-connection.ts`、`src/main/claude/sdk-transport/claude-agent-sdk-control-requests.ts`、`src/main/claude/structured/launch/claude-structured-launch-args.ts`。
  - 每会话一个长连接进程，懒启动、空闲约 30s 回收（沿用 `dsh.rs` 的策略）。参数：`--print --input-format stream-json --output-format stream-json --verbose --include-partial-messages`，首轮 `--session-id <uuid>`，之后 `--resume <uuid>`，`--model`、`--permission-mode` 由驱动掌握，用户 extraArgs 里冲突的 flag 剔除。
  - 先 `initialize` 握手，再发 `control_request` / `control_response`：`set_model`、`set_permission_mode`、`interrupt`、`get_context_usage`、`supported_models`（用到的 subtype 以 orca 代码为准）。
  - 运行中改模型/权限走 `set_options` → control_request；中断走 `interrupt`，带 `expected_run_id` 时和现有「核对 → 取消」互斥语义一致（见 `docs/api/session-run-targets.md`）。
- 事件翻译：
  - `stream_event` 的 `message_start` / `content_block_start` / `content_block_delta` / `content_block_stop` 按 `message_id` + `parent_tool_use_id` 归并到同一条 item：`text_delta` → 文本增量，`thinking_delta` → 思考增量（默认折叠），`input_json_delta` → 拼工具参数。参考 `src/main/claude/structured/journal/claude-streamed-thinking.ts`、`claude-streamed-text-checkpoints.ts`、`claude-streamed-block-identity.ts`、`claude-structured-item-translation.ts`。
  - 完整 `assistant` 帧的 `tool_use` 与 `user` 帧的 `tool_result` 配对成工具卡片（`isClaudeToolUseContent`、`claudeToolResultFailed`），item `content.kind = "tool"`；实时和刷新后的历史用同一套 item 键规则。
  - 过滤 harness 注入的 user 消息（`claude-internal-message-content.ts` 的 `isClaudeInjectedUserMessage`）。
  - 子代理：`parent_tool_use_id` 非空的事件归到子代理，`task` 工具调用对应子会话（先按 `docs/api/subagents.md` 的 `kind=subagent` 记录，能上报多少报多少，报告里说明）。
  - `usage`（`input_tokens` / `cache_creation_input_tokens` / `cache_read_input_tokens` / `output_tokens`）→ 实时用量与上下文快照（`claude-context-usage.ts`）；`rate_limit_event` 或聚合账号 429 文本 → `usage_limit` notice + `resetsAt`（`claude-usage-limits.ts`、`claude-limit-line.ts`）；compaction → notice。失败分类参考 `claude-assistant-failures.ts`、`claude-auth-error-classification.ts`、`claude-api-retry-row.ts`、`claude-turn-failure` 相关文件。
- 审批（默认上行手机）：
  - 权限请求通过 `can_use_tool` 控制请求上行，转成 notice 发给 Server（走现有 `runtime/notices` + `interaction.respond` 通道），用户允许/拒绝后回 `control_response`。**不再一律自动允许**。
  - 若 CLI 版本不支持 `can_use_tool`（看 `initialize` 响应），用 `--settings <Connector 临时文件>` 注入 `PermissionRequest` hook 作替代；两者都不行才退回「按 `--permission-mode` 静态档位」并在 capability 里标 `approval: unsupported`。是否支持以本机 `claude --version` 实测为准，写进报告。
  - 仅当运行时设置显式 `permissionMode = "auto"` 才本地自动放行，并在会话状态里提示。
- 历史：`claude.rs` 的 `project_history`（约 655 行）放开 `tool_use`、`tool_result`、`thinking` 三种块，补 `provider/model/usage` 标注；丢弃 harness 注入消息。

### C. 三端最小消费（P1 不追求 UI 完整，P4 再做全）

- 让新 item 类型（tool / thinking）和 notice 类型能被现有消费者正确渲染或至少不报错：
  - Android 会话详情时间线：`feature/sessiondetail`、`ui/screens/sessiondetail` 识别 `content.kind == "tool"` 与思考块（折叠），notice 卡片支持 approval（命令/权限摘要 + 允许/拒绝按钮，调 `interaction.respond`）。能做的先做，做不了完整样式就放最小可用版，报告里写明。
  - 桌面 `StatusPage` 如无会话详情则只需确保不崩；`desktop/charts` 的类型定义同步新字段。
  - Server：如 notice / timeline item 的组装需要认识新类型，在对应 repo/handler 里补，并把 `docs/api/` 相应段落更新。

## 验证（全部要真实跑，没跑写「未执行」）

1. `cd rust && cargo fmt --all && cargo clippy -p aa-connector --all-targets -- -D warnings && cargo test -p aa-connector`（新增单测覆盖：流式增量归并、工具配对、注入消息过滤、control_request 编码、审批允许/拒绝、usage_limit 解析、常驻进程复用与回收）。
2. 涉及 Server 改动：`./scripts/run-aa-server-tests.sh`。
3. Android 改动：`cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug`。
4. 真机端到端：用本机 `claude` CLI 实际起一波会话，验证：同一会话连续两轮只起一个 claude 进程、输出中途能看到文字流/思考/工具卡片、发一个需要批准的 Bash 命令后手机端点允许继续 / 点拒绝 agent 收到拒绝、运行中改模型或权限生效、中断生效、刷新后历史与实时一致。如何启动本地联调看 `./local-up.sh` 与 `PROJECT.md`。
5. `./scripts/gen-repo-index.sh` 刷新索引，更新 `docs/ROUTES.md`、`docs/api/`、`docs/ERRORS.md`、`PROJECT.md` 的已知问题段（如需要）。

## 交回

最后给一份报告：改了哪些文件（路径）、每条验收项的实测结果（命令 + 输出摘要）、没做的/没过的及原因、本机 `claude --version` 与它是否支持 `can_use_tool`。
