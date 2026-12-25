# Antigravity 桌面版接入（`antigravity-desktop` 桌面桥接）修复与补齐方案

> 已废弃，被 `docs/design/adapters-and-orchestration.md` §2.4 `agy acp` 取代。

状态：设计稿，待确认。最后更新 2026-12-23。取代同日早先的 `agy` CLI ACP 方案（用户要的是桌面版）。

## 1. 结论先说：桌面版能做，卡点只有一个

`antigravity-desktop` 的 Connector 适配器（`rust/aa-connector/src/runtime/antigravity_desktop.rs`，2379 行）和官方 `agentapi` 驱动链路都在，桌面本体也在跑。现在不可用不是桌面做不了，是**桥接插件没在跑**：

- 适配器通过 `~/.agentary/antigravity-bridge.json`（发现文件，含 `url` + `token` + `appData`）找 sidecar 的 HTTP 服务（`antigravity_desktop.rs:184-212`）。本机这个文件**不存在**，所以 `sidecar_reachable()=false`，`runtime.discover` 会把 `antigravity-desktop` 报成 `available:false`。
- 桥接插件其实早就装好了：`~/.gemini/config/plugins/agents-anywhere/sidecars/aa_bridge/`（`plugin.json` + `sidecar.json` + `main.mjs` 216 行 + `summaries.mjs` 113 行，2026-12-11）。它用官方 `sidecar_sdk`（`~/.gemini/antigravity/lib/node_modules/sidecar_sdk/index.mjs`），由桌面应用在 `--import register_loader.js` 的进程里拉起（`pgrep` 能看到两个 `antigravity --import=…/register_loader.js main.mjs` 进程正在跑），但它的最新日志停在 12-09、事件停在 12-04，说明它现在没在给 Agentary 供服务（大概率是插件被停用或 sidecar 启动失败）。
- 它发布发现文件到的是**旧路径** `~/.agents-anywhere/antigravity-bridge.json`（`main.mjs` 第 25-26 行），而适配器 12-18 重构后只认 `~/.agentary/antigravity-bridge.json`（`antigravity_desktop.rs:157-160`）。就算插件跑起来，两边也对不上。**这是第一个必修点。**
- 插件 `main.mjs` 提供的端点：`/aa/new-conversation`（`app.startConversation` → `agentapi new-conversation`）、`/aa/send-message`（`app.sendMessage` → `agentapi send-message`）、`/aa/metadata`、`/aa/conversations`（`summaries.mjs` 读 `conversation_summaries.db` + `brain`）、`/aa/steps`（tail `brain/<conv>/.system_generated/logs/transcript.jsonl`，RUNNING 行后写覆盖前写）、`/aa/models`（写死的 10 个模型）、`/aa/ping`。适配器调用的就是这些路径。

### 1.1 2026-12-23 实测更正（收尾验证）

- 插件其实**正在跑**：pid 422024，`http://127.0.0.1:33393`，`/aa/ping` 返回 `ok:true`，`/aa/conversations` 返回 78 个会话，`lsVersion: hub-2.40.0`。日志“停在 12-09”是读错了目录（`~/.gemini/antigravity/sidecar_data/agents-anywhere/logs` 不存在）。
- 唯一断点是发现文件路径：插件写 `~/.agents-anywhere/antigravity-bridge.json`（12-23 19:09 还在更新），适配器只读 `~/.agentary/antigravity-bridge.json`。
- 已改插件 `~/.gemini/config/plugins/agents-anywhere/sidecars/aa_bridge/main.mjs`：`DISCOVERY_DIR` 改为 `~/.agentary`，并在 `publishDiscovery()/removeDiscovery()` 里两处路径都写（旧路径保留兼容）；备份在 `main.mjs.bak-before-agentary-discovery-20261223`。并把当前运行中的发现文件复制到 `~/.agentary/antigravity-bridge.json`。
- 实测结果（用适配器本身调）：`sidecar_reachable=true`、`ping=Ok(ok:true, pid 422024)`、`model_catalog=10`、`session_discover=78`。`cargo test -p aa-connector --lib runtime::` 51 passed。
- 注意：插件进程是 19:09 启动的，改了 `main.mjs` 要等桌面重启插件后新路径才由插件自己写；在此之前 `~/.agentary` 那份是手工复制的，插件退出时不会删它，重启后自动覆盖。已启用的归档同步（`ARCHIVE_SYNC_RUNTIMES` 含 `antigravity-desktop`）在发现文件就位后即可汇报归档状态。

## 2. 适配器与插件的接口核对（逐条，都有代码依据）

| 适配器调用 | 插件是否有 | 结论 |
| --- | --- | --- |
| `POST /aa/new-conversation {message, model, workspace}` | 有 | 正常；`workspace` 经 `projectForWorkspace` 映射到桌面项目 |
| `POST /aa/send-message {conversationId, message}` | 有 | 正常 |
| `POST /aa/steps {conversationId, after, limit}` | 有 | 正常；适配器 `poll_turn` 500ms 轮询（`antigravity_desktop.rs:824`） |
| `POST /aa/conversations` | 有 | 正常（最多 50 根 + 200 子） |
| `POST /aa/models` | 有，**写死 10 个** | 适配器 `models()` 以来它，失败才回退到内置 `FALLBACK_MODELS`（同一份 10 个）。桌面端换模型/账号有别的模型时这里不会更新。`antigravity_state.pbtxt` 里现在是 `last_selected_agent_model: MODEL_PLACEHOLDER_M532`，写死的 id（`gemini-4-neon-high` 等）能不能被 `agentapi new-conversation --model` 接受**待实测**（插件注释说这是桌面 picker 的 key） |
| `POST /aa/ping` | 有 | 正常 |
| `runtime.capabilities` | 适配器自己算 `capability_set`（`antigravity_desktop.rs:2212`） | 无阻塞 |
| 中断 | `main.mjs` 没有 `/aa/cancel`；适配器 `session_interrupt` 文案就是“Antigravity 桌面侧不提供中断接口；任务仍会在桌面继续运行”（`mod.rs:2503`） | **与 claude/codex 差距最大的一项**。桌面无公开取消 API（`agentapi` 只有 3 个子命令） |
| 打开历史会话续聊 | 适配器 `start_conversation_turn` 对已有会话 `external` 也能用（`session_send_message` 分支）；插件 `/aa/send-message` 支持任意 conversationId | 可用，需验证 |
| 读取桌面归档状态 | 适配器 `read_archived_conversation_ids` 直接读 `~/.gemini/antigravity/annotations/*.pbtxt`（`antigravity_desktop.rs:300`） | 不依赖插件 |
| 通知订阅（桌面侧自己跑的回合） | 插件无推送，只能轮询 `/aa/steps` | 已有轮询，无阻塞 |

## 3. 修复与提升到“和 claude/codex 一样流畅”的步骤

### 3.1 让桥接先跑起来（2026-12-23 已完成，见 1.1）

- 插件发现路径已改到 `~/.agentary` 并双写旧路径；当前运行中的 sidecar 已能被适配器发现（`sidecar_reachable=true`、`ping ok`、`discover=78`）。
- 待桌面重启插件进程后复核一次：`~/.agentary/antigravity-bridge.json` 的 pid 变为新 sidecar 的 pid（且 `updatedAt` 刷新）。

### 3.2 补齐“流畅度”缺口（只走官方支持通道）——2026-12-23 已完成部分 + 实测结果

**硬约束（用户 2026-12-23 定的）**：只用官方支持的通道。工程上：只用插件 + 官方 `agentapi` + 桌面公开文件；**不**直连 `language_server` 内部 HTTP/gRPC、**不**伪造 sidecar 环境、**不**读 OAuth/凭据、**不**调上游模型 API、**不**改桌面安装文件、**不**多账号刷额度。

**实测（对运行中的真桌面、官方接口）：**

| 实测项 | 结果 |
| --- | --- |
| `POST /aa/new-conversation {message, model:"gemini-4-neon-high"}` | **0.22s 返回** `conversationId`，不阻塞整轮；随后 transcript 正常写入 `USER_INPUT` → `PLANNER_RESPONSE`，`--model` 接受静态表里的 slug（`model: gemini-4-neon-high` 已落到 `PLANNER_RESPONSE.model`）。结论：模型表保留静态、首轮不阻塞，无需改插件。 |
| `POST /aa/send-message {conversationId, message}`（旧插件代码） | 返回是**入队即返（0.18s）**，不阻塞；但桌面把 sidecar 发来的消息记成 `SYSTEM_MESSAGE`（“not actually sent by the user … provided by the system”），不是用户轮次。桌面能完成并回复（reply `AGY_BRIDGE_LIVE_OK`）。 |
| `agentapi send-message --as-user <conv> <msg>` | 官方 flag（sidecar 专用，字符串表：“`--as-user` can only be used by a sidecar, such as a scheduled automation”）：把消息以用户身份写入。已把插件 `/aa/send-message` 改成默认走 `--as-user`（`data.asUser === false` 保留旧行为）；适配器发送体加 `"asUser": true`（旧插件忽略该字段，向后兼容）。**需桌面重启插件进程后生效**（当前运行的 pid 422024 仍是旧代码，实测仍产生 SYSTEM_MESSAGE）。 |
| `send-message` 对桌面端自己创建的会话（history） | 能发、能被桌面接受并立即开始生成（返回前就出现新 `PLANNER_RESPONSE`，`AGY_ASUSER_OK`）。结论：放开只读限制；桌面忙时（transcript 有 `PLANNER_RESPONSE/RUNNING`）返回 `session_conflict`。 |
| 桌面上“已把某条消息标为 user” | 只在 `--as-user` 下出现 `USER_INPUT`；不带时是 `SYSTEM_MESSAGE`。 |

**本轮代码改动（`rust/aa-connector/src/runtime/antigravity_desktop.rs` + `mod.rs`）：**

1. **本地中断**（官方无取消接口）：`session.interrupt` 从“返回不支持”改为 `DesktopBridge::session_interrupt`——置 `interrupt_requested`、abort 轮询任务、活跃时发 `session.state.updated(idle)` + `session.turnEnded(outcome:"interrupted")`；`poll_turn` 在 500ms 轮询点检查该标志，命中即退出并同样发上述通知；下一次 `send_message` 清除该标志。`capability_set` 增加 `session.interrupt`。
2. **历史会话可续聊**：`publish_inventory` 导入的桌面会话 `read_only=true` 不再挡发消息（`session_send_message` 去掉只读拒绝），但 `session_state` 的 `statusReason` 不再写 `native_attach_required`；`session_selections_update` 仍拒绝改配置；发送前查 `/aa/steps`，若存在 `type=PLANNER_RESPONSE,status=RUNNING` 的步骤即返回 `session_conflict`；`baseline` 用同一份 steps 的最大 step_index（不再多打一次）。
3. **`/aa/send-message` 带 `"asUser": true`**（等插件重启后桌面会把它当用户轮次，而不是系统通知）。
4. **测试**（mock sidecar 端到端，`axum` 本地回放 `/aa/*`）：`local_interrupt_stops_the_poller_and_clears_on_next_send`、`history_session_is_continuable_when_idle_and_refuses_when_busy`、`capabilities_advertise_local_interrupt` 以及原有 7 个；`cargo test -p aa-connector` 96+ 全过、`cargo clippy -p aa-connector --all-targets -- -D warnings` 干净、`cargo fmt` 已跑。

**插件 `~/.gemini/config/plugins/agents-anywhere/sidecars/aa_bridge/main.mjs` 本轮改动**（备份 `main.mjs.bak-before-agentary-discovery-20261223`）：
- 发现目录 `~/.agentary`（双写旧路径）——上一轮已做。
- `/aa/send-message` 默认调用 `agentapi send-message --as-user <conv> <msg>`（`execFileSync` 调 `ANTIGRAVITY_AGENTAPI_EXE`，与 SDK 同法）；`asUser:false` 时走 SDK `app.sendMessage`。`node --check` 通过，**未在运行中的 sidecar 里生效，需桌面重启插件进程**。

**仍待办（下一轮）：**
- 桌面重启插件进程后复核：`~/.agentary/antigravity-bridge.json` pid 刷新；`/aa/send-message` 后 transcript 出现 `USER_INPUT` 而不是 `SYSTEM_MESSAGE`。
- 用 Connector 真跑一轮：手机/桌面新建 agy（antigravity-desktop）会话 → 首字延迟 → 工具卡片 → 完成；中断（本地语义）→ 再发；打开桌面历史会话续聊；桌面忙时被拒。
- 重新构建 `aa-connector` 并交给桌面 daemon 物化（当前运行中的 connector 是旧二进制 `/home/chen/.agentary/desktop/connector-bin/3.1.0/aa-connector`，本轮 Rust 改动尚未部署）。

### 3.3 验收清单（桌面真机）

1. `runtime.discover`：`antigravity-desktop available:true`。
2. 手机/桌面新建会话，发一句话：10 秒内看到首段文字（轮询间隔 500ms）；工具调用以 tool 卡片出现；结束后状态回 idle。
3. 同一会话第二轮：不新建 conversation，`/aa/steps` 增量正确。
4. 桌面端自己新建的会话在 Agentary 历史列表出现（inventory），点开能看时间线，能续聊。
5. 切换模型后新会话用新模型（看 `/aa/steps` 的 `PLANNER_RESPONSE.model`）。
6. 中断行为符合第 3.2.3 的决定。

## 4. 待确认（已按“只用官方支持通道”收敛）

1. 插件已确认在跑，发现路径已修（见 1.1）；没有待确认项。
2. 第 3.2 节里标“先实测”的 1/2/4 三项，都在官方 `agentapi` 范围内；测出来是负面结果就按降级方案做（静态模型表、只读会话、本地取消），不绕路。
3. 中断只能是“本地取消”（桌面端任务继续跑），这是桌面无官方取消接口的结果。

## 5. 与早先 `agy` 方案的关系

早先稿把目标理解成 `agy` CLI（ACP stdio），已作废，仅保留其调查到的“历史存储格式 / transcript 字段”事实（`brain/*/**/transcript.jsonl`、`conversations_fts`），这些 `antigravity_desktop.rs` 已经在用。本方案不动 `agy` CLI 任何东西。

## 6. 设备应用管理（2026-12-23 追加）

在既有设备应用通道上扩展，只管理 6 个固定应用：**向日葵（awesun）、FlClash、ChatGPT/Codex（chatgpt）、Antigravity（agy）、Claude、DSH NEXT**。

- **Connector**（`rust/aa-connector/src/local.rs`）：`MANAGED_APPS` 白名单（appId → 进程名）；`apps.list` 对白名单应用按 `/proc/<pid>/comm` 实测 `running`；`apps.launch`/`apps.stop` 拒绝白名单外应用（`app not managed`）。`apps.stop`：匹配 comm 的全部进程先 SIGTERM，3 秒内退出即 `stopped:true`，否则 SIGKILL；不碰 pid<=1、自身和僵尸进程。
- **FlClash 代理**：启动（或已在运行再次点启动）FlClash 时用 `gsettings` 设 GNOME 系统代理：`mode=manual`，http/https/socks host=127.0.0.1 port=7890，`ignore-hosts=['localhost','127.0.0.0/8','::1']`；关闭 FlClash 时把 `mode` 置回 `none`。launch 响应带 `proxy:{enabled,mode,host,port}`。FlClash 自身没有命令行/dbus 开关，这是唯一不改它配置文件的可靠方式；它在退出时可能按自己的设置改回系统代理，属于其行为。
- **Server**（`routes/device_tools.rs` + `lib.rs`）：新增 `POST /api/v2/connectors/{connectorId}/apps/{appId}/stop`（响应 `wasRunning/stopped`；白名单外 422 `app_not_managed`）；launch 响应透传 `proxy`。
- **Android**：`DeviceAppsApi.stopApp`、`DevicesController.stopDeviceApp`、`DeviceAppsSheet` 运行中的应用行右侧加“关闭”按钮（X 图标），启动 FlClash 成功提示“系统代理已开启”；新增 strings（en + zh-rCN）；`DeviceAppsApiTest` 4 个新用例。
- **验证**：`cargo test -p aa-connector -p aa-server` 通过（connector lib 98、server 77+64 等），`cargo clippy --all-targets -- -D warnings` 干净；本机实跑 connector `apps.list` 确认 5 个应用 running=true、DSH false、任意 appId stop 被拒；Android `DeviceAppsApiTest` 9 个通过，`compileDebugKotlin` 通过。真机/真部署（Connector 与 APK 更新）未做。
- **文档**：`docs/api/device-apps.md` 增加白名单表、stop 接口、FlClash 代理说明。

## 7. Claude 模型选择与思考强度（2026-12-23 追加）

- **问题**：claude 运行时的 `runtime.modelCatalog` 每个模型 `reasoningItems` 都是 `[]`，客户端没有思考强度可选；`run_turn` 也没传 `--effort`。
- **改动**（`rust/aa-connector/src/runtime/claude.rs` + `mod.rs`）：
  - 每个 Claude 模型（别名 / bridge / gateway 三个来源）带 5 个 reasoning 项：`low / medium / high / xhigh / max`（`default: high`），`selectionId` 编码为 `<model>|effort:<level>`；模型本身 `selectionId` 置 null（必须选一个强度）。
  - `finish_claude_turn` 拆 `model` 选择：`<model>|effort:<level>` → `--model <model> --effort <level>`；纯 model id 照旧不带 `--effort`。优先级：选择后缀 > 显式 `reasoning` 选择 > 运行时 config 的 `effort`（新字段，默认 `high`）。
  - `claude::config_fields` 加 `effort` 枚举；`run_turn` 新增 `effort` 参数传 `--effort`（已实测本机 claude CLI 支持该 flag：low/medium/high/xhigh/max）。
- **验证**：`cargo test -p aa-connector -p aa-server` 全过（connector lib 99）；新增 `claude_models_expose_reasoning_effort_items`；clippy 干净；release connector 重建（13c1b155…）并重新打包桌面 AppImage、重启 daemon 物化；server 已 `--prod` 重建并上线（2026-12-23 23:39 前后）。
- **未验证**：真机在手机“新建会话/会话详情”里实际选 model+effort 并看到 claude 收到 `--effort`（需要一次端到端）。
