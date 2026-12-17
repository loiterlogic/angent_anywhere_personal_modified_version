use crate::auth::DEFAULT_CONNECTOR_TOKEN_TTL_SECONDS;
use crate::error::ApiError;
use crate::models::{IngestRequest, IngestResponse};
use crate::repo::idempotency::{request_hash, IdempotencyGuard};
use crate::routes::require_connector;
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

/// `POST /api/v2/connector/auth` — exchange the long-lived connector credential
/// for a short-lived HMAC access token (same format as the Python server).
pub async fn exchange_token(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let authorization = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| ApiError::unauthorized("expected Connector authorization"))?;
    let credential = authorization
        .strip_prefix("Connector ")
        .ok_or_else(|| ApiError::unauthorized("expected Connector authorization"))?;
    let (connector_id, token) = credential
        .split_once(':')
        .ok_or_else(|| ApiError::unauthorized("invalid connector credential format"))?;
    if connector_id.is_empty() || token.is_empty() {
        return Err(ApiError::unauthorized(
            "invalid connector credential format",
        ));
    }
    if !crate::repo::auth::verify_connector_token(&state.pool, connector_id, token).await? {
        return Err(ApiError::unauthorized("invalid connector credential"));
    }
    let credential_hash = crate::repo::auth::sha256_hex(token.as_bytes());
    let access_token = state
        .auth
        .create_connector_access_token(connector_id, &credential_hash);
    Ok(Json(json!({
        "accessToken": access_token,
        "expiresIn": DEFAULT_CONNECTOR_TOKEN_TTL_SECONDS,
    })))
}

/// `POST /api/v2/connector/ingest` — batched connector notifications.
///
/// Timeline notifications for one session share a transaction; the response is
/// stored under an optional `Idempotency-Key` header while holding a
/// PostgreSQL advisory lock so retries replay the exact first response.
pub async fn ingest(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    crate::metrics::ServerMetrics::incr(&state.metrics.ingest_requests_total);
    let (connector_id, owner_user_id) = require_connector(&state, &headers).await?;
    let payload: IngestRequest = serde_json::from_slice(&body)
        .map_err(|error| ApiError::unprocessable(format!("invalid ingest payload: {error}")))?;
    if payload.notifications.is_empty() {
        return Err(ApiError::unprocessable("notifications must not be empty"));
    }
    let request_digest = request_hash(&body);
    let key = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let mut guard = match key {
        Some(key) => Some(
            IdempotencyGuard::acquire(&state.pool, &connector_id, &key)
                .await
                .map_err(|error| {
                    tracing::error!(%error, "acquire idempotency guard failed");
                    error
                })?,
        ),
        None => None,
    };
    if let Some(active) = guard.as_mut() {
        match active.lookup(&request_digest).await {
            Ok(Some(hit)) => {
                crate::metrics::ServerMetrics::incr(&state.metrics.idempotent_hits_total);
                if let Some(guard) = guard.take() {
                    guard.release().await;
                }
                let status = StatusCode::from_u16(hit.status).unwrap_or(StatusCode::OK);
                return Ok((status, Json(hit.body)).into_response());
            }
            Ok(None) => {}
            Err(error) => {
                if let Some(guard) = guard.take() {
                    guard.release().await;
                }
                return Err(error);
            }
        }
    }

    let result = crate::repo::ingest::ingest_notifications_with_wake(
        &state.pool,
        &state.hub,
        &connector_id,
        &owner_user_id,
        &payload.notifications,
        Some(state.queue_wake.as_ref()),
    )
    .await;

    if let Ok(response) = &result {
        state.metrics.ingest_notifications_total.fetch_add(
            response.accepted as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        if let Some(active) = guard.as_mut() {
            let body_value = serde_json::to_value(response).unwrap_or(serde_json::Value::Null);
            if let Err(error) = active.store(&request_digest, 200, &body_value).await {
                if let Some(guard) = guard.take() {
                    guard.release().await;
                }
                return Err(error);
            }
        }
    }
    if let Some(guard) = guard.take() {
        guard.release().await;
    }
    match result {
        Ok(response) => {
            Ok(Json(serde_json::to_value(response).unwrap_or_default()).into_response())
        }
        Err(error) => Err(error),
    }
}

/// Kept for route tests that want to construct the response shape directly.
pub fn empty_ingest_response() -> IngestResponse {
    IngestResponse {
        accepted: 0,
        rejected: Vec::new(),
        server_time: crate::time::utc_now(),
    }
}

/// `GET /api/v2/connector/sessions/{session_id}/attachments/{file_id}/content`
/// — connector-side download of a user-uploaded attachment.
pub async fn attachment_content(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, file_id)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let (connector_id, _owner) = require_connector(&state, &headers).await?;
    let now = crate::time::utc_now();
    let _ = sqlx::query("UPDATE connectors SET last_seen_at = $2, updated_at = $2 WHERE id = $1")
        .bind(&connector_id)
        .bind(&now)
        .execute(&state.pool)
        .await;
    let owned: Option<String> = sqlx::query_scalar(
        "SELECT s.id FROM sessions s JOIN connectors c ON c.id = s.connector_id \
         WHERE s.id = $1 AND s.connector_id = $2 AND c.revoked = 0 LIMIT 1",
    )
    .bind(&session_id)
    .bind(&connector_id)
    .fetch_optional(&state.pool)
    .await?;
    if owned.is_none() {
        return Err(ApiError::not_found("file not found"));
    }
    if file_id.contains('/') || file_id.contains('\\') || !file_id.starts_with("file_") {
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
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(&file_id)
        .to_string();
    let sha256 = metadata
        .get("sha256")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    let body = crate::routes::session_files::file_body(&blob).await?;
    let mut response = Response::new(body);
    let response_headers = response.headers_mut();
    let media_type = metadata
        .get("mediaType")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or("application/octet-stream");
    if let Ok(value) = HeaderValue::from_str(media_type) {
        response_headers.insert(header::CONTENT_TYPE, value);
    }
    response_headers.insert(
        "x-file-name",
        HeaderValue::from_bytes(crate::routes::session_files::latin1_safe(&name).as_bytes())
            .unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    response_headers.insert(
        "x-file-sha256",
        HeaderValue::from_str(&sha256).unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    if !sha256.is_empty() {
        if let Ok(value) = HeaderValue::from_str(&format!("\"{sha256}\"")) {
            response_headers.insert(header::ETAG, value);
        }
    }
    Ok(response)
}
