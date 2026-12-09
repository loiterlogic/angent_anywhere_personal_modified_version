# API v2 Namespace Migration

Agents Anywhere v2 serves product APIs under `/api/v2`.

The server also serves the DSH plugin login page at `/`. Only API, SSE, and WebSocket endpoints live under `/api/v2`.

## Route Mapping

| Old root path | New v2 path |
| --- | --- |
| `/health` | `/api/v2/health` |
| `/auth/*` | `/api/v2/auth/*` |
| `/oauth/*` | `/api/v2/oauth/*` |
| `/.well-known/oauth-authorization-server` | `/api/v2/.well-known/oauth-authorization-server` |
| `/admin/*` | `/api/v2/admin/*` |
| `/agents/*` | `/api/v2/agents/*` |
| `/connectors/*` | `/api/v2/connectors/*` |
| `/pairing/*` | `/api/v2/pairing/*` |
| `/sessions/*` | `/api/v2/sessions/*` |
| `/connector/*` | `/api/v2/connector/*` |

## Connector Migration

Connector config still stores the server origin:

```bash
uvx anywhere-cli configure \
  --server-url http://127.0.0.1:8000 \
  --connector-id conn_xxx \
  --connector-token cxt_xxx
```

Do not store `/api/v2` in `serverUrl`.

`connector.server.urls` owns endpoint construction through `api_v2_path()`,
`api_v2_url()`, and `ws_url()`. Connector HTTP and WebSocket calls now target:

- `POST /api/v2/connector/auth`
- `POST /api/v2/connector/ingest`
- `WS /api/v2/connector/ws`
- `GET /api/v2/connector/sessions/{session_id}/attachments/{file_id}/content`
- `PUT /api/v2/connector/fs/transfers/{transfer_id}`
- `WS /api/v2/connector/terminals/{terminal_id}/relay`

Connector health probes use `/api/v2/health`.

Server-generated connector URLs, such as file transfer `uploadUrl` and runtime attachment `downloadUrl`, are also returned with `/api/v2` included. Connector URL helpers are idempotent for already-prefixed paths.

## Compatibility Rule

Do not add new root-level API routes in v2. If a route is product API, SSE, or WebSocket, mount it under `/api/v2`.
