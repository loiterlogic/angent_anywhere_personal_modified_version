use crate::error::ApiError;
use crate::models::{AuthConfigResponse, AuthResponse, LoginRequest};
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
pub struct PasswordSaltRequest {
    pub email: String,
}

pub async fn config(State(state): State<AppState>) -> Result<Json<AuthConfigResponse>, ApiError> {
    let needs_bootstrap = crate::repo::auth::count_users(&state.pool).await? == 0;
    Ok(Json(AuthConfigResponse {
        needs_bootstrap,
        setup_token_expires_at: if needs_bootstrap {
            Some(state.setup_token.expires_at_iso())
        } else {
            None
        },
        server_time: crate::time::utc_now(),
    }))
}

pub async fn password_salt(
    State(state): State<AppState>,
    Json(payload): Json<PasswordSaltRequest>,
) -> Result<Json<Value>, ApiError> {
    let salt = crate::repo::auth::password_salt_for_email(&state.pool, &payload.email)
        .await?
        .unwrap_or_else(random_salt);
    Ok(Json(json!({
        "salt": salt,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn login(
    State(state): State<AppState>,
    Json(payload): Json<LoginRequest>,
) -> Result<Json<AuthResponse>, ApiError> {
    let Some(user) = crate::repo::auth::verified_user_by_email(&state.pool, &payload.email).await?
    else {
        return Err(ApiError::unauthorized("invalid credentials"));
    };
    let valid = if let Some(verifier) = payload.password_verifier.as_deref() {
        crate::auth::AuthConfig::verify_password_verifier(verifier, &user.password_hash)
    } else if let Some(password) = payload.password.as_deref() {
        state.auth.verify_password(password, &user.password_hash)
    } else {
        false
    };
    if !valid {
        return Err(ApiError::unauthorized("invalid credentials"));
    }
    Ok(Json(AuthResponse {
        user_id: user.id.clone(),
        email: user.email.clone(),
        email_verified: user.email_verified_at.is_some(),
        display_name: user.display_name.clone(),
        role: user.role.clone(),
        access_token: state.auth.create_user_access_token(&user.id),
        token_type: "bearer",
        server_time: crate::time::utc_now(),
    }))
}

pub async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<crate::models::AuthMeResponse>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let user = crate::repo::auth::user_by_id(&state.pool, &user_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("invalid or expired access token"))?;
    Ok(Json(user.to_me(crate::time::utc_now())))
}

fn random_salt() -> String {
    let first = uuid::Uuid::new_v4();
    let second = uuid::Uuid::new_v4();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&first.as_bytes()[..8]);
    bytes[8..].copy_from_slice(&second.as_bytes()[..8]);
    URL_SAFE_NO_PAD.encode(bytes)
}

// ---------------------------------------------------------------------------
// Registration, profile, password and mobile login
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterRequest {
    pub email: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub password_verifier: Option<String>,
    #[serde(default)]
    pub password_salt: Option<String>,
    #[serde(default)]
    pub setup_token: Option<String>,
}

pub async fn register(
    State(state): State<AppState>,
    Json(payload): Json<RegisterRequest>,
) -> Result<Json<AuthResponse>, ApiError> {
    let user_count = crate::repo::auth::count_users(&state.pool).await?;
    if user_count > 0 {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            json!("registration is closed"),
        ));
    }
    if !state.setup_token.verify(payload.setup_token.as_deref()) {
        return Err(ApiError::unauthorized(
            "invalid or expired setup token — find the current token in the server log",
        ));
    }
    let password_hash = crate::repo::accounts::password_hash_from_payload(
        payload.password.as_deref(),
        payload.password_verifier.as_deref(),
        payload.password_salt.as_deref(),
        state.config.password_iterations,
    )
    .map_err(ApiError::unprocessable)?;
    let Some(password_hash) = password_hash else {
        return Err(ApiError::unprocessable("password is required"));
    };
    let display_name = payload
        .display_name
        .clone()
        .unwrap_or_else(|| payload.email.clone());
    let created = crate::repo::accounts::create_bootstrap_admin(
        &state.pool,
        crate::repo::accounts::NewUser {
            email: &payload.email,
            display_name: &display_name,
            password_hash: &password_hash,
        },
    )
    .await?;
    state.setup_token.consume();
    Ok(Json(AuthResponse {
        user_id: created.id.clone(),
        email: created.email.clone(),
        email_verified: created.email_verified_at.is_some(),
        display_name: created.display_name.clone(),
        role: created.role.clone(),
        access_token: state.auth.create_user_access_token(&created.id),
        token_type: "bearer",
        server_time: crate::time::utc_now(),
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangePasswordRequest {
    #[serde(default)]
    pub new_password: Option<String>,
    #[serde(default)]
    pub new_password_verifier: Option<String>,
    #[serde(default)]
    pub new_password_salt: Option<String>,
}

pub async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ChangePasswordRequest>,
) -> Result<axum::http::StatusCode, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if payload
        .new_password
        .as_deref()
        .is_none_or(|value| value.is_empty())
        && payload
            .new_password_verifier
            .as_deref()
            .is_none_or(|value| value.is_empty())
    {
        return Err(ApiError::unprocessable("new password is required"));
    }
    let password_hash = crate::repo::accounts::password_hash_from_payload(
        payload.new_password.as_deref(),
        payload.new_password_verifier.as_deref(),
        payload.new_password_salt.as_deref(),
        state.config.password_iterations,
    )
    .map_err(ApiError::unprocessable)?;
    if let Some(password_hash) = password_hash {
        crate::repo::accounts::update_password(&state.pool, &user_id, &password_hash).await?;
        crate::repo::oauth_tokens::revoke_all_refresh_tokens(&state.pool, &user_id).await?;
    }
    Ok(axum::http::StatusCode::NO_CONTENT)
}
