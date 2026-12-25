# 会话附件

会话附件从 Android 上传到 Server 文件存储，消息或新会话创建请求只携带
`fileId`（新建会话另有临时 `uploadId`），由 Server 校验并补全元数据，再通过
Connector WebSocket 下发下载引用；Connector 下载并校验完整批次后交给运行时。

## 上传

### 已有会话

`POST /api/v2/sessions/{session_id}/attachments`

- `multipart/form-data`，字段名 `files`，每次 1–6 个文件。
- 单文件上限 25 MiB；Server 边读边写并计算 SHA-256，空文件 422，超限 413。
- 响应：

```json
{
  "attachments": [
    {
      "fileId": "file_xxx",
      "sessionId": "sess_xxx",
      "name": "photo.png",
      "size": 1234,
      "sha256": "…",
      "mediaType": "image/png",
      "createdAt": "2026-…",
      "downloadUrl": "/api/v2/sessions/sess_xxx/attachments/file_xxx",
      "openUrl": "/api/v2/sessions/sess_xxx/attachments/file_xxx/open",
      "thumbnailUrl": "/api/v2/sessions/sess_xxx/attachments/file_xxx/thumb?w=512"
    }
  ],
  "serverTime": "…"
}
```

### 新建会话临时上传

`POST /api/v2/attachment-uploads`

- 面向尚不存在的会话；请求格式与限额同上（1–6 个 `files` 字段，单文件 25 MiB）。
- 响应：

```json
{
  "uploadId": "…",
  "attachments": [
    {
      "uploadId": "…",
      "fileId": "file_xxx",
      "name": "note.txt",
      "mediaType": "text/plain",
      "size": 16,
      "sha256": "…"
    }
  ],
  "serverTime": "…"
}
```

- 临时上传记录保存在 `session_attachment_uploads`，文件位于 Server 文件存储的
  `upload_<uploadId>` 命名空间。上传新草稿时会清理超过 24 小时的临时草稿
  （数据库行与文件）。
- `create-and-start` 收到 `attachments: [{"uploadId": "…", "fileId": "…"}]`
  后校验归属并把文件复制进新会话的文件存储，再继续创建流程。创建失败回滚时
  会清理该会话目录。仍兼容旧的 `contentBase64` 内联附件（会校验大小/SHA-256）。
- `uploadId` 对应文件在 24 小时内可重复用于 create-and-start 重试（例如网络
  超时后客户端重新提交）。
- 已有会话中上传超过 24 小时、且未被任何时间线条目、队列消息、规划/目标状态、
  运行时投影或计划文档引用的文件，由 Server 每小时一次的维护任务（`maintenance`）
  清理；每轮最多删除 200 个，草稿上传命名空间 `upload_*` 仍按自己的 TTL 处理。
  被时间线或队列引用的文件不会删除，也不删除仍在 TTL 内、可能等待发送的文件。

## 发送消息

`POST /api/v2/sessions/{session_id}/runtime/messages`
`POST /api/v2/sessions/{session_id}/runtime/steer`

请求新增可选字段：

```json
{
  "content": "",
  "clientMessageId": "cm_…",
  "queue": "auto",
  "attachments": [{"fileId": "file_xxx"}]
}
```

- `content` 与 `attachments` 至少一项非空；允许仅附件发送。
- 每个 `fileId` 必须是当前会话已上传文件；重复、不存在或超过 10 个返回 422
  （`invalid_attachment` / `attachment_not_found`）。
- 消息幂等指纹包含附件 ID 列表，相同 `clientMessageId` 更换附件会返回
  `idempotency_key_conflict`。
- 忙碌会话使用 `queue=auto|interrupt` 时，`attachments_json` 保存解析后的附件
  元数据，队列快照的 `item.attachments` 会显示；Dispatcher 派发时重新校验文件
  并附带 `attachments` / `timelineAttachments`。队列表项 PATCH 的
  `attachments: [{"fileId": "…"}]` 同样按会话文件解析后保存。
- 转发给 Connector 的字段：

```json
{
  "attachments": [
    {
      "fileId": "file_xxx",
      "name": "note.txt",
      "mediaType": "text/plain",
      "size": 16,
      "sha256": "…",
      "downloadUrl": "/api/v2/connector/sessions/sess_xxx/attachments/file_xxx/content",
      "platformOpenUrl": "/api/v2/sessions/sess_xxx/attachments/file_xxx/open"
    }
  ],
  "timelineAttachments": [
    {"fileId": "file_xxx", "name": "note.txt", "mediaType": "text/plain", "size": 16, "sha256": "…"}
  ]
}
```

## Connector 下载与运行时投递

`GET /api/v2/connector/sessions/{session_id}/attachments/{file_id}/content`

- 仅当前会话所属的 Connector（Bearer connector access token）可读；响应携带
  `x-file-name`、`x-file-sha256`、ETag 与 `Cache-Control: private, max-age=3600`。
- Connector 对每条消息的附件批次先全部下载并校验 `size` / `sha256`
  （`attachment_not_found`、`attachment_mismatch`、`attachments_unsupported`），
  再于本地缓存目录按内容寻址落盘：
  - Raccoon（ACP）与 Codex：图片以 `image` / `localImage` 投递；其他文件以
    `resource_link`（ACP）或本地路径提示（Codex）投递。DSH 当前声明
    `attachments: false`，收到附件会明确拒绝。
  - Codex 在时间线用户消息的 `content.attachments` 中回填 `timelineAttachments`，
    新会话首条消息（仅附件）同样触发首个 turn。
- 缓存目录为 Connector 状态目录下的 `attachments/`，校验失败不会覆盖已有文件。

## Android 上传与 Outbox

- 附件上传使用流式 multipart（分块写入 + 边读边计算 SHA-256），读取过程中
  按 25 MiB 实际字节数截断；声明大小超限会在打开流之前拒绝。
- 同时进行读取/上传的附件限制为 2 个；新建会话在选附件时即上传到
  `attachment-uploads`，发送时仅引用 `uploadId + fileId`，不再 Base64 进 JSON。
- Outbox 待上传附件保存到应用私有文件（`filesDir/outbox-attachments`），payload
  只记录 `localPath`（兼容读取旧行的 `dataBase64`）；重试上传按 multipart 顺序
  回填 `fileId`，不再按文件名匹配。Outbox 终止（成功、永久失败、过期）后删除
  对应本地文件。
- 单次 multipart 上限统一为 6 个文件（Android 选择上限同为 6）。
