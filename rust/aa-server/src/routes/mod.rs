use crate::auth::AuthConfig;
use crate::error::ApiError;
use crate::state::AppState;
use axum::http::HeaderMap;

pub mod auth;
pub mod connector;
pub mod connector_files;
pub mod connector_ws;
pub mod connectors;
pub mod device_tools;
pub mod gateway;
pub mod goals;
pub mod health;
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
    state
        .auth
        .verify_user_access_token(token)
        .ok_or_else(|| ApiError::unauthorized("invalid or expired access token"))
}

pub async fn require_connector(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(String, String), ApiError> {
    let token = bearer_token(headers)
        .ok_or_else(|| ApiError::unauthorized("invalid connector access token"))?;
    let now = crate::time::epoch_seconds();
    if let Some(cached) = state.connector_auth_cache.get(token, now) {
        return Ok(cached);
    }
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
    if let Some(expires_at) = AuthConfig::connector_access_token_expiry(token) {
        state.connector_auth_cache.insert(
            token,
            crate::state::ConnectorAuthEntry {
                connector_id: verified.clone(),
                owner: owner.clone(),
                expires_at,
            },
            now,
        );
    }
    Ok((verified, owner))
}
