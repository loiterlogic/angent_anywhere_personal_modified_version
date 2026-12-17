//! Connector workspace file and preview routes (`/api/v2/connectors/{id}/fs/*`).
//!
//! Mirrors Python `agent_server/api/connector_files.py`: ownership/online
//! checks, workspace path resolution, Connector RPC forwarding (`fs.readDir`,
//! `fs.prepareDownload`, `fs.readText`, `fs.writeFile`), single-use preview
//! tokens, and the ephemeral transfer relay.

use crate::error::ApiError;
use crate::fs_transfers::{FsTransfer, TransferChunk};
use crate::routes::session_files::content_disposition;
use crate::state::AppState;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, map::Map, Value};
use std::collections::BTreeMap;
use std::time::Duration;

pub const FS_PREVIEW_OPEN_TOKEN_KIND: &str = "fs_preview_open";
pub const FS_PREVIEW_ACCESS_TOKEN_KIND: &str = "fs_preview_access";
pub const FS_PREVIEW_OPEN_EXPIRES_IN: i64 = 5 * 60;
pub const FS_PREVIEW_ACCESS_EXPIRES_IN: i64 = 15 * 60;

const DEFAULT_READ_TEXT_MAX_BYTES: i64 = 1_048_576;
const MAX_READ_TEXT_BYTES: i64 = 4_194_304;

#[derive(Debug, Deserialize, Default)]
pub struct FsQuery {
    pub root: Option<String>,
    pub token: Option<String>,
    #[serde(rename = "previewAccessToken")]
    pub preview_access_token: Option<String>,
}

fn now_plus_seconds(seconds: i64) -> String {
    crate::time::format_utc(chrono::Utc::now() + chrono::Duration::seconds(seconds))
}

// ---------------------------------------------------------------------------
// Workspace path resolution (mirrors services/workspace.py)
// ---------------------------------------------------------------------------

fn looks_like_windows_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        || path.starts_with("\\\\")
        || path.starts_with("//")
        || (path.contains('\\') && !path.starts_with('/'))
}

fn clean_remote_path(path: &str) -> String {
    let value = path.trim();
    let bytes = value.as_bytes();
    let value = if bytes.len() >= 3
        && bytes[0] == b'/'
        && bytes[1].is_ascii_alphabetic()
        && bytes[2] == b':'
    {
        &value[1..]
    } else {
        value
    };
    if value.is_empty() {
        ".".to_string()
    } else {
        value.to_string()
    }
}

fn split_drive(path: &str) -> (&str, &str) {
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        (&path[..2], &path[2..])
    } else {
        ("", path)
    }
}

fn normpath_posix(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if let Some(last) = parts.last() {
                    if *last != ".." {
                        parts.pop();
                    } else if !absolute {
                        parts.push("..");
                    }
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    if absolute {
        format!("/{}", parts.join("/"))
    } else if parts.is_empty() {
        ".".to_string()
    } else {
        parts.join("/")
    }
}

fn normpath_windows(path: &str) -> String {
    let normalized = path.replace('/', "\\");
    let (drive, rest) = split_drive(&normalized);
    let absolute = rest.starts_with('\\');
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                if let Some(last) = parts.last() {
                    if *last != ".." {
                        parts.pop();
                    } else if !absolute {
                        parts.push("..");
                    }
                } else if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("\\");
    if !drive.is_empty() {
        format!("{drive}\\{joined}")
    } else if absolute {
        format!("\\{joined}")
    } else if joined.is_empty() {
        ".".to_string()
    } else {
        joined
    }
}

fn join_windows(root: &str, rest: &str) -> String {
    if rest.is_empty() {
        return root.to_string();
    }
    if rest.starts_with('\\') || rest.starts_with('/') || !split_drive(rest).0.is_empty() {
        return rest.to_string();
    }
    if root.is_empty() {
        rest.to_string()
    } else if root.ends_with('\\') || root.ends_with('/') {
        format!("{root}{rest}")
    } else {
        format!("{root}\\{rest}")
    }
}

pub fn resolve_workspace_path(root: Option<&str>, raw_path: &str) -> Result<String, ApiError> {
    let Some(root) = root.filter(|value| !value.is_empty()) else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            json!("session cwd is required"),
        ));
    };
    if looks_like_windows_path(root) {
        let root_path = normpath_windows(&clean_remote_path(root));
        let path = clean_remote_path(raw_path);
        if path.starts_with('~') {
            return Ok(path);
        }
        let (drive, _) = split_drive(&path);
        let resolved = if !drive.is_empty()
            && (path[drive.len()..].starts_with('/') || path[drive.len()..].starts_with('\\'))
        {
            path.clone()
        } else if path.starts_with('\\') || path.starts_with('/') {
            let (root_drive, _) = split_drive(&root_path);
            if root_drive.is_empty() {
                path.clone()
            } else {
                format!("{root_drive}{path}")
            }
        } else if !drive.is_empty() {
            let trimmed = path[drive.len()..].trim_start_matches(['\\', '/']);
            join_windows(&root_path, trimmed)
        } else {
            join_windows(&root_path, &path)
        };
        return Ok(normpath_windows(&resolved));
    }
    let root_path = normpath_posix(&clean_remote_path(root));
    let path = clean_remote_path(raw_path);
    if path.starts_with('~') {
        return Ok(path);
    }
    if path.starts_with('/') {
        return Ok(normpath_posix(&path));
    }
    Ok(normpath_posix(&format!("{root_path}/{path}")))
}

// ---------------------------------------------------------------------------
// Connector ownership / RPC helpers
// ---------------------------------------------------------------------------

async fn owned_connector(
    state: &AppState,
    user_id: &str,
    connector_id: &str,
) -> Result<crate::models::ConnectorView, ApiError> {
    crate::repo::connectors::get_connector(&state.pool, user_id, connector_id)
        .await
        .map_err(|_| ApiError::not_found("connector not found"))
}

async fn owned_online_connector(
    state: &AppState,
    user_id: &str,
    connector_id: &str,
) -> Result<crate::models::ConnectorView, ApiError> {
    let connector = owned_connector(state, user_id, connector_id).await?;
    if !state.connectors.is_online(connector_id).await {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            json!("connector is offline"),
        ));
    }
    Ok(connector)
}

fn connector_scope_id(connector_id: &str) -> String {
    format!("browse_{connector_id}")
}

fn connector_error(method: &str, error: crate::repo::connector_rpc::ConnectorRpcError) -> ApiError {
    use crate::repo::connector_rpc::ConnectorRpcError;
    match error {
        ConnectorRpcError::Offline | ConnectorRpcError::OfflineReason(_) => {
            ApiError::new(StatusCode::CONFLICT, json!("connector is offline"))
        }
        ConnectorRpcError::Timeout => ApiError::new(
            StatusCode::GATEWAY_TIMEOUT,
            json!(format!("{method} timed out")),
        ),
        ConnectorRpcError::Remote { code, message } => ApiError::new(
            StatusCode::BAD_GATEWAY,
            json!(if message.is_empty() { code } else { message }),
        ),
        other => ApiError::new(StatusCode::BAD_GATEWAY, json!(other.to_string())),
    }
}

async fn request_connector(
    state: &AppState,
    connector_id: &str,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, ApiError> {
    state
        .connectors
        .send_request(connector_id, method, params, timeout)
        .await
        .map_err(|error| connector_error(method, error))
}

// ---------------------------------------------------------------------------
// Request body / signed preview token helpers
// ---------------------------------------------------------------------------

fn parse_json_object(body: &Bytes) -> Result<Map<String, Value>, ApiError> {
    if body.is_empty() {
        return Ok(Map::new());
    }
    serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|value| value.as_object().cloned())
        .ok_or_else(|| ApiError::unprocessable("request body must be a JSON object"))
}

fn required_string(map: &Map<String, Value>, key: &str) -> Result<String, ApiError> {
    map.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| ApiError::unprocessable(format!("{key} is required")))
}

fn read_text_max_bytes(map: &Map<String, Value>) -> Result<i64, ApiError> {
    match map.get("maxBytes") {
        None | Some(Value::Null) => Ok(DEFAULT_READ_TEXT_MAX_BYTES),
        Some(value) => {
            let number = value
                .as_i64()
                .filter(|number| (1..=MAX_READ_TEXT_BYTES).contains(number))
                .ok_or_else(|| ApiError::unprocessable("maxBytes is out of range"))?;
            Ok(number)
        }
    }
}

struct PreviewPayload {
    user_id: String,
    connector_id: String,
    root: String,
    path: String,
}

fn preview_payload_from_token(
    auth: &crate::auth::AuthConfig,
    kind: &str,
    token: &str,
) -> Option<PreviewPayload> {
    let data = crate::repo::accounts::verify_signed_token(auth, kind, token)?;
    let field = |name: &str| {
        data.get(name)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    Some(PreviewPayload {
        user_id: field("user_id")?,
        connector_id: field("connector_id")?,
        root: field("root")?,
        path: field("path")?,
    })
}

fn preview_access_payload(state: &AppState, token: &str) -> Result<PreviewPayload, ApiError> {
    preview_payload_from_token(&state.auth, FS_PREVIEW_ACCESS_TOKEN_KIND, token)
        .ok_or_else(|| ApiError::unauthorized("invalid preview access token"))
}

fn create_preview_token(
    state: &AppState,
    kind: &str,
    payload: &PreviewPayload,
    expires_in: i64,
) -> String {
    let mut values = BTreeMap::new();
    values.insert("user_id".to_string(), json!(payload.user_id));
    values.insert("connector_id".to_string(), json!(payload.connector_id));
    values.insert("root".to_string(), json!(payload.root));
    values.insert("path".to_string(), json!(payload.path));
    crate::repo::accounts::create_signed_token(&state.auth, kind, values, expires_in)
}

async fn record_fs_preview_token(
    state: &AppState,
    token: &str,
    payload: &PreviewPayload,
    expires_at: &str,
) -> Result<(), ApiError> {
    let token_hash = crate::repo::auth::sha256_hex(token.as_bytes());
    let now = crate::time::utc_now();
    sqlx::query(
        "INSERT INTO fs_preview_tokens (token_hash, user_id, connector_id, root, path, \
         expires_at, created_at, consumed_at) VALUES ($1, $2, $3, $4, $5, $6, $7, NULL)",
    )
    .bind(&token_hash)
    .bind(&payload.user_id)
    .bind(&payload.connector_id)
    .bind(&payload.root)
    .bind(&payload.path)
    .bind(expires_at)
    .bind(&now)
    .execute(&state.pool)
    .await?;
    Ok(())
}

async fn consume_fs_preview_token(
    state: &AppState,
    token: &str,
    payload: &PreviewPayload,
) -> Result<bool, ApiError> {
    let token_hash = crate::repo::auth::sha256_hex(token.as_bytes());
    let now = crate::time::utc_now();
    let result = sqlx::query(
        "UPDATE fs_preview_tokens SET consumed_at = $2 WHERE token_hash = $1 \
         AND user_id = $3 AND connector_id = $4 AND root = $5 AND path = $6 \
         AND consumed_at IS NULL AND expires_at >= $2",
    )
    .bind(&token_hash)
    .bind(&now)
    .bind(&payload.user_id)
    .bind(&payload.connector_id)
    .bind(&payload.root)
    .bind(&payload.path)
    .execute(&state.pool)
    .await?;
    Ok(result.rows_affected() == 1)
}

async fn prepare_download(
    state: &AppState,
    connector_id: &str,
    root: &str,
    path: &str,
) -> Result<(Value, std::sync::Arc<FsTransfer>), ApiError> {
    let result = request_connector(
        state,
        connector_id,
        "fs.prepareDownload",
        json!({
            "sessionId": connector_scope_id(connector_id),
            "root": root,
            "path": path,
        }),
        Duration::from_secs(30),
    )
    .await?;
    let Some(object) = result.as_object() else {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            json!("invalid fs.prepareDownload response"),
        ));
    };
    let result_path = object
        .get("path")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| path.to_string());
    let fallback_name = path.rsplit('/').next().unwrap_or("").to_string();
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if fallback_name.is_empty() {
                "download".to_string()
            } else {
                fallback_name
            }
        });
    let size = object.get("size").and_then(Value::as_i64).unwrap_or(0);
    let sha256 = object
        .get("sha256")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let media_type = object
        .get("mediaType")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("application/octet-stream")
        .to_string();
    let transfer = state
        .fs_transfers
        .create(
            connector_id,
            root,
            &result_path,
            &name,
            size,
            &sha256,
            &media_type,
        )
        .await;
    Ok((result, transfer))
}

fn transfer_download_url(
    connector_id: &str,
    transfer: &FsTransfer,
    preview: Option<&str>,
) -> String {
    let base = format!(
        "/api/v2/connectors/{connector_id}/fs/transfers/{}?token={}",
        transfer.meta.transfer_id, transfer.meta.token
    );
    match preview {
        Some(token) => format!(
            "{base}&previewAccessToken={}",
            crate::routes::session_files::percent_encode(token)
        ),
        None => base,
    }
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// `POST /api/v2/connectors/{connector_id}/fs/list`
pub async fn connector_fs_list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
    Query(query): Query<FsQuery>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let user_id = crate::routes::require_user(&state, &headers).await?;
    let connector = owned_online_connector(&state, &user_id, &connector_id).await?;
    let payload = parse_json_object(&body)?;
    let root_value = query
        .root
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            payload
                .get("root")
                .and_then(Value::as_str)
                .filter(|value| !value.trim().is_empty())
                .map(str::to_string)
        })
        .ok_or_else(|| ApiError::unprocessable("root is required"))?;
    let raw_path = match payload.get("path") {
        None => ".".to_string(),
        Some(Value::String(value)) => value.clone(),
        Some(_) => return Err(ApiError::unprocessable("path must be a string")),
    };
    let path = if connector.device_os.as_deref() == Some("windows") && raw_path.is_empty() {
        String::new()
    } else {
        resolve_workspace_path(Some(&root_value), &raw_path)?
    };
    let result = request_connector(
        &state,
        &connector_id,
        "fs.readDir",
        json!({
            "sessionId": connector_scope_id(&connector_id),
            "root": root_value,
            "path": path,
        }),
        Duration::from_secs(30),
    )
    .await?;
    Ok(Json(json!({"ok": true, "result": result})))
}

/// `POST /api/v2/connectors/{connector_id}/fs/read`
pub async fn connector_fs_read(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
    Query(query): Query<FsQuery>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let user_id = crate::routes::require_user(&state, &headers).await?;
    owned_online_connector(&state, &user_id, &connector_id).await?;
    let root = query
        .root
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::unprocessable("root is required"))?;
    let payload = parse_json_object(&body)?;
    let raw_path = required_string(&payload, "path")?;
    let path = resolve_workspace_path(Some(&root), &raw_path)?;
    let (result, transfer) = prepare_download(&state, &connector_id, &root, &path).await?;
    let mut merged = result.as_object().cloned().unwrap_or_default();
    merged.insert("transferId".into(), json!(transfer.meta.transfer_id));
    merged.insert("token".into(), json!(transfer.meta.token));
    merged.insert(
        "downloadUrl".into(),
        json!(transfer_download_url(&connector_id, &transfer, None)),
    );
    Ok(Json(json!({"ok": true, "result": merged})))
}

/// `POST /api/v2/connectors/{connector_id}/fs/preview-token`
pub async fn connector_fs_preview_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
    Query(query): Query<FsQuery>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let user_id = crate::routes::require_user(&state, &headers).await?;
    owned_connector(&state, &user_id, &connector_id).await?;
    let root = query
        .root
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::unprocessable("root is required"))?;
    let payload = parse_json_object(&body)?;
    let raw_path = required_string(&payload, "path")?;
    let path = resolve_workspace_path(Some(&root), &raw_path)?;
    let preview = PreviewPayload {
        user_id,
        connector_id: connector_id.clone(),
        root: root.clone(),
        path: path.clone(),
    };
    let token = create_preview_token(
        &state,
        FS_PREVIEW_OPEN_TOKEN_KIND,
        &preview,
        FS_PREVIEW_OPEN_EXPIRES_IN,
    );
    let expires_at = now_plus_seconds(FS_PREVIEW_OPEN_EXPIRES_IN);
    record_fs_preview_token(&state, &token, &preview, &expires_at).await?;
    Ok(Json(json!({
        "previewToken": token,
        "expiresAt": expires_at,
        "serverTime": crate::time::utc_now(),
    })))
}

/// `POST /api/v2/connectors/{connector_id}/fs/readText`
pub async fn connector_fs_read_text(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
    Query(query): Query<FsQuery>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let user_id = crate::routes::require_user(&state, &headers).await?;
    owned_online_connector(&state, &user_id, &connector_id).await?;
    let root = query
        .root
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::unprocessable("root is required"))?;
    let payload = parse_json_object(&body)?;
    let raw_path = required_string(&payload, "path")?;
    let max_bytes = read_text_max_bytes(&payload)?;
    let path = resolve_workspace_path(Some(&root), &raw_path)?;
    let result = request_connector(
        &state,
        &connector_id,
        "fs.readText",
        json!({
            "sessionId": connector_scope_id(&connector_id),
            "root": root,
            "path": path,
            "maxBytes": max_bytes,
        }),
        Duration::from_secs(30),
    )
    .await?;
    let mut merged = result.as_object().cloned().unwrap_or_default();
    merged.insert("serverTime".into(), json!(crate::time::utc_now()));
    Ok(Json(Value::Object(merged)))
}

/// `POST /api/v2/connectors/{connector_id}/fs/write`
pub async fn connector_fs_write(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
    Query(query): Query<FsQuery>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let user_id = crate::routes::require_user(&state, &headers).await?;
    owned_online_connector(&state, &user_id, &connector_id).await?;
    let root = query
        .root
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::unprocessable("root is required"))?;
    let payload = parse_json_object(&body)?;
    let raw_path = required_string(&payload, "path")?;
    let content = payload
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::unprocessable("content is required"))?
        .to_string();
    let encoding = match payload.get("encoding") {
        None | Some(Value::Null) => "utf8".to_string(),
        Some(Value::String(value)) if value == "utf8" || value == "utf-8" => value.clone(),
        Some(_) => return Err(ApiError::unprocessable("encoding must be utf8 or utf-8")),
    };
    let if_match = match payload.get("ifMatch") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) if value.len() == 64 => Some(value.clone()),
        Some(_) => return Err(ApiError::unprocessable("ifMatch must be 64 characters")),
    };
    let path = resolve_workspace_path(Some(&root), &raw_path)?;
    let mut params = serde_json::Map::new();
    params.insert("sessionId".into(), json!(connector_scope_id(&connector_id)));
    params.insert("root".into(), json!(root));
    params.insert("path".into(), json!(path));
    params.insert("content".into(), json!(content));
    params.insert("encoding".into(), json!(encoding));
    if let Some(if_match) = if_match {
        params.insert("ifMatch".into(), json!(if_match));
    }
    let result = request_connector(
        &state,
        &connector_id,
        "fs.writeFile",
        Value::Object(params),
        Duration::from_secs(30),
    )
    .await?;
    Ok(Json(json!({"ok": true, "result": result})))
}

/// `POST /api/v2/connectors/fs/preview-session`
pub async fn create_connector_fs_preview_session(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let map = payload.as_object().cloned().unwrap_or_default();
    let token = required_string(&map, "previewToken")?;
    let Some(preview) = preview_payload_from_token(&state.auth, FS_PREVIEW_OPEN_TOKEN_KIND, &token)
    else {
        return Err(ApiError::bad_request("invalid preview token"));
    };
    let consumed = consume_fs_preview_token(&state, &token, &preview).await?;
    if !consumed {
        return Err(ApiError::bad_request(
            "preview token was already used or expired",
        ));
    }
    let access_token = create_preview_token(
        &state,
        FS_PREVIEW_ACCESS_TOKEN_KIND,
        &preview,
        FS_PREVIEW_ACCESS_EXPIRES_IN,
    );
    Ok(Json(json!({
        "previewAccessToken": access_token,
        "expiresAt": now_plus_seconds(FS_PREVIEW_ACCESS_EXPIRES_IN),
        "connectorId": preview.connector_id,
        "root": preview.root,
        "path": preview.path,
        "serverTime": crate::time::utc_now(),
    })))
}

/// `POST /api/v2/connectors/fs/preview/readText`
pub async fn connector_fs_preview_read_text(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let map = payload.as_object().cloned().unwrap_or_default();
    let token = required_string(&map, "previewAccessToken")?;
    let max_bytes = read_text_max_bytes(&map)?;
    let preview = preview_access_payload(&state, &token)?;
    owned_online_connector(&state, &preview.user_id, &preview.connector_id).await?;
    let result = request_connector(
        &state,
        &preview.connector_id,
        "fs.readText",
        json!({
            "sessionId": connector_scope_id(&preview.connector_id),
            "root": preview.root,
            "path": preview.path,
            "maxBytes": max_bytes,
        }),
        Duration::from_secs(30),
    )
    .await?;
    let mut merged = result.as_object().cloned().unwrap_or_default();
    merged.insert("serverTime".into(), json!(crate::time::utc_now()));
    Ok(Json(Value::Object(merged)))
}

/// `POST /api/v2/connectors/fs/preview/read`
pub async fn connector_fs_preview_read(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let map = payload.as_object().cloned().unwrap_or_default();
    let token = required_string(&map, "previewAccessToken")?;
    let preview = preview_access_payload(&state, &token)?;
    owned_online_connector(&state, &preview.user_id, &preview.connector_id).await?;
    let (result, transfer) =
        prepare_download(&state, &preview.connector_id, &preview.root, &preview.path).await?;
    let mut merged = result.as_object().cloned().unwrap_or_default();
    merged.insert("transferId".into(), json!(transfer.meta.transfer_id));
    merged.insert("token".into(), json!(transfer.meta.token));
    merged.insert(
        "downloadUrl".into(),
        json!(transfer_download_url(
            &preview.connector_id,
            &transfer,
            Some(&token)
        )),
    );
    Ok(Json(json!({"ok": true, "result": merged})))
}

/// `GET /api/v2/connectors/{connector_id}/fs/transfers/{transfer_id}`
pub async fn connector_fs_transfer_download(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, transfer_id)): Path<(String, String)>,
    Query(query): Query<FsQuery>,
) -> Result<Response, ApiError> {
    let token = query
        .token
        .ok_or_else(|| ApiError::unprocessable("token is required"))?;
    let transfer = state.fs_transfers.get(&transfer_id, &token).await;
    let user_id = if let Some(preview_token) = query.preview_access_token.as_deref() {
        let preview = preview_access_payload(&state, preview_token)?;
        let allowed = transfer.as_ref().is_some_and(|transfer| {
            transfer.meta.connector_id == connector_id
                && preview.connector_id == connector_id
                && preview.root == transfer.meta.root
                && preview.path == transfer.meta.path
        });
        if !allowed {
            return Err(ApiError::not_found("transfer not found"));
        }
        preview.user_id
    } else {
        user_id_from_authorization(&state, &headers)?
    };
    owned_online_connector(&state, &user_id, &connector_id).await?;
    let Some(transfer) = transfer else {
        return Err(ApiError::not_found("transfer not found"));
    };
    if transfer.meta.connector_id != connector_id {
        return Err(ApiError::not_found("transfer not found"));
    }
    request_connector(
        &state,
        &connector_id,
        "fs.uploadPreparedDownload",
        json!({
            "sessionId": connector_scope_id(&connector_id),
            "transferId": transfer.meta.transfer_id,
            "token": transfer.meta.token,
            "uploadUrl": format!("/api/v2/connector/fs/transfers/{}", transfer.meta.transfer_id),
            "root": transfer.meta.root,
            "path": transfer.meta.path,
        }),
        Duration::from_secs(10),
    )
    .await?;

    let Some(receiver) = transfer.take_receiver().await else {
        return Err(ApiError::not_found("transfer not found"));
    };
    let deadline = transfer.deadline();
    let stream = futures_util::stream::unfold(
        (receiver, deadline),
        |(mut receiver, deadline)| async move {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return None;
            }
            match tokio::time::timeout(remaining, receiver.recv()).await {
                Ok(Some(TransferChunk::Data(bytes))) => {
                    Some((Ok::<Bytes, std::io::Error>(bytes), (receiver, deadline)))
                }
                _ => None,
            }
        },
    );
    let body = Body::from_stream(stream);
    let mut response = Response::new(body);
    let response_headers = response.headers_mut();
    let media_type = if transfer.meta.media_type.is_empty() {
        "application/octet-stream"
    } else {
        transfer.meta.media_type.as_str()
    };
    if let Ok(value) = HeaderValue::from_str(media_type) {
        response_headers.insert(header::CONTENT_TYPE, value);
    }
    let name = if transfer.meta.name.is_empty() {
        transfer_id.clone()
    } else {
        transfer.meta.name.clone()
    };
    if let Ok(value) = HeaderValue::from_str(&content_disposition("attachment", &name)) {
        response_headers.insert(header::CONTENT_DISPOSITION, value);
    }
    response_headers.insert(
        "x-file-name",
        HeaderValue::from_bytes(crate::routes::session_files::latin1_safe(&name).as_bytes())
            .unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    response_headers.insert(
        "x-file-sha256",
        HeaderValue::from_str(&transfer.meta.sha256)
            .unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    response_headers.insert(
        "x-file-size",
        HeaderValue::from_str(&transfer.meta.size.to_string())
            .unwrap_or_else(|_| HeaderValue::from_static("0")),
    );
    Ok(response)
}

fn user_id_from_authorization(state: &AppState, headers: &HeaderMap) -> Result<String, ApiError> {
    let value = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| ApiError::unauthorized("missing user access token"))?;
    let token = value
        .strip_prefix("Bearer ")
        .ok_or_else(|| ApiError::unauthorized("missing user access token"))?;
    state
        .auth
        .verify_user_access_token(token)
        .ok_or_else(|| ApiError::unauthorized("invalid user access token"))
}

/// `PUT /api/v2/connector/fs/transfers/{transfer_id}` — connector upload side
/// of the relay. Streams the body into the transfer's bounded channel.
pub async fn connector_fs_transfer_upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(transfer_id): Path<String>,
    Query(query): Query<FsQuery>,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let (connector_id, _owner) = crate::routes::require_connector(&state, &headers).await?;
    let token = query
        .token
        .ok_or_else(|| ApiError::unprocessable("token is required"))?;
    let now = crate::time::utc_now();
    let _ = sqlx::query("UPDATE connectors SET last_seen_at = $2, updated_at = $2 WHERE id = $1")
        .bind(&connector_id)
        .bind(&now)
        .execute(&state.pool)
        .await;
    let Some(transfer) = state.fs_transfers.get(&transfer_id, &token).await else {
        return Err(ApiError::not_found("transfer not found"));
    };
    if transfer.meta.connector_id != connector_id {
        return Err(ApiError::not_found("transfer not found"));
    }
    let mut stream = Box::pin(body.into_data_stream());
    while let Some(chunk) = stream.next().await {
        match chunk {
            Ok(bytes) => {
                if !transfer.send(TransferChunk::Data(bytes)).await {
                    return Err(ApiError::not_found("transfer not found"));
                }
            }
            Err(_) => {
                transfer.send(TransferChunk::Error).await;
                return Err(ApiError::bad_request("invalid transfer body"));
            }
        }
    }
    if !transfer.send(TransferChunk::End).await {
        return Err(ApiError::not_found("transfer not found"));
    }
    Ok(Json(json!({"status": "accepted"})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_posix_paths() {
        assert_eq!(
            resolve_workspace_path(Some("/repo"), "src").unwrap(),
            "/repo/src"
        );
        assert_eq!(
            resolve_workspace_path(Some("/repo"), "/etc/hosts").unwrap(),
            "/etc/hosts"
        );
        assert_eq!(resolve_workspace_path(Some("/repo"), "~/x").unwrap(), "~/x");
        assert_eq!(
            resolve_workspace_path(Some("/repo/"), "./a/../b").unwrap(),
            "/repo/b"
        );
        assert!(resolve_workspace_path(None, "x").is_err());
        assert!(resolve_workspace_path(Some(""), "x").is_err());
    }

    #[test]
    fn resolves_windows_paths() {
        assert_eq!(
            resolve_workspace_path(Some(r"C:\Users\admin"), ".").unwrap(),
            r"C:\Users\admin"
        );
        assert_eq!(
            resolve_workspace_path(
                Some(r"C:\Users\admin"),
                "/C:/Users/admin/agent-server/README.md"
            )
            .unwrap(),
            r"C:\Users\admin\agent-server\README.md"
        );
        assert_eq!(
            resolve_workspace_path(Some(r"C:\Users\admin"), "sub\\file.txt").unwrap(),
            r"C:\Users\admin\sub\file.txt"
        );
        assert_eq!(resolve_workspace_path(Some("~"), ".").unwrap(), "~");
    }
}
