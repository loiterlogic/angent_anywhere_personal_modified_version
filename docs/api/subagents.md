# 子智能体会话

子智能体（subagent / 子代理）对话是父对话的执行细节，**不进入任何会话列表**。App 在父对话内提供「子智能体」入口切换查看；子对话默认只读，DSH 的 continuable 子智能体可以继续对话（见下）。

## 数据来源

- **Antigravity Desktop**：`antigravity-bridge` 的 `list_sessions` 在 `_meta.aa` 里给出 `parentSessionId` 与 `sourceState.reason = "subagent"`。Connector 的 ACP 原生清单把它们转成 `session.meta.upsert` 的 `metadata.subagent = true` 与 `metadata.parentSession = <父原生 id>`。
- **DSH**：插件同步流对父会话发布的子智能体会话带同样的 metadata（只读快照）。
- Adapter / Connector 不需要为旧行做额外迁移：每次原生清单重建时都会带 metadata，Server 按 `(connectorId, runtimeId, externalSessionId)` 匹配并更新已有行。

## Server 行为

`sessions` 表新增：

| 列 | 说明 |
| --- | --- |
| `kind` | `chat`（默认）或 `subagent` |
| `parent_external_session_id` | 父会话的原生 `externalSessionId`，SQL 解析成 AA session id 后放进 `SessionView.parentSessionId` |

- `GET /sessions`、`GET /sessions/list`、项目内会话、Dashboard 快照与只读历史快照的会话列表**一律排除** `kind = "subagent"`。
- 子智能体行不写 `archived`，`kind` 是唯一判据：来源状态为 `archived` 时不会把它归档，批量归档与整设备归档跳过子智能体，对单个子智能体 id 的归档返回 404。迁移 `v2_64` 已把存量行回正。
- `SessionView` 新增 `kind` 与 `parentSessionId`；旧客户可以忽略这两个字段。

## `GET /api/v2/sessions/{sessionId}/subagents`

返回该会话的直接子智能体会话，按创建时间升序：

```json
{
  "subagents": [
    {
      "id": "sess_...",
      "kind": "subagent",
      "parentSessionId": "sess_parent",
      "title": "子代理 · research",
      "status": "idle",
      "sourceAvailability": "available",
      "lastActivityAt": "2026-12-11T14:21:38.597Z"
    }
  ],
  "serverTime": "2026-12-11T14:30:00Z"
}
```

会话不存在或不属于当前账号返回 404。父会话本身不是子智能体时返回空数组。

## 继续对话（DSH continuable）

- DSH 的子智能体目录项带 `mode`，只有 `continuable` 的子智能体能接收后续消息。DSH 插件通过自己的子智能体控制面
  `ctx.subagents.prompt({ requestId, childSessionId, delivery: "queue", content })` 投递，不走会话控制器的 `prompt`（后者拒绝子智能体会话）。
- Server 不新增接口：客户端对子智能体行照常调用 `POST /sessions/{id}/runtime/messages`，与任何会话一样要求 Connector 在线与
  `session.send_message` 能力。插件对 continuable 子智能体上报 `session.send_message` / `session.interrupt` 可用，其余子智能体仍是只读。
- 子智能体运行时的增量（时间线、状态、通知、回合结束）由插件同步流照常推送。
- 插件拒绝时返回 `SUBAGENT_NOT_RESUMABLE`（不支持继续）、`SUBAGENT_UNAUTHORIZED`、`SUBAGENT_BUSY`（暂时无法接收），App 按普通发送失败展示。
- Connector 侧：ACP 原生清单里的子智能体行（`_meta.aa.parentSessionId`）现在会随 `session.meta.upsert` 带上 `metadata.subagent` 与
  `metadata.parentSession`；已绑定的原生行在首次发现父链接时补发一次，之后不再重复。

## 客户端约定

- 列表、收件箱、Now、搜索都不显示 `kind = "subagent"`。
- 会话详情：`kind = "subagent"` 时标题旁显示「父对话」；普通会话常显「子智能体」按钮，进入会话时不发请求，第一次点开抽屉时才加载并显示数量。
- 子智能体会话可查看时间线、文件与用量；只有 Server 报告可发送时才显示输入框，否则显示「子智能体对话 · 只读」。
- 旧 Server 没有 `/subagents` 接口时客户端隐藏入口，不报错。
