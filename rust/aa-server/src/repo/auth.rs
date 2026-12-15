//! Authentication and account repository queries.

use crate::models::{AuthMeResponse, ConnectorView, ProjectView};
use sqlx::{PgPool, Row};

#[derive(Debug, Clone)]
pub struct UserRow {
    pub id: String,
    pub password_hash: String,
    pub role: String,
    pub disabled: bool,
    pub email: Option<String>,
    pub email_verified_at: Option<String>,
    pub display_name: String,
    pub avatar: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl UserRow {
    pub fn to_me(&self, server_time: String) -> AuthMeResponse {
        AuthMeResponse {
            user_id: self.id.clone(),
            email: self.email.clone(),
            email_verified: self.email_verified_at.is_some(),
            display_name: self.display_name.clone(),
            role: self.role.clone(),
            disabled: self.disabled,
            avatar: self.avatar.clone(),
            server_time,
        }
    }
}

fn user_from_row(row: &sqlx::postgres::PgRow) -> UserRow {
    UserRow {
        id: row.get("id"),
        password_hash: row.get("password_hash"),
        role: row.get("role"),
        disabled: row.try_get::<i32, _>("disabled").unwrap_or(0) != 0,
        email: row.get("email"),
        email_verified_at: row.get("email_verified_at"),
        display_name: row.get("display_name"),
        avatar: row.get("avatar"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

const USER_COLUMNS: &str = "id, password_hash, role, disabled, email, email_verified_at, display_name, avatar, created_at, updated_at";

pub fn normalize_email(email: &str) -> Result<String, String> {
    let normalized = email.trim().to_lowercase();
    let mut parts = normalized.split('@');
    let Some(local) = parts.next() else {
        return Err("a valid email address is required".to_string());
    };
    let Some(domain) = parts.next() else {
        return Err("a valid email address is required".to_string());
    };
    if parts.next().is_some()
        || normalized.len() > 254
        || local.is_empty()
        || local.len() > 64
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
        || domain.is_empty()
    {
        return Err("a valid email address is required".to_string());
    }
    Ok(normalized)
}

/// Email login requires a verified address, matching `verify_email_user`.
pub async fn verified_user_by_email(
    pool: &PgPool,
    email: &str,
) -> Result<Option<UserRow>, sqlx::Error> {
    let Ok(normalized) = normalize_email(email) else {
        return Ok(None);
    };
    let query = format!(
        "SELECT {USER_COLUMNS} FROM users WHERE email = $1 AND disabled = 0 AND email_verified_at IS NOT NULL LIMIT 1"
    );
    let row = sqlx::query(&query)
        .bind(normalized)
        .fetch_optional(pool)
        .await?;
    Ok(row.as_ref().map(user_from_row))
}

pub async fn password_salt_for_email(
    pool: &PgPool,
    email: &str,
) -> Result<Option<String>, sqlx::Error> {
    let normalized = match normalize_email(email) {
        Ok(value) => value,
        Err(_) => return Ok(None),
    };
    let password_hash: Option<String> = sqlx::query_scalar(
        "SELECT password_hash FROM users WHERE email = $1 AND disabled = 0 \
         AND email_verified_at IS NOT NULL LIMIT 1",
    )
    .bind(normalized)
    .fetch_optional(pool)
    .await?;
    Ok(password_hash
        .as_deref()
        .and_then(crate::auth::AuthConfig::password_salt)
        .map(str::to_string))
}

pub async fn user_by_id(pool: &PgPool, user_id: &str) -> Result<Option<UserRow>, sqlx::Error> {
    let query = format!("SELECT {USER_COLUMNS} FROM users WHERE id = $1 LIMIT 1");
    let row = sqlx::query(&query)
        .bind(user_id)
        .fetch_optional(pool)
        .await?;
    Ok(row.as_ref().map(user_from_row))
}

pub async fn count_users(pool: &PgPool) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(pool)
        .await
}

pub async fn instance_setting(pool: &PgPool, key: &str) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT value FROM instance_settings WHERE key = $1")
        .bind(key)
        .fetch_optional(pool)
        .await
}

pub async fn connector_credential_hash(
    pool: &PgPool,
    connector_id: &str,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT token_hash FROM connectors WHERE id = $1 AND revoked = 0 LIMIT 1")
        .bind(connector_id)
        .fetch_optional(pool)
        .await
}

pub async fn connector_owner(
    pool: &PgPool,
    connector_id: &str,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT user_id FROM connectors WHERE id = $1 AND revoked = 0 LIMIT 1")
        .bind(connector_id)
        .fetch_optional(pool)
        .await
}

/// Check a raw connector token against the stored SHA-256 hash.
pub async fn verify_connector_token(
    pool: &PgPool,
    connector_id: &str,
    token: &str,
) -> Result<bool, sqlx::Error> {
    let Some(stored) = connector_credential_hash(pool, connector_id).await? else {
        return Ok(false);
    };
    Ok(stored == sha256_hex(token.as_bytes()))
}

pub async fn touch_connector(
    pool: &PgPool,
    connector_id: &str,
    connection_id: Option<&str>,
) -> Result<(), sqlx::Error> {
    let now = crate::time::utc_now();
    sqlx::query(
        "UPDATE connectors SET last_seen_at = $1, updated_at = $1, \
         presence_connection_id = COALESCE($3, presence_connection_id) \
         WHERE id = $2 AND revoked = 0",
    )
    .bind(&now)
    .bind(connector_id)
    .bind(connection_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn list_connectors(
    pool: &PgPool,
    user_id: &str,
) -> Result<Vec<ConnectorView>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT id, user_id, name, connector_kind, device_os, status, last_seen_at, \
         created_at, updated_at FROM connectors \
         WHERE user_id = $1 AND revoked = 0 ORDER BY updated_at DESC, created_at DESC",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|row| ConnectorView {
            id: row.get("id"),
            user_id: row.get("user_id"),
            name: row.get("name"),
            connector_kind: row.get("connector_kind"),
            device_os: row.get("device_os"),
            status: row.get("status"),
            last_seen_at: row.get("last_seen_at"),
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        })
        .collect())
}

pub async fn list_projects(pool: &PgPool, user_id: &str) -> Result<Vec<ProjectView>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT p.id, p.user_id, p.connector_id, p.name, p.workspace_path, \
                p.manually_created, p.pinned, p.pinned_at, p.created_at, p.updated_at, \
                (SELECT count(*) FROM sessions s WHERE s.project_id = p.id \
                   AND s.archived = 0 AND s.kind <> 'subagent') AS active_session_count, \
                (SELECT max(COALESCE(NULLIF(s.latest_item_time, ''), NULLIF(s.last_activity_at, ''), s.created_at)) \
                   FROM sessions s WHERE s.project_id = p.id AND s.kind <> 'subagent') AS last_activity_at \
         FROM projects p WHERE p.user_id = $1 \
         ORDER BY p.pinned DESC, p.pinned_at DESC NULLS LAST, last_activity_at DESC NULLS LAST, p.updated_at DESC, p.id DESC",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|row| ProjectView {
            id: row.get("id"),
            user_id: row.get("user_id"),
            connector_id: row.get("connector_id"),
            name: row.get("name"),
            workspace_path: row.get("workspace_path"),
            manually_created: row.get("manually_created"),
            pinned: row.get::<i32, _>("pinned") != 0,
            pinned_at: row.get("pinned_at"),
            active_session_count: row.get("active_session_count"),
            sidebar_session_counts: crate::models::empty_sidebar_counts(),
            last_activity_at: row.get("last_activity_at"),
            created_at: row.get("created_at"),
            updated_at: row.get("updated_at"),
        })
        .collect())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_emails_like_the_python_repository() {
        assert_eq!(
            normalize_email(" User@Example.COM ").unwrap(),
            "user@example.com"
        );
        assert!(normalize_email("no-at").is_err());
        assert!(normalize_email(".a@example.com").is_err());
        assert!(normalize_email("a..b@example.com").is_err());
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
