use crate::auth::AuthConfig;
use crate::error::ApiError;
use crate::state::AppState;
use axum::http::{HeaderMap, StatusCode};

pub mod admin;
pub mod agents;
pub mod announcements;
pub mod auth;
pub mod budget;
pub mod connector;
pub mod connector_files;
pub mod connector_ws;
pub mod connectors;
pub mod device_tools;
pub mod diagnostics;
pub mod goals;
pub mod health;
pub mod oauth;
pub mod oauth_flows;
pub mod pairing;
pub mod planning;
pub mod projects;
pub mod queue;
pub mod realtime;
pub mod realtime_v3;
pub mod runtime_control;
pub mod runtime_types;
pub mod runtime_workflows;
pub mod runtimes;
pub mod search;
pub mod session_files;
pub mod sessions;
pub mod shares;
pub mod tasks;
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
