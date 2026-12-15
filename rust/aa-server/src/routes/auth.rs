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
    #[serde(default)]
    pub code: Option<String>,
}

pub async fn register(
    State(state): State<AppState>,
    Json(payload): Json<RegisterRequest>,
) -> Result<Json<AuthResponse>, ApiError> {
    let user_count = crate::repo::auth::count_users(&state.pool).await?;
    let bootstrap = user_count == 0;
    if bootstrap && !state.setup_token.verify(payload.setup_token.as_deref()) {
        return Err(ApiError::unauthorized(
            "invalid or expired setup token — find the current token in the server log",
        ));
    }
    if !bootstrap {
        let registration_open =
            crate::repo::auth::instance_setting(&state.pool, "registration_open")
                .await?
                .as_deref()
                == Some("true");
        if !registration_open {
            return Err(ApiError::new(
                axum::http::StatusCode::FORBIDDEN,
                json!("registration is closed"),
            ));
        }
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
    let require_code = crate::repo::accounts::email_verification_enabled(&state.pool).await?;
    let created = crate::repo::accounts::create_email_user_with_code(
        &state.pool,
        &state.config.secret,
        crate::repo::accounts::NewUser {
            email: &payload.email,
            display_name: &display_name,
            password_hash: &password_hash,
            role: if bootstrap { "admin" } else { "member" },
            bootstrap,
        },
        require_code,
        payload.code.as_deref(),
    )
    .await?;
    if bootstrap {
        state.setup_token.consume();
    }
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
pub struct ProfileRequest {
    #[serde(default)]
    pub display_name: Option<String>,
}

pub async fn update_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<ProfileRequest>,
) -> Result<Json<crate::models::AuthMeResponse>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        crate::repo::accounts::set_display_name(
            &state.pool,
            &user_id,
            payload.display_name.as_deref(),
        )
        .await?,
    ))
}

#[derive(Debug, Deserialize)]
pub struct AvatarRequest {
    pub avatar: String,
}

const AVATAR_MAX_LENGTH: usize = 256 * 1024;

fn valid_avatar(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("data:image/") else {
        return false;
    };
    let Some((media, encoded)) = rest.split_once(";base64,") else {
        return false;
    };
    matches!(media, "png" | "jpeg" | "jpg" | "webp" | "gif")
        && !encoded.is_empty()
        && encoded.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '+' | '/' | '=')
        })
}

pub async fn update_avatar(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<AvatarRequest>,
) -> Result<Json<crate::models::AuthMeResponse>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let avatar = payload.avatar.trim();
    if avatar.len() > AVATAR_MAX_LENGTH {
        return Err(ApiError::new(
            axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            json!("avatar exceeds 256KB limit"),
        ));
    }
    if !valid_avatar(avatar) {
        return Err(ApiError::unprocessable(
            "avatar must be a data:image/{png,jpeg,webp,gif};base64,... URL",
        ));
    }
    Ok(Json(
        crate::repo::accounts::set_avatar(&state.pool, &user_id, Some(avatar)).await?,
    ))
}

pub async fn clear_avatar(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<crate::models::AuthMeResponse>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        crate::repo::accounts::set_avatar(&state.pool, &user_id, None).await?,
    ))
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
    }
    Ok(axum::http::StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct BindEmailRequest {
    pub email: String,
    #[serde(default)]
    pub code: Option<String>,
}

pub async fn bind_email(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<BindEmailRequest>,
) -> Result<Json<crate::models::AuthMeResponse>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        crate::repo::accounts::bind_email_with_code(
            &state.pool,
            &state.config.secret,
            &user_id,
            &payload.email,
            payload.code.as_deref(),
        )
        .await?,
    ))
}

// ---------------------------------------------------------------------------
// Mobile QR login
// ---------------------------------------------------------------------------

pub async fn mobile_login_qr(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let expires_at = crate::repo::accounts::iso_from_epoch(
        crate::time::epoch_seconds() + crate::repo::accounts::MOBILE_LOGIN_EXPIRES_IN,
    );
    let login_token = crate::repo::accounts::create_signed_token(
        &state.auth,
        crate::repo::accounts::MOBILE_LOGIN_TOKEN_KIND,
        crate::repo::accounts::mobile_login_payload(&user_id),
        crate::repo::accounts::MOBILE_LOGIN_EXPIRES_IN,
    );
    crate::repo::accounts::record_mobile_login_token(&state, &user_id, &login_token, &expires_at)
        .await?;
    Ok(Json(json!({
        "userId": user_id,
        "loginToken": login_token,
        "expiresAt": expires_at,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileLoginRequest {
    pub user_id: String,
    pub login_token: String,
    #[serde(default)]
    pub device_name: Option<String>,
}

pub async fn mobile_login_request(
    State(state): State<AppState>,
    Json(payload): Json<MobileLoginRequest>,
) -> Result<Json<crate::repo::accounts::MobileLoginStatus>, ApiError> {
    if !crate::repo::accounts::verify_mobile_login(
        &state.auth,
        &payload.login_token,
        &payload.user_id,
    ) {
        return Err(ApiError::unauthorized(
            "invalid or expired mobile login token",
        ));
    }
    let status = crate::repo::accounts::request_mobile_login(
        &state,
        &payload.login_token,
        &payload.user_id,
        payload.device_name.as_deref(),
    )
    .await?
    .ok_or_else(|| ApiError::unauthorized("invalid or expired mobile login token"))?;
    Ok(Json(status))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileLoginStatusRequest {
    pub login_token: String,
}

pub async fn mobile_login_status(
    State(state): State<AppState>,
    Json(payload): Json<MobileLoginStatusRequest>,
) -> Result<Json<crate::repo::accounts::MobileLoginStatus>, ApiError> {
    crate::repo::accounts::mobile_login_token_status(&state, &payload.login_token)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("mobile login token not found"))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileLoginConfirmRequest {
    pub login_token: String,
    #[serde(default = "default_approved")]
    pub approved: bool,
}

fn default_approved() -> bool {
    true
}

pub async fn mobile_login_confirm(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<MobileLoginConfirmRequest>,
) -> Result<Json<crate::repo::accounts::MobileLoginStatus>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if !crate::repo::accounts::verify_mobile_login(&state.auth, &payload.login_token, &user_id) {
        return Err(ApiError::unauthorized(
            "invalid or expired mobile login token",
        ));
    }
    crate::repo::accounts::resolve_mobile_login(&state, &payload.login_token, payload.approved)
        .await?
        .map(Json)
        .ok_or_else(|| ApiError::unauthorized("invalid or expired mobile login token"))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileLoginExchangeRequest {
    pub user_id: String,
    pub login_token: String,
}

pub async fn mobile_login_exchange(
    State(state): State<AppState>,
    Json(payload): Json<MobileLoginExchangeRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if !crate::repo::accounts::verify_mobile_login(
        &state.auth,
        &payload.login_token,
        &payload.user_id,
    ) {
        return Err(ApiError::unauthorized(
            "invalid or expired mobile login token",
        ));
    }
    if !crate::repo::accounts::consume_mobile_login(&state, &payload.login_token, &payload.user_id)
        .await?
    {
        return Err(ApiError::unauthorized(
            "invalid or expired mobile login token",
        ));
    }
    let user = crate::repo::auth::user_by_id(&state.pool, &payload.user_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("user no longer exists"))?;
    if user.disabled {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            json!("account disabled"),
        ));
    }
    let refresh_token = crate::repo::accounts::create_signed_token(
        &state.auth,
        crate::repo::accounts::MOBILE_REFRESH_TOKEN_KIND,
        crate::repo::accounts::mobile_refresh_payload(&user.id),
        crate::repo::accounts::MOBILE_REFRESH_EXPIRES_IN,
    );
    let expires_at = crate::repo::accounts::iso_from_epoch(
        crate::time::epoch_seconds() + crate::repo::accounts::MOBILE_REFRESH_EXPIRES_IN,
    );
    Ok(Json(json!({
        "auth": AuthResponse {
            user_id: user.id.clone(),
            email: user.email.clone(),
            email_verified: user.email_verified_at.is_some(),
            display_name: user.display_name.clone(),
            role: user.role.clone(),
            access_token: state.auth.create_user_access_token(&user.id),
            token_type: "bearer",
            server_time: crate::time::utc_now(),
        },
        "refreshToken": refresh_token,
        "expiresAt": expires_at,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileLoginRefreshRequest {
    pub refresh_token: String,
}

pub async fn mobile_login_refresh(
    State(state): State<AppState>,
    Json(payload): Json<MobileLoginRefreshRequest>,
) -> Result<Json<AuthResponse>, ApiError> {
    let Some(subject) =
        crate::repo::accounts::verify_mobile_refresh(&state.auth, &payload.refresh_token)
    else {
        return Err(ApiError::unauthorized(
            "invalid or expired mobile refresh token",
        ));
    };
    let user = crate::repo::auth::user_by_id(&state.pool, &subject)
        .await?
        .ok_or_else(|| ApiError::unauthorized("user no longer exists"))?;
    if user.disabled {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            json!("account disabled"),
        ));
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
