//! Database-backed, revocable OAuth refresh tokens.

use crate::repo::auth::sha256_hex;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};

pub const REFRESH_TOKEN_TTL_SECONDS: i64 = 60 * 60 * 24 * 30;

#[derive(Debug, Clone)]
pub struct IssuedRefreshToken {
    pub token: String,
    pub expires_in: i64,
}

#[derive(Debug, Clone)]
pub struct RefreshTokenRecord {
    pub user_id: String,
    pub scope: String,
    pub remaining_seconds: i64,
}

fn new_refresh_token() -> String {
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    format!("oart_{}", URL_SAFE_NO_PAD.encode(bytes))
}

fn token_hash(token: &str) -> String {
    sha256_hex(token.as_bytes())
}

pub async fn issue_refresh_token(
    pool: &PgPool,
    user_id: &str,
    client_id: &str,
    scope: &str,
) -> Result<IssuedRefreshToken, sqlx::Error> {
    let token = new_refresh_token();
    let now = Utc::now();
    let expires_at =
        crate::time::format_utc(now + chrono::Duration::seconds(REFRESH_TOKEN_TTL_SECONDS));
    sqlx::query(
        "INSERT INTO oauth_refresh_tokens \
         (token_hash, user_id, client_id, scope, expires_at, revoked_at, created_at) \
         VALUES ($1, $2, $3, $4, $5, NULL, $6)",
    )
    .bind(token_hash(&token))
    .bind(user_id)
    .bind(client_id)
    .bind(scope)
    .bind(&expires_at)
    .bind(crate::time::format_utc(now))
    .execute(pool)
    .await?;
    Ok(IssuedRefreshToken {
        token,
        expires_in: REFRESH_TOKEN_TTL_SECONDS,
    })
}

pub async fn verify_refresh_token(
    pool: &PgPool,
    token: &str,
    client_id: &str,
) -> Result<Option<RefreshTokenRecord>, sqlx::Error> {
    let row = sqlx::query(
        "SELECT user_id, scope, expires_at, revoked_at \
         FROM oauth_refresh_tokens WHERE token_hash = $1 AND client_id = $2",
    )
    .bind(token_hash(token))
    .bind(client_id)
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let revoked_at: Option<String> = row.get("revoked_at");
    if revoked_at.is_some() {
        return Ok(None);
    }
    let expires_text: String = row.get("expires_at");
    let Ok(expires_at) = DateTime::parse_from_rfc3339(&expires_text) else {
        return Ok(None);
    };
    let now = Utc::now();
    if expires_at.with_timezone(&Utc) <= now {
        return Ok(None);
    }
    Ok(Some(RefreshTokenRecord {
        user_id: row.get("user_id"),
        scope: row.get("scope"),
        remaining_seconds: (expires_at.with_timezone(&Utc) - now).num_seconds().max(0),
    }))
}

pub async fn revoke_refresh_token(
    pool: &PgPool,
    token: &str,
    client_id: &str,
) -> Result<bool, sqlx::Error> {
    let updated = sqlx::query(
        "UPDATE oauth_refresh_tokens SET revoked_at = $3 \
         WHERE token_hash = $1 AND client_id = $2 AND revoked_at IS NULL",
    )
    .bind(token_hash(token))
    .bind(client_id)
    .bind(crate::time::utc_now())
    .execute(pool)
    .await?;
    Ok(updated.rows_affected() > 0)
}

pub async fn revoke_all_refresh_tokens(pool: &PgPool, user_id: &str) -> Result<u64, sqlx::Error> {
    let updated = sqlx::query(
        "UPDATE oauth_refresh_tokens SET revoked_at = $2 \
         WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .bind(crate::time::utc_now())
    .execute(pool)
    .await?;
    Ok(updated.rows_affected())
}
