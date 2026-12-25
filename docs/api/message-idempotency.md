# 普通消息发送的幂等与超时预算

本文描述 `POST /sessions/{id}/runtime/messages` 与 `POST /sessions/{id}/runtime/steer`
在第五轮之后的行为。**只有携带非空 `clientMessageId` 的请求进入这条幂等路径**；
不带该字段的旧客户端保持原行为（不记录、不去重）。

## 超时预算

三层预算必须依次放大，否则会出现「客户端先放弃、电脑其实已开始执行」：

| 层级 | 预算 | 位置 |
| --- | ---: | --- |
| Connector 运行时就绪确认（Codex `thread/resume` + `turn/start` / `turn/steer`，含 IPC follower 路径） | 45s | `aa-connector/src/runtime/mod.rs` `RUNTIME_WRITE_ACK_TIMEOUT` |
| Server 会话写入 RPC（send / steer / 中断 / 队列派发） | 60s | `aa-server/src/repo/sessions.rs` `SESSION_WRITE_RPC_TIMEOUT` |
| Android HTTP 读超时（send / steer / 中断） | 75s | `SessionsApi.kt` `RUNTIME_WRITE_READ_TIMEOUT_SECONDS` |

45s 只约束「接受/启动确认」，不限制已经开始的回合本身：DSH 的 ACP prompt 与
Antigravity 的轮询仍按各自的 3600s / 1800s 在后台完成。DSH 的 `session/resume`
仍沿用 ACP 客户端的 60s 请求超时（`initialize` 20s 另计）；极慢恢复超过 45s 时
由 Server / Connector 的幂等记录在重试中兜底。

## 幂等键

- 键：`(session_id, clientMessageId)`，加 `method`（`send` / `steer`）区分。
- Server 侧表：`session_message_operations`（迁移 `0010_message_operations.sql`）。
  - `pending`：已领取执行租约（120s）；重复请求返回 409 `message_in_progress`。
  - `accepted`：首次成功响应原文；重复请求原样回放（含 `delivery=queued` 的入队结果）。
  - 请求指纹（方法 + 正文 + `queue`）不同而键相同 → 409 `idempotency_key_conflict`。
- Connector 侧表：`runtime_operations`（状态库 schema 3，`operations/<scope>.sqlite3`）。
  - `accepted` 保留 24h 内回放；`pending` 60s 内阻止重复执行，过期后可被接管。
  - 运行时明确拒绝会删除 pending 记录，允许用户整改后重试同一个键。

## 结果分类

| 结果 | Server 响应 | 记录处理 |
| --- | --- | --- |
| 成功 | 200 | 存为 `accepted`，回放 |
| Connector 明确拒绝 / 连接离线（确定未执行） | 4xx/409 | 删除 pending，可重试 |
| Connector RPC 超时 / `outcome_unknown`（可能已执行） | 504，`queryBeforeRetry: true` | 保留 pending 并立即释放租约 |

客户端看到 504 `outcome_unknown` 时，用**同一个 `clientMessageId`** 重新 POST 即等价于
「查询并重试」：Connector 若已执行则回放既有结果，未执行才会真正开始。因此本轮不新增
独立的查询接口。

## 边界

- 只覆盖普通发送与 Steer。会话创建、审批响应、中断各自使用既有规则（中断已绑定
  `runId` 与过期时间）。
- Server 进程崩溃时未落库的 pending 租约最多 120s 后由新请求接管；Connector 已接受但
  Server 未及记录响应的窗口内，重试由 Connector 的 `runtime_operations` 去重。
