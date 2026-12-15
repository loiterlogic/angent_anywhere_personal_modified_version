# 任务卡（Tasks）

任务卡是手机端的「工作单位」：一个任务可以重试多次、关联多个会话，但用户看到的是一条
持续的记录，而不是散落在会话列表里的多个对话。

任务只由 Server 保存元数据，**不改变 Runtime/Connector 协议，也不由 Server 自动创建会话**。
客户端先用现有 `POST /sessions/create-and-start` 创建会话，再调用
`POST /tasks/{taskId}/sessions` 把会话链接回任务；这样运行时准备、模型选择、权限和幂等
语义都继续走原有的 Session 工作流。

## 端点

```http
GET    /api/v2/tasks?state=open|done|archived
POST   /api/v2/tasks
GET    /api/v2/tasks/{taskId}
PATCH  /api/v2/tasks/{taskId}
DELETE /api/v2/tasks/{taskId}
POST   /api/v2/tasks/{taskId}/sessions   {"sessionId":"sess_..."}
```

`state` 可选；不传时返回全部。`PATCH` 至少提供一个字段（`title`、`priority`、`state`）。
链接会话是幂等的：同一个 `sessionId` 重复提交不会产生第二行，也不报错。

## TaskView

```json
{
  "id": "task_xxx",
  "userId": "user",
  "connectorId": "conn_xxx",
  "projectId": "proj_xxx",
  "projectName": "AGC",
  "deviceName": "工作机",
  "runtime": "codex",
  "runtimeId": "codex",
  "title": "AGC Task 6 官方预检",
  "prompt": "执行 v4.1 Task 6 的官方预检……",
  "priority": "normal",
  "state": "open",
  "sessionIds": ["sess_xxx"],
  "createdAt": "2026-12-11T03:00:00.000Z",
  "updatedAt": "2026-12-11T03:00:00.000Z"
}
```

`priority` 为 `normal | high`；`state` 为 `open | done | archived`。任务状态只表达用户
自己的计划状态，会话状态仍以 `SessionView.status` 为准；客户端把两者组合成「等你 /
运行中 / 失败 / 待开始 / 完成」。

## 约束

- `connectorId`、`projectId` 必须属于当前用户，且项目必须属于同一设备。
- 链接的会话必须属于当前用户，并且与任务在同一个 Connector 上。
- 删除任务只删除任务与链接，不删除会话或运行时历史。
- 任务正文上限 20,000 字符，标题上限 200 字符；服务端只做长度和空白校验，不解释正文。

## 迁移

- Alembic `v2_61` 新增 `tasks`、`task_sessions`；`CURRENT_SCHEMA_REVISION=v2_61`，
  `CURRENT_SCHEMA_VERSION=2.61`。
- 旧 Server 会忽略这两张表；回滚不需要删数据。
