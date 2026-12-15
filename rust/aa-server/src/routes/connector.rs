use crate::auth::DEFAULT_CONNECTOR_TOKEN_TTL_SECONDS;
use crate::error::ApiError;
use crate::models::{IngestRequest, IngestResponse};
use crate::repo::idempotency::{request_hash, IdempotencyGuard};
use crate::routes::require_connector;
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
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

    let result = crate::repo::ingest::ingest_notifications(
        &state.pool,
        &state.hub,
        &connector_id,
        &owner_user_id,
        &payload.notifications,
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
