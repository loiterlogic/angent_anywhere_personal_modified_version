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
    let rows = sqlx::query_as::<_, (String, String)>(
        "SELECT key, value FROM instance_settings WHERE key = ANY($1)",
    )
    .bind(vec![
        "registration_open".to_string(),
        "oauth_registration_open".to_string(),
        "password_reset_enabled".to_string(),
    ])
    .fetch_all(&state.pool)
    .await?;
    let setting = |key: &str| {
        rows.iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
            .unwrap_or("false")
    };
    Ok(Json(AuthConfigResponse {
        email_verification_required: false,
        needs_bootstrap,
        registration_open: setting("registration_open") == "true",
        oauth_registration_open: setting("oauth_registration_open") == "true",
        oauth_enabled: false,
        oauth_provider_label: None,
        password_reset_enabled: false,
        setup_token_expires_at: None,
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
