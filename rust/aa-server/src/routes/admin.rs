//! `/api/v2/admin/*` control-plane routes.
//!
//! Instance settings, user listing/creation/update/deletion. OAuth provider
//! configuration, email delivery settings and the Python OAuth flows are not
//! migrated yet; `/admin/settings` surfaces the stored values it understands.

use crate::error::ApiError;
use crate::repo::accounts;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

pub(crate) async fn require_admin(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<String, ApiError> {
    let user_id = require_user(state, headers).await?;
    let user = crate::repo::auth::user_by_id(&state.pool, &user_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("invalid or expired access token"))?;
    if user.role != "admin" {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            json!("admin role required"),
        ));
    }
    Ok(user_id)
}

async fn setting_bool(state: &AppState, key: &str) -> Result<bool, ApiError> {
    Ok(crate::repo::auth::instance_setting(&state.pool, key)
        .await?
        .as_deref()
        == Some("true"))
}

async fn settings_view(state: &AppState) -> Result<Value, ApiError> {
    let registration_open = setting_bool(state, "registration_open").await?;
    let oauth_registration_open = setting_bool(state, "oauth_registration_open").await?;
    let password_reset_enabled = setting_bool(state, "password_reset_enabled").await?;
    let oauth: Option<Value> = crate::repo::auth::instance_setting(&state.pool, "oauth_provider")
        .await?
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .filter(|value| value.is_object())
        .map(|mut value| {
            if let Value::Object(ref mut map) = value {
                map.remove("clientSecret");
            }
            value
        });
    let email: Value = crate::repo::auth::instance_setting(&state.pool, "email_verification")
        .await?
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    Ok(json!({
        "registrationOpen": registration_open,
        "oauthRegistrationOpen": oauth_registration_open,
        "passwordResetEnabled": password_reset_enabled,
        "oauth": oauth,
        "email": {
            "enabled": email.get("enabled").and_then(Value::as_bool).unwrap_or(false),
            "fromAddress": email.get("fromAddress").and_then(Value::as_str).unwrap_or(""),
            "apiKeyConfigured": email.get("apiKey").and_then(Value::as_str)
                .is_some_and(|value| !value.is_empty()),
        },
    }))
}

pub async fn get_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    Ok(Json(settings_view(&state).await?))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsUpdate {
    #[serde(default)]
    pub registration_open: Option<bool>,
    #[serde(default)]
    pub oauth_registration_open: Option<bool>,
    #[serde(default)]
    pub password_reset_enabled: Option<bool>,
}

pub async fn patch_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<SettingsUpdate>,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    let now = crate::time::utc_now();
    for (key, value) in [
        ("registration_open", payload.registration_open),
        ("oauth_registration_open", payload.oauth_registration_open),
        ("password_reset_enabled", payload.password_reset_enabled),
    ] {
        if let Some(value) = value {
            sqlx::query(
                "INSERT INTO instance_settings (key, value, updated_at) VALUES ($1, $2, $3) \
                 ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, \
                 updated_at = EXCLUDED.updated_at",
            )
            .bind(key)
            .bind(if value { "true" } else { "false" })
            .bind(&now)
            .execute(&state.pool)
            .await?;
        }
    }
    Ok(Json(settings_view(&state).await?))
}

#[derive(Debug, Deserialize)]
pub struct ListUsersQuery {
    pub limit: Option<i64>,
    #[serde(default)]
    pub offset: i64,
}

pub async fn list_users(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ListUsersQuery>,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    if query.offset < 0 {
        return Err(ApiError::unprocessable("offset must be non-negative"));
    }
    if query
        .limit
        .is_some_and(|limit| !(1..=1000).contains(&limit))
    {
        return Err(ApiError::unprocessable("limit must be between 1 and 1000"));
    }
    let users = accounts::list_users(&state.pool, query.limit, query.offset).await?;
    let total = crate::repo::auth::count_users(&state.pool).await?;
    Ok(Json(json!({
        "users": users.iter().map(accounts::admin_user_json).collect::<Vec<_>>(),
        "total": total,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminUserCreate {
    pub email: String,
    pub display_name: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub password_verifier: Option<String>,
    #[serde(default)]
    pub password_salt: Option<String>,
    #[serde(default = "default_member")]
    pub role: String,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub skip_email_verification: bool,
}

fn default_member() -> String {
    "member".to_string()
}

pub async fn create_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<AdminUserCreate>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    require_admin(&state, &headers).await?;
    let password_hash = accounts::password_hash_from_payload(
        payload.password.as_deref(),
        payload.password_verifier.as_deref(),
        payload.password_salt.as_deref(),
        state.config.password_iterations,
    )
    .map_err(ApiError::unprocessable)?
    .ok_or_else(|| ApiError::unprocessable("password is required"))?;
    let require_code = accounts::email_verification_enabled(&state.pool).await?
        && !payload.skip_email_verification;
    let created = accounts::create_email_user_with_code(
        &state.pool,
        &state.config.secret,
        accounts::NewUser {
            email: &payload.email,
            display_name: &payload.display_name,
            password_hash: &password_hash,
            role: &payload.role,
            bootstrap: false,
        },
        require_code,
        payload.code.as_deref(),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(accounts::admin_user_json(&created)),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdminUserUpdate {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub disabled: Option<bool>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub password_verifier: Option<String>,
    #[serde(default)]
    pub password_salt: Option<String>,
}

pub async fn update_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    Json(payload): Json<AdminUserUpdate>,
) -> Result<Json<Value>, ApiError> {
    let admin_id = require_admin(&state, &headers).await?;
    let target = user_id.trim().to_lowercase();
    if target.is_empty() {
        return Err(ApiError::not_found("user not found"));
    }
    let admin = crate::repo::auth::user_by_id(&state.pool, &admin_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("invalid or expired access token"))?;
    if target == admin_id {
        if payload
            .role
            .as_deref()
            .is_some_and(|role| role != admin.role)
        {
            return Err(ApiError::conflict("cannot change your own role"));
        }
        if payload.disabled == Some(true) {
            return Err(ApiError::conflict("cannot disable yourself"));
        }
    }
    if crate::repo::auth::user_by_id(&state.pool, &target)
        .await?
        .is_none()
    {
        return Err(ApiError::not_found("user not found"));
    }
    if let Some(display_name) = payload.display_name.as_deref() {
        accounts::set_display_name(&state.pool, &target, Some(display_name)).await?;
    }
    if let Some(role) = payload.role.as_deref() {
        accounts::update_user_role(&state.pool, &target, role).await?;
    }
    if let Some(disabled) = payload.disabled {
        accounts::set_user_disabled(&state.pool, &target, disabled).await?;
    }
    if payload.password.is_some() || payload.password_verifier.is_some() {
        let password_hash = accounts::password_hash_from_payload(
            payload.password.as_deref(),
            payload.password_verifier.as_deref(),
            payload.password_salt.as_deref(),
            state.config.password_iterations,
        )
        .map_err(ApiError::unprocessable)?;
        if let Some(password_hash) = password_hash {
            accounts::update_password(&state.pool, &target, &password_hash).await?;
        }
    }
    crate::repo::auth::user_by_id(&state.pool, &target)
        .await?
        .map(|user| Json(accounts::admin_user_json(&user)))
        .ok_or_else(|| ApiError::not_found("user not found"))
}

pub async fn delete_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let admin_id = require_admin(&state, &headers).await?;
    let target = user_id.trim().to_lowercase();
    if target == admin_id {
        return Err(ApiError::conflict("cannot delete yourself"));
    }
    accounts::delete_user(&state.pool, &target, &state.connectors).await?;
    Ok(StatusCode::NO_CONTENT)
}
