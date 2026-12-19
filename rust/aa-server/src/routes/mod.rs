use crate::auth::AuthConfig;
use crate::error::ApiError;
use crate::state::AppState;
use axum::http::{HeaderMap, StatusCode};

pub mod agents;
pub mod auth;
pub mod budget;
pub mod connector;
pub mod connector_files;
pub mod connector_ws;
pub mod connectors;
pub mod device_tools;
pub mod goals;
pub mod health;
pub mod oauth;
pub mod oauth_flows;
pub mod planning;
pub mod projects;
pub mod queue;
pub mod realtime;
pub mod realtime_v3;
pub mod runtime_control;
pub mod runtime_types;
pub mod runtime_workflows;
pub mod runtimes;
pub mod session_files;
pub mod sessions;
pub mod usage;
pub mod usage_reports;
pub mod web;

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

pub fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?;
    value.strip_prefix("Bearer ")
}

pub async fn require_user(state: &AppState, headers: &HeaderMap) -> Result<String, ApiError> {
    let token =
        bearer_token(headers).ok_or_else(|| ApiError::unauthorized("authentication required"))?;
    let user_id = state
        .auth
        .verify_user_access_token(token)
        .ok_or_else(|| ApiError::unauthorized("invalid or expired access token"))?;
    let user = crate::repo::auth::user_by_id(&state.pool, &user_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("invalid or expired access token"))?;
    if user.disabled {
        return Err(ApiError::unauthorized("user is disabled"));
    }
    Ok(user_id)
}

pub async fn require_connector(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(String, String), ApiError> {
    let token = bearer_token(headers)
        .ok_or_else(|| ApiError::unauthorized("invalid connector access token"))?;
    let connector_id = AuthConfig::connector_access_token_id(token)
        .ok_or_else(|| ApiError::unauthorized("invalid connector access token"))?
        .to_string();
    let credential_hash = crate::repo::auth::connector_credential_hash(&state.pool, &connector_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("invalid connector access token"))?;
    let verified = state
        .auth
        .verify_connector_access_token(token, &credential_hash)
        .ok_or_else(|| ApiError::unauthorized("invalid connector access token"))?;
    let owner = crate::repo::auth::connector_owner(&state.pool, &verified)
        .await?
        .ok_or_else(|| ApiError::unauthorized("invalid connector access token"))?;
    Ok((verified, owner))
}

pub fn not_implemented(message: &str) -> ApiError {
    ApiError::coded(StatusCode::NOT_IMPLEMENTED, "not_implemented_v3", message)
}
