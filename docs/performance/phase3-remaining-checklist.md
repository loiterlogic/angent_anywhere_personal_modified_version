# Phase 3 剩余迁移核对清单

> **历史文档说明（2026-12-17 Phase 8）**：Python 参考实现 `server/`、`connector/` 已从仓库删除；
> 下文中的 `server/...`、`connector/...`、`uv run`、`pytest` 等路径与命令仅作历史记录，
> 当前生产实现是 `rust/aa-server`、`rust/aa-connector` 与 `dsh-plugin/`（见 PROJECT.md）。

> **2026-12-16 最终说明**：本清单为旧基线盘点。其后终端/Shell、邮件/外部 IdP、tokens-anywhere/userinfo、管理员用量与 `UsageRecorder` 已按个人自用直接删除（非迁移），根目录 React 原型也已删除；当前 Python 与 Rust 没有缺失 API 方法，剩余收尾见 `refactor-handoff.md` §2。

> 本清单由审计子代理重新生成，基线 master @ ffbb305 + 后续并发提交（runtime config 校验/脱敏切片）已迁移项请以最新代码为准。

- 核对日期：2026-12-15（Asia/Shanghai）
- 基线：`master @ 9082a9f`（`feat(server): Rust 迁移 Runtime 配置 schema 校验与敏感字段脱敏`）。
- 说明：审计期间仓库被并发推进，HEAD 从 `8cc3f89` 前进到 `9082a9f`（`60afc0d` 规划、`257067d`
  `/admin/service`、`b5c3fd0` agents 410、`9d95d1b` Runtime 能力/目录/命令、`ffbb305` Runtime 启停、
  `9082a9f` Runtime config schema/脱敏）。本文所有“缺失”结论均以 `9082a9f` 的已提交代码为准。
- 方法：用 AST 静态解析 `server/agent_server/api/*.py` 的 `APIRouter` 前缀与全部装饰器（含
  `websocket`），补上 `app.py` 里直接注册的 `/health*`；从 `rust/aa-server/src/lib.rs` 的
  `.route(...)` 提取方法与路径，脚本化求差；再逐个打开 Python handler/service 核对字段与依赖。
- 口径：按 `(HTTP 方法, 路径)` 比较；Rust 用 `get(...)` 注册的 WebSocket 视为覆盖 Python 的
  `websocket` 路由。未执行任何构建或测试。

> 2026-12-15 晚更新：本文正文仍是 `9082a9f` 基线时的盘点。此后已提交的迁移切片
> （`0c21e6a` 之后的用量上报/报表、会话 Runtime 状态/目录/选择、runtime-workflows 会话动作、会话创建、
> OAuth 授权码流程等）不在下方“缺失”表内；以 `git log` 最新代码为准重新运行脚本核对。按最新代码
> 重算：Python 201 方法/路由、Rust 121、仍缺 85（主要剩终端/Shell 19、文件与附件 17、
> runtime-workflows 部分 5、OAuth userinfo + 邮件/外部 IdP 4、用量报表/导入 4、静态登录页与
> Redis 收尾）。其中用量报表三路由与 OAuth userinfo 由正在进行的切片覆盖，提交后会进一步减少。

## 1. 盘点结果

| 项目 | 数量 |
| --- | --- |
| Python 路由（方法+路径） | 204（201 个 router 装饰器，加 `app.py` 的 3 个 `/health*`） |
| Python 路由路径 | 172（其中 7 条 WebSocket） |
| Rust 已注册（方法+路径） | 129 / 106 条路径 |
| **缺失（方法+路径）** | **76（72 HTTP + 4 WS），分布在 68 条路径** |
| 两侧都有的路径 | 105 条；其中 `POST /api/v2/sessions` 是唯一“路径已存在但方法缺失”的项 |
| Rust 独有 | `GET /api/v2/metrics`（Python 没有该路由） |

与文档核对结果：

- `PROJECT.md` 3.0 进展里的“OAuth、Resend 邮件、用量报表/导入与 Connector 用量上报、分享附件下载、
  Runtime 能力校验/自动启动与 config 校验/脱敏子路由、队列 Redis 租约/即时唤醒”仍是缺失项，与代码一致；
  但同一段第 156–159 行又写了 Runtime 能力/目录/命令已迁移，第 163 行仍把“Runtime 能力校验/自动启动”
  列为未迁移，属于同一段的重复/过时表述（见 §8）。
- `refactor-phase6.md` 最末几次切片（规划、`/admin/service`、agents 410、Runtime 控制、Runtime 启停、
  config schema/脱敏）与代码一致；但 2026-12-15 较早切片末尾第 511 行“规划尚未迁移”等备注已过时。
- **“规划”已迁移**（`GET/POST /sessions/{id}/planning`、操作回执、`/plans*`），本文不再列为缺失；
  但 `planning_creations`、规划附件、`runtime-workflows` 仍缺失。
- **“agents 旧目录路由”已迁移**（Rust 返回 410），不再列为缺失。
- **“Runtime 能力/目录/命令”“Runtime 启停”“Runtime config schema 校验/敏感字段脱敏”已迁移**，
  不再列为缺失；`/admin/service` 已迁移。
- 仍补充发现：`GET /api/v2/connectors/{connector_id}/protocol/capabilities` 是 Python 的 **410 占位**
  （非功能路由），不能当成“能力查询”迁移；`/runtime-workflows` 的 12 个方法与 `create-and-start`
  均未迁移，是当前最大控制面缺口。

## 2. 缺失路由清单

列约定：契约变更一列指是否必须先改 `contracts/` 或 `docs/api/`（“否（既有契约）”表示接口已在现有契约/文档中定义，
迁移不需要新增字段）；难度为小/中/大；顺序为建议迁移批次。

### A. 会话创建与运行时会话子路由（5 路由 / 5 方法，最高优先）

| 方法与路径 | Python 文件:函数 | 请求/响应关键字段与校验 | 依赖 | 契约变更 | 难度/顺序 |
| --- | --- | --- | --- | --- | --- |
| POST `/api/v2/sessions` | `sessions.py:create_session` | 体 `SessionCreateRequest`（extra=forbid）：`connectorId`、`projectId`(非空)、`runtime`、`runtimeId?`、`externalSessionId?`、`title?`、`cwd?`、`selections`(0–32)。无 `externalSessionId` → 422 “new sessions must use /sessions/create-and-start”；校验 Connector 归属、项目绑定与 cwd=workspace；`require_running=false`；返回 `{session, connectorResult:null}`，发布 Dashboard 事件 | PostgreSQL sessions/projects/connectors；`with_effective_session_connector_status`；timeline broker | 否（既有 SessionView） | 中 / 1（与 create-and-start 同批） |
| POST `/api/v2/sessions/create-and-start` | `sessions.py:create_and_start_session` → `services/session_run.py:SessionRunService.create_and_start_session` | 体 `SessionCreateAndStartRequest`：`connectorId/projectId/runtime/runtimeId?`、`content`(必填)、`selections`、`planningIntent{operationId}`、`goalIntent{operationId}`、`runtimeOptions`(≤16)、`attachments`(≤10 `InlineAttachmentRef`)、`clientMessageId?`、`title/cwd`；校验 `/goal`、`/plan` 前缀意图与身份一致、项目绑定、runtime 实例 running（`require_running=true`）、Connector 在线、`runtime.attachment` 能力与 MIME 策略、`session.goal` 实时能力；预占 `session_active_runs`、写入 `planning_creations`/`goal_operations`、附件落文件存储；Connector RPC `session.create`（60 s，带 `content/attachments/timelineAttachments/selections/goalIntent/planningIntent/title/cwd/runtimeOptions/clientMessageId`）；失败回滚/标 unknown 并保留会话；返回 `{session, connectorResult, attachments?}`，发布 Dashboard 与 protocol 更新 | Connector RPC `session.create`；文件存储（本地/S3）；DB session_active_runs/planning_creations/goal_operations/goal_event_outbox/usage_events；Redis runtime-state 缓存；timeline broker | 否（`contracts/runtime-workflows/1.1`、`docs/api/planning.md` 已定义） | 大 / 1（与 goal/planning 分支一起） |
| GET `/api/v2/sessions/{session_id}/runtime/catalogs/model` | `sessions.py:session_runtime_model_catalog` | 校验会话归属；`ensure_active_running`（runtime 未启动则先启动）；Connector RPC `runtime.modelCatalog`（`{runtime,runtimeId,limit:200,sessionId}`，30 s）；回包需为对象 `catalog`，否则 502 `invalid_runtime_catalog`；返回 `{catalog: ProtocolModelCatalog, serverTime}` | Connector RPC `runtime.modelCatalog`；DeviceRuntimeService.ensure_active_running（Rust 已有同类实现） | 否 | 中 / 2 |
| GET `/api/v2/sessions/{session_id}/runtime/catalogs/permission` | `sessions.py:session_runtime_permission_catalog` | 同上，转发 `runtime.permissionCatalog`，校验 `ProtocolPermissionCatalog` | 同上 | 否 | 中 / 2 |
| PATCH `/api/v2/sessions/{session_id}/runtime/selections` | `sessions.py:patch_session_selections` → `SessionRunService.update_session_selections` | 体 `{selections: {model?/permission?: str|null}}`（至少 1 项、≤32）；会话归属、Connector 在线；按 `catalog.model`/`catalog.permission` 做实时 `session.capabilities` 能力校验；`ensure_session_runtime_running`；Connector RPC `session.selections.update`（`sessionId/runtime/runtimeId/externalSessionId?/selections`，30 s）；写回 `SessionRuntimeState`、发布 protocol 更新；返回 `{ok, state, connectorResult, serverTime}` | Connector RPC `session.selections.update`、`session.capabilities`；runtime state 缓存（Python 用 Redis）；timeline broker | 否 | 中 / 2（Android `SessionsApi.kt` 现网调用） |

### B. 文件与附件存储/传输（17 路由 / 17 方法）

| 方法与路径 | Python 文件:函数 | 请求/响应关键字段与校验 | 依赖 | 契约变更 | 难度/顺序 |
| --- | --- | --- | --- | --- | --- |
| PUT `/api/v2/connector/fs/transfers/{transfer_id}` | `connector_ingress.py:connector_fs_transfer_upload` | Connector Bearer；query `token`；校验 active connector 与 transfer 归属；流式写入 Relay；返回 `{"status":"accepted"}`；transfer 不存在 404 | Redis `fs-download:{id}`/`:chunks`（多实例中继）；Connector 凭证；流式 body | 是（Connector↔Server 传输协议，见 `docs/api/namespace.md`） | 大 / 3 |
| GET `/api/v2/connector/sessions/{session_id}/attachments/{file_id}/content` | `connector_ingress.py:connector_attachment_content` | Connector Bearer；校验 active connector、会话属于该 Connector；响应头 `X-File-Name`、`X-File-Sha256`、`ETag`（若本地） | 文件存储（本地/S3）；Connector 凭证；附件元数据 | 是（Connector 拉取附件） | 大 / 3 |
| POST `/api/v2/connectors/fs/preview-session` | `connector_files.py:create_connector_fs_preview_session` | 体 `{previewToken}`；校验签名 token（kind `fs_preview_open`，5 min）并**单次消费** `fs_preview_tokens` 行；返回 `{previewAccessToken(15m), expiresAt, connectorId, root, path, serverTime}`；无效/重复 400 | DB `fs_preview_tokens`；签名密钥；新签名 kind `fs_preview_access` | 是（token 语义） | 中 / 4 |
| POST `/api/v2/connectors/fs/preview/readText` | `connector_files.py:connector_fs_preview_read_text` | 体 `{previewAccessToken, maxBytes? 1–4MiB 默认 1MiB}`；校验预览 token、Connector 归属与在线；RPC `fs.readText`（`{sessionId:browse_{cid}, root, path, maxBytes}`，30 s）；返回 `FsReadTextResponse{path,name,size,sha256,encoding,content,truncated,binary,serverTime}` | Connector RPC `fs.readText`；签名 token；在线检查 | 否（`docs/api/namespace.md` 既有） | 中 / 4 |
| POST `/api/v2/connectors/fs/preview/read` | `connector_files.py:connector_fs_preview_read` | 体 `{previewAccessToken}`；校验 token；`prepare_download`（`fs.prepareDownload` + transfer）；返回 `{ok, result:{...transferId,token,downloadUrl 带 previewAccessToken}}` | Connector RPC `fs.prepareDownload`；Redis 传输中继；文件存储读取 | 是（transfer 协议） | 中 / 4 |
| POST `/api/v2/connectors/{connector_id}/fs/list` | `connector_files.py:connector_fs_list` | 体可选 `{root?, path?}`，query `root` 二者取一；`root` 缺失 422；`path` 非字符串 422；Windows 空 path 保留；Connector 归属+在线；RPC `fs.readDir`（30 s）；返回 `RpcResponsePayload{ok,result}` | Connector RPC `fs.readDir`；workspace 路径解析 | 否 | 中 / 4（Android `FilesApi.kt` 现网调用） |
| POST `/api/v2/connectors/{connector_id}/fs/read` | `connector_files.py:connector_fs_read` | 体 `FsReadRequest{path}`，query `root`(非空)；归属+在线；`fs.prepareDownload` 建 transfer；返回 `{ok,result:{transferId,token,downloadUrl}}` | Connector RPC `fs.prepareDownload`；Redis 中继 | 是（transfer 协议） | 中 / 4 |
| POST `/api/v2/connectors/{connector_id}/fs/preview-token` | `connector_files.py:create_connector_fs_preview_token` | 体 `{path}`，query `root`；只要求 Connector 归属（不要求在线）；签发 5 min 打开 token 并写 `fs_preview_tokens`；返回 `{previewToken, expiresAt, serverTime}` | DB `fs_preview_tokens`；签名密钥 | 是（token 语义） | 中 / 4 |
| POST `/api/v2/connectors/{connector_id}/fs/readText` | `connector_files.py:connector_fs_read_text` | 体 `FsReadTextRequest{path, maxBytes 1–4MiB}`，query `root`；归属+在线；RPC `fs.readText`；返回 `FsReadTextResponse` | Connector RPC `fs.readText` | 否 | 中 / 4（Android 调用） |
| POST `/api/v2/connectors/{connector_id}/fs/write` | `connector_files.py:connector_fs_write` | 体 `FsWriteRequest{path, content, encoding:"utf8"|"utf-8", ifMatch? 64 位 sha256}`，query `root`；归属+在线；RPC `fs.writeFile`（`ifMatch` 透传，Connector 侧校验文件哈希） | Connector RPC `fs.writeFile` | 否 | 中 / 4 |
| GET `/api/v2/connectors/{connector_id}/fs/transfers/{transfer_id}` | `connector_files.py:connector_fs_transfer_download` | query `token`、可选 `previewAccessToken`、可选 `Authorization`；校验 transfer 归属与预览 root/path 绑定；用户令牌或预览令牌二选一；发起 `fs.uploadPreparedDownload` 让 Connector PUT 到 `/api/v2/connector/fs/transfers/{id}`；流式响应并带 `Content-Disposition`、`X-File-Name/Sha256/Size` | Connector RPC `fs.uploadPreparedDownload`；Redis 中继队列；流式 HTTP | 是（transfer 上传/下行协议） | 大 / 3 |
| GET `/api/v2/public/shares/{share_id}/attachments/{file_id}` | `shares.py:public_share_attachment` | 公开（无鉴权）；share 不存在 404；`file_id` 不在 `allowedFileIds` 404；本地 blob 校验哈希或读远端；响应头 `Content-Disposition`、`Cache-Control: private,max-age=300` | 文件存储；share 快照表 | 否（`docs/api` 分享语义） | 中 / 4 |
| GET `/api/v2/sessions/local/{session_id}/{file_id}` | `sessions_fs.py:local_file_raw` | query `token`（签名 kind `local_file`，5 min，含 sessionId/fileId）校验失败 401；读本地 blob 并校验哈希；`FileResponse`（Range/ETag/Cache） | 文件存储（仅本地后端）；签名密钥 | 是（本地签名 URL） | 中 / 4 |
| POST `/api/v2/sessions/{session_id}/attachments` | `sessions_fs.py:create_attachments` | multipart `files`（1–5 个；单文件 ≤25 MiB；空文件 422、超 5 个 422、超大 413）；会话归属；`save_user_upload_stream` 逐块落盘；返回 `{attachments:[UploadedAttachment{fileId,sessionId,name,size,sha256,mediaType,createdAt,downloadUrl,openUrl,thumbnailUrl}], serverTime}`；后台预热缩略图 | 文件存储（本地/S3）；multipart 流；缩略图（Pillow）；签名 URL | 是（上传响应/URL 契约） | 大 / 3（Android 上传现网调用） |
| GET `/api/v2/sessions/{session_id}/attachments/{file_id}` | `sessions_fs.py:attachment_download` | 会话归属；读 blob 并校验完整性；返回 `FsDownloadResponse{fileId,sessionId,path,name,size,sha256,contentBase64,createdAt,serverTime}` | 文件存储 | 否 | 中 / 4 |
| GET `/api/v2/sessions/{session_id}/attachments/{file_id}/open` | `sessions_fs.py:attachment_open` | 认证可用 `Authorization` 或 query `token`（用户访问令牌）；本地 blob 直接返回（ETag/Content-Disposition），远端返回 302 到后端签名 URL | 文件存储；用户/本地签名令牌 | 否 | 中 / 4 |
| GET `/api/v2/sessions/{session_id}/attachments/{file_id}/thumb` | `sessions_fs.py:attachment_thumbnail` | 认证同上；`w` 吸附 256/512/1024；仅本地 blob；Pillow 生成 WebP 并缓存；不可用/不支持 404；`ETag`、`Cache-Control: immutable`、`X-Thumbnail-Width` | 文件存储（本地）；Pillow；缩略图缓存 | 否 | 中 / 4 |

### C. 终端与 Shell（19 路由 / 25 方法）

| 方法与路径 | Python 文件:函数 | 请求/响应关键字段与校验 | 依赖 | 契约变更 | 难度/顺序 |
| --- | --- | --- | --- | --- | --- |
| WS `/api/v2/connector/terminals/{terminal_id}/relay` | `connector_ingress.py:connector_terminal_relay_ws` | Connector 侧 WS；query `token`=终端 relay token（否则 1008）；终端必须已注册；发 `start`（mode/terminalId/sessionId/root/cwd/shell/command/args/profile/cols/rows/env/persistent）；随后收 `ready/output/replay/exit/error/response`；`attach` 模式经 `terminal_stream_hub` 广播 | Redis TerminalBroker 全量状态（`terminal:*`、`terminal-relay:*`、`terminal-session:*`、`terminal-connector:*`、`terminal-browser:*`、scrollback）+ 多个 Pub/Sub 频道 | 是（`docs/api/realtime.md` 已写 WS 协议） | 大 / 5（Connector 现网依赖） |
| POST `/api/v2/connectors/{connector_id}/shell/exec` | `connector_shell.py:connector_shell_exec` | 体 `ShellExecRequest{command(非空), cwd?, timeoutMs 1..300000}`；query `root` 必填；归属+在线；路径解析；RPC `shell.exec`（`sessionId:browse_{cid},root,cwd,command,timeoutMs`，超时 `min(timeout/1000+5,310)`）；返回 `{ok, result}` | Connector RPC `shell.exec`；workspace 解析 | 否 | 中 / 6（候选降级/删除） |
| POST `/api/v2/connectors/{connector_id}/shell/tasks` | `connector_shell.py:connector_shell_task_start` | 体同上；创建 ShellTask（`sht_`），RPC `shell.task.start`（`taskId/sessionId/root/cwd/command/timeoutMs`，10 s）；失败 `shell.task.cancel` 并 abandon；返回 `ShellTaskStartResponse{taskId,sessionId,command,cwd,timeoutMs,status,result,error,serverTime}` | Connector RPC `shell.task.start/cancel`；ShellTaskManager（Redis `shell-task:{id}` + 频道 `shell-task:{id}`）；ShellTask 完成由 Connector 通知 `shell.task.completed` 驱动 | 是（shell task 通知） | 中 / 6 |
| GET `/api/v2/connectors/{connector_id}/shell/tasks/{task_id}/wait` | `connector_shell.py:connector_shell_task_wait` | query `timeoutMs`（默认 120000，1..300000）；归属；等待 Redis/内存任务完成；任务不存在 404；超时 408 并 `shell.task.cancel`；返回 `ShellTaskWaitResponse` | ShellTaskManager + Redis Pub/Sub；Connector RPC `shell.task.cancel` | 否 | 中 / 6 |
| GET,POST `/api/v2/connectors/{connector_id}/terminals` | `connector_terminal.py:connector_terminal_list/connector_terminal_create` | GET：归属校验，返回 `{terminals, serverTime}`；POST：query `root` 必填，体 `TerminalCreateRequest{cwd?,shell?,command?,args≤100,profile?,cols 80..500,rows 24..200,label≤64,ephemeralGroupId?,persistent?,env?}`，清理陈旧 user 终端、生成 `trm_`，RPC `terminal.relay.connect`（`terminalId/sessionId:browse_{cid}/token`，15 s）等 relay 连接，返回 `{terminal,serverTime}` | Redis TerminalBroker；Connector RPC `terminal.relay.connect`；relay WS | 是（终端 relay） | 大 / 5 |
| GET,POST `/api/v2/connectors/{connector_id}/terminals-v2` | `connector_terminal.py:connector_terminal_list_v2/connector_terminal_create_v2` | GET：在线校验；RPC `terminal.list`（`{sessionId:browse_{cid}}`，10 s）；按 DB `connector_terminal_roots` 补 root/cwd 并 prune；POST：`root` 必填，生成 `trm_`，RPC `terminal.create`（完整参数 + `outputTransport:"relay"`，15 s），写 `connector_terminal_roots`，规范化视图；两者返回 `RpcResponsePayload` | Connector RPC `terminal.list/terminal.create`；DB `connector_terminal_roots`；relay | 是（v2 终端协议） | 大 / 5 |
| PATCH,DELETE `/api/v2/connectors/{connector_id}/terminals-v2/{terminal_id}` | `connector_terminal.py:connector_terminal_rename_v2/connector_terminal_close_v2` | PATCH 体 `{label 1..64}`，RPC `terminal.rename`（10 s），补 root/cwd；DELETE RPC `terminal.close`（10 s）并清 broker/root 记录；归属+在线；返回 `RpcResponsePayload` | Connector RPC `terminal.rename/terminal.close`；DB roots；broker 清理 | 否 | 中 / 5 |
| PATCH `/api/v2/connectors/{connector_id}/terminals-v2/{terminal_id}/persistence` | `connector_terminal.py:connector_terminal_set_persistence_v2` | 体 `{persistent}`；RPC `terminal.setPersistent`（10 s）；`terminal_not_found` 时删除 root 记录并 404；返回规范化视图 | Connector RPC `terminal.setPersistent`；DB roots | 否 | 中 / 5 |
| POST `/api/v2/connectors/{connector_id}/terminals-v2/{terminal_id}/resize` | `connector_terminal.py:connector_terminal_resize_v2` | 体 `{cols 1..500, rows 1..200}`；`TerminalRelayService` 确保 relay（`terminal.relay.connect`，`mode:attach`，15 s）；经 relay 发 `{type:"resize"}`；返回 `RpcResponsePayload` | Relay（WS）+ Connector RPC `terminal.relay.connect`；TerminalBroker | 是（relay 帧） | 大 / 5 |
| POST `/api/v2/connectors/{connector_id}/terminals-v2/{terminal_id}/write` | `connector_terminal.py:connector_terminal_write_v2` | 体 `{dataBase64}`（缺失/非字符串 422）；经 relay 发 `{type:"input",data}`；返回 `RpcResponsePayload` | Relay；TerminalBroker | 是（relay 帧） | 大 / 5 |
| GET `/api/v2/connectors/{connector_id}/terminals-v2/{terminal_id}/snapshot` | `connector_terminal.py:connector_terminal_snapshot_v2` | 经 relay 请求 `{type:"snapshot", fromSeq?}`；返回 `RpcResponsePayload`（含 terminal/dataBase64/seq） | Relay；TerminalBroker | 是（relay 帧） | 大 / 5 |
| WS `/api/v2/connectors/{connector_id}/terminals-v2/{terminal_id}/stream` | `connector_terminal.py:connector_terminal_stream_v2` | 鉴权 query `token` 或 Bearer（4401）；Connector 归属（4404）；先经 relay 取 snapshot 并重放 `replay`，`exit` 终端发送退出；客户端 `input/resize/ping` 转发；经 `terminal_stream_hub` 跨实例广播 | Relay + `terminal-stream:{connector_id}` 频道；TerminalBroker；hub | 是（v2 终端流协议） | 大 / 5 |
| DELETE,PATCH `/api/v2/connectors/{connector_id}/terminals/{terminal_id}` | `connector_terminal.py:connector_terminal_close/connector_terminal_rename` | 归属校验（DELETE 要求在线）；broker 查终端并按 `session_id=browse_{cid}` 匹配，否则 404；PATCH 仅改 broker label；DELETE 调 `terminal.close`（忽略失败）并移除；返回 `{terminal,serverTime}` | Redis TerminalBroker | 否 | 中 / 5（旧协议） |
| POST `/api/v2/connectors/{connector_id}/terminals/{terminal_id}/resize` | `connector_terminal.py:connector_terminal_resize` | 归属+在线；broker 查终端；RPC `terminal.resize`（10 s）；`closed:true` 则移除并 404；更新 broker 尺寸；返回 `{terminal,serverTime}` | Connector RPC `terminal.resize`；TerminalBroker | 否 | 中 / 5（旧协议） |
| WS `/api/v2/connectors/{connector_id}/terminals/{terminal_id}/stream` | `connector_terminal.py:connector_terminal_stream` | 鉴权同 v2；归属（4404）；broker `attach_client` 并从 `fromSeq` 重放；`input/resize/ping` 转发到 Connector；断开且无客户端时关闭 user 终端 | TerminalBroker + relay + 频道 | 是（旧 WS 协议） | 大 / 5（旧协议） |
| GET,POST `/api/v2/sessions/{session_id}/terminals` | `sessions_terminal.py:terminal_list/terminal_create` | 会话归属；`local_rpc_session` 要求 Connector 在线且会话有 cwd；POST 体 `TerminalCreateRequest`（同上）+ 清理陈旧 ephemeral 组，RPC `terminal.create`（`terminalId/sessionId/root/cwd/...`，15 s），broker 绑定当前连接；返回 `{terminal,serverTime}` / `{terminals,serverTime}` | Connector RPC `terminal.create/terminal.relay.connect`；TerminalBroker；DB 会话 | 是（终端会话协议） | 大 / 5（Android 终端功能已删，候选不迁） |
| DELETE,PATCH `/api/v2/sessions/{session_id}/terminals/{terminal_id}` | `sessions_terminal.py:terminal_close/terminal_rename` | 会话归属；broker 查终端并校验 `term.session_id`；PATCH 改 label；DELETE 调 `terminal.close`（10 s，失败仅告警）并移除；返回 `{terminal,serverTime}` | Connector RPC `terminal.close`；TerminalBroker | 否 | 中 / 5 |
| POST `/api/v2/sessions/{session_id}/terminals/{terminal_id}/resize` | `sessions_terminal.py:terminal_resize` | 体 `{cols,rows}`；`local_rpc_session`（离线 409）；RPC `terminal.resize`；`closed:true` 则移除并 404；返回 `{terminal,serverTime}` | Connector RPC `terminal.resize`；TerminalBroker | 否 | 中 / 5 |
| WS `/api/v2/sessions/{session_id}/terminals/{terminal_id}/stream` | `sessions_terminal.py:terminal_stream` | query `token`/Bearer；会话归属（4401/4404）；终端属于会话；`attach_client(fromSeq)`；`input` → `terminal.write` RPC，`resize` → `terminal.resize`，`ping`→`pong`；断开且无客户端关闭 user 终端 | Connector RPC `terminal.write/resize`；TerminalBroker；relay 频道 | 是（旧会话 WS） | 大 / 5（Android 终端已删，候选不迁） |

### D. OAuth 与邮件（8 路由 / 9 方法）

| 方法与路径 | Python 文件:函数 | 请求/响应关键字段与校验 | 依赖 | 契约变更 | 难度/顺序 |
| --- | --- | --- | --- | --- | --- |
| GET `/api/v2/.well-known/oauth-authorization-server` | `oauth.py:oauth_metadata` | 无鉴权；按请求源/代理头返回 `issuer`、`authorization_endpoint`、`token_endpoint`、`response_types_supported:["code"]`、`grant_types_supported:["authorization_code"]`、`code_challenge_methods_supported:["S256"]` | 无（仅 origin 解析）；`AGENT_SERVER_PUBLIC_ORIGIN` | 否 | 小 / 6 |
| GET `/api/v2/oauth/authorize` | `oauth.py:oauth_authorize` | query `response_type=code`、`client_id`、`redirect_uri`、`code_challenge`（43 位 base64url/`S256`）、`code_challenge_method`、`scope`、`state≤512`；第一方客户端（mobile/desktop/dsh-plugin）与 `tokens-anywhere`（env 配置）；机密客户端跳 `/#/tokens-anywhere-oauth?...` 同意页，公开客户端用 Bearer 用户令牌直接签发 code 并 302；校验失败 404/503/422 | 第一方客户端注册表 `core/oauth_clients.py`；DB `oauth_clients`/`oauth_accounts`/`oauth_authorization_codes`；用户令牌 | 是（现有 OAuth 文档已有） | 中 / 6（Android 扫码登录与插件登录页依赖） |
| POST `/api/v2/oauth/authorize` | `oauth.py:oauth_authorize_json` | Bearer 用户；JSON `{approved?, response_type, client_id, redirect_uri, code_challenge, code_challenge_method, scope, state}`；`approved=false` 时回调 `error=access_denied`；成功返回 `{redirectUrl, serverTime}`；422 校验 | 用户令牌；OAuth 表；PKCE | 否 | 中 / 6（登录页 `web/index.html` 现网调用） |
| POST `/api/v2/oauth/token` | `oauth.py:oauth_token` | form `grant_type=authorization_code`、`code`、`client_id`、`redirect_uri`、`code_verifier`(43–128 正则)、`client_secret?`；机密客户端常量时间比较 secret，PKCE 校验、redirect 精确匹配；消费授权码；机密客户端发 5 min 资料令牌（HMAC claims `client_id/client_key/grant/scope`），公开客户端发用户访问令牌；返回 `{access_token, token_type:"Bearer", expires_in, scope, refresh_token:null}`；错误 400/401/403/422 | DB 授权码/账号；OAuth 客户端配置；签名密钥 | 否 | 中 / 6（Android `Auth.kt` 现网调用） |
| GET `/api/v2/oauth/userinfo` | `oauth.py:oauth_userinfo` | Bearer 资料令牌（`oauth_userinfo`，5 min，`client_id=tokens-anywhere`）；校验 `client_key`、scope（必须含 `profile`，子集 `profile/email`）、授权记录与 `user_id`；返回 `{userid, name, email, email_verified, avatar}`；失败 401 + `WWW-Authenticate` | 用户资料；OAuth 客户端配置 | 否 | 中 / 6（第三方 tokens-anywhere） |
| GET `/api/v2/auth/oauth/start` | `auth.py:oauth_start` | query `returnTo?`；读 `instance_settings.oauth_provider` 配置；`build_authorize_url` 拼回调 `/api/v2/auth/oauth/callback`；配置无效 404；返回 `{authorizeUrl, serverTime}` | 外部 OAuth 提供方（authorize/token/userinfo URL + client_id/secret）；`instance_settings` | 是（OAuth provider 设置字段） | 中 / 6 |
| GET `/api/v2/auth/oauth/callback` | `auth.py:oauth_callback` | query `code/state/error`；用 provider 换 identity（HTTP 外部）；按 `oauth_accounts(subject)` 或邮箱查用户；302 到前端并带 `oauth_status`（authenticated/needs_password/needs_registration）、`oauth_pending`（签名 10 min）、`oauth_email/display_name` 或 `oauth_error` | 外部 OAuth 提供方 HTTP；DB oauth_accounts/users；签名密钥 | 是（登录回跳参数） | 大 / 6 |
| POST `/api/v2/auth/oauth/finalize` | `auth.py:oauth_finalize` | 体 `OAuthFinalizeRequest{pendingToken, email?, displayName?, code?, password?, passwordVerifier?, passwordSalt?, setPassword?}`；校验 pending token（10 min）；已绑定直接登录；否则按邮箱绑定（校验密码）或新建用户（遵守 `oauth_registration_open`、邮箱验证码；失败回滚）；返回 `{auth: AuthResponse, serverTime}` | DB 用户/验证码/oauth_accounts；`oauth_registration_open`；邮件设置 | 是（OAuth 登录落地契约） | 大 / 6 |
| POST `/api/v2/auth/email-code` | `auth.py:send_email_code` | 体 `EmailCodeRequest{email≤320, purpose register|bind|reset, setupToken?, pendingToken?}`；`bind` 需登录（401）；`register` 需注册开放/管理员/oauth 注册开放/bootstrap setup token，否则 403；`reset` 需 passwordResetEnabled，否则 409；邮件未启用 409；规范化邮箱、查重；DB 签发 6 位码（`email_verification_codes` + `email_verification_limits`，同一邮箱每小时 >10 次 429 `Retry-After:60`）；Resend POST `https://api.resend.com/emails` 发送；失败 502 并作废码；返回 `{expiresIn:600, retryAfter:60, serverTime}` | 外部 **Resend**（`instance_settings.email_verification` 的 apiKey/fromAddress）；DB 验证码/限流；`PATCH /admin/settings` 的 email/oauth 写入尚未迁移 | 是（邮件配置/验证码契约） | 大 / 6（Android `Auth.kt:164` 现网调用） |

### E. 用量（7 路由 / 7 方法）

| 方法与路径 | Python 文件:函数 | 请求/响应关键字段与校验 | 依赖 | 契约变更 | 难度/顺序 |
| --- | --- | --- | --- | --- | --- |
| POST `/api/v2/connector/usage` | `model_usage.py:ingest_usage` | Connector Bearer；要求 `Content-Type: application/json`（否则 415）、请求体 ≤2 MiB（413，流式读）、`UsageIngest.records` 1–250 条；记录字段校验（tool/origin/id/at/precision/tokens 等，`effort` 忽略）；按 `(user,tool,source,id)` 幂等写入；账号不可用 403、设备撤销 401；返回 `{inserted}` | DB `usage_events` 及小时汇总表；Connector 凭证；记录 schema | 否（`docs/api/model-usage.md`） | 大 / 4 |
| POST `/api/v2/usage/import/{format}` | `model_usage.py:import_usage` | 用户 Bearer；`format` 为 `dsh-ledger|splitrail|synthetic`；query `timeZone`（≤100，默认 Asia/Shanghai，需有效 IANA 时区否则 422）；JSON 体 ≤32 MiB，拒绝非有限数；`parse_import` 校验并转换为 facts，事务写入（同文件重复导入不重复计数，historical=true）；返回 `{inserted, records, notices}` | `services/model_usage_import.py` 规则；DB usage 事实表；时区数据 | 否（文档已写） | 大 / 4 |
| GET `/api/v2/usage/report` | `model_usage_reports.py:get_usage_report` | 用户 Bearer；query：`period`=today/7d/30d/90d/all/custom（默认 7d）、`fromDate/toDate`（仅 custom，否则 422）、`timeZone`（有效 IANA，缺省取账号 display）、可重复 `tool/model/project/channel/group`（各自上限）；按价格版本、峰值时段、时区聚合；返回 `ModelUsageReport`（totals/days/hours/dayHours/dayOnly/rankings/largestSessions/options/peak/timeZone/fromDate/toDate 等） | DB usage_events/usage_facts、价格版本/汇率、display 设置；时区数据库；**要求数值/舍入/时区全等** | 否（`docs/api/model-usage.md` 详细定义） | 大 / 4（Android `UsageApi.kt` 现网调用） |
| GET `/api/v2/usage/session` | `model_usage_reports.py:get_usage_session` | query 必须恰好 1 个 `tool` 与 `sessionId`（key）；返回会话 `ModelUsageSession`（totals/cacheHitRate/含 turnId 的 turns） | DB usage facts/价格 | 否 | 中 / 4 |
| GET `/api/v2/usage/export` | `model_usage_reports.py:export_usage` | 参数同 report 加 `format=summary-csv|calls-csv|json`；`summary-csv` 返回带表头日汇总 CSV；其余分块导出（64 KiB 批次、SpooledTemporaryFile 1 MiB 溢写、流式响应）；CSV 对以 `= + - @`（含全角）开头的字符串前置 `'` 防注入；JSON 含 `report`+`records`；文件名 `usage-summary.csv` 等 | 同 report；流式响应与溢出写盘 | 否 | 大 / 4 |
| GET `/api/v2/admin/usage/report` | `admin_usage.py:get_usage_report` | 管理员；query `from/to`（YYYY-MM-DD，缺省 to=今天 in tz、from=to-29）、`tz`（IANA，默认 UTC）；校验 from≤to、跨度 ≤366 天，否则 422；返回 `UsageReportResponse`（`range/summary/daily/hourOfDay/users/runtimes/devices/quality/serverTime`） | DB `usage_events`/`usage_hourly_*`/`usage_inventory_*`；时区；**依赖 UsageRecorder 持续写事件** | 否（`docs/api/admin-usage.md`） | 大 / 4 |
| GET `/api/v2/admin/usage/live` | `admin_usage.py:get_usage_live` | 管理员；返回 `{onlineConnectors, totalConnectors, runningTurns, activeUsers15m, serverTime}`；在线 Connector 来自 presence，`runningTurns` 来自 `session_active_runs`，`activeUsers15m` 来自 `usage_events` 近 15 分钟 | Connector 在线状态（Rust `connectors` registry 内存，无跨进程）；DB `session_active_runs`、`usage_events` | 否 | 中 / 4 |

### F. runtime-workflows（11 路由 / 12 方法）

公共语义：`runtime_workflows.py:invoke` 把 `KeyError`→404、`ValueError/WorkflowError`→其 `status`（默认 409）且 `detail={code,message}`、`DeviceRuntimeError`→其码、`ConnectorOffline/ConnectorRpcError/TimeoutError`→503 `{code,message,queryBeforeRetry:true}`；
`RuntimeWorkflowService._call` 每次先 `runtimes.get_runtime`，RPC 参数固定带 `runtime`、`runtimeId`，20 s。

| 方法与路径 | Python 文件:函数 | 请求/响应关键字段与校验 | 依赖 | 契约变更 | 难度/顺序 |
| --- | --- | --- | --- | --- | --- |
| POST `/api/v2/runtime-workflows/preparations`（202） | `runtime_workflows.py:prepare` → `services/runtime_workflows.py:prepare` | 体 `PrepareWorkspaceRequest{connectorId, runtimeId, projectId, clientPreparationId}`（extra=forbid、各 ≤160）；runtime 必须 running；`runtime.capabilities` 需 `runtime.workspace.prepare` supported/available/allowed（否则 422 `workflow_unsupported`）；项目须属于该 Connector（422 `project_workspace_mismatch`）；ID=`prep_`+fingerprint；写 `runtime_workflows(kind=preparation)`；调 `workspace.prepare`；返回 `WorkflowView{protocolVersion,id,kind,connectorId,runtimeId,projectId,sessionId?,state}` | DB `runtime_workflows`；Connector RPC `runtime.capabilities`、`workspace.prepare`；runtime 实例/项目归属 | 否（`contracts/runtime-workflows/1.1` 已定义） | 大 / 5 |
| POST `/api/v2/runtime-workflows/creations`（202） | `runtime_workflows.py:begin` → `begin` | 体 `BeginCreationRequest{preparationId, createOperationId, expectedRevision, catalogRevision, selections{model,permission}, configuration?, planningIntent?, clientMessageId, content≤1e6, attachments≤10, title?}`；校验附件总大小 ≤32 MiB（422 `invalid_attachment/attachments_too_large`）；必须已有 preparation；带 `planningIntent` 时需 `session.planning` 能力且 `metadata.preparedCreation=true`，否则写入 `rejected` 预约结果；写 `runtime_workflows(kind=creation)`；调 `workspace.preparation.reserve` + `session.creation.begin`；返回 `WorkflowView` | DB `runtime_workflows`、附件解析（复用 session_run `_decode_inline_attachment`，依赖文件存储语义）；RPC `workspace.preparation.reserve`、`session.creation.begin`、`runtime.capabilities` | 否（同上） | 大 / 5 |
| GET `/api/v2/runtime-workflows/{kind}/{identifier}` | `runtime_workflows.py:get` → `get` | `kind`∈{preparation,creation}；查 `runtime_workflows` 归属；未决则 `workspace.preparation.get` / `session.creation.get`；未找到 404；返回 `WorkflowView`（含 state） | DB `runtime_workflows`；RPC `workspace.preparation.get`、`session.creation.get` | 否 | 中 / 5 |
| POST `/api/v2/runtime-workflows/{kind}/{identifier}/responses` | `runtime_workflows.py:respond` → `respond` | 体 `WorkflowInteractionResponse{interactionId, requestRevision≥0, ownerGeneration, responseOperationId, actionId, input?}`；已拒绝预约→409 `not_pending`；转发 `workspace.preparation.respond` 或 `session.creation.respond`（`preparationId`/`createOperationId` + payload，exclude_none）；返回 runtime 回包 | DB workflow；RPC `workspace.preparation.respond`、`session.creation.respond`；能力校验 | 否 | 中 / 5 |
| POST `/api/v2/runtime-workflows/{kind}/{identifier}/cancel` | `runtime_workflows.py:cancel` → `cancel` | 体 `CancelRequest{operationId 1..160}`；已拒绝预约直接返回视图；`workspace.preparation.cancel` 或 `session.creation.cancel`（`cancelOperationId`）；保存结果；返回 `WorkflowView` | DB workflow；RPC `workspace.preparation.cancel`、`session.creation.cancel` | 否 | 中 / 5 |
| GET,POST `/api/v2/runtime-workflows/sessions/{session_id}/configuration` | `runtime_workflows.py:get_configuration/update_configuration` | GET：`session_action(session.configuration.get)` → 需实时的 `session.capabilities` 中含 `session.configuration.read`；POST 体 `UpdateAgentConfigurationRequest{expectedRevision, operationId≤160, values: {str: str|bool} ≤128}` → 需 `session.configuration.update`；均转发同名 RPC（`sessionId` + values），20 s | Connector RPC `session.capabilities`、`session.configuration.get/update`；会话归属 | 否 | 中 / 5（Android `RuntimeWorkflowApi.kt` 现网调用） |
| GET `/api/v2/runtime-workflows/sessions/{session_id}/tree` | `runtime_workflows.py:session_tree` | query `cursor?`；`session_action("session.tree", {limit:500, cursor?})`，需 `session.execution_position.read` 能力；转发 `session.tree`；返回 runtime 对象 | RPC `session.capabilities`、`session.tree` | 否 | 中 / 5 |
| POST `/api/v2/runtime-workflows/sessions/{session_id}/position` | `runtime_workflows.py:select_position` | 体 `PositionSelectionRequest{fileEntriesDigest, sourceEpoch, positionRevision, leafId?}`；需 `session.execution_position.select`；转发 `session.position.select` | RPC `session.capabilities`、`session.position.select` | 否 | 中 / 5 |
| POST `/api/v2/runtime-workflows/sessions/{session_id}/close` | `runtime_workflows.py:close_session` | 体 `CloseRuntimeSessionRequest{ownerGeneration, closeOperationId}`；需 `session.close`（`available` 或该 method 允许 unavailable）；转发 `session.close` | RPC `session.capabilities`、`session.close` | 否 | 中 / 5 |
| POST `/api/v2/runtime-workflows/sessions/{session_id}/operations`（202） | `runtime_workflows.py:agent_operation` | 体 `AgentOperationRequest{operation: authentication.status|resources.get|resources.reload|queue.get|queue.clear|message.follow_up|session.rename|session.fork|directories.add|tools.set, operationId, expectedGeneration, values≤128}`；映射到对应能力（`session.authentication.read`…`session.tools.update`）；转发 `session.agent.operate` | RPC `session.capabilities`、`session.agent.operate` | 否 | 中 / 5（Android 调用） |
| POST `/api/v2/runtime-workflows/sessions/{session_id}/recover`（202） | `runtime_workflows.py:recover_session` | 体 `RecoverRuntimeSessionRequest{operationId, expectedGeneration, cliExited: bool, sourceRevision?}`（extra=forbid）；需 `session.recover` 能力（available 可不要求）；转发 `session.recover` | RPC `session.capabilities`、`session.recover` | 否 | 中 / 5（Android 调用） |

### G. 已移除路由的 410 占位（1 路由 / 1 方法）

| 方法与路径 | Python 文件:函数 | 请求/响应关键字段与校验 | 依赖 | 契约变更 | 难度/顺序 |
| --- | --- | --- | --- | --- | --- |
| GET `/api/v2/connectors/{connector_id}/protocol/capabilities` | `connectors.py:get_connector_protocol_capabilities` | 用户 Bearer；校验 Connector 归属（否则 404）；**始终 410** `{code:"connector_protocol_capabilities_route_removed", message, use:"/connectors/{connectorId}/runtimes/{runtimeId}/capabilities"}`，不启动 runtime、不发 RPC | 无 RPC；仅 DB Connector 归属 | 否 | 小 / 6（可按 Python 注册 410，或确认旧客户端淘汰后连同 Python 路由一起删） |

## 3. 非路由依赖（Python 模块只提供服务，没有路由）

| 模块 | 内容 | 迁移时归入 |
| --- | --- | --- |
| `api/connector_common.py` | `require_owned_connector` / `require_owned_online_connector`（404/409）、`connector_scope_id=browse_{id}`、Connector 错误→409/502/504 映射 | 所有 Connector 路由共用的鉴权/错误映射（Rust 需补齐语义） |
| `api/error_handlers.py` | `ConnectorServiceError`→409/504/502/500；`WorkspaceServiceError`→404/409 | 异常到 HTTP 的统一映射 |
| `api/server_push_websocket.py` | 服务端推送 WS 的取消/关闭工具 | 实时路由基础设施 |
| `services/attachments.py`、`services/thumbnails.py`、`infra/files/{base,local,s3}.py` | 附件 blob 读写、完整性校验、签名本地 URL、WebP 缩略图（Pillow）、本地/S3 后端（`AGENT_SERVER_FILES_BACKEND`、`AGENT_SERVER_FILES_LOCAL_ROOT`） | 新 Rust 文件存储层；附件/分享/上传路由依赖 |
| `services/workspace.py` | `request_connector`（Offline→409、RPC→502、Timeout→504）、`request_connector_bound`、`resolve_workspace_path`（Windows/绝对路径校验）、`local_rpc_session` | fs/shell/terminal 路由的公共路径解析与 RPC 封装 |
| `services/connector_files.py`、`infra/fs_downloads.py` | `fs.prepareDownload`/`fs.uploadPreparedDownload` 封装；Redis transfer 中继（`fs-download:{id}` 元数据 + `:chunks` 列表、BLPOP、30 s 租约/TTL、`_ERROR_MESSAGE`） | fs 路由依赖；多实例/单进程二选一实现 |
| `infra/terminal_broker.py`、`infra/terminal_stream_hub.py`、`services/terminal.py`、`services/terminal_relay.py` | 终端注册/scrollback/事件 Pub/Sub、relay 租赁（30 s 续租 10 s）、跨实例广播、终端生命周期与 relay 帧 | 终端与 shell 路由依赖；规模最大 |
| `services/shell_tasks.py`、`services/connector_shell.py`、`services/connector_realtime.py` | shell 任务状态（Redis `shell-task:{id}` + 频道）、任务等待/取消、Connector 通知 `shell.task.started/completed`、`terminal.output/exited` 处理 | shell 路由依赖 |
| `services/email_delivery.py` | 读/写 `instance_settings.email_verification`（enabled/apiKey/fromAddress），Resend POST `https://api.resend.com/emails`，失败作废验证码 | `/auth/email-code` 与 `PATCH /admin/settings` 的 email 写入 |
| `services/oauth.py`、`core/oauth_clients.py` | 外部 OAuth provider 配置（authorizeUrl/tokenUrl/userInfoUrl/clientId/secret/scopes/claims）、HTTPS 换取 identity、10 min pending token；第一方客户端注册表（mobile/desktop/dsh-plugin）与 env 配置的 `tokens-anywhere`（`AGENT_SERVER_TOKENS_ANYWHERE_*`） | `/auth/oauth/*`、`/oauth/*` |
| `services/usage_events.py`（`UsageRecorder`）、`services/usage_maintenance.py`、`services/usage_rates.py`、`services/usage_report_warmer.py`、`services/usage_report.py`、`infra/repositories/model_usage*.py`、`services/model_usage_import.py`、`core/usage_pricing.py` | 事件缓冲写入（`user.active/session.created/session.viewed/message.sent/turn.ended/approval.*/runtime.error/connector.online`）、小时汇总、库存快照与保留期清理、USD/CNY 汇率与重新定价、报表缓存预热、报表/导出/导入计算 | 用量路由与 `/admin/usage/*`；**Rust 目前完全没有 `usage_events` 写入**，必须在删 Python 前补齐，否则报表无数据 |
| `services/planning/service.py` 与 `infra/repositories/planning.py` 的 `planning_creations` 部分 | `save_planning_creation` 等创建意图记录（Rust 规划切片明确未含） | `create-and-start` 的 `planningIntent` 分支与 `runtime-workflows` 创建 |
| `services/runtime_workflows.py`、`services/runtime_workflow_ports.py`、`infra/repositories/runtime_workflows.py` | preparation/creation 流程状态机、能力校验（`session.capabilities`）、`runtime_workflows` 表读写、`WorkflowView` 组装 | `/runtime-workflows/*` 全部路由 |
| `services/goal/outbox.py`、`infra/repositories/goals.py` 的 `goal_event_outbox` | 后台每秒投递已提交 goal 事件到 timeline broker | Goal 已迁移但事件发布未迁移（非路由）；见 §5 |
| `services/connector_notifications.py` 中其余通知处理器 | `session.meta.upsert/updated`、`session.inventory.begin`、`session.state.updated`、`session.turnEnded`、`session.planning.updated`、`session.goal.updated`、`runtime.catalog.updated`、`notice.upsert`、`runtime.error` 等（Rust `repo/ingest.rs` 仅处理 heartbeat/preferences/protocol.capabilitiesUpdated/runtime.statusChanged/timeline.*） | 删除 Python 前须评估这些通知的缺失对客户端与用量的影响（用量 `turn.ended`、审批事件直接依赖它） |

## 4. Python 删除前必须清理的 Redis 用法与后台任务

键前缀为 `AGENT_SERVER_REDIS_PREFIX`（默认 `agents-anywhere`），格式 `key(prefix, part...)`；频道为 `prefix:channel:*`。

| Redis 键/频道 | 用途 | 所在模块 |
| --- | --- | --- |
| `lock:{name}`（多把租约锁） | 跨进程互斥：`connector-lifecycle:{id}`、`connector:{id}`、`runtime:{connector}:{runtime}`、`session-revision:{session}`、`terminal-session:{session}`、`terminal-meta:{terminal}`、`relay:{connector}:{terminal}`、`shell-task:{task}`、`runtime-state-refresh:{session}`、`usage-maintenance`、`usage-fx`、`instance-announcement`、`setup-token` | `infra/redis_coordinator.py` 及调用方 |
| `connector:presence:{connector_id}` | Connector 在线租约（跨 worker 路由/心跳，`connector_rpc.py`） | `infra/connector_rpc.py` |
| `session-revision:{session}:{head,lease-end,lease-epoch,published}` | 会话修订号分段租约与去重发布计数 | `services/session_revision_allocator.py` |
| `session-runtime-state:{session}` | 运行时状态缓存（24 h TTL，脚本拒绝旧 `updatedSeq`） | `services/session_runtime_state_cache.py` |
| `timeline-buffer:{session}:{items,source,mark-read}`、`timeline-buffer:dirty` | 时间线写缓冲与脏会话集合 | `services/timeline_write_buffer.py` |
| `message-queue-dispatch:{session_id}` | 队列调度 claim（租约 + 删除归属校验），配合 30 s sweep | `services/session_message_queue.py` |
| `fs-download:{transfer_id}`、`fs-download:{transfer_id}:chunks` | 文件传输元数据与分块队列（rpush/blpop、TTL） | `infra/fs_downloads.py` |
| `shell-task:{task_id}`、频道 `shell-task:{task_id}` | shell 任务状态与完成通知 | `services/shell_tasks.py` |
| `terminal:{id}`、`terminal:{id}:scrollback`、`terminal-session:{session}`、`terminal-connector:{connector}`、`terminal-relay:{id}`、`terminal-browser:{id}` | 终端注册/scrollback/relay 租约与客户端注册（TTL 24 h / 1 h） | `infra/terminal_broker.py` |
| 频道 `terminal-broker`、`terminal-ready:{terminal_id}`、`terminal-stream:{connector_id}` | 终端事件、relay 就绪、流事件跨实例广播 | `terminal_broker.py`、`terminal_stream_hub.py` |
| `ws-ticket:{ticket_hash}` | 一次性 WS ticket（60 s） | `infra/ws_tickets.py` |
| `setup-token` | 多 worker 共享 bootstrap setup token | `services/setup_tokens.py` |
| 频道 `timeline:{session_id}`、`dashboard:{user_id}` | 时间线/仪表盘变更广播 | `infra/timeline_broker.py` |
| 频道 `connector-rpc:{instance_id}` | 多 worker 间把 RPC 转发到持有 Connector 连接的实例 | `infra/connector_rpc.py` |
| 认证：移动扫码登录、邮箱验证码、会话令牌都不在 Redis；邮箱限流在 PostgreSQL `email_verification_limits`（非 Redis） | 无 Redis 限流/认证键 | `api/auth.py`、`infra/repositories/email_accounts.py` |
| `RedisError` 全局处理器 → 503 `coordination_unavailable`；`ProcessSettings` 在 `workers>1` 时强制要求 Redis | 删除 Redis 需同时调整配置校验、`/health/ready` 的 redis 检查（目前返回 `not_configured`）、`/admin/service` 的 `coordination` 字段 | `app.py`、`core/process_settings.py` |

后台任务（`app.py` lifespan 启动）：

| 任务 | 位置 | 作用 / 删除前状态 |
| --- | --- | --- |
| `_connector_presence_watchdog` | `app.py` 每 5 s | `expire_stale`、清理失联 Connector 终端、请求能力刷新、发布 Dashboard |
| `ConnectorDeletionRecovery.run` | `services/connector_deletion.py` | 恢复待删 Connector 的文件/会话/终端清理；Rust 删除未清文件存储 |
| `UsageMaintenanceLoop.run` | `services/usage_maintenance.py` 每 15 min（Redis 锁 `usage-maintenance`） | 写入每日库存快照、按 `AGENT_SERVER_USAGE_RETENTION_DAYS`（默认 400）清理 `usage_events`/rollups；Rust 无 |
| `UsageRateLoop.run` | `services/usage_rates.py` 每 6 h（锁 `usage-fx`，HTTP `https://open.er-api.com/v6/latest/USD`） | 记录汇率并为美元模型新建价格版本；Rust 无 |
| `UsageReportWarmer` | `services/usage_report_warmer.py`（`AGENT_SERVER_USAGE_REPORT_WARM_SECONDS`，默认 240 s） | 预热报表缓存；Rust 无报表缓存 |
| `run_goal_outbox` | `services/goal/outbox.py` 每 1 s | 投递 `goal_event_outbox` 中的 goal 事件；Rust 无此表消费 |
| `MessageQueueDispatcher.start()` | `services/session_message_queue.py` 30 s sweep + 事件唤醒；Redis claim + renew | Rust 已有 30 s 调度器，但无 Redis 租约与 idle/就绪即时唤醒；Python 删除前需确认唤醒事件由谁发出 |
| `UsageRecorder` sweeper | `services/usage_events.py` 1 s 刷批 | 所有用量统计来源；Rust 完全没有写入路径 |
| `TimelineWriteBuffer` sweeper、`TimelineBroker` 监听、`TerminalBroker` 心跳/租约刷新、`TerminalStreamHub` 监听、`ConnectorRpcManager` 监听、`run_malloc_trim_loop`（可选） | `app.py` lifespan | 分别依赖 Redis Pub/Sub、租约与多 worker 转发；Rust 目前单进程内存实现 |

## 5. `server/agent_server` 中仍在运行时依赖 Python 的入口

| 入口 | 位置 | 说明 |
| --- | --- | --- |
| 生产镜像默认命令 | `docker/Dockerfile:36` `CMD ["uv", "--no-sync", "python", "-m", "agent_server.main"]`；`docker/Dockerfile.dev:34` uvicorn | 当前 server 镜像仍是 FastAPI；Rust `aa-server` 只在 `rust/`，未进 Compose |
| Compose 迁移与服务 | `docker/docker-compose.postgres.yml` 的 `migrate-next`（`python -m agent_server.infra.db.migrations upgrade`）与 `server-next`（server 镜像、8000、Redis） | 没有 `aa-server` 服务；Caddy/端口切流未改 |
| 本地启动 | `local-up.sh`（`uv run python -m agent_server.infra.db.migrations upgrade`、`uv run uvicorn agent_server.app:create_app`） | 仍是 Python 控制面 |
| 测试前置 | `scripts/run-aa-server-tests.sh` 先用 Python Alembic 升级到 `v2_64` 基线，再 `cargo run -p aa-server -- migrate` | Rust 启动/ready 拒绝非 `v2_64` 基线，强依赖 Python 迁移器 |
| 插件登录页静态文件 | `server/agent_server/app.py:466-555`（`AGENT_SERVER_STATIC_DIR` 默认 `server/agent_server/web`） | Rust 没注册静态路由/登录页；删 Python 后 `GET /`、`/login`、`_next/assets` 不可用 |
| Alembic 迁移与 schema | `server/agent_server/infra/db/migrations.py`、`server/migrations/versions/` | 基线 `v2_64` 仍由 Python 生成；Rust 只内嵌 `0001_v3_expand.sql` |
| Connector 运行时 worker | 插件打包的 `connector/connector/worker.py`（Phase 4 未完成原生适配器） | Rust Connector 仍把大部分 RPC 转发给 Python worker |
| `__pycache__`/源码目录 | `server/agent_server/**` 全部 31 个 API 文件中的 handler | 未迁移路由本身仍由 Python 提供，包括 Android/Connector 现网调用的路径 |

## 6. 现有 Python 测试文件中覆盖缺失路由的关键测试

| 测试文件 | 关键测试（与缺失路由相关） |
| --- | --- |
| `server/tests/test_backend_mvp.py` | `test_platform_session_create_without_external_session_is_rejected`、`test_session_create_does_not_persist_external_session_model_selection`、`test_session_create_does_not_persist_external_session_permission_selection`、`test_session_create_and_start_preallocates_session_and_passes_selections`、`test_claude_session_create_without_external_session_uses_create_and_start`；`test_patch_session_selections_routes_to_runtime_and_reads_live_state`、`test_patch_session_selections_does_not_persist_runtime_rejection`、`test_patch_session_selections_rejects_connector_identity_mismatch`；`test_send_message_forwards_uploaded_attachment_metadata_to_connector`、`test_client_uploads_attachment_and_connector_downloads_by_session`；`test_connector_fs_read_needs_no_session_control`、`test_connector_fs_read_allows_absolute_paths_outside_workspace_root`、`test_connector_fs_read_prepares_transfer_without_persisting`、`test_fs_download_relay_streams_uploaded_chunks`、`test_fs_and_shell_rpc_forward_validated_workspace_params`、`test_fs_and_shell_rpc_forward_windows_workspace_params`、`test_connector_fs_list_supports_body_and_query_roots`、`test_connector_fs_list_preserves_windows_empty_top_level`、`test_shell_task_start_waits_for_connector_completion`、`test_shell_task_wait_timeout_abandons_and_cancels`；`test_user_terminal_create_cleans_stale_ephemeral_groups`、`test_connector_terminal_lifecycle_uses_workspace_scope`、`test_connector_terminal_v2_forwards_lifecycle_to_connector`、`test_connector_terminal_v2_stream_uses_websocket_protocol`、`test_terminal_broker_forwards_browser_events_to_connector_relay`、`test_user_terminal_resize_removes_terminal_missing_on_connector`；`test_reply_share_is_public_but_only_exposes_selected_items_and_files`、`test_session_share_is_an_immutable_snapshot`、`test_session_share_flushes_pending_timeline_before_snapshot`；`test_protocol_capabilities_ingest_and_merge`（含 410 断言） |
| `server/tests/test_auth.py` | `test_oauth_metadata_advertises_authorization_code_pkce`、`test_oauth_finalize_requires_oauth_registration_for_new_user`、`test_oauth_start_uses_return_to_origin_for_redirect_uri`、`test_first_party_oauth_authorization_code_pkce_round_trip`、`test_first_party_oauth_authorize_json_returns_app_callback`、`test_desktop_oauth_authorization_code_pkce_round_trip`、`test_oauth_authorize_rejects_unregistered_redirects`、`test_web_oauth_browser_login_and_cancellation`、`test_web_oauth_profile_contains_avatar_and_token_cannot_access_account`、`test_web_oauth_rejects_invalid_parameters_and_exact_redirect_mismatches`、`test_web_oauth_profile_scope_expiry_disabled_and_deleted_accounts`、`test_web_oauth_expired_code_and_disabled_client`、`test_fs_preview_token_is_consumed_once` |
| `server/tests/test_email_accounts.py` | `test_registration_requires_code_and_consumes_it_once`、`test_email_code_is_scoped_to_address_purpose_and_authenticated_user`、`test_expiration_resend_cooldown_and_old_code_invalidation`、`test_incorrect_attempt_budget_survives_resend`、`test_send_limits_are_per_email_not_shared_client_ip`、`test_delivery_failure_never_leaves_usable_code`、`test_concurrent_code_consumption_allows_only_one_binding`、`test_password_reset_is_off_by_default_and_uses_reset_codes`、`test_oauth_email_claim_does_not_bypass_enabled_verification`、`test_oauth_binding_conflict_rolls_back_new_account` |
| `server/tests/test_plugin_onboarding.py` | `test_plugin_oauth_round_trip_and_replay`、`test_plugin_redirect_has_exact_loopback_boundary` |
| `server/tests/test_runtime_config.py` | `test_connector_runtime_scoped_reads_start_active_runtime_before_rpc`（运行级能力/目录/命令；Rust 已迁移，此测试为对照）、`test_session_runtime_catalog_reads_start_active_runtime_before_rpc`、`test_removed_agent_catalog_route_does_not_start_runtime` |
| `server/tests/test_runtime_instances_lifecycle.py` | `test_named_session_create_starts_an_active_stopped_instance`、`test_discovered_custom_provider_type_routes_named_sessions`、`test_named_session_create_rejects_mismatched_connector_identity`（`create-and-start`） |
| `server/tests/test_model_usage_report_db.py` | `test_model_usage_routes_repricing_idempotence_overlap_and_exports`、`test_report_cache_never_serves_a_stale_answer`、`test_report_periods_day_hours_and_day_only`、`test_warm_usage_report_cache_serves_the_next_unfiltered_read` |
| `server/tests/test_model_usage_connector_e2e.py` | `test_connector_payload_is_accepted_by_the_server`、`test_a_device_token_cannot_read_reports`、`test_rejects_a_record_the_contract_forbids`、`test_import_requires_an_account_token`、`test_raccoon_payload_is_accepted_by_the_server` |
| `server/tests/test_usage_statistics.py` | `test_usage_report_maps_hours_onto_the_requested_timezone`、`test_usage_report_validation_and_authorization`、`test_usage_live_reports_presence_and_running_turns`、`test_usage_maintenance_snapshots_inventory_and_prunes_old_events`、`test_usage_recorder_buffers_until_flush_and_throttles_presence` |
| `server/tests/test_usage_rates.py` | `test_rate_is_fetched_once_per_day_and_prices_usd_models`、`test_a_moved_rate_creates_a_new_version_without_repricing_history`、`test_a_hand_set_price_is_never_overwritten`、`test_a_failed_fetch_keeps_the_previous_rate` |
| `server/tests/test_model_usage_import.py` | `test_ledger_recovers_local_day_and_reconciles_totals`、`test_splitrail_maps_counts_and_resolves_project`、`test_repeated_import_has_stable_unique_ids`（均为解析层；HTTP 入口在 `test_model_usage_connector_e2e.py`） |
| `server/tests/test_attachment_streaming.py` | `test_attachment_thumbnail_renders_webp_and_is_cacheable`、`test_attachment_thumbnail_is_not_offered_for_unreadable_images`、`test_streamed_attachment_reads_reject_tampered_blob`、`test_attachment_thumbnail_skips_images_over_pixel_budget` |
| `server/tests/test_attachment_mime_policy.py` | `test_runtime_attachment_gate_uses_mime_metadata`、`test_missing_policy_is_compatible_but_empty_or_invalid_policy_refuses` |
| `server/tests/test_terminal_persistence.py`、`test_terminal_relay.py`、`test_connector_services.py` | `test_terminal_create_paths_forward_persistent`、`test_terminal_relay_start_forwards_persistent`、`test_relay_request_response_crosses_workers_and_fences_replaced_socket`、`test_live_relay_needs_no_control_rpc_and_rejects_another_connector`、`test_snapshot_boundary_deduplicates_pending_output_and_reconnect_replays`、`test_shell_service_abandons_task_when_start_rpc_fails`、`test_file_service_prepares_ephemeral_download` |
| `server/tests/test_redis_infrastructure.py` | `test_ws_ticket_can_be_consumed_once_on_another_instance`、`test_shell_task_completion_crosses_instances`、`test_terminal_stream_events_cross_instances`、`test_fs_download_relay_streams_between_instances`、`test_interactive_terminal_routes_relay_and_scrollback_cross_instances`（Redis 删除前必须确认单进程语义） |
| `server/tests/test_session_message_queue.py` | `test_running_session_queues_and_dispatches_after_idle`、`test_send_capability_lag_keeps_message_waiting`、`test_published_queue_becomes_a_live_queue_event`（队列 Redis 租约与唤醒） |
| `server/tests/test_native_history_workflows.py` | 仅服务层测试（`RuntimeWorkflowService`），未经过 HTTP 路由；HTTP 层缺测试覆盖，属风险 |
| `server/tests/test_session_create_title.py` | 仅 repository 层标题裁剪，不覆盖 HTTP 路由 |

## 7. 建议迁移顺序与难度汇总

1. **会话创建与运行时子路由（中/大，2–3 天）**：`POST /sessions`、`POST /sessions/create-and-start`、`PATCH .../runtime/selections`、两个 session runtime catalogs。先补 `UsageRecorder`（写 `usage_events` + 小时汇总）与文件存储最小落盘/删除，否则 create-and-start 的附件与统计无法与 Python 全等。风险最高的是失败回滚、`active_runs`、goal/planning 分支与 `session.create` 60 s 超时语义。
2. **Runtime workflows（中/大，2–3 天）**：11 条路由 + `runtime_workflows` 表 + `session.capabilities` 能力校验 + 503 `queryBeforeRetry` 语义；Android `RuntimeWorkflowApi.kt` 正在调用 `configuration/tree/position/close/operations/recover`。
3. **文件与附件（中/大，3–4 天）**：先实现本地文件存储（流式写/读、sha256、缩略图可选）与签名 URL，再迁 `/sessions/{id}/attachments` 上传/下载/open/thumb；fs 预览链路最后做（含 `fs_preview_tokens` 单次消费与 `fs.prepareDownload` transfer 中继）。多实例若暂不做，单进程内存 transfer 即可，但 Redis 删除时间线要同步调整。
4. **用量（大，3–5 天）**：`/connector/usage`、`/usage/import/{format}`、`/usage/report`、`/usage/session`、`/usage/export`、`/admin/usage/report|live`。必须先有 `usage_events` 写入（上文第 1 步），并做黄金对比：时区、四舍五入、峰值价、CSV 注入转义、导出分块与 `inserted/records/notices`。
5. **OAuth 与邮件（大，2–4 天）**：第一方 OAuth + `tokens-anywhere`（Android 扫码登录、插件登录页 `web/index.html` 均依赖 `POST /oauth/authorize` 与 `POST /oauth/token`）、provider OAuth `/auth/oauth/*`（依赖外部 IdP 与 `instance_settings.oauth_provider`）、`/auth/email-code`（Resend + 验证码/限流 + `PATCH /admin/settings` email/oauth 写入）。无 `tokens-anywhere` 配置时 OAuth 端点应保持 404/503 原语义。
6. **终端与 Shell（大，评估是否迁移而非删除）**：`PROJECT.md` 已写明 Android 终端功能整体删除，当前仓库 Android API 无 terminals/shell 调用；仍在使用的是 **Connector 的 `WS /connector/terminals/{id}/relay`**（`connector/connector/server/terminal_relay.py`）和旧 web 端未迁控制面的历史路由。建议先确认是否仍需终端控制面；若不再需要，按 AGENTS.md“删除优先”在 Python/Rust 两端一起删除，而不是把 19 条路由和 Redis 终端状态（`terminal:*`）搬进 Rust。若保留，优先只迁 Connector relay WS 与最小 v2 生命周期，顺序放最后。
7. **410 占位 `GET /connectors/{id}/protocol/capabilities`（小）**：可与任意切片一起补 410，或确认旧客户端淘汰后与 Python 路由一起删除。
8. **删除 Python 前收尾**：`runtime_workflows`/`planning_creations`/`goal_event_outbox` 事件、`usage_events` 写入与清理、`/admin/settings` email/oauth 写入、`/metrics` 对比、静态登录页（Rust 需自带 `web/index.html` 或 Caddy 提供）、Alembic 迁移器替换（Rust 目前要求 `v2_64` 基线）、Connector Python worker（Phase 4）——这些完成前 `server/agent_server` 与 Redis 都不能删。Runtime config 的 schema 校验/敏感字段脱敏已在 `9082a9f` 迁移，不再列入。

## 8. 与文档不一致及意外发现

- **`PROJECT.md` 内部矛盾**：3.0 Phase 3 段同时写了“Runtime 能力/目录/命令读取子路由（含 `ensure_active_running` 自动 `runtime.start`…）已迁移”和“Runtime 能力校验/自动启动与 config 校验/脱敏子路由…仍未迁移”。实际已迁移的是“能力/目录/命令转发 + 自动启动 + config schema/脱敏”；`rust/README.md` 的“尚未迁移”列表同样停在旧阶段。
- **`refactor-phase6.md` 旧切片备注过时**：`#511` 所在切片的“规划、Runtime 能力校验/自动启动…仍未迁移”已被后续切片推翻，但原文未改；阅读时要以文件末尾为准。
- **并发修改**：审计期间 HEAD 从 `8cc3f89` 连续前进 6 个提交（`60afc0d`、`257067d`、`b5c3fd0`、`9d95d1b`、`ffbb305`、`9082a9f`），本文按 `9082a9f` 计；若有后续并发切片落地，缺失数需重算（脚本见本文方法）。
- **Android 仍有死路径**：`RuntimeWorkflowApi.components()` 调用 `/connectors/{id}/runtimes/{id}/components`，但 Python 与 Rust 都没有该路由；这是既有遗留，不是本次迁移缺口。
- **`POST /api/v2/runtime-workflows/sessions/{id}/operations` 等 11 条路由没有任何 HTTP 级 Python 测试**（`test_native_history_workflows.py` 只测 service）。Rust 迁移需自行补 HTTP 等价测试，不能用现有 Python 测试作为回归基线。
- **`GET /api/v2/connectors/{id}/protocol/capabilities` 不是功能路由**，而是 Python 为删除旧能力接口保留的 410 占位；迁移清单中容易误当成“Runtime 能力查询”。
- **`/api/v2/metrics` 只有 Rust 有**：Python 没有该路由。Phase 3 退出标准说“全部 API 由 aa-server 提供”时，需要明确该 prometheus 指标端点属于新增能力，避免核对时误判 Python 少一条。
- **终端路由数量大但与当前客户端脱节**：4 条 WS + 19 条 HTTP 的终端/Shell 路由占缺失项约三分之一，Android 已删终端功能，Connector 仍依赖 relay WS；建议先决策“删掉还是迁移”。
- **Python 静态登录页只由 Python 提供**：Rust `aa-server` 没有 `GET /`、`/login`、静态资源路由，即使 API 全迁完，删 Python 前仍需把 `server/agent_server/web/index.html` 交给 Rust 或前置代理托管。
- **Rust 缺失 `usage_events` 写入**：这是报表、统计、`/admin/usage/live` 的共同数据源，但 `refactor-phase6.md` 只写了“用量报表/导入未迁移”，未单列“事件记录（UsageRecorder）尚未迁移”这一跨路由基础能力。

## 9. Phase 3 退出标准缺口（对照 `REFACTOR_PLAN.md:395-404`）

- 全部 API 由 `aa-server` 提供：**未达成**（76 方法/68 路径缺失；另有静态登录页与 `/metrics` 差异）。
- 旧 Android 2.7.1 与旧 DSH 插件在兼容周期内可用：**未达成**——Android 现网仍调用 `POST /sessions/create-and-start`、`PATCH .../runtime/selections`、`POST /auth/email-code`、`POST /oauth/token`、`GET /usage/report|session|export`、`POST /usage/import/{format}`、`/runtime-workflows/*`（见 `SessionsApi.kt`、`Auth.kt`、`UsageApi.kt`、`RuntimeWorkflowApi.kt`）；插件登录页调用 `POST /oauth/authorize`、`GET /auth/config`、`POST /auth/register`、`POST /auth/login`。
- 数值/导出对比通过：**未达成**——报表、导入、CSV/JSON 导出均未迁移，且无 Rust 侧对照测试。
- 镜像启动到 ready ≤ 1 s、可回滚：与本次核对无直接关系，但 Compose 仍是 Python server 镜像，未切到单二进制。
- 去掉 SQLAlchemy/uvicorn 运行依赖、默认 Compose 删除 Redis：**未达成**（Redis 键/锁/频道/后台任务见 §4，Compose 仍含 `redis-next` 且 `server-next` 为 Python 镜像）。
- Alembic 迁移到内嵌 SQL 迁移器：**未达成**（Rust `migrate` 仍要求 Alembic `v2_64` 已执行，Python 迁移仍是前置）。

## 10. 核对口径与复现要点

- Python：`server/agent_server/api/*.py`（31 个 router 文件，另有 `connector_common.py`、`error_handlers.py`、`server_push_websocket.py`、`__init__.py` 无路由）+ `server/agent_server/app.py` 的 `/api/v2/health`、`/health/live`、`/health/ready`（health 路由由 `app.py` 直接注册，不在 router 中）。
- Rust：`rust/aa-server/src/lib.rs` 的 `.route(...)`；当前已含 `routes/{admin,announcements,agents,auth,connector,connectors,connector_ws,device_tools,goals,health,pairing,planning,projects,queue,realtime,runtime_control,runtimes,runtime_types,sessions,shares,tasks,usage}.rs`。
- 缺失清单脚本口径：`(method,path)` 不在 Rust 已注册集合，且不把 Rust `get(ws)` 与 Python `websocket` 之间的路径差异当作缺失；WebSocket 4 条为：
  `WS /api/v2/connector/terminals/{terminal_id}/relay`、
  `WS /api/v2/connectors/{connector_id}/terminals/{terminal_id}/stream`、
  `WS /api/v2/connectors/{connector_id}/terminals-v2/{terminal_id}/stream`、
  `WS /api/v2/sessions/{session_id}/terminals/{terminal_id}/stream`。
- 本文只写分析结论，不修改任何 Python/Rust/Android 代码或既有文档；核对后如有新提交，以当时 `git rev-parse HEAD` 为准重新运行同一对比。
