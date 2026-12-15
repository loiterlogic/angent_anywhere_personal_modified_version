//! Account mutations: registration, profile, avatar, password and mobile login.
//!
//! Mirrors the Python `/auth/*` control-plane write paths that do not require
//! outbound email delivery. Email sending (`/auth/email-code`) is intentionally
//! not migrated yet because the Rust server has no Resend HTTP client.

use crate::error::ApiError;
use crate::models::AuthMeResponse;
use crate::repo::auth::UserRow;
use crate::state::AppState;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sqlx::{PgPool, Row};
use std::collections::BTreeMap;

pub const CODE_ATTEMPTS: i32 = 5;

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
    pub role: &'a str,
    pub bootstrap: bool,
}

/// Create an email user, serializing first-admin creation on the users table.
pub async fn create_email_user(pool: &PgPool, new_user: NewUser<'_>) -> Result<UserRow, ApiError> {
    let email =
        crate::repo::auth::normalize_email(new_user.email).map_err(ApiError::unprocessable)?;
    let display_name =
        normalize_display_name(Some(new_user.display_name)).map_err(ApiError::unprocessable)?;
    if new_user.password_hash.is_empty() {
        return Err(ApiError::unprocessable("password is required"));
    }
    if !matches!(new_user.role, "admin" | "member") {
        return Err(ApiError::unprocessable("invalid role"));
    }
    let mut tx = pool.begin().await?;
    if new_user.bootstrap {
        // Serialize first-account creation across concurrent registrations.
        sqlx::query("SELECT pg_advisory_xact_lock(4141454)")
            .execute(&mut *tx)
            .await?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
            .fetch_one(&mut *tx)
            .await?;
        if count > 0 {
            return Err(ApiError::conflict("registration is closed"));
        }
    }
    let user_id = format!("usr_{}", random_hex(24));
    let now = crate::time::utc_now();
    let inserted = sqlx::query(
        "INSERT INTO users (id, password_hash, role, disabled, email, email_verified_at, \
         display_name, created_at, updated_at) \
         VALUES ($1, $2, $3, 0, $4, $5, $6, $5, $5)",
    )
    .bind(&user_id)
    .bind(new_user.password_hash)
    .bind(new_user.role)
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
    if new_user.bootstrap {
        sqlx::query(
            "INSERT INTO instance_settings (key, value, updated_at) VALUES ('registration_open', 'false', $1) \
             ON CONFLICT (key) DO UPDATE SET value = 'false', updated_at = EXCLUDED.updated_at",
        )
        .bind(&now)
        .execute(&mut *tx)
        .await?;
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

pub async fn set_display_name(
    pool: &PgPool,
    user_id: &str,
    display_name: Option<&str>,
) -> Result<AuthMeResponse, ApiError> {
    let display_name = normalize_display_name(display_name).map_err(ApiError::unprocessable)?;
    let now = crate::time::utc_now();
    let result = sqlx::query("UPDATE users SET display_name = $2, updated_at = $3 WHERE id = $1")
        .bind(user_id)
        .bind(&display_name)
        .bind(&now)
        .execute(pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::unauthorized("user is unavailable"));
    }
    let user = crate::repo::auth::user_by_id(pool, user_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("user is unavailable"))?;
    Ok(user.to_me(crate::time::utc_now()))
}

pub async fn set_avatar(
    pool: &PgPool,
    user_id: &str,
    avatar: Option<&str>,
) -> Result<AuthMeResponse, ApiError> {
    let now = crate::time::utc_now();
    let result = sqlx::query("UPDATE users SET avatar = $2, updated_at = $3 WHERE id = $1")
        .bind(user_id)
        .bind(avatar)
        .bind(&now)
        .execute(pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::unauthorized("user is unavailable"));
    }
    let user = crate::repo::auth::user_by_id(pool, user_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("user is unavailable"))?;
    Ok(user.to_me(crate::time::utc_now()))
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

/// Bind an email address to an existing user. The email service is disabled in
/// this migration slice, so no verification code is required.
pub async fn bind_email(
    pool: &PgPool,
    user_id: &str,
    email: &str,
) -> Result<AuthMeResponse, ApiError> {
    let email = crate::repo::auth::normalize_email(email).map_err(ApiError::unprocessable)?;
    let now = crate::time::utc_now();
    let result = sqlx::query(
        "UPDATE users SET email = $2, email_verified_at = $3, updated_at = $3 \
         WHERE id = $1 AND disabled = 0",
    )
    .bind(user_id)
    .bind(&email)
    .bind(&now)
    .execute(pool)
    .await;
    match result {
        Ok(result) if result.rows_affected() == 1 => {}
        Ok(_) => return Err(ApiError::unprocessable("user is unavailable")),
        Err(sqlx::Error::Database(database)) if database.is_unique_violation() => {
            return Err(ApiError::conflict("email is already in use"));
        }
        Err(error) => return Err(error.into()),
    }
    let user = crate::repo::auth::user_by_id(pool, user_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("user is unavailable"))?;
    Ok(user.to_me(crate::time::utc_now()))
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

// ---------------------------------------------------------------------------
// Mobile QR login
// ---------------------------------------------------------------------------

pub const MOBILE_LOGIN_TOKEN_KIND: &str = "mobile_login";
pub const MOBILE_REFRESH_TOKEN_KIND: &str = "mobile_refresh";
pub const MOBILE_LOGIN_EXPIRES_IN: i64 = 120;
pub const MOBILE_REFRESH_EXPIRES_IN: i64 = 60 * 60 * 24 * 30;
const MOBILE_AUDIENCE: &str = "agents-anywhere-mobile";

pub fn create_signed_token(
    auth: &crate::auth::AuthConfig,
    kind: &str,
    payload: BTreeMap<String, serde_json::Value>,
    expires_in: i64,
) -> String {
    let mut body = serde_json::Map::new();
    body.insert("kind".to_string(), serde_json::json!(kind));
    body.insert(
        "exp".to_string(),
        serde_json::json!(chrono::Utc::now().timestamp() + expires_in),
    );
    for (key, value) in payload {
        body.insert(key, value);
    }
    let encoded = URL_SAFE_NO_PAD.encode(
        aa_contract::canonical_json(&serde_json::Value::Object(body))
            .unwrap_or_else(|_| "{}".to_string())
            .as_bytes(),
    );
    let signature = auth.sign_bytes(encoded.as_bytes());
    format!("{encoded}.{}", URL_SAFE_NO_PAD.encode(signature))
}

pub fn verify_signed_token(
    auth: &crate::auth::AuthConfig,
    kind: &str,
    token: &str,
) -> Option<serde_json::Value> {
    let (body, signature) = token.split_once('.')?;
    let expected = auth.sign_bytes(body.as_bytes());
    let received = URL_SAFE_NO_PAD.decode(signature).ok()?;
    if !crate::auth::constant_time_eq(&expected, &received) {
        return None;
    }
    let decoded = URL_SAFE_NO_PAD.decode(body).ok()?;
    let data: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    if data.get("kind")?.as_str()? != kind {
        return None;
    }
    let expires = data.get("exp")?.as_i64()?;
    if expires < chrono::Utc::now().timestamp() {
        return None;
    }
    Some(data)
}

pub fn token_hash(token: &str) -> String {
    crate::repo::auth::sha256_hex(token.as_bytes())
}

pub fn iso_from_epoch(value: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(value, 0)
        .map(crate::time::format_utc)
        .unwrap_or_else(crate::time::utc_now)
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileLoginStatus {
    pub status: &'static str,
    pub user_id: Option<String>,
    pub device_name: Option<String>,
    pub expires_at: Option<String>,
    pub requested_at: Option<String>,
    pub approved_at: Option<String>,
    pub server_time: String,
}

pub async fn record_mobile_login_token(
    state: &AppState,
    user_id: &str,
    token: &str,
    expires_at: &str,
) -> Result<(), ApiError> {
    let now = crate::time::utc_now();
    sqlx::query(
        "INSERT INTO mobile_login_tokens (token_hash, user_id, expires_at, created_at) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(token_hash(token))
    .bind(user_id)
    .bind(expires_at)
    .bind(&now)
    .execute(&state.pool)
    .await?;
    Ok(())
}

pub async fn mobile_login_token_status(
    state: &AppState,
    token: &str,
) -> Result<Option<MobileLoginStatus>, ApiError> {
    let row = sqlx::query(
        "SELECT user_id, device_name, expires_at, requested_at, approved_at, rejected_at, \
         consumed_at FROM mobile_login_tokens WHERE token_hash = $1",
    )
    .bind(token_hash(token))
    .fetch_optional(&state.pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(mobile_status_from_row(&row)))
}

fn mobile_status_from_row(row: &sqlx::postgres::PgRow) -> MobileLoginStatus {
    let now = crate::time::utc_now();
    let consumed_at: Option<String> = row.get("consumed_at");
    let expires_at: Option<String> = row.get("expires_at");
    let rejected_at: Option<String> = row.get("rejected_at");
    let approved_at: Option<String> = row.get("approved_at");
    let requested_at: Option<String> = row.get("requested_at");
    let status = if consumed_at.is_some() {
        "consumed"
    } else if expires_at
        .as_deref()
        .is_some_and(|value| value < now.as_str())
    {
        "expired"
    } else if rejected_at.is_some() {
        "rejected"
    } else if approved_at.is_some() {
        "approved"
    } else if requested_at.is_some() {
        "pending_web_confirm"
    } else {
        "pending_scan"
    };
    MobileLoginStatus {
        status,
        user_id: row.get::<Option<String>, _>("user_id"),
        device_name: row.get::<Option<String>, _>("device_name"),
        expires_at,
        requested_at,
        approved_at,
        server_time: now,
    }
}

/// Record the phone's scan, matching `request_mobile_login_token`.
pub async fn request_mobile_login(
    state: &AppState,
    token: &str,
    user_id: &str,
    device_name: Option<&str>,
) -> Result<Option<MobileLoginStatus>, ApiError> {
    let normalized = user_id.trim().to_lowercase();
    let now = crate::time::utc_now();
    let row = sqlx::query(
        "SELECT consumed_at, expires_at, rejected_at, requested_at FROM mobile_login_tokens \
         WHERE token_hash = $1 AND user_id = $2",
    )
    .bind(token_hash(token))
    .bind(&normalized)
    .fetch_optional(&state.pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let consumed: Option<String> = row.get("consumed_at");
    let expires_at: String = row.get("expires_at");
    let rejected: Option<String> = row.get("rejected_at");
    if consumed.is_some() || expires_at < now {
        return Ok(None);
    }
    if rejected.is_some() {
        return mobile_login_token_status(state, token).await;
    }
    let requested_at: Option<String> = row.get("requested_at");
    let device_name = device_name
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.chars().take(80).collect::<String>());
    sqlx::query(
        "UPDATE mobile_login_tokens SET device_name = $2, requested_at = $3 \
         WHERE token_hash = $1",
    )
    .bind(token_hash(token))
    .bind(device_name)
    .bind(requested_at.as_deref().unwrap_or(&now))
    .execute(&state.pool)
    .await?;
    mobile_login_token_status(state, token).await
}

/// Approve or reject a scanned login from the already signed-in web session.
pub async fn resolve_mobile_login(
    state: &AppState,
    token: &str,
    approved: bool,
) -> Result<Option<MobileLoginStatus>, ApiError> {
    let now = crate::time::utc_now();
    let row = sqlx::query(
        "SELECT consumed_at, expires_at, requested_at FROM mobile_login_tokens \
         WHERE token_hash = $1",
    )
    .bind(token_hash(token))
    .fetch_optional(&state.pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let consumed: Option<String> = row.get("consumed_at");
    let expires_at: String = row.get("expires_at");
    if consumed.is_some() || expires_at < now {
        return Ok(None);
    }
    let requested_at: Option<String> = row.get("requested_at");
    if requested_at.is_none() {
        return mobile_login_token_status(state, token).await;
    }
    let (approved_at, rejected_at) = if approved {
        (Some(now.clone()), None)
    } else {
        (None, Some(now.clone()))
    };
    sqlx::query(
        "UPDATE mobile_login_tokens SET approved_at = $2, rejected_at = $3 \
         WHERE token_hash = $1",
    )
    .bind(token_hash(token))
    .bind(approved_at)
    .bind(rejected_at)
    .execute(&state.pool)
    .await?;
    mobile_login_token_status(state, token).await
}

/// Consume an approved login token and hand the phone a refresh credential.
pub async fn consume_mobile_login(
    state: &AppState,
    token: &str,
    user_id: &str,
) -> Result<bool, ApiError> {
    let normalized = user_id.trim().to_lowercase();
    let now = crate::time::utc_now();
    let row = sqlx::query(
        "SELECT consumed_at, expires_at, approved_at, rejected_at \
         FROM mobile_login_tokens WHERE token_hash = $1 AND user_id = $2",
    )
    .bind(token_hash(token))
    .bind(&normalized)
    .fetch_optional(&state.pool)
    .await?;
    let Some(row) = row else {
        return Ok(false);
    };
    let consumed: Option<String> = row.get("consumed_at");
    let expires_at: String = row.get("expires_at");
    let approved_at: Option<String> = row.get("approved_at");
    let rejected_at: Option<String> = row.get("rejected_at");
    if consumed.is_some() || expires_at < now || approved_at.is_none() || rejected_at.is_some() {
        return Ok(false);
    }
    let updated = sqlx::query(
        "UPDATE mobile_login_tokens SET consumed_at = $2 \
         WHERE token_hash = $1 AND consumed_at IS NULL",
    )
    .bind(token_hash(token))
    .bind(&now)
    .execute(&state.pool)
    .await?;
    Ok(updated.rows_affected() == 1)
}

pub fn mobile_refresh_payload(user_id: &str) -> BTreeMap<String, serde_json::Value> {
    let mut payload = BTreeMap::new();
    payload.insert("sub".to_string(), serde_json::json!(user_id));
    payload.insert("aud".to_string(), serde_json::json!(MOBILE_AUDIENCE));
    payload.insert("nonce".to_string(), serde_json::json!(random_hex(32)));
    payload
}

pub fn mobile_login_payload(user_id: &str) -> BTreeMap<String, serde_json::Value> {
    mobile_refresh_payload(user_id)
}

pub fn verify_mobile_refresh(
    auth: &crate::auth::AuthConfig,
    refresh_token: &str,
) -> Option<String> {
    let data = verify_signed_token(auth, MOBILE_REFRESH_TOKEN_KIND, refresh_token)?;
    if data.get("aud").and_then(serde_json::Value::as_str) != Some(MOBILE_AUDIENCE) {
        return None;
    }
    data.get("sub")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

pub fn verify_mobile_login(
    auth: &crate::auth::AuthConfig,
    login_token: &str,
    user_id: &str,
) -> bool {
    verify_signed_token(auth, MOBILE_LOGIN_TOKEN_KIND, login_token)
        .and_then(|data| {
            data.get("sub")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        })
        .is_some_and(|subject| subject == user_id)
}

// ---------------------------------------------------------------------------
// Email verification codes (stored by the Python server; no mail delivery here)
// ---------------------------------------------------------------------------

pub async fn email_verification_enabled(pool: &PgPool) -> Result<bool, ApiError> {
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT value FROM instance_settings WHERE key = 'email_verification' LIMIT 1",
    )
    .fetch_optional(pool)
    .await?;
    let enabled = raw
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("enabled").and_then(serde_json::Value::as_bool))
        .unwrap_or(false);
    Ok(enabled)
}

fn email_code_scope(email: &str, purpose: &str, user_id: &str) -> String {
    crate::repo::auth::sha256_hex(format!("{email}\0{purpose}\0{user_id}").as_bytes())
}

fn email_code_hash(secret: &str, nonce: &str, code: &str) -> String {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes())
        .expect("HMAC accepts any key length");
    mac.update(format!("email-code:{nonce}:{code}").as_bytes());
    let digest = mac.finalize().into_bytes();
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        output.push_str(&format!("{byte:02x}"));
    }
    output
}

/// Consume an email verification code inside an open transaction, mirroring
/// Python's `_consume_email_code`.
async fn consume_email_code_in_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    secret: &str,
    email: &str,
    purpose: &str,
    user_id: &str,
    code: Option<&str>,
) -> Result<bool, ApiError> {
    let scope = email_code_scope(email, purpose, user_id);
    let row = sqlx::query(
        "SELECT code_hash, nonce, expires_at, failed_attempts, consumed_at \
         FROM email_verification_codes WHERE scope = $1 FOR UPDATE",
    )
    .bind(&scope)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = row else {
        return Ok(false);
    };
    let expires_at: i64 = row.get("expires_at");
    let failed: i32 = row.get("failed_attempts");
    let consumed_at: Option<String> = row.get("consumed_at");
    if consumed_at.is_some()
        || expires_at <= crate::time::epoch_seconds()
        || failed >= CODE_ATTEMPTS
    {
        return Ok(false);
    }
    let stored_hash: String = row.get("code_hash");
    let nonce: String = row.get("nonce");
    let valid = code
        .filter(|value| !value.is_empty())
        .map(|value| email_code_hash(secret, &nonce, value))
        .is_some_and(|candidate| {
            crate::auth::constant_time_eq(candidate.as_bytes(), stored_hash.as_bytes())
        });
    if !valid {
        sqlx::query(
            "UPDATE email_verification_codes SET failed_attempts = failed_attempts + 1 \
             WHERE scope = $1",
        )
        .bind(&scope)
        .execute(&mut **tx)
        .await?;
        return Ok(false);
    }
    let consumed = sqlx::query(
        "UPDATE email_verification_codes SET consumed_at = $2 \
         WHERE scope = $1 AND consumed_at IS NULL AND failed_attempts < $3",
    )
    .bind(&scope)
    .bind(crate::time::epoch_seconds().to_string())
    .bind(CODE_ATTEMPTS)
    .execute(&mut **tx)
    .await?;
    Ok(consumed.rows_affected() == 1)
}

/// Public wrapper used by registration and admin user creation.
pub async fn consume_email_code(
    pool: &PgPool,
    secret: &str,
    email: &str,
    purpose: &str,
    user_id: &str,
    code: Option<&str>,
) -> Result<bool, ApiError> {
    let normalized = crate::repo::auth::normalize_email(email).map_err(ApiError::unprocessable)?;
    let mut tx = pool.begin().await?;
    let valid =
        consume_email_code_in_tx(&mut tx, secret, &normalized, purpose, user_id, code).await?;
    tx.commit().await?;
    Ok(valid)
}

/// Bind an email only after verifying the code when email verification is on.
pub async fn bind_email_with_code(
    pool: &PgPool,
    secret: &str,
    user_id: &str,
    email: &str,
    code: Option<&str>,
) -> Result<AuthMeResponse, ApiError> {
    let email = crate::repo::auth::normalize_email(email).map_err(ApiError::unprocessable)?;
    let require_code = email_verification_enabled(pool).await?;
    let mut tx = pool.begin().await?;
    let mut valid_code = true;
    if require_code {
        valid_code =
            consume_email_code_in_tx(&mut tx, secret, &email, "bind", user_id, code).await?;
    }
    if !valid_code {
        return Err(ApiError::unprocessable(
            "invalid or expired verification code",
        ));
    }
    let now = crate::time::utc_now();
    let result = sqlx::query(
        "UPDATE users SET email = $2, email_verified_at = $3, updated_at = $3 \
         WHERE id = $1 AND disabled = 0",
    )
    .bind(user_id)
    .bind(&email)
    .bind(&now)
    .execute(&mut *tx)
    .await;
    match result {
        Ok(result) if result.rows_affected() == 1 => {}
        Ok(_) => return Err(ApiError::unprocessable("user is unavailable")),
        Err(sqlx::Error::Database(database)) if database.is_unique_violation() => {
            return Err(ApiError::conflict("email is already in use"));
        }
        Err(error) => return Err(error.into()),
    }
    tx.commit().await?;
    let user = crate::repo::auth::user_by_id(pool, user_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("user is unavailable"))?;
    Ok(user.to_me(crate::time::utc_now()))
}

/// Register with required email code when email verification is enabled.
pub async fn create_email_user_with_code(
    pool: &PgPool,
    secret: &str,
    new_user: NewUser<'_>,
    require_code: bool,
    code: Option<&str>,
) -> Result<UserRow, ApiError> {
    if !require_code {
        return create_email_user(pool, new_user).await;
    }
    let email =
        crate::repo::auth::normalize_email(new_user.email).map_err(ApiError::unprocessable)?;
    let display_name =
        normalize_display_name(Some(new_user.display_name)).map_err(ApiError::unprocessable)?;
    let mut tx = pool.begin().await?;
    let valid_code =
        consume_email_code_in_tx(&mut tx, secret, &email, "register", "", code).await?;
    if !valid_code {
        return Err(ApiError::unprocessable(
            "invalid or expired verification code",
        ));
    }
    let user_id = format!("usr_{}", random_hex(24));
    let now = crate::time::utc_now();
    let inserted = sqlx::query(
        "INSERT INTO users (id, password_hash, role, disabled, email, email_verified_at, \
         display_name, created_at, updated_at) \
         VALUES ($1, $2, $3, 0, $4, $5, $6, $5, $5)",
    )
    .bind(&user_id)
    .bind(new_user.password_hash)
    .bind(new_user.role)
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

// ---------------------------------------------------------------------------
// Admin user management
// ---------------------------------------------------------------------------

/// Admin-facing user shape (`UserView`), including createdAt/updatedAt.
pub fn admin_user_json(user: &UserRow) -> serde_json::Value {
    serde_json::json!({
        "userId": user.id,
        "email": user.email,
        "emailVerified": user.email_verified_at.is_some(),
        "displayName": user.display_name,
        "role": user.role,
        "disabled": user.disabled,
        "avatar": user.avatar,
        "createdAt": user.created_at,
        "updatedAt": user.updated_at,
    })
}

pub async fn list_users(
    pool: &PgPool,
    limit: Option<i64>,
    offset: i64,
) -> Result<Vec<UserRow>, ApiError> {
    let rows = sqlx::query(
        "SELECT id, password_hash, role, disabled, email, email_verified_at, display_name, \
         avatar, created_at, updated_at FROM users \
         ORDER BY created_at ASC, id ASC \
         LIMIT $1 OFFSET $2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(crate::repo::auth::user_row_from_pg)
        .collect())
}

async fn other_active_admin_count(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    excluded_user_id: &str,
) -> Result<i64, ApiError> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM users WHERE role = 'admin' AND disabled = 0 AND id <> $1",
    )
    .bind(excluded_user_id)
    .fetch_one(&mut **tx)
    .await?;
    Ok(count)
}

pub async fn update_user_role(
    pool: &PgPool,
    target_id: &str,
    role: &str,
) -> Result<UserRow, ApiError> {
    if !matches!(role, "admin" | "member") {
        return Err(ApiError::unprocessable(format!("invalid role: {role}")));
    }
    let target = target_id.trim().to_lowercase();
    let mut tx = pool.begin().await?;
    let current = sqlx::query("SELECT role, disabled FROM users WHERE id = $1 FOR UPDATE")
        .bind(&target)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| ApiError::not_found("user not found"))?;
    let current_role: String = current.get("role");
    let current_disabled: i32 = current.get("disabled");
    if current_role == "admin"
        && role != "admin"
        && current_disabled == 0
        && other_active_admin_count(&mut tx, &target).await? == 0
    {
        return Err(ApiError::conflict("cannot demote the last admin"));
    }
    sqlx::query("UPDATE users SET role = $2, updated_at = $3 WHERE id = $1")
        .bind(&target)
        .bind(role)
        .bind(crate::time::utc_now())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    crate::repo::auth::user_by_id(pool, &target)
        .await?
        .ok_or_else(|| ApiError::not_found("user not found"))
}

pub async fn set_user_disabled(
    pool: &PgPool,
    target_id: &str,
    disabled: bool,
) -> Result<UserRow, ApiError> {
    let target = target_id.trim().to_lowercase();
    let mut tx = pool.begin().await?;
    let current = sqlx::query("SELECT role, disabled FROM users WHERE id = $1 FOR UPDATE")
        .bind(&target)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| ApiError::not_found("user not found"))?;
    let current_role: String = current.get("role");
    let current_disabled: i32 = current.get("disabled");
    if disabled
        && current_role == "admin"
        && current_disabled == 0
        && other_active_admin_count(&mut tx, &target).await? == 0
    {
        return Err(ApiError::conflict("cannot disable the last admin"));
    }
    sqlx::query("UPDATE users SET disabled = $2, updated_at = $3 WHERE id = $1")
        .bind(&target)
        .bind(i32::from(disabled))
        .bind(crate::time::utc_now())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    crate::repo::auth::user_by_id(pool, &target)
        .await?
        .ok_or_else(|| ApiError::not_found("user not found"))
}

/// Delete a user after its devices, sessions and projects are removed.
/// Guards the last active admin like Python's `ensure_user_deletable`.
pub async fn delete_user(
    pool: &PgPool,
    target_id: &str,
    manager: &crate::repo::connector_rpc::ConnectorRegistry,
) -> Result<(), ApiError> {
    let target = target_id.trim().to_lowercase();
    let mut tx = pool.begin().await?;
    let current = sqlx::query("SELECT role, disabled FROM users WHERE id = $1 FOR UPDATE")
        .bind(&target)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| ApiError::not_found("user not found"))?;
    let role: String = current.get("role");
    let disabled: i32 = current.get("disabled");
    if role == "admin" && disabled == 0 && other_active_admin_count(&mut tx, &target).await? == 0 {
        return Err(ApiError::conflict("cannot delete the last admin"));
    }
    let connectors: Vec<String> =
        sqlx::query_scalar("SELECT id FROM connectors WHERE user_id = $1")
            .bind(&target)
            .fetch_all(&mut *tx)
            .await?;
    for connector_id in &connectors {
        if let Some(connection) = manager.connection_for(connector_id).await {
            manager.unregister(&connection).await;
        }
        sqlx::query("DELETE FROM sessions WHERE connector_id = $1")
            .bind(connector_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM projects WHERE connector_id = $1")
            .bind(connector_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM pairing_codes WHERE connector_id = $1")
            .bind(connector_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM connectors WHERE id = $1")
            .bind(connector_id)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(&target)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
