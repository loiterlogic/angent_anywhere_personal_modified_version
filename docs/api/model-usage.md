# 用量与费用 API

> **历史文档说明（2026-12-17 Phase 8）**：Python 参考实现 `server/`、`connector/` 已从仓库删除；
> 下文中的 `server/...`、`connector/...`、`uv run`、`pytest` 等路径与命令仅作历史记录，
> 当前生产实现是 `rust/aa-server`、`rust/aa-connector` 与 `desktop/` 桌面应用（见 PROJECT.md）。

路径以 `/api/v2` 为前缀。所有读取和设置按当前账号隔离，使用 `Authorization: Bearer <用户访问令牌>`。采集器使用同样的请求头传送 Connector 访问令牌至 `/connector/usage`，账号由已配对设备确定。

## 用量事实与采集

`POST /connector/usage` 接收 `{"records":[...]}`，每批 1–250 条，返回 `{"inserted":123}`。成功后才能提交本地扫描游标。记录按账号、工具、来源和 `id` 幂等，`id` 应由桌面工具的原生会话及事件标识确定，文件移动和进程重启后保持稳定。

| 字段 | 值 |
| --- | --- |
| `id` | 来源内稳定标识，1–256 字符 |
| `tool` | `codex`（Codex CLI）、`antigravity`（Antigravity CLI）、`dsh`（DeepSeek Harness）、`raccoon`（商汤小浣熊）、`trae`（Trae IDE） |
| `origin` | `native`（桌面日志）；`ledger`、`splitrail`、`synthetic` 为历史数据，导入接口已移除 |
| `at` | 带偏移的 ISO 8601 时间，比如 `2026-12-09T13:00:00Z` |
| `precision` | `call`（有调用级事实）、`bucket`（时分桶或活动记录）、`day`（日期粒度） |
| `model`, `project`, `sessionId`, `turnId`, `channel`, `group` | 模型、原始工作区绝对路径、原生会话和轮次标识、稳定渠道和分组名称。源数据缺失时为 `null` |
| `inputTokens`, `outputTokens`, `cacheReadTokens`, `cacheWriteTokens`, `reasoningTokens` | 可空非负整数。输入是未命中的输入，缓存读写另列。推理是来源披露的输出子项，用于统计 |
| `replies`, `calls`, `toolCalls`, `fileReads`, `fileEdits`, `shellCommands` | 可空非负整数。`null` 代表来源无法提供相应数值 |
| `credits` | 仅 `trae` 记录使用：该条消息消耗的点数（十进制字符串或数字）。Server 按官方 1 点 = ¥0.025 折算 `costCny`；`trae` 的 token 记录由 harness checkpoint 的 `token_usage` 事件提供，不带 `credits` |

记录不含价格、用户 ID、提示词、命令内容、文件内容或原始响应。历史所附价格不会导入。原生会话和日期重叠时优先取原生记录，其次 DSH 账本，再次 Splitrail，防止同一调用重复累计。判定重叠使用 `Asia/Shanghai` 日期和原生会话标识，独立于报表的显示时区。合成数据独立累计，始终排除在会话排行之外。保存的原始记录仍可对账。

## 报表与明细

`GET /usage/report` 使用以下参数。

- `period` 为 `today`、`7d`、`30d`、`90d`、`all` 或 `custom`，默认为 `7d`。`custom` 同时提供 `fromDate`、`toDate`（`YYYY-MM-DD`，含首尾）。`timeZone` 是有效 IANA 时区，省略时使用账号显示设置。
- `tool`、`model`、`project`、`channel` 和 `group` 可以各自重复。同字段取并集，跨字段取交集。
- `GET /usage/report` 支持 `compact=true`：省略 `hours`、`largestSessions`、`peak` 和 `rankings.projects`，非 `today` 周期再省略 `dayHours` 与 `dayOnly`；桌面端用量页固定使用精简报表，其余客户端不传时保持完整字段。

报表字段包括 `timeZone`、`fromDate`、`toDate`、`totals`、`averageCostCny`、`cacheHitRate`、`days`、`dayTools`、`hours`、`dayHours`、`dayOnly`、`rankings`、`largestSessions`、`options`、`peak`。`dayTools` 按 `date` 与 `tool` 给出与 `days` 同形的按天 × 工具指标条目（含 `date`、`tool` 及全部计数字段、`tokens`、`costCny`），按日期、工具升序排列，同一天各工具指标之和等于 `days` 中该日指标。`dayHours` 按 `date`（`YYYY-MM-DD`）和 `hour`（0–23）给出非按天粒度的用量，供 App 和插件绘制 30 天「每日 × 时段」热力图；按天汇总的历史事实没有小时，不进入 `dayHours`，而是按日期进入 `dayOnly`（条目与 `days` 同形，所以每天的 `days` 等于该日 `dayHours` 与 `dayOnly` 之和）。`totals` 和各分组包含全部计数字段、`tokens` 和 `costCny`。金额以十进制字符串表达。无调用或未知缓存分母时对应比率为 `null`。`days` 使用 `date`，`hours` 使用 `weekday`（周一为 0）和 `hour`。`rankings` 有 `models`、`tools`、`projects` 三个榜，每项带 `key`、`color`（前五名为 0–4，其余为 `null`）；另有 `modelTools`，按 `tool` 与 `model` 组合分组（每项带 `tool`、`model` 及同一套指标，按 token 用量降序），同一模型被多个 Agent 使用时分行列出，客户端据此按 Agent 上色。`largestSessions` 带 `tool`、`sessionId`、`project`。`options` 有 `tools`、`models`、`projects`、`channels`、`groups`，为 `{key, deleted}` 条目数组（`models` 按 token 用量降序）；另有 `toolModels`，为 `{tool: [model, …]}` 的映射（每个 Agent 下的模型同样按 token 用量降序），供客户端在选定 Agent 后只列出该 Agent 用过的模型（与筛选条件无关，始终反映账号全部记录）。思考强度维度已删除：旧版 Connector 上传里残留的 `effort` 字段会被忽略（不存储、不进入报表），不会让整批上传失败；带 `effort=` 的报表请求返回 422。`peak` 提供已配置模型的当前价段和下一次切换信息（`model`、`period`、`nextAt`、`nextPeriod`）。


## 定价、显示与渠道

- `GET /usage/settings` 返回 `{display, prices, channels, groups}`。`prices` 按模型返回 `{model, versions}`，版本含 `id`、`effectiveAt`、`rates` 和 `peak`，按最新在前排序。已有用量但尚未定价的模型版本列表为空。
- 官方刊例价由 Server 内置价目表提供（`server/agent_server/core/usage_pricing.py`）。美元报价按当日 USD/CNY 汇率折算成人民币后写入价格版本，人民币报价直接录入。汇率每个自然日最多取一次并记录在 `model_usage_rates`，变动时只为受影响的模型新建版本，历史记录保持原价。这一过程不经过 API，客户端只会看到多出来的价格版本。
- `PUT /usage/price` 保存 `{model, rates, peak}`。`rates` 为 `input`、`output`、`cacheRead`、`cacheWrite`，以人民币每百万 token 计，默认均为 0。可选 `peak` 为 `{rates, timeZone, windows}`。`windows` 条目有 `weekdays`（0 周一至 6 周日）、`startMinute`（0–1439）、`endMinute`（0–1440），跨午夜的时段归起始日。日期粒度的记录按平价计。首次保存为此前未定价的记录补算一次。之后新产生的事实使用产生时生效的版本，每笔账可追溯。
- 已存储的 `display`、`channels`、`groups` 仍由 `GET /usage/settings` 返回，并继续用于 `GET /usage/report` 的渠道/分组筛选与历史数据；`PUT /usage/display`、`PUT /usage/channel`、`PUT /usage/group` 写入接口已在 2026-12-22 P0 清理中移除。

## 已移除的历史接口

以下一次性接口已在 2026-12-22 P0 清理中移除，历史记录与分组、渠道、价格数据仍保留并可在报表中查询：

- `GET /usage/export`（CSV/JSON 导出）
- `GET /usage/session`（会话级费用明细）
- `POST /usage/import/{format}`（`dsh-ledger`、`splitrail`、`synthetic` 历史快照导入）
- `PUT /usage/display`、`PUT /usage/channel`、`PUT /usage/group`
- `/usage/budget`（预算读写）
