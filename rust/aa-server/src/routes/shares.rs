//! Session share routes.

use crate::error::ApiError;
use crate::repo::shares;
use crate::routes::require_user;
use crate::state::AppState;
use axum::body::Body;
use axum::extract::{OriginalUri, Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareCreateRequest {
    pub scope: String,
    #[serde(default)]
    pub item_ids: Vec<String>,
}

/// Origin for links generated outside a handler: honours
/// `AGENT_SERVER_PUBLIC_ORIGIN`, then forwarded/host headers.
pub fn public_origin_for(headers: &HeaderMap) -> String {
    public_origin_with_fallback(headers, "localhost")
}

fn public_origin_with_fallback(headers: &HeaderMap, fallback_host: &str) -> String {
    if let Ok(configured) = std::env::var("AGENT_SERVER_PUBLIC_ORIGIN") {
        let trimmed = configured.trim().trim_end_matches('/');
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let scheme = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .unwrap_or("http");
    let host = headers
        .get("x-forwarded-host")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            headers
                .get(axum::http::header::HOST)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string)
        })
        .unwrap_or_else(|| fallback_host.to_string());
    format!("{scheme}://{host}")
}

fn public_origin(headers: &HeaderMap, uri: &OriginalUri) -> String {
    public_origin_with_fallback(headers, uri.0.host().unwrap_or("localhost"))
}

pub async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    uri: OriginalUri,
    Json(payload): Json<ShareCreateRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let share = shares::create(
        &state,
        &user_id,
        &session_id,
        &payload.scope,
        &payload.item_ids,
    )
    .await?;
    let share_id = share["shareId"].as_str().unwrap_or_default().to_string();
    let share_path = format!("/share/{share_id}");
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "shareId": share_id,
            "sharePath": share_path,
            "shareUrl": format!("{}{}", public_origin(&headers, &uri), share_path),
            "scope": share["scope"],
            "createdAt": share["createdAt"],
        })),
    ))
}

pub async fn public_get(
    State(state): State<AppState>,
    Path(share_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(shares::public_share(&state, &share_id).await?))
}

const CACHE_CONTROL_SHARED: &str = "private, max-age=3600";

fn share_content_disposition(name: &str) -> String {
    let fallback: String = name
        .chars()
        .map(|character| {
            let code = character as u32;
            if (32..127).contains(&code) && character != '"' && character != '\\' {
                character
            } else {
                '_'
            }
        })
        .collect();
    let ascii_name = if fallback.is_empty() {
        "attachment".to_string()
    } else {
        fallback
    };
    format!(
        "inline; filename=\"{}\"; filename*=UTF-8''{}",
        ascii_name,
        crate::routes::session_files::percent_encode(name)
    )
}

/// `GET /api/v2/public/shares/{share_id}/attachments/{file_id}` — public
/// attachment bytes constrained to `allowed_file_ids_json`.
pub async fn public_attachment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((share_id, file_id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let row =
        sqlx::query("SELECT session_id, allowed_file_ids_json FROM session_shares WHERE id = $1")
            .bind(&share_id)
            .fetch_optional(&state.pool)
            .await?
            .ok_or_else(|| ApiError::not_found("share not found"))?;
    let session_id: String = row.get("session_id");
    let allowed_raw: String = row.get("allowed_file_ids_json");
    let allowed: Vec<String> = serde_json::from_str(&allowed_raw).unwrap_or_default();
    if !allowed.iter().any(|candidate| candidate == &file_id) {
        return Err(ApiError::not_found("file not found"));
    }
    let metadata = match state.files.metadata(&session_id, &file_id).await {
        Ok(metadata) => metadata,
        Err(crate::files::FileError::NotFound) => {
            return Err(ApiError::not_found("file not found"))
        }
        Err(other) => return Err(ApiError::internal(other.to_string())),
    };
    let blob = match state.files.local_path(&session_id, &file_id).await {
        Ok(blob) => blob,
        Err(crate::files::FileError::NotFound) => {
            return Err(ApiError::not_found("file not found"))
        }
        Err(other) => return Err(ApiError::internal(other.to_string())),
    };
    crate::routes::session_files::verify_local_file(&blob, &metadata).await?;

    let name = metadata
        .get("name")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(&file_id)
        .to_string();
    let sha256 = metadata
        .get("sha256")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if !sha256.is_empty() {
        let etag = format!("\"{sha256}\"");
        if crate::routes::session_files::if_none_match(&headers, &etag) {
            let mut response = Response::new(Body::empty());
            *response.status_mut() = StatusCode::NOT_MODIFIED;
            response
                .headers_mut()
                .insert(header::ETAG, HeaderValue::from_str(&etag).unwrap());
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static(CACHE_CONTROL_SHARED),
            );
            return Ok(response);
        }
    }
    let body = crate::routes::session_files::file_body(&blob).await?;
    let mut response = Response::new(body);
    let response_headers = response.headers_mut();
    let media_type = metadata
        .get("mediaType")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("application/octet-stream");
    if let Ok(value) = HeaderValue::from_str(media_type) {
        response_headers.insert(header::CONTENT_TYPE, value);
    }
    if let Ok(value) = HeaderValue::from_str(&share_content_disposition(&name)) {
        response_headers.insert(header::CONTENT_DISPOSITION, value);
    }
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_CONTROL_SHARED),
    );
    if !sha256.is_empty() {
        if let Ok(value) = HeaderValue::from_str(&format!("\"{sha256}\"")) {
            response_headers.insert(header::ETAG, value);
        }
    }
    Ok(response)
}
