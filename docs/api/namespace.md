# API v2 Namespace Migration

Agentary v2 serves product APIs under `/api/v2`.

The server also serves the desktop app's OAuth login page at `/` (compatible with `#/desktop-oauth`). Only API, SSE, and WebSocket endpoints live under `/api/v2`.

## Route Mapping

| Old root path | New v2 path |
| --- | --- |
| `/health` | `/api/v2/health` |
| `/auth/*` | `/api/v2/auth/*` |
| `/oauth/*` | `/api/v2/oauth/*` |
| `/admin/*` | `/api/v2/admin/*` |
| `/agents/*` | `/api/v2/agents/*` |
| `/connectors/*` | `/api/v2/connectors/*` |
| `/pairing/*` | `/api/v2/pairing/*` |
| `/sessions/*` | `/api/v2/sessions/*` |
| `/connector/*` | `/api/v2/connector/*` |

## Connector Migration

Connector config stores the server origin:

```json
{
  "serverUrl": "http://127.0.0.1:8000",
  "connectorId": "conn_xxx",
  "connectorToken": "cxt_xxx"
}
```

Start it with `aa-connector start --config connector.json`. Do not store `/api/v2` in `serverUrl`.

`connector.server.urls` owns endpoint construction through `api_v2_path()`,
`api_v2_url()`, and `ws_url()`. Connector HTTP and WebSocket calls now target:

- `POST /api/v2/connector/auth`
- `POST /api/v2/connector/ingest`
- `WS /api/v2/connector/ws`
- `GET /api/v2/connector/sessions/{session_id}/attachments/{file_id}/content`
- `PUT /api/v2/connector/fs/transfers/{transfer_id}`

Connector health probes use `/api/v2/health`.

Server-generated connector URLs, such as file transfer `uploadUrl` and runtime attachment `downloadUrl`, are also returned with `/api/v2` included. Connector URL helpers are idempotent for already-prefixed paths.

## Compatibility Rule

Do not add new root-level API routes in v2. If a route is product API, SSE, or WebSocket, mount it under `/api/v2`.
