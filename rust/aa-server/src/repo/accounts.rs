//! Account mutations: first-admin bootstrap, password change and mobile login.
//! Email verification, profile editing and avatar upload are intentionally omitted
//! for the single-admin personal deployment.

use crate::error::ApiError;
use crate::repo::auth::UserRow;
use crate::state::AppState;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sqlx::PgPool;

pub fn normalize_display_name(value: Option<&str>) -> Result<String, String> {
    let display_name = value.unwrap_or("").trim();
    if display_name.is_empty()
        || display_name.chars().count() > 64
        || display_name
            .chars()
            .any(|character| (character as u32) < 32)
    {
        return Err("display name must be 1-64 characters".to_string());
    }
    Ok(display_name.to_string())
}

/// Process-level setup token stored in app state.
pub fn setup_token_expires_at(state: &AppState) -> String {
    state.setup_token.expires_at_iso()
}

pub fn verify_setup_token(state: &AppState, candidate: Option<&str>) -> bool {
    state.setup_token.verify(candidate)
}

pub struct NewUser<'a> {
    pub email: &'a str,
    pub display_name: &'a str,
    pub password_hash: &'a str,
}

/// Create the one admin account, serializing first-account creation on the
/// users table so concurrent bootstrap requests cannot create two admins.
pub async fn create_bootstrap_admin(
    pool: &PgPool,
    new_user: NewUser<'_>,
) -> Result<UserRow, ApiError> {
    let email =
        crate::repo::auth::normalize_email(new_user.email).map_err(ApiError::unprocessable)?;
    let display_name =
        normalize_display_name(Some(new_user.display_name)).map_err(ApiError::unprocessable)?;
    if new_user.password_hash.is_empty() {
        return Err(ApiError::unprocessable("password is required"));
    }
    let mut tx = pool.begin().await?;
    // Serialize first-account creation across concurrent registrations.
    sqlx::query("SELECT pg_advisory_xact_lock(4141454)")
        .execute(&mut *tx)
        .await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&mut *tx)
        .await?;
    if count > 0 {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            serde_json::json!("registration is closed"),
        ));
    }
    let user_id = format!("usr_{}", random_hex(24));
    let now = crate::time::utc_now();
    let inserted = sqlx::query(
        "INSERT INTO users (id, password_hash, role, disabled, email, email_verified_at, \
         display_name, created_at, updated_at) \
         VALUES ($1, $2, 'admin', 0, $3, $4, $5, $4, $4)",
    )
    .bind(&user_id)
    .bind(new_user.password_hash)
    .bind(&email)
    .bind(&now)
    .bind(&display_name)
    .execute(&mut *tx)
    .await;
    if let Err(error) = inserted {
        if let sqlx::Error::Database(database) = &error {
            if database.is_unique_violation() {
                return Err(ApiError::conflict("email is already in use"));
            }
        }
        return Err(error.into());
    }
    tx.commit().await?;
    crate::repo::auth::user_by_id(pool, &user_id)
        .await?
        .ok_or_else(|| ApiError::internal("created user vanished"))
}

pub fn random_hex(bytes: usize) -> String {
    let mut output = String::with_capacity(bytes * 2);
    while output.len() < bytes * 2 {
        let uuid = uuid::Uuid::new_v4();
        for byte in uuid.as_bytes() {
            output.push_str(&format!("{byte:02x}"));
            if output.len() >= bytes * 2 {
                break;
            }
        }
    }
    output
}

pub async fn update_password(
    pool: &PgPool,
    user_id: &str,
    password_hash: &str,
) -> Result<(), ApiError> {
    if password_hash.is_empty() {
        return Err(ApiError::unprocessable("password is required"));
    }
    let now = crate::time::utc_now();
    let result = sqlx::query("UPDATE users SET password_hash = $2, updated_at = $3 WHERE id = $1")
        .bind(user_id)
        .bind(password_hash)
        .bind(&now)
        .execute(pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::unauthorized("user is unavailable"));
    }
    Ok(())
}

pub fn password_hash_from_payload(
    password: Option<&str>,
    verifier: Option<&str>,
    salt: Option<&str>,
    iterations: u32,
) -> Result<Option<String>, String> {
    if let Some(verifier) = verifier {
        let salt = salt
            .filter(|value| !value.is_empty())
            .ok_or_else(|| "password salt is required".to_string())?;
        if verifier.is_empty() {
            return Err("password verifier is required".to_string());
        }
        return Ok(Some(format!("pbkdf2_sha256${salt}${verifier}")));
    }
    let Some(password) = password.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let salt = salt
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(random_salt);
    Ok(Some(
        crate::auth::AuthConfig::new("", iterations).hash_password(password, &salt),
    ))
}

pub fn random_salt() -> String {
    let first = uuid::Uuid::new_v4();
    let second = uuid::Uuid::new_v4();
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&first.as_bytes()[..8]);
    bytes[8..].copy_from_slice(&second.as_bytes()[..8]);
    URL_SAFE_NO_PAD.encode(bytes)
}
