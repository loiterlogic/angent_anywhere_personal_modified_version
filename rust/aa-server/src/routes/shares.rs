//! Session share routes.

use crate::error::ApiError;
use crate::repo::shares;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{OriginalUri, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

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
