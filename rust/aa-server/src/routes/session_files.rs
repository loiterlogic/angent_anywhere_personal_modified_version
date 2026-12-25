//! Session attachment routes.
//!
//! Mirrors Python `agent_server/api/sessions_fs.py` (+ `services/attachments.py`):
//! user uploads (`POST /sessions/{id}/attachments`), JSON download with base64
//! content, inline `open`, and WebP `thumb`.

use crate::error::ApiError;
use crate::files::{self, FileError};
use crate::routes::{bearer_token, require_user};
use crate::state::AppState;
use crate::thumbnails;
use axum::body::{Body, Bytes};
use axum::extract::{Multipart, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;
use futures_util::stream;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::path::Path as IoPath;
use std::time::Duration;
use tokio::io::AsyncReadExt;

pub const MAX_UPLOAD_FILES_PER_REQUEST: usize = 6;
pub const MAX_UPLOAD_FILE_BYTES: u64 = 25 * 1024 * 1024;
pub const FILE_OPEN_EXPIRES_IN: i64 = 300;
pub const CACHE_CONTROL_IMMUTABLE: &str = "private, max-age=31536000, immutable";
pub const STREAM_CHUNK_BYTES: usize = 64 * 1024;

fn file_error(error: FileError) -> ApiError {
    match error {
        FileError::NotFound => ApiError::not_found("file not found"),
        FileError::Invalid(message) => ApiError::internal(message),
        FileError::Empty => ApiError::unprocessable("upload is empty"),
        FileError::TooLarge(limit) => ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            json!(format!("upload exceeds {limit} bytes")),
        ),
        FileError::Io(message) => ApiError::internal(message),
    }
}

/// `_validate_file_id`: anything not shaped like `file_*` is simply not found.
fn validate_attachment_file_id(file_id: &str) -> Result<(), ApiError> {
    if file_id.contains('/') || file_id.contains('\\') || !file_id.starts_with("file_") {
        return Err(ApiError::not_found("file not found"));
    }
    Ok(())
}

async fn owned_session_exists(
    state: &AppState,
    user_id: &str,
    session_id: &str,
) -> Result<bool, ApiError> {
    Ok(
        crate::repo::sessions::get_session(&state.pool, user_id, session_id)
            .await?
            .is_some(),
    )
}

fn verify_bytes(data: &[u8], metadata: &Value) -> Result<(), ApiError> {
    let expected = metadata
        .get("sha256")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let size = metadata.get("size").and_then(Value::as_u64);
    if files::sha256_hex(data) != expected || size != Some(data.len() as u64) {
        return Err(ApiError::internal(
            "stored file metadata does not match content",
        ));
    }
    Ok(())
}

pub(crate) async fn verify_local_file(path: &IoPath, metadata: &Value) -> Result<(), ApiError> {
    let expected = metadata
        .get("sha256")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if expected.is_empty() {
        return Ok(());
    }
    let path = path.to_path_buf();
    let expected = expected.to_string();
    let actual = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
        use sha2::{Digest, Sha256};
        let mut file = std::fs::File::open(&path)?;
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 1024 * 1024];
        loop {
            let read = std::io::Read::read(&mut file, &mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        let digest = hasher.finalize();
        let mut output = String::with_capacity(digest.len() * 2);
        for byte in digest {
            output.push_str(&format!("{byte:02x}"));
        }
        Ok(output)
    })
    .await
    .map_err(|_| ApiError::internal("attachment integrity check failed"))?
    .map_err(|_| ApiError::internal("attachment integrity check failed"))?;
    if actual != expected {
        return Err(ApiError::internal("attachment integrity check failed"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Header helpers (same wire format as Python sessions_fs.py)
// ---------------------------------------------------------------------------

fn ascii_filename_fallback(value: &str) -> String {
    let filtered: String = value.chars().filter(|c| c.is_ascii()).collect();
    let trimmed = filtered.trim();
    if trimmed.is_empty() {
        "attachment".to_string()
    } else {
        trimmed.to_string()
    }
}

fn quoted_filename(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// `urllib.parse.quote(value, safe="")`.
pub(crate) fn percent_encode(value: &str) -> String {
    let mut output = String::new();
    for byte in value.as_bytes() {
        let keep = matches!(
            *byte,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~'
        );
        if keep {
            output.push(*byte as char);
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

pub fn content_disposition(disposition: &str, filename: &str) -> String {
    let ascii_name = ascii_filename_fallback(filename);
    let utf8_name = percent_encode(filename);
    format!(
        "{disposition}; filename={}; filename*=UTF-8''{}",
        quoted_filename(&ascii_name),
        utf8_name
    )
}

pub(crate) fn latin1_safe(value: &str) -> String {
    value
        .chars()
        .map(|c| if (c as u32) <= 0xFF { c } else { '?' })
        .collect()
}

fn header_value(value: &str) -> HeaderValue {
    HeaderValue::from_bytes(latin1_safe(value).as_bytes())
        .unwrap_or_else(|_| HeaderValue::from_static(""))
}

pub(crate) fn if_none_match(headers: &HeaderMap, etag: &str) -> bool {
    let Some(header_value) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    header_value.split(',').any(|tag| {
        let tag = tag.trim();
        tag == "*" || tag == etag || tag == format!("W/{etag}")
    })
}

pub(crate) async fn file_body(path: &IoPath) -> Result<Body, ApiError> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| ApiError::not_found("file not found"))?;
    let body_stream = stream::unfold(file, |mut file| async move {
        let mut buffer = vec![0u8; STREAM_CHUNK_BYTES];
        match file.read(&mut buffer).await {
            Ok(0) => None,
            Ok(read) => {
                buffer.truncate(read);
                Some((Ok::<Bytes, std::io::Error>(Bytes::from(buffer)), file))
            }
            Err(error) => Some((Err(error), file)),
        }
    });
    Ok(Body::from_stream(body_stream))
}

/// Stream one stored blob from disk with the Python attachment headers.
async fn attachment_stream_response(
    request_headers: &HeaderMap,
    path: &IoPath,
    metadata: &Value,
) -> Result<Response, ApiError> {
    let name = metadata
        .get("name")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| {
            path.file_name()
                .and_then(|value| value.to_str())
                .unwrap_or("attachment")
        })
        .to_string();
    let sha256 = metadata
        .get("sha256")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if !sha256.is_empty() {
        let etag = format!("\"{sha256}\"");
        if if_none_match(request_headers, &etag) {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::NOT_MODIFIED;
            response
                .headers_mut()
                .insert(header::ETAG, header_value(&etag));
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static(CACHE_CONTROL_IMMUTABLE),
            );
            return Ok(response);
        }
    }
    let body = file_body(path).await?;
    let mut response = Response::new(body);
    let headers = response.headers_mut();
    let media_type = metadata
        .get("mediaType")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("application/octet-stream");
    if let Ok(value) = HeaderValue::from_str(media_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    if let Ok(value) = HeaderValue::from_str(&content_disposition("inline", &name)) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    headers.insert("x-file-name", header_value(&name));
    headers.insert("x-file-sha256", header_value(&sha256));
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_CONTROL_IMMUTABLE),
    );
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if !sha256.is_empty() {
        headers.insert(header::ETAG, header_value(&format!("\"{sha256}\"")));
    }
    Ok(response)
}

// ---------------------------------------------------------------------------
// Auth helpers
// ---------------------------------------------------------------------------

fn user_id_from_header_or_query(
    state: &AppState,
    headers: &HeaderMap,
    token: Option<&str>,
) -> Result<String, ApiError> {
    if let Some(authorization) = bearer_token(headers) {
        if let Some(user_id) = state.auth.verify_user_access_token(authorization) {
            return Ok(user_id);
        }
    }
    if let Some(token) = token {
        if let Some(user_id) = state.auth.verify_user_access_token(token) {
            return Ok(user_id);
        }
    }
    Err(ApiError::unauthorized("invalid user access token"))
}

async fn authorize_user_file(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    file_id: &str,
) -> Result<(), ApiError> {
    if !owned_session_exists(state, user_id, session_id).await? {
        return Err(ApiError::not_found("file not found"));
    }
    validate_attachment_file_id(file_id)
}

// ---------------------------------------------------------------------------
// Routes
// ---------------------------------------------------------------------------

fn guess_media_type(name: &str) -> String {
    let extension = IoPath::new(name)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let guessed = match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "txt" | "log" => "text/plain",
        "md" => "text/markdown",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "svg" => "image/svg+xml",
        "zip" => "application/zip",
        _ => "",
    };
    guessed.to_string()
}

fn uploaded_attachment_view(session_id: &str, saved: &Value) -> Value {
    let file_id = saved.get("fileId").and_then(Value::as_str).unwrap_or("");
    let name = saved.get("name").and_then(Value::as_str).unwrap_or(file_id);
    let media_type = saved
        .get("mediaType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut view = Map::new();
    view.insert("fileId".into(), json!(file_id));
    view.insert("sessionId".into(), json!(session_id));
    view.insert("name".into(), json!(name));
    view.insert(
        "size".into(),
        saved.get("size").cloned().unwrap_or(json!(0)),
    );
    view.insert(
        "sha256".into(),
        saved.get("sha256").cloned().unwrap_or(json!("")),
    );
    view.insert("mediaType".into(), json!(media_type));
    view.insert(
        "createdAt".into(),
        saved.get("createdAt").cloned().unwrap_or(json!("")),
    );
    view.insert(
        "downloadUrl".into(),
        json!(format!(
            "/api/v2/sessions/{session_id}/attachments/{file_id}"
        )),
    );
    view.insert(
        "openUrl".into(),
        json!(format!(
            "/api/v2/sessions/{session_id}/attachments/{file_id}/open"
        )),
    );
    view.insert(
        "thumbnailUrl".into(),
        json!(if thumbnails::is_supported_media_type(media_type) {
            format!("/api/v2/sessions/{session_id}/attachments/{file_id}/thumb?w=512")
        } else {
            String::new()
        }),
    );
    Value::Object(view)
}

/// `POST /api/v2/sessions/{session_id}/attachments` — multipart upload of 1–6
/// files (25 MiB each); streams each field straight to disk while hashing.
pub async fn upload_attachment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if !owned_session_exists(&state, &user_id, &session_id).await? {
        return Err(ApiError::not_found("session not found"));
    }

    let mut attachments: Vec<Value> = Vec::new();
    let mut seen_files: usize = 0;
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|_| ApiError::bad_request("invalid multipart body"))?
    {
        if field.name() != Some("files") {
            continue;
        }
        seen_files += 1;
        if seen_files > MAX_UPLOAD_FILES_PER_REQUEST {
            return Err(ApiError::unprocessable(format!(
                "at most {MAX_UPLOAD_FILES_PER_REQUEST} files per request"
            )));
        }
        let name = field
            .file_name()
            .filter(|value| !value.is_empty())
            .unwrap_or("attachment")
            .to_string();
        let media_type = field
            .content_type()
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| guess_media_type(&name));
        let created_at = crate::time::utc_now();
        let file_id = files::new_file_id();
        let metadata = files::file_metadata(
            &file_id,
            &session_id,
            &name,
            &media_type,
            "user",
            &created_at,
        );
        let mut writer = state
            .files
            .start_stream(&session_id, &file_id, Some(MAX_UPLOAD_FILE_BYTES))
            .await
            .map_err(file_error)?;
        loop {
            let chunk = match field.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(_) => {
                    writer.abort().await;
                    return Err(ApiError::bad_request("invalid multipart body"));
                }
            };
            if let Err(error) = writer.push(&chunk).await {
                match error {
                    FileError::TooLarge(limit) => {
                        return Err(ApiError::new(
                            StatusCode::PAYLOAD_TOO_LARGE,
                            json!(format!("file '{name}' exceeds {limit} bytes")),
                        ))
                    }
                    other => return Err(file_error(other)),
                }
            }
        }
        let saved = match writer.finish(metadata).await {
            Ok(saved) => saved,
            Err(FileError::Empty) => {
                return Err(ApiError::unprocessable(format!("file '{name}' is empty")))
            }
            Err(other) => return Err(file_error(other)),
        };
        if thumbnails::is_supported_media_type(&media_type) {
            let state_clone = state.clone();
            let warm_session = session_id.clone();
            let warm_file = file_id.clone();
            tokio::spawn(async move {
                let _ = tokio::time::timeout(Duration::from_secs(30), async move {
                    if let Ok(blob) = state_clone
                        .files
                        .local_path(&warm_session, &warm_file)
                        .await
                    {
                        let _ = thumbnails::ensure_thumbnail(
                            &blob,
                            thumbnails::DEFAULT_THUMBNAIL_WIDTH,
                        )
                        .await;
                    }
                })
                .await;
            });
        }
        attachments.push(uploaded_attachment_view(&session_id, &saved));
    }
    if attachments.is_empty() {
        return Err(ApiError::unprocessable("no files were uploaded"));
    }
    Ok(Json(json!({
        "attachments": attachments,
        "serverTime": crate::time::utc_now(),
    })))
}

/// `POST /api/v2/attachment-uploads` — multipart upload of 1–6 files for a
/// session that does not exist yet. Returns an `uploadId`; create-and-start
/// claims `{uploadId, fileId}` references into the new session store.
pub async fn upload_draft_attachment(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if let Err(error) = crate::repo::attachments::prune_expired_uploads(&state).await {
        tracing::warn!(%error, "failed to prune expired attachment drafts");
    }
    let upload_id = crate::repo::accounts::random_hex(16);
    let namespace = format!("upload_{upload_id}");
    let mut attachments: Vec<Value> = Vec::new();
    let mut rows: Vec<(String, String, String, u64, String)> = Vec::new();
    let mut seen_files: usize = 0;
    let cleanup = |state: &AppState, namespace: &str| {
        let state = state.clone();
        let namespace = namespace.to_string();
        async move {
            let _ = state.files.delete_session(&namespace).await;
        }
    };
    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|_| ApiError::bad_request("invalid multipart body"))?
    {
        if field.name() != Some("files") {
            continue;
        }
        seen_files += 1;
        if seen_files > MAX_UPLOAD_FILES_PER_REQUEST {
            cleanup(&state, &namespace).await;
            return Err(ApiError::unprocessable(format!(
                "at most {MAX_UPLOAD_FILES_PER_REQUEST} files per request"
            )));
        }
        let name = field
            .file_name()
            .filter(|value| !value.is_empty())
            .unwrap_or("attachment")
            .to_string();
        let media_type = field
            .content_type()
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| guess_media_type(&name));
        let file_id = files::new_file_id();
        let metadata = crate::repo::attachments::draft_metadata(
            &file_id,
            &namespace,
            &name,
            &media_type,
            &user_id,
        );
        let mut writer = state
            .files
            .start_stream(&namespace, &file_id, Some(MAX_UPLOAD_FILE_BYTES))
            .await
            .map_err(file_error)?;
        loop {
            let chunk = match field.chunk().await {
                Ok(Some(chunk)) => chunk,
                Ok(None) => break,
                Err(_) => {
                    writer.abort().await;
                    cleanup(&state, &namespace).await;
                    return Err(ApiError::bad_request("invalid multipart body"));
                }
            };
            if let Err(error) = writer.push(&chunk).await {
                writer.abort().await;
                cleanup(&state, &namespace).await;
                return match error {
                    FileError::TooLarge(limit) => Err(ApiError::new(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        json!(format!("file '{name}' exceeds {limit} bytes")),
                    )),
                    other => Err(file_error(other)),
                };
            }
        }
        let saved = match writer.finish(metadata).await {
            Ok(saved) => saved,
            Err(FileError::Empty) => {
                cleanup(&state, &namespace).await;
                return Err(ApiError::unprocessable(format!("file '{name}' is empty")));
            }
            Err(other) => {
                cleanup(&state, &namespace).await;
                return Err(file_error(other));
            }
        };
        let file_id = saved
            .get("fileId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let saved_name = saved
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&name)
            .to_string();
        let saved_media = saved
            .get("mediaType")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let size = saved.get("size").and_then(Value::as_u64).unwrap_or(0);
        let sha256 = saved
            .get("sha256")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        rows.push((
            file_id.clone(),
            saved_name.clone(),
            saved_media.clone(),
            size,
            sha256.clone(),
        ));
        attachments.push(json!({
            "uploadId": upload_id,
            "fileId": file_id,
            "name": saved_name,
            "mediaType": saved_media,
            "size": size,
            "sha256": sha256,
        }));
    }
    if attachments.is_empty() {
        cleanup(&state, &namespace).await;
        return Err(ApiError::unprocessable("no files were uploaded"));
    }
    if let Err(error) =
        crate::repo::attachments::insert_upload_rows(&state.pool, &upload_id, &user_id, &rows).await
    {
        cleanup(&state, &namespace).await;
        return Err(error);
    }
    Ok(Json(json!({
        "uploadId": upload_id,
        "attachments": attachments,
        "serverTime": crate::time::utc_now(),
    })))
}

/// `GET /api/v2/sessions/{session_id}/attachments/{file_id}` — JSON download
/// carrying the base64 blob plus metadata.
pub async fn download_attachment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, file_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if !owned_session_exists(&state, &user_id, &session_id).await? {
        return Err(ApiError::not_found("file not found"));
    }
    validate_attachment_file_id(&file_id)?;
    let (data, metadata) = match state.files.read(&session_id, &file_id).await {
        Ok(value) => value,
        Err(FileError::NotFound) => return Err(ApiError::not_found("file not found")),
        Err(error) => return Err(file_error(error)),
    };
    verify_bytes(&data, &metadata)?;
    use base64::Engine;
    let content_base64 = base64::engine::general_purpose::STANDARD.encode(&data);
    Ok(Json(json!({
        "fileId": metadata.get("fileId").cloned().unwrap_or(json!(file_id)),
        "sessionId": metadata.get("sessionId").cloned().unwrap_or(json!(session_id)),
        "path": metadata.get("path").cloned().unwrap_or(json!("")),
        "name": metadata.get("name").cloned().unwrap_or(json!(file_id)),
        "size": metadata.get("size").cloned().unwrap_or(json!(data.len())),
        "sha256": metadata.get("sha256").cloned().unwrap_or(json!("")),
        "contentBase64": content_base64,
        "createdAt": metadata.get("createdAt").cloned().unwrap_or(json!("")),
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct AttachmentQuery {
    pub token: Option<String>,
    pub w: Option<i64>,
}

/// `GET /api/v2/sessions/{session_id}/attachments/{file_id}/open`
pub async fn open_attachment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, file_id)): Path<(String, String)>,
    Query(query): Query<AttachmentQuery>,
) -> Result<Response, ApiError> {
    let user_id = user_id_from_header_or_query(&state, &headers, query.token.as_deref())?;
    authorize_user_file(&state, &user_id, &session_id, &file_id).await?;
    let metadata = match state.files.metadata(&session_id, &file_id).await {
        Ok(metadata) => metadata,
        Err(FileError::NotFound) => return Err(ApiError::not_found("file not found")),
        Err(error) => return Err(file_error(error)),
    };
    let blob = match state.files.local_path(&session_id, &file_id).await {
        Ok(path) => path,
        Err(FileError::NotFound) => return Err(ApiError::not_found("file not found")),
        Err(error) => return Err(file_error(error)),
    };
    verify_local_file(&blob, &metadata).await?;
    attachment_stream_response(&headers, &blob, &metadata).await
}

/// `GET /api/v2/sessions/{session_id}/attachments/{file_id}/thumb`
pub async fn attachment_thumbnail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, file_id)): Path<(String, String)>,
    Query(query): Query<AttachmentQuery>,
) -> Result<Response, ApiError> {
    let user_id = user_id_from_header_or_query(&state, &headers, query.token.as_deref())?;
    authorize_user_file(&state, &user_id, &session_id, &file_id).await?;
    let metadata = match state.files.metadata(&session_id, &file_id).await {
        Ok(metadata) => metadata,
        Err(FileError::NotFound) => return Err(ApiError::not_found("file not found")),
        Err(error) => return Err(file_error(error)),
    };
    let blob = match state.files.local_path(&session_id, &file_id).await {
        Ok(path) => path,
        Err(FileError::NotFound) => return Err(ApiError::not_found("thumbnail unavailable")),
        Err(error) => return Err(file_error(error)),
    };
    let width = thumbnails::normalise_width(query.w);
    let Some(thumb) = thumbnails::ensure_thumbnail(&blob, width).await else {
        return Err(ApiError::not_found("thumbnail unavailable"));
    };
    let sha256 = metadata
        .get("sha256")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let etag_seed = if sha256.is_empty() {
        String::new()
    } else {
        format!("{sha256}-w{width}")
    };
    if !etag_seed.is_empty() {
        let etag = format!("\"{etag_seed}\"");
        if if_none_match(&headers, &etag) {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::NOT_MODIFIED;
            response
                .headers_mut()
                .insert(header::ETAG, header_value(&etag));
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static(CACHE_CONTROL_IMMUTABLE),
            );
            return Ok(response);
        }
    }
    let original_name = metadata
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("image");
    let stem = IoPath::new(original_name)
        .file_stem()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty())
        .unwrap_or("image");
    let thumb_name = format!("{stem}.webp");
    let body = file_body(&thumb).await?;
    let mut response = Response::new(body);
    let response_headers = response.headers_mut();
    response_headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/webp"));
    if let Ok(value) = HeaderValue::from_str(&content_disposition("inline", &thumb_name)) {
        response_headers.insert(header::CONTENT_DISPOSITION, value);
    }
    response_headers.insert("x-file-sha256", header_value(&sha256));
    response_headers.insert(
        "x-thumbnail-width",
        HeaderValue::from_str(&width.to_string()).unwrap(),
    );
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_CONTROL_IMMUTABLE),
    );
    if !etag_seed.is_empty() {
        response_headers.insert(header::ETAG, header_value(&format!("\"{etag_seed}\"")));
    }
    Ok(response)
}
