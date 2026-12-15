# Antigravity Desktop Bridge

把**正在运行的 Antigravity 桌面版**接入 Agents Anywhere：手机上建会话、发消息、
看回复，**不需要安装 `agy` CLI**。任务始终由原版 Antigravity 运行时执行。

> 状态：实验性（2026-12-04 真机端到端验证通过：新建会话 + 续聊两轮，正文正常回流；
> 2026-12-09 补齐模型目录与实时工具结果，API 端到端验证通过）。
> 合规依据与能力边界见下方「合规边界」与「当前能力与限制」。

## 组成

```text
手机 App ── AA Server ── Connector (antigravity-desktop runtime)
                              │ stdio ACP
                              ▼
                    adapter/aa_antigravity_adapter.py
                              │ 仅回环 HTTP（官方 sidecar 注入的 token）
                              ▼
                    Antigravity 桌面 Sidecar 插件 (plugin/)
                              │ 官方 agentapi
                              ▼
                    原版 Antigravity 运行时（执行任务、写 transcript）
```

- `plugin/`：官方 Sidecar 插件。桌面启动时注入凭据，插件把 `new-conversation` /
  `send-message` / `get-conversation-metadata`（官方 agentapi）与官方
  transcript 读路径封装成仅回环的 HTTP API，并发布发现文件
  `~/.agents-anywhere/antigravity-bridge.json`（0600）。
- `adapter/`：ACP 适配器（Python 标准库，无第三方依赖），把上述 API 映射为
  AA 的 runtime 协议；`aa-antigravity-acp` 是 Connector 启动用的入口 shim。
- Connector 侧注册为独立 runtime `antigravity-desktop`
  （显示名「Antigravity Desktop (Bridge)」），与走 CLI 的 `antigravity` 互不影响。

## 安装

```bash
./install.sh            # 装插件 + 启用 + 装适配器入口（config.json 自动备份）
./install.sh --uninstall
```

然后：

1. **重启 Antigravity 桌面**（插件随桌面启动）。
2. 电脑端用本仓库源码跑 Connector（根目录 `agents-anywhere-start.sh`）。
3. 手机 App → 设备页 → Agents 管理 → 添加「Antigravity Desktop (Bridge)」。

自检：`~/.agents-anywhere/bin/aa-antigravity-acp --check`
应输出 `antigravity-desktop bridge ready`。

## 合规边界（2026-12-01 版条款）

- 只通过**官方插件机制 + 官方 agentapi** 驱动**未修改的** Antigravity 运行时；
  属于条款明确允许的「第三方 UI 外壳 + 插件」类别。
- **不**提取/转发 OAuth token，**不**直连模型 API，**不**做号池/转售。
- 残余风险：自动风控可能误伤（社区有案例）；违规后果上限为暂停 Antigravity
  访问（可申诉，不连坐 Google 主账号）。条款可能再变，使用前请自行确认。

## 当前能力与限制

| 能力 | 状态 |
| --- | --- |
| 新建会话并发消息 | ✅ 真机验证 |
| 同会话续聊 | ✅ 真机验证 |
| 回复正文回流 | ✅ 官方 transcript（PLANNER_RESPONSE.content） |
| 思考过程 | ✅ 官方 transcript 的 `thinking` 字段，按步骤回流 |
| 工具调用展示 | ✅ 名称、参数、命令/文件目标 |
| 工具结果展示 | ✅ 后续 GENERIC 步骤按顺序挂到对应工具调用 |
| 模型选择 | ✅ 新建会话可选 Gemini 4 Neon / Carbon / Hydrogen、Claude Opus/Sonnet 5.5 的常用档位 |
| 历史会话导入 | ✅ 只读导入桌面已有会话，可续聊 |
| 子代理 | ✅ 子对话内联为父对话时间线的 Agent 调用条目，不再作为独立对话导入 |
| 远程中断 | ❌ agentapi 未暴露；会话内如实提示 |
| 审批转发 | ❌ 未暴露；请在桌面端处理 |

限制原因：官方 `agentapi` 目前只有 `new-conversation` / `send-message` /
`get-conversation-metadata` 三个命令；读路径依赖官方 transcript 文件
（与内置 Swarm 插件同源），为轮询而非推送，延迟约 0.5–1 秒。模型只能在新建
会话时选择；桌面会话一旦创建，后续不能通过 agentapi 换模型。