# P2 提示词：Antigravity 从桌面桥接切到 `agy acp`

把下面整段贴进新对话。

---

你要在 `agentanywhere` 仓库里实施 **P2：Antigravity 从桌面桥接切换到 `agy acp`**。动手前先读 `docs/design/adapters-and-orchestration.md`（重点看「已拍板」「重构纪律」「2.1 统一抽象」「2.4 Antigravity」「2.5 三端展示」「4. 分阶段实施」里的 P2 一行），再读 `docs/design/agy-runtime.md`（旧桥接方案，只用来对照要删什么）。

## 总规则

- 全面重构，不打补丁：被取代的旧路径整文件/整函数删除，不留 `if legacy { … } else { … }`，不做「桥接回退」分支。
- 数据契约先行：新的 notice 类型、错误码、字段先写到 `rust/aa-contract` 或 `contracts/runtime-errors/1.0/messages.json`，再写 Connector 产出和三端消费。错误码 `quota_exceeded`、`model_unavailable` 等已存在，直接复用，缺的才加。
- 只动 P2 范围内的东西。Claude（P1，已提交 `e4eca69`）不要回退；Codex 信任/配置/delta 是 P3；编排是 P5-P6，都不要碰。
- 仓库约定（`AGENTS.md`）：定位代码先看 `docs/INDEX.md` / `docs/SYMBOLS.md` / `docs/ROUTES.md`，搜索用 `git grep -n`。改了路由/函数后跑 `./scripts/gen-repo-index.sh` 刷新。
- 参考实现都在 `vendor/integrations/orca`（下面路径相对该目录）。本机**没有** `agy` 可执行文件（`which agy` 为空，`~/.local/bin/antigravity` 是 Electron 桌面壳 v2.40.0，不是 `agy acp`），所以 P2 的「真机跑一遍」这次做不到——代码要按 orca 的协议形状写死并对齐，交付时明确写「`agy` 未安装，端到端未执行」，不要编造运行结果。单测用假 `agy` 进程（照 `claude.rs` 的 fake CLI 测试写法）覆盖。

## P2 交付内容

### A. 删除 `antigravity-desktop`

先 `git grep -n "antigravity-desktop\|antigravity_desktop"` 列出全部引用点，一次性清理（`docs/MAP.md`、`docs/SYMBOLS.md`、`docs/ERRORS.md`、`docs/ROUTES.md` 是生成物，改完代码重跑索引即可，不用手改）：

- 删 `rust/aa-connector/src/runtime/antigravity_desktop.rs`、`rust/aa-connector/src/runtime/http.rs` 及其测试；`mod.rs` 里对应分支/字段/方法/测试、`ARCHIVE_SYNC_RUNTIMES` 里的 `"antigravity-desktop"`、`driver.rs` 的 `DriverKind::AntigravityDesktop`（改成 `AntigravityAcp` 并按 `runtime_type = "antigravity-acp"` 解析）。
- `runtime.discover` 不再出现 `antigravity-desktop`；发现的运行时是 `antigravity-acp`。
- Server 运行时描述、`contracts/runtime-errors`、`rust/aa-connector/tests/transport_control.rs` 的运行时列表、`rust/aa-server/tests/postgres_data_plane.rs` 里涉及 `antigravity-desktop` 的断言。
- Android 标签/图标映射：`feature/devices/DeviceRuntimeState.kt`、`model/RuntimeIdentity.kt`、`ui/screens/home/SessionAgentIcon.kt`、相关单测（`DeviceRuntimeStateTest.kt`、`DeviceRuntimeTypesTest.kt`、`NewSessionModelCatalogTest.kt`）改成 `antigravity-acp`（显示名 Antigravity，图标沿用 ic_session_agent_antigravity）。
- 桌面（`desktop/`、`desktop/charts/`）里的 antigravity-desktop 引用（如有）。
- `docs/design/agy-runtime.md` 文件头加一行「已废弃，被 adapters-and-orchestration.md §2.4 `agy acp` 取代」。
- 存量 `antigravity-desktop` 会话在 Server 侧按历史数据保留只读，不需要迁移代码。
- 清理完成后 `git grep -n "antigravity-desktop\|antigravity_desktop"` 应只剩：历史文档、存量数据兼容说明、以及明确记录「不再支持」的地方。

### B. 新增 `antigravity-acp` 运行时

`runtime_type = "antigravity-acp"`，显示名 Antigravity，驱动实现新文件 `rust/aa-connector/src/runtime/antigravity_acp.rs`，走 P1 的 `AgentDriver` trait（`runtime/driver.rs` + `runtime/driver_host.rs` 的通知映射，不新写一套通知）。参考 orca：

- 启动（`src/main/antigravity/antigravity-acp-launch-spec.ts:113-135`）：
  ```
  agy acp [--dangerously-skip-permissions] [--add-dir <dir>]...
  # 恢复历史：--conversation <id>（-conversation 也是合法写法，agy 是 Go flag）
  # 环境变量：AGY_CLI_DISABLE_AUTO_UPDATE=true
  ```
  每会话一个常驻进程（懒启动、空闲回收沿用 `claude.rs` / `dsh.rs` 的 30s 策略）。
- 就绪判定（`src/main/antigravity/antigravity-host-acp.ts:64-78`、`antigravity-host-acp-version.ts`、`antigravity-acp-runtime-probe.ts`）：`initialize` 返回 `agentInfo.name === "Antigravity ACP Server"`、版本 ≥ `1.5.5`、`protocolVersion === 1`、`agentCapabilities.loadSession === true`、`sessionCapabilities.resume` 和 `list` 都在、支持 system prompt。不满足就不注册该运行时，`runtime.discover` 报 `antigravity-acp available:false` 并带原因（未安装 / 版本过低 / 不是 Antigravity ACP Server / 目录不可用等），没有回退通道。可执行文件路径走 runtime config 的 `agyPath`（默认 PATH 里找 `agy`），解析逻辑写到 `config_fields` 里。
- 环境清理（`src/main/antigravity/antigravity-acp-environment-sanitizer.ts`）：继承环境里的 `GEMINI_API_KEY`、`GCLOUD_PROJECT`、`CLOUDSDK_CORE_PROJECT`、`GOOGLE_*`、`AGY_ACP_*` 以及 Chromium Crashpad 管道变量删掉；只按所选认证方式保留：api-key 方式保留 `GEMINI_API_KEY`、`GOOGLE_GEMINI_BASE_URL`；Agent Platform 方式保留 `GOOGLE_APPLICATION_CREDENTIALS`、`GOOGLE_CLOUD_PROJECT`/`LOCATION`/`QUOTA_PROJECT`、`CLOUDSDK_CORE_PROJECT`。认证方式由 runtime config 字段指定（如 `authMode: "agy-login" | "api-key" | "agent-platform"`，默认 orca 的 `agy-login`，即不保留 key 相关变量）。先把参考文件读清楚再定字段，别猜。
- 复用 `rust/aa-connector/src/runtime/acp.rs`，但按方案改：
  - `session/request_permission` 目前是读循环里自动选 `allow_once`/`allow_always`（`acp.rs:45-79, 132-141`，`permission_response`），**改成上行通知**：转 `notice.approval`，不自动 allow。选项的 `_meta["agy.security.warning"]`（`{title,message}`）原样放 notice 里展示（`src/main/acp/acp-dialects/antigravity-dialect.ts:46-62`）。用户回复走现有 `interaction.respond` → ACP `session/request_permission` 的响应。注意：`dsh` 还在用 `acp.rs` 的自动 allow，不要让 dsh 行为回归——把「权限上行」做成 ACP 客户端的选项/trait 注入，dsh 保持原样（或把 dsh 的权限策略也做成可配置，但 P2 只要求 antigravity 上行）。
  - 若 `toolCallId` 以 `interaction_` 开头，是**提问不是审批**：转 `notice.question`（单选 offered option，不允许自由文本；`antigravity-question-requests.ts:29-58`），**绝不自动允许**。
  - `elicitation/message` 的 form 模式：`message` 完全匹配 `The agent has (a question|\d+ questions)\.` 时是问题表单，字段 title 才是真问题（`antigravity-question-requests.ts:13-27`，表单呈现 `src/main/acp/requests/acp-form-elicitation.ts`）。
  - `session/update` 的 `plan` / `plan_update` / `plan_removed` → `DriverEvent::Plan`（`src/main/acp/timeline/acp-plan-update.ts`）。
  - `session/update` 工具更新字段归一化（`antigravity-dialect.ts:64-100` 的 `normalizeToolUpdate`）：`CommandLine/command_line/commandLine` → `command`；`Cwd/WorkingDirectory/working_dir/workingDir` → `cwd`；`combinedOutput/exit_code` → `rawOutput {stdout, exitCode}`。
  - 其它 agent 发起请求：按 dialect 处理，不再一律 method-not-found（读清 `antigravity-dialect.ts` 里定义了哪些请求类型）。
  - 中断、流式、审批全部走 ACP 协议本身，不再轮询 `/aa/steps`。
- 错误分类（写进或复用 `contracts/runtime-errors` 已有 code）：
  - quota：单行 ≤ 2048 字符且匹配 `antigravity-quota-notice.ts:15` 的 `QUOTA_NOTICE_LEAD`（如 `⚠ Individual quota reached … Resets in 2h30m0s`）→ `quota_exceeded`，把相对重置时间换算成 `resetsAt`（`providerResetWaitMs`）。
  - 模型下线/未知模型/预测拒绝/placeholder 模型 → `model_unavailable` 等（`antigravity-executor-error.ts` 各判定函数）。
  - 鉴权/网络错误（`antigravity-oauth-network-error.ts`、`classifyAntigravityAuthError`）→ `auth_required` / `rate_limit` 等已有 code。
- 会话隔离：每会话 `--app-data-dir` 独立槽位，auth/settings/MCP 凭据用硬链接或软链接共享（`antigravity-session-store.ts` 的 `linkSharedFile` 思路）。一次做到位：每会话一个槽位，共享文件按 `linkSharedFile` 规则建硬链接，建不了（EXDEV/EPERM 等）退回复制并在槽位路径用后清掉；槽位目录在会话关闭或归档后清理（`antigravity-session-slot-cleanup.ts` 的语义）。
- 历史恢复：`--conversation <id>` 恢复。`runtime.discover` 的会话发现从 `agy` 的本地会话存储读（参考 `agy-conversation-backend.ts`、`antigravity-session-store.ts`、`antigravity-transcript-import.ts` 的数据位置与格式），project 到现有 `timeline.sync` / `session.inventory.*` 契约。

### C. 三端最小消费

- Android：确认 `antigravity-acp` 的标签/图标/能力展示正常，`RuntimeIdentity` 映射填好；notice 卡片已有 approval/question/form 通用渲染（P1 之后），有缺的字段补上。
- 桌面：`StatusPage` 的运行时检测配置能渲染 `antigravity-acp` 的 `config_fields`（字符串/枚举/布尔/对象），类型同步到 `desktop/charts`。
- Server：如 notice / timeline 组装需要认识新类型（`question`/`form`/`quota`），在对应 repo/handler 补，并更新 `docs/api/`。

## 验证（全部要真实跑，没跑写「未执行」）

1. `cd rust && cargo fmt --all && cargo clippy -p aa-connector --all-targets -- -D warnings && cargo test -p aa-connector`——新增单测覆盖：`initialize` 就绪判定（版本/名称/能力，假 ACP 进程）、`session/request_permission` 转 notice 且不自动 allow、`interaction_` 前缀转 question、form elicitation 识别、`plan` 事件、工具字段归一化、quota 文本 → `quota_exceeded` + `resetsAt`、环境清理、槽位创建/清理。
2. `bash ./scripts/run-aa-server-tests.sh`（脚本没有执行位，用 `bash` 调）。
3. 若改了 Android：`cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug`。
4. 若改了 desktop/charts：`cd desktop/charts && npm run build`。
5. 真机端到端：本机没有 `agy`，**未执行**；报告里给出装好 `agy`（≥ 1.5.5）后的复现步骤（怎么配 runtime、发什么、看什么）。
6. `./scripts/gen-repo-index.sh` 刷新索引，更新 `docs/ROUTES.md`、`docs/api/`、`docs/ERRORS.md`、`PROJECT.md` 已知问题段。

## 交回

最后给一份报告：改了哪些文件、删了哪些文件/引用点（`git grep` 剩余数量）、每条验收项的实测结果（命令 + 输出摘要）、未执行项及原因、`agy` 未安装这件事的影响范围、以及 P1 的 `driver.rs` / `driver_host.rs` 是否为 P2 做了任何接口调整。
