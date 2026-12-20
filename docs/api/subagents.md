# 子智能体会话

子智能体（subagent / 子代理）对话是父对话的执行细节，**不进入任何会话列表**。App 在父对话内提供「子智能体」入口切换查看；子对话默认只读，DSH 的 continuable 子智能体可以继续对话（见下）。

## 数据来源

- **DSH**：当前 Connector 本地日志扫描忽略 `origin=subagent`，不发布 DSH 子智能体会话，也不投影子智能体控制面。
- **Antigravity**：原生清单把 `_meta.aa.parentSessionId` 转成 `metadata.subagent` / `metadata.parentSession` 上报（只读快照）；其它适配器当前不投影子代理控制面。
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

- 当前 Connector 不接入 DSH 插件，不再投影 DSH 子智能体控制面：DSH 本地日志扫描忽略 `origin=subagent`，
  这些子对话不出现在会话列表，也无法从 App 继续对话。
- Server 不新增接口：客户端对可列出的子智能体行照常调用 `POST /sessions/{id}/runtime/messages`，与任何会话一样要求 Connector 在线与
  `session.send_message` 能力；旧实现曾对 continuable 子智能体上报 `session.send_message` / `session.interrupt` 可用，其余子智能体仍是只读。
- 原生清单里带 `metadata.subagent` / `metadata.parentSession` 的行（见 Antigravity）随 `session.meta.upsert` 上报；
  已绑定的原生行在首次发现父链接时补发一次，之后不再重复。
- Server 拒绝时返回 `SUBAGENT_NOT_RESUMABLE`（不支持继续）、`SUBAGENT_UNAUTHORIZED`、`SUBAGENT_BUSY`（暂时无法接收），App 按普通发送失败展示。

## 客户端约定

- 列表、收件箱、Now、搜索都不显示 `kind = "subagent"`。
- 会话详情：`kind = "subagent"` 时标题旁显示「父对话」；普通会话常显「子智能体」按钮，进入会话时不发请求，第一次点开抽屉时才加载并显示数量。
- 子智能体会话可查看时间线、文件与用量；只有 Server 报告可发送时才显示输入框，否则显示「子智能体对话 · 只读」。
- 旧 Server 没有 `/subagents` 接口时客户端隐藏入口，不报错。
