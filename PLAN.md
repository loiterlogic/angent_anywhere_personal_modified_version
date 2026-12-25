# Agentary 计划

2026-12-22

## P4  模型渠道网关（trae / 小浣熊 / WorkBuddy / CodeArts）

2026-12-22 需求澄清完成，待实施。

### 结论（逐条，均可追溯本次澄清）

**渠道与功能范围**

1. 接四个渠道：`trae`、`raccoon`（商汤小浣熊）、`workbuddy`（含 `workbuddy-global`）、`codearts`。四个都是重点，不是先做后补的过渡方案。
2. 只搬"模型接入"核心：登录态、账号池、模型清单、协议转换、转发。
3. 不搬：看板、签到/活动、公告、插件中心、应用内升级、省 token、路由 combo、聚合渠道（76 家 BYOK）、EAC 渠道、Kilo 免费池、用量账本（桌面已有用量记录）。
4. Agentary 自己的模型列表/选择器不聚合这四个渠道，只在这四个渠道的管理界面和网关里出现。

**模型可见性**

5. 每个渠道下只暴露在管理界面勾选过的模型；未勾选的模型在 DSH、Claude、Agentary 任何选择器里都**不出现**（隐藏，不是锁定），并且请求本身会被拒，不只是看不见。
6. 模型 id 用 `渠道/模型`（如 `trae/deepseek-v4.1-flash-1214`），沿用现有 8326 通道网关的命名。
7. `/v1/models` 返回结构与现有网关兼容：`id`、`object`、`created`、`owned_by`、`name`、`input`、`reasoning`。
8. 显示名（`name`）**不带**倍率后缀（现状带 `· x0.11`，本次改为不带）。
9. 模型清单手动刷新：在管理界面点"刷新"向上游拉一次并落盘缓存，不做自动定时刷新。

**账号池**

10. 同一渠道的多个账号全部显示。
11. 使用顺序可拖拽排序，语义是**按序降级**：第一个账号 429/过期/槽位占满时再试下一个。
12. 遇到限流（429）换号，并在界面上显示冷却状态（换号 + 冷却可见）。

**为 DSH 与 Claude 提供的对外形态**

13. 对外是一个 OpenAI/Anthropic 兼容的 HTTP 网关：`POST /v1/chat/completions`、`POST /v1/responses`、`POST /v1/messages`、`POST /v1/messages/count_tokens`、`GET /v1/models`，覆盖流式 SSE、工具调用、thinking 块、usage。
14. 内部是"统一 Provider 层 + 协议适配层"：内部统一消息模型（role/content、tool calls、reasoning、images、usage），四个渠道各自适配进内部模型；对外只写一套内部模型 → OpenAI、一套 → Anthropic。渠道差异（登录、刷新、换号、冷却、白名单、槽位）留在 Provider 层。
15. 网关是**本机独立 Rust 进程**，不塞进桌面 App 进程；桌面 App 负责拉起、守护、退出时可选停止。
16. 监听仅 `127.0.0.1`，**固定端口**（建议避开现有端口，如 18832）。
17. 本机网关用 API key 鉴权，DSH 与 Claude 凭此接入。
18. Android 不经过网关：手机只看管理界面（勾选、账号顺序、登录态状态），不转发模型请求。
19. DSH 接入：在 DSH profile 里新增一个 OpenAI 兼容 provider 条目指向本网关，不改现有插件、不接管 8326。
20. Claude 桌面端接入：复用本机现有接入机制，只把 base URL 换成本网关地址；Claude 里展示的是 `/v1/models` 的 `name` 字段，保持结构兼容即可保留分组/标签显示。

**登录态与凭据**

21. 第一次从现有 DSH 插件写到磁盘的文件一次性导入（沿用各插件自己的导出格式），来源：
    - trae / raccoon：`~/.dsh/channel-pack/state.json`（账号与 `credentialRef` 指向的宿主凭据库；以现有实现为准）
    - workbuddy：`~/.dsh/workbuddy-vault/cn`、`~/.dsh/workbuddy-vault/global`
    - codearts：`~/.dsh/.codearts-accounts.json`
22. 之后 Agentary 自己管理：管理界面支持网页登录 + JSON 导入（沿用插件现有导出格式），不再依赖 DSH 插件的文件。
23. 凭据存本机明文 JSON，权限 0600。
24. 白名单、账号顺序等放独立配置文件，路径 `~/.agentary/desktop/gateway.json`（桌面与 Server 均可读）。

**界面**

25. 桌面端（Tauri）新增一页：四渠道模型勾选、账号列表与拖拽排序、登录/JSON 导入、刷新模型清单、冷却状态。
26. Android 端只读查看同内容（勾选状态、账号顺序、登录态）。
27. 两端口径一致，共享同一份配置。

**其他**

28. 不做用量统计/账本，桌面端已有自己的用量记录。

### 待实现（按顺序）

- [x] 新建独立 Rust crate / 二进制（暂名 `aa-gateway`），承载 Provider 层 + 协议层 + 本机 HTTP 服务。
- [x] 内部消息模型与四条渠道 Provider 适配（trae、raccoon、workbuddy、codearts）。
- [x] `/v1/chat/completions`、`/v1/messages`、`/v1/responses`、`/v1/models` 路由与 SSE 流式。
- [x] 账号池：排序、按序降级、429 冷却、槽位占满换号、token 刷新。
- [x] 白名单模型过滤（`/v1/models` 与请求校验双层）。
- [x] 配置读写（网关配置、白名单、账号顺序）+ 0600 凭据读写。
- [x] 一次性迁移脚本（四个渠道的现有文件 → Agentary 凭据）。
- [x] 桌面端管理页 + Android 只读页。
- [x] DSH profile 增加指向本网关的 OpenAI 兼容 provider 条目。
- [x] Claude 桌面端 base URL 切换验证。

### 验证

- 本机启动网关，用 curl/OpenAI SDK 各打一轮 chat、stream、tool call、thinking、图片。
- DSH 里选中网关模型完成一轮对话与工具调用。
- Claude 桌面端完成一轮对话，确认模型分组/显示正常。
- 白名单勾选/取消后 `/v1/models` 与请求校验同步生效。
- 多账号 429 时自动换号、冷却标记可见。
- 桌面端与 Android 管理页读写同一份配置。
- 未执行项：真机跨端回归、线上部署。
