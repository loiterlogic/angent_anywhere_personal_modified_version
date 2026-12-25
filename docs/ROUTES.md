# ROUTES — /api/v2 路由 → handler → 文档

> 自动生成，勿手改：`./scripts/gen-repo-index.sh`。来源：`rust/aa-server/src/lib.rs:build_router`。
> handler 格式为 `file:行`；文档来自 `docs/api/*.md` 中字面出现的路径。

共 122 条。

| Method | Path | handler (file:line) | 文档 |
|---|---|---|---|
| GET | `/` | `index` `rust/aa-server/src/routes/web.rs:12` | - |
| POST | `/api/v2/attachment-uploads` | `upload_draft_attachment` `rust/aa-server/src/routes/session_files.rs:493` | `docs/api/attachments.md` |
| POST | `/api/v2/auth/change-password` | `change_password` `rust/aa-server/src/routes/auth.rs:177` | `docs/api/namespace.md` |
| GET | `/api/v2/auth/config` | `config` `rust/aa-server/src/routes/auth.rs:18` | `docs/api/namespace.md` |
| POST | `/api/v2/auth/login` | `login` `rust/aa-server/src/routes/auth.rs:44` | `docs/api/namespace.md` |
| GET | `/api/v2/auth/me` | `me` `rust/aa-server/src/routes/auth.rs:74` | `docs/api/namespace.md` |
| POST | `/api/v2/auth/password-salt` | `password_salt` `rust/aa-server/src/routes/auth.rs:31` | `docs/api/namespace.md` |
| POST | `/api/v2/auth/register` | `register` `rust/aa-server/src/routes/auth.rs:114` | `docs/api/namespace.md` |
| POST | `/api/v2/connector/auth` | `exchange_token` `rust/aa-server/src/routes/connector.rs:16` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| PUT | `/api/v2/connector/fs/transfers/{transfer_id}` | `connector_fs_transfer_upload` `rust/aa-server/src/routes/connector_files.rs:592` | `docs/api/namespace.md` |
| POST | `/api/v2/connector/ingest` | `ingest` `rust/aa-server/src/routes/connector.rs:53` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/connector/sessions/{session_id}/attachments/{file_id}/content` | `attachment_content` `rust/aa-server/src/routes/connector.rs:143` | `docs/api/attachments.md`, `docs/api/namespace.md` |
| POST | `/api/v2/connector/usage` | `ingest_connector_usage` `rust/aa-server/src/routes/usage.rs:36` | `docs/api/namespace.md` |
| GET | `/api/v2/connector/ws` | `connector_ws` `rust/aa-server/src/routes/connector_ws.rs:27` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/connectors` | `list` `rust/aa-server/src/routes/connectors.rs:60` | `docs/api/device-apps.md`, `docs/api/device-metrics.md`, `docs/api/device-power.md`, `docs/api/device-settings.md`, `docs/api/namespace.md` |
| POST | `/api/v2/connectors` | `create` `rust/aa-server/src/routes/connectors.rs:76` | `docs/api/device-apps.md`, `docs/api/device-metrics.md`, `docs/api/device-power.md`, `docs/api/device-settings.md`, `docs/api/namespace.md` |
| DELETE | `/api/v2/connectors/{connector_id}` | `delete` `rust/aa-server/src/routes/connectors.rs:139` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}` | `get` `rust/aa-server/src/routes/connectors.rs:106` | `docs/api/namespace.md` |
| PATCH | `/api/v2/connectors/{connector_id}` | `update` `rust/aa-server/src/routes/connectors.rs:119` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}/apps` | `apps_list` `rust/aa-server/src/routes/device_tools.rs:270` | `docs/api/namespace.md` |
| POST | `/api/v2/connectors/{connector_id}/apps/{app_id}/launch` | `apps_launch` `rust/aa-server/src/routes/device_tools.rs:296` | `docs/api/namespace.md` |
| POST | `/api/v2/connectors/{connector_id}/apps/{app_id}/stop` | `apps_stop` `rust/aa-server/src/routes/device_tools.rs:337` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}/device-settings` | `get_device_settings` `rust/aa-server/src/routes/connectors.rs:197` | `docs/api/namespace.md` |
| PATCH | `/api/v2/connectors/{connector_id}/device-settings` | `patch_device_settings` `rust/aa-server/src/routes/connectors.rs:212` | `docs/api/namespace.md` |
| POST | `/api/v2/connectors/{connector_id}/fs/list` | `connector_fs_list` `rust/aa-server/src/routes/connector_files.rs:375` | `docs/api/namespace.md` |
| POST | `/api/v2/connectors/{connector_id}/fs/read` | `connector_fs_read` `rust/aa-server/src/routes/connector_files.rs:422` | `docs/api/namespace.md` |
| POST | `/api/v2/connectors/{connector_id}/fs/readText` | `connector_fs_read_text` `rust/aa-server/src/routes/connector_files.rs:450` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}/fs/transfers/{transfer_id}` | `connector_fs_transfer_download` `rust/aa-server/src/routes/connector_files.rs:486` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}/metrics` | `metrics` `rust/aa-server/src/routes/device_tools.rs:105` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}/power` | `power_state_get` `rust/aa-server/src/routes/device_tools.rs:186` | `docs/api/namespace.md` |
| POST | `/api/v2/connectors/{connector_id}/power/display` | `power_display_off` `rust/aa-server/src/routes/device_tools.rs:215` | `docs/api/namespace.md` |
| POST | `/api/v2/connectors/{connector_id}/power/inhibit` | `power_inhibit` `rust/aa-server/src/routes/device_tools.rs:197` | `docs/api/namespace.md` |
| POST | `/api/v2/connectors/{connector_id}/power/profile` | `power_profile` `rust/aa-server/src/routes/device_tools.rs:227` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}/preferences` | `preferences` `rust/aa-server/src/routes/connectors.rs:176` | `docs/api/namespace.md` |
| POST | `/api/v2/connectors/{connector_id}/revoke` | `revoke` `rust/aa-server/src/routes/connectors.rs:155` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}/runtime-types` | `list_runtime_types` `rust/aa-server/src/routes/runtime_types.rs:35` | `docs/api/namespace.md` |
| POST | `/api/v2/connectors/{connector_id}/runtime-types/discover` | `discover_runtime_types` `rust/aa-server/src/routes/runtime_types.rs:75` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}/runtimes` | `list` `rust/aa-server/src/routes/runtimes.rs:107` | `docs/api/namespace.md` |
| POST | `/api/v2/connectors/{connector_id}/runtimes` | `create` `rust/aa-server/src/routes/runtimes.rs:147` | `docs/api/namespace.md` |
| POST | `/api/v2/connectors/{connector_id}/runtimes/discover` | `discover` `rust/aa-server/src/routes/runtimes.rs:121` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}/runtimes/{runtime_id}` | `get` `rust/aa-server/src/routes/runtimes.rs:238` | `docs/api/namespace.md` |
| PATCH | `/api/v2/connectors/{connector_id}/runtimes/{runtime_id}` | `patch` `rust/aa-server/src/routes/runtimes.rs:254` | `docs/api/namespace.md` |
| PUT | `/api/v2/connectors/{connector_id}/runtimes/{runtime_id}/active` | `put_active` `rust/aa-server/src/routes/runtimes.rs:382` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}/runtimes/{runtime_id}/capabilities` | `capabilities` `rust/aa-server/src/routes/runtime_control.rs:390` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}/runtimes/{runtime_id}/catalogs/model` | `model_catalog` `rust/aa-server/src/routes/runtime_control.rs:439` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}/runtimes/{runtime_id}/catalogs/permission` | `permission_catalog` `rust/aa-server/src/routes/runtime_control.rs:455` | `docs/api/namespace.md` |
| GET | `/api/v2/connectors/{connector_id}/runtimes/{runtime_id}/commands` | `commands` `rust/aa-server/src/routes/runtime_control.rs:471` | `docs/api/namespace.md` |
| DELETE | `/api/v2/connectors/{connector_id}/runtimes/{runtime_id}/config` | `delete_config` `rust/aa-server/src/routes/runtimes.rs:429` | `docs/api/namespace.md` |
| PUT | `/api/v2/connectors/{connector_id}/runtimes/{runtime_id}/config` | `put_config` `rust/aa-server/src/routes/runtimes.rs:279` | `docs/api/namespace.md` |
| GET | `/api/v2/gateway/config` | `config` `rust/aa-server/src/routes/gateway.rs:86` | `docs/api/gateway.md` |
| GET | `/api/v2/gateway/status` | `status` `rust/aa-server/src/routes/gateway.rs:95` | `docs/api/gateway.md` |
| GET | `/api/v2/health` | `health` `rust/aa-server/src/routes/health.rs:9` | `docs/api/namespace.md` |
| GET | `/api/v2/health/live` | `health` `rust/aa-server/src/routes/health.rs:9` | `docs/api/namespace.md` |
| GET | `/api/v2/health/ready` | `ready` `rust/aa-server/src/routes/health.rs:17` | `docs/api/namespace.md` |
| GET | `/api/v2/oauth/authorize` | `authorize_get` `rust/aa-server/src/routes/oauth_flows.rs:332` | `docs/api/namespace.md` |
| POST | `/api/v2/oauth/authorize` | `authorize_post` `rust/aa-server/src/routes/oauth_flows.rs:357` | `docs/api/namespace.md` |
| POST | `/api/v2/oauth/revoke` | `revoke` `rust/aa-server/src/routes/oauth_flows.rs:504` | `docs/api/namespace.md` |
| POST | `/api/v2/oauth/token` | `token` `rust/aa-server/src/routes/oauth_flows.rs:384` | `docs/api/namespace.md` |
| GET | `/api/v2/projects` | `list` `rust/aa-server/src/routes/projects.rs:35` | - |
| POST | `/api/v2/projects` | `create` `rust/aa-server/src/routes/projects.rs:47` | - |
| DELETE | `/api/v2/projects/{project_id}` | `delete` `rust/aa-server/src/routes/projects.rs:92` | - |
| PATCH | `/api/v2/projects/{project_id}` | `update` `rust/aa-server/src/routes/projects.rs:71` | - |
| GET | `/api/v2/projects/{project_id}/sessions` | `list_sessions` `rust/aa-server/src/routes/projects.rs:119` | - |
| POST | `/api/v2/projects/{project_id}/sessions/archive-all` | `archive_sessions` `rust/aa-server/src/routes/projects.rs:155` | - |
| GET | `/api/v2/realtime/v3` | `control_ws` `rust/aa-server/src/routes/realtime_v3.rs:33` | `docs/api/realtime.md` |
| POST | `/api/v2/runtime-workflows/sessions/{session_id}/close` | `close_session` `rust/aa-server/src/routes/runtime_workflows.rs:52` | - |
| GET | `/api/v2/runtime-workflows/sessions/{session_id}/configuration` | `get_configuration` `rust/aa-server/src/routes/runtime_workflows.rs:12` | - |
| POST | `/api/v2/runtime-workflows/sessions/{session_id}/configuration` | `update_configuration` `rust/aa-server/src/routes/runtime_workflows.rs:31` | - |
| POST | `/api/v2/runtime-workflows/sessions/{session_id}/operations` | `agent_operation` `rust/aa-server/src/routes/runtime_workflows.rs:66` | - |
| POST | `/api/v2/runtime-workflows/sessions/{session_id}/recover` | `recover_session` `rust/aa-server/src/routes/runtime_workflows.rs:86` | - |
| GET | `/api/v2/sessions` | `list` `rust/aa-server/src/routes/sessions.rs:18` | `docs/api/attachments.md`, `docs/api/goals.md`, `docs/api/namespace.md`, `docs/api/realtime.md`, `docs/api/session-history-snapshot.md`, `docs/api/session-message-queue.md`, `docs/api/session-run-targets.md`, `docs/api/subagents.md` |
| POST | `/api/v2/sessions` | `create_session` `rust/aa-server/src/routes/sessions.rs:1222` | `docs/api/attachments.md`, `docs/api/goals.md`, `docs/api/namespace.md`, `docs/api/realtime.md`, `docs/api/session-history-snapshot.md`, `docs/api/session-message-queue.md`, `docs/api/session-run-targets.md`, `docs/api/subagents.md` |
| POST | `/api/v2/sessions/archive` | `archive_many` `rust/aa-server/src/routes/sessions.rs:303` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/create-and-start` | `create_and_start_session` `rust/aa-server/src/routes/sessions.rs:1234` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/read` | `mark_read_many` `rust/aa-server/src/routes/sessions.rs:337` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/unarchive` | `unarchive_many` `rust/aa-server/src/routes/sessions.rs:320` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/{session_id}/attachments` | `upload_attachment` `rust/aa-server/src/routes/session_files.rs:378` | `docs/api/attachments.md`, `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/attachments/{file_id}` | `download_attachment` `rust/aa-server/src/routes/session_files.rs:641` | `docs/api/attachments.md`, `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/attachments/{file_id}/open` | `open_attachment` `rust/aa-server/src/routes/session_files.rs:679` | `docs/api/attachments.md`, `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/attachments/{file_id}/thumb` | `attachment_thumbnail` `rust/aa-server/src/routes/session_files.rs:702` | `docs/api/attachments.md`, `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/events` | `events` `rust/aa-server/src/routes/sessions.rs:132` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/goal` | `read` `rust/aa-server/src/routes/goals.rs:12` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/{session_id}/goal` | `execute` `rust/aa-server/src/routes/goals.rs:21` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/goal/operations/{operation_id}` | `operation` `rust/aa-server/src/routes/goals.rs:33` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/meta` | `meta` `rust/aa-server/src/routes/sessions.rs:41` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| PATCH | `/api/v2/sessions/{session_id}/meta` | `patch_meta` `rust/aa-server/src/routes/sessions.rs:242` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/planning` | `read` `rust/aa-server/src/routes/planning.rs:13` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/{session_id}/planning` | `execute` `rust/aa-server/src/routes/planning.rs:22` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/planning/operations/{operation_id}` | `operation` `rust/aa-server/src/routes/planning.rs:34` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/plans` | `plans` `rust/aa-server/src/routes/planning.rs:46` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/plans/{plan_id}/{revision}` | `plan` `rust/aa-server/src/routes/planning.rs:61` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/plans/{plan_id}/{revision}/markdown` | `plan_markdown` `rust/aa-server/src/routes/planning.rs:72` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/runtime/capabilities` | `runtime_capabilities` `rust/aa-server/src/routes/sessions.rs:834` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/runtime/catalogs/model` | `runtime_model_catalog` `rust/aa-server/src/routes/sessions.rs:1183` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/runtime/catalogs/permission` | `runtime_permission_catalog` `rust/aa-server/src/routes/sessions.rs:1195` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/runtime/commands` | `runtime_commands_list` `rust/aa-server/src/routes/sessions.rs:857` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/{session_id}/runtime/commands` | `runtime_command_execute` `rust/aa-server/src/routes/sessions.rs:923` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/{session_id}/runtime/interrupt` | `runtime_interrupt` `rust/aa-server/src/routes/sessions.rs:773` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/{session_id}/runtime/messages` | `runtime_message` `rust/aa-server/src/routes/sessions.rs:662` | `docs/api/attachments.md`, `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/runtime/notices` | `runtime_notices` `rust/aa-server/src/routes/sessions.rs:982` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/{session_id}/runtime/notices/{notice_id}/respond` | `runtime_notice_respond` `rust/aa-server/src/routes/sessions.rs:1055` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| DELETE | `/api/v2/sessions/{session_id}/runtime/queue` | `clear` `rust/aa-server/src/routes/queue.rs:31` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/runtime/queue` | `read` `rust/aa-server/src/routes/queue.rs:20` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| PUT | `/api/v2/sessions/{session_id}/runtime/queue/order` | `reorder` `rust/aa-server/src/routes/queue.rs:61` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/{session_id}/runtime/queue/resume` | `resume` `rust/aa-server/src/routes/queue.rs:43` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| DELETE | `/api/v2/sessions/{session_id}/runtime/queue/{message_id}` | `delete_item` `rust/aa-server/src/routes/queue.rs:79` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| PATCH | `/api/v2/sessions/{session_id}/runtime/queue/{message_id}` | `update_item` `rust/aa-server/src/routes/queue.rs:128` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/{session_id}/runtime/queue/{message_id}/retry` | `retry_item` `rust/aa-server/src/routes/queue.rs:90` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/{session_id}/runtime/queue/{message_id}/send-now` | `send_now` `rust/aa-server/src/routes/queue.rs:102` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| PATCH | `/api/v2/sessions/{session_id}/runtime/selections` | `patch_runtime_selections` `rust/aa-server/src/routes/sessions.rs:1207` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/runtime/state` | `runtime_state` `rust/aa-server/src/routes/sessions.rs:823` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/{session_id}/runtime/steer` | `runtime_steer` `rust/aa-server/src/routes/sessions.rs:722` | `docs/api/attachments.md`, `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/runtime/usage` | `runtime_usage` `rust/aa-server/src/routes/sessions.rs:1022` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/snapshot` | `snapshot` `rust/aa-server/src/routes/sessions.rs:150` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/subagents` | `subagents` `rust/aa-server/src/routes/sessions.rs:809` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| POST | `/api/v2/sessions/{session_id}/sync` | `sync_session` `rust/aa-server/src/routes/sessions.rs:1117` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| GET | `/api/v2/sessions/{session_id}/timeline` | `timeline` `rust/aa-server/src/routes/sessions.rs:66` | `docs/api/namespace.md`, `docs/api/realtime.md` |
| PUT | `/api/v2/usage/price` | `save_price` `rust/aa-server/src/routes/usage.rs:21` | - |
| GET | `/api/v2/usage/report` | `usage_report` `rust/aa-server/src/routes/usage_reports.rs:249` | - |
| GET | `/api/v2/usage/settings` | `settings` `rust/aa-server/src/routes/usage.rs:13` | - |
| POST | `/api/v2/ws-ticket` | `create_ws_ticket` `rust/aa-server/src/routes/realtime.rs:23` | `docs/api/realtime.md` |
| GET | `/login` | `index` `rust/aa-server/src/routes/web.rs:12` | - |
