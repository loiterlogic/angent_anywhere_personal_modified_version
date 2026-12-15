//! Connector (device) CRUD, token rotation and device settings.
//!
//! Mirrors the Python `/api/v2/connectors` control-plane routes. Status returned
//! to clients is the effective status: online when the in-process Connector
//! WebSocket registry holds a live connection, otherwise offline.

use crate::error::ApiError;
use crate::models::ConnectorView;
use crate::repo::auth::sha256_hex;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{json, Value};
use sqlx::{PgPool, Row};

const CONNECTOR_COLUMNS: &str =
    "id, user_id, name, connector_kind, device_os, status, last_seen_at, created_at, updated_at";

fn connector_from_row(row: &sqlx::postgres::PgRow) -> ConnectorView {
    ConnectorView {
        id: row.get("id"),
        user_id: row.get("user_id"),
        name: row.get("name"),
        connector_kind: row.get("connector_kind"),
        device_os: row.get("device_os"),
        status: row.get("status"),
        last_seen_at: row.get("last_seen_at"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
    }
}

fn new_connector_token() -> String {
    // Two v4 UUIDs give 32 random bytes. URL-safe base64 without padding
    // matches Python's `secrets.token_urlsafe(32)` shape.
    let mut bytes = [0u8; 32];
    bytes[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    bytes[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    format!("cxt_{}", URL_SAFE_NO_PAD.encode(bytes))
}

fn installation_connector_id(user_id: &str, installation_id: &str) -> String {
    let digest = sha256_hex(format!("{user_id}:{installation_id}").as_bytes());
    format!("conn_{}", &digest[..24])
}

pub async fn list_connectors(pool: &PgPool, user_id: &str) -> Result<Vec<ConnectorView>, ApiError> {
    let rows = sqlx::query(&format!(
        "SELECT {CONNECTOR_COLUMNS} FROM connectors \
         WHERE user_id = $1 AND revoked = 0 ORDER BY updated_at DESC, created_at DESC"
    ))
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(connector_from_row).collect())
}

pub async fn get_connector(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
) -> Result<ConnectorView, ApiError> {
    let row = sqlx::query(&format!(
        "SELECT {CONNECTOR_COLUMNS} FROM connectors \
         WHERE id = $1 AND user_id = $2 AND revoked = 0 LIMIT 1"
    ))
    .bind(connector_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| ApiError::not_found("connector not found"))?;
    Ok(connector_from_row(&row))
}

pub struct CreatedConnector {
    pub connector: ConnectorView,
    pub token: String,
    pub token_prefix: String,
}

pub async fn create_connector(
    pool: &PgPool,
    user_id: &str,
    name: &str,
    connector_kind: &str,
    installation_id: Option<&str>,
) -> Result<CreatedConnector, ApiError> {
    let token = new_connector_token();
    let token_prefix: String = token.chars().take(12).collect();
    let token_hash = sha256_hex(token.as_bytes());
    let now = crate::time::utc_now();
    let connector_id = match installation_id {
        Some(value) => installation_connector_id(user_id, value),
        None => format!(
            "conn_{}",
            URL_SAFE_NO_PAD
                .encode(uuid::Uuid::new_v4().as_bytes())
                .chars()
                .take(14)
                .collect::<String>()
        ),
    };
    let inserted = sqlx::query(
        "INSERT INTO connectors (id, user_id, name, connector_kind, status, token_hash, \
         token_prefix, revoked, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, 'offline', $5, $6, 0, $7, $7) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(&connector_id)
    .bind(user_id)
    .bind(name)
    .bind(connector_kind)
    .bind(&token_hash)
    .bind(&token_prefix)
    .bind(&now)
    .execute(pool)
    .await?;

    if inserted.rows_affected() == 0 {
        if installation_id.is_none() {
            return Err(ApiError::conflict("connector already exists"));
        }
        // A registration response may have been lost; explicit retry with the
        // same installation key reissues credentials for the same connector.
        // A deleted installation keeps its revoked row; users must pick a new
        // installationId instead of resurrecting the old connector.
        let revoked: Option<i32> =
            sqlx::query_scalar("SELECT revoked FROM connectors WHERE id = $1")
                .bind(&connector_id)
                .fetch_optional(pool)
                .await?;
        return match revoked {
            Some(0) => rotate_connector_token(pool, user_id, &connector_id).await,
            _ => Err(ApiError::conflict(
                "installation was deleted; use a new installationId",
            )),
        };
    }

    let connector = get_connector(pool, user_id, &connector_id).await?;
    Ok(CreatedConnector {
        connector,
        token,
        token_prefix,
    })
}

pub async fn update_connector_name(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
    name: Option<&str>,
) -> Result<ConnectorView, ApiError> {
    if let Some(name) = name {
        let now = crate::time::utc_now();
        let result = sqlx::query(
            "UPDATE connectors SET name = $3, updated_at = $4 \
             WHERE id = $1 AND user_id = $2 AND revoked = 0",
        )
        .bind(connector_id)
        .bind(user_id)
        .bind(name)
        .bind(&now)
        .execute(pool)
        .await?;
        if result.rows_affected() == 0 {
            return Err(ApiError::not_found("connector not found"));
        }
    }
    get_connector(pool, user_id, connector_id).await
}

pub async fn rotate_connector_token(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
) -> Result<CreatedConnector, ApiError> {
    let token = new_connector_token();
    let token_prefix: String = token.chars().take(12).collect();
    let token_hash = sha256_hex(token.as_bytes());
    let now = crate::time::utc_now();
    let result = sqlx::query(
        "UPDATE connectors SET token_hash = $3, token_prefix = $4, status = 'offline', \
         presence_instance_id = NULL, presence_connection_id = NULL, updated_at = $5 \
         WHERE id = $1 AND user_id = $2 AND revoked = 0",
    )
    .bind(connector_id)
    .bind(user_id)
    .bind(&token_hash)
    .bind(&token_prefix)
    .bind(&now)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::not_found("connector not found"));
    }
    let connector = get_connector(pool, user_id, connector_id).await?;
    Ok(CreatedConnector {
        connector,
        token,
        token_prefix,
    })
}

/// Permanently delete a connector and the rows that depend on it.
///
/// Mirrors the SQL deletion half of the Python service; blob storage cleanup
/// stays on the Python server until file storage is ported.
pub async fn delete_connector(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
) -> Result<(), ApiError> {
    let mut tx = pool.begin().await?;
    let row = sqlx::query("SELECT id FROM connectors WHERE id = $1 AND user_id = $2 FOR UPDATE")
        .bind(connector_id)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?;
    if row.is_none() {
        return Err(ApiError::not_found("connector not found"));
    }
    // Sessions cascade their timeline/attachments; projects restrict deletion,
    // so sessions must go first. Pairing rows predate the FK and are explicit.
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
    tx.commit().await?;
    Ok(())
}

pub async fn get_preferences(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
) -> Result<Value, ApiError> {
    let value: Option<Option<String>> = sqlx::query_scalar(
        "SELECT user_preferences FROM connectors \
         WHERE id = $1 AND user_id = $2 AND revoked = 0 LIMIT 1",
    )
    .bind(connector_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await?;
    let stored = value.ok_or_else(|| ApiError::not_found("connector not found"))?;
    Ok(stored
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({})))
}

/// Stored device settings, tolerant of missing/partial/legacy JSON.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSettings {
    pub confirm_quit_on_shutdown: bool,
}

pub async fn stored_device_settings(
    pool: &PgPool,
    connector_id: &str,
) -> Result<DeviceSettings, ApiError> {
    let stored: Option<String> =
        sqlx::query_scalar("SELECT device_settings FROM connectors WHERE id = $1 LIMIT 1")
            .bind(connector_id)
            .fetch_optional(pool)
            .await?
            .flatten();
    let value: Option<Value> = stored.and_then(|text| serde_json::from_str(&text).ok());
    let Some(Value::Object(map)) = value else {
        return Ok(DeviceSettings::default());
    };
    Ok(DeviceSettings {
        confirm_quit_on_shutdown: map
            .get("confirmQuitOnShutdown")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

pub async fn update_device_settings(
    pool: &PgPool,
    connector_id: &str,
    settings: &DeviceSettings,
) -> Result<(), ApiError> {
    let now = crate::time::utc_now();
    sqlx::query(
        "UPDATE connectors SET device_settings = $2, updated_at = $3 \
         WHERE id = $1 AND revoked = 0",
    )
    .bind(connector_id)
    .bind(serde_json::to_string(settings).unwrap_or_else(|_| "{}".to_string()))
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Pairing codes (pairing/start, claim, poll)
// ---------------------------------------------------------------------------

pub struct StartedPairing {
    pub pairing_id: String,
    pub code: String,
    pub expires_at: String,
    pub ttl_seconds: i64,
}

pub async fn create_pairing(
    pool: &PgPool,
    server_url: Option<&str>,
    ttl_seconds: i64,
) -> Result<StartedPairing, ApiError> {
    if !(60..=86_400).contains(&ttl_seconds) {
        return Err(ApiError::unprocessable(
            "ttlSeconds must be between 60 and 86400",
        ));
    }
    let now = crate::time::utc_now();
    let expires_at =
        crate::repo::accounts::iso_from_epoch(crate::time::epoch_seconds() + ttl_seconds);
    for _ in 0..16 {
        let pairing_id = format!("pair_{}", crate::repo::accounts::random_hex(10));
        let code = format!("{:06}", random_code());
        let inserted = sqlx::query(
            "INSERT INTO pairing_codes (id, code, status, server_url, expires_at, created_at) \
             VALUES ($1, $2, 'pending', $3, $4, $5) ON CONFLICT (code) DO NOTHING",
        )
        .bind(&pairing_id)
        .bind(&code)
        .bind(server_url)
        .bind(&expires_at)
        .bind(&now)
        .execute(pool)
        .await?;
        if inserted.rows_affected() == 1 {
            return Ok(StartedPairing {
                pairing_id,
                code,
                expires_at,
                ttl_seconds,
            });
        }
    }
    Err(ApiError::internal("could not allocate pairing code"))
}

fn random_code() -> u32 {
    let bytes = uuid::Uuid::new_v4().into_bytes();
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) % 1_000_000
}

pub struct ClaimedPairing {
    pub connector: ConnectorView,
    pub token: String,
}

pub async fn claim_pairing(
    pool: &PgPool,
    user_id: &str,
    code: &str,
    name: &str,
    server_url: Option<&str>,
    connector_id: Option<&str>,
    connector_token: Option<&str>,
) -> Result<ClaimedPairing, ApiError> {
    let now = crate::time::utc_now();
    let row = sqlx::query("SELECT id, status, expires_at FROM pairing_codes WHERE code = $1")
        .bind(code)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| ApiError::not_found("pairing code not found"))?;
    let row_id: String = row.get("id");
    let status: String = row.get("status");
    let expires_at: String = row.get("expires_at");
    if status != "pending" || expires_at <= now {
        return Err(ApiError::conflict("pairing code is not claimable"));
    }

    let claimed = if connector_id.is_some() || connector_token.is_some() {
        let (Some(connector_id), Some(connector_token)) = (connector_id, connector_token) else {
            return Err(ApiError::conflict(
                "connector id and token must be provided together",
            ));
        };
        let owner = crate::repo::auth::connector_owner(pool, connector_id)
            .await?
            .ok_or_else(|| ApiError::conflict("invalid connector credential"))?;
        if owner != user_id
            || !crate::repo::auth::verify_connector_token(pool, connector_id, connector_token)
                .await?
        {
            return Err(ApiError::conflict("invalid connector credential"));
        }
        let connector = get_connector(pool, user_id, connector_id).await?;
        ClaimedPairing {
            connector,
            token: connector_token.to_string(),
        }
    } else {
        let created = create_connector(pool, user_id, name, "cli", None).await?;
        ClaimedPairing {
            connector: created.connector,
            token: created.token,
        }
    };

    let mut tx = pool.begin().await?;
    let updated = sqlx::query(
        "UPDATE pairing_codes SET status = 'claimed', connector_id = $2, \
         connector_token = $3, claimed_at = $4, \
         server_url = COALESCE($5, server_url) \
         WHERE id = $1 AND status = 'pending'",
    )
    .bind(&row_id)
    .bind(&claimed.connector.id)
    .bind(&claimed.token)
    .bind(&now)
    .bind(server_url)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::conflict("pairing code is not claimable"));
    }
    tx.commit().await?;
    Ok(claimed)
}

/// Poll a pairing; on a claimed record with a server URL, hand the connector
/// bundle once and mark it consumed.
pub async fn poll_pairing(pool: &PgPool, pairing_id: &str) -> Result<Value, ApiError> {
    let now = crate::time::utc_now();
    let mut tx = pool.begin().await?;
    let row = sqlx::query(
        "SELECT id, status, connector_id, connector_token, server_url, expires_at \
         FROM pairing_codes WHERE id = $1 FOR UPDATE",
    )
    .bind(pairing_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ApiError::not_found("pairing id not found"))?;
    let id: String = row.get("id");
    let status: String = row.get("status");
    let expires_at: String = row.get("expires_at");
    if status == "pending" && expires_at <= now {
        sqlx::query("UPDATE pairing_codes SET status = 'expired' WHERE id = $1")
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(json!({"status": "expired", "expiresAt": expires_at}));
    }
    if status != "claimed" {
        tx.commit().await?;
        return Ok(json!({"status": status, "expiresAt": expires_at}));
    }
    let connector_id: Option<String> = row.get("connector_id");
    let connector_token: Option<String> = row.get("connector_token");
    let server_url: Option<String> = row.get("server_url");
    let (Some(connector_id), Some(connector_token), Some(server_url)) =
        (connector_id, connector_token, server_url)
    else {
        return Err(ApiError::conflict(
            "claimed pairing is missing connector config",
        ));
    };
    sqlx::query("UPDATE pairing_codes SET status = 'consumed', consumed_at = $2 WHERE id = $1")
        .bind(&id)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(json!({
        "status": "claimed",
        "config": {
            "serverUrl": server_url,
            "connectorId": connector_id,
            "connectorToken": connector_token,
        },
        "expiresAt": expires_at,
    }))
}

/// Persist the preferences a Connector reports through ingest.
pub async fn update_preferences(
    pool: &PgPool,
    connector_id: &str,
    preferences: Value,
) -> Result<(), ApiError> {
    if !preferences.is_object() {
        return Err(ApiError::unprocessable("preferences must be an object"));
    }
    let now = crate::time::utc_now();
    sqlx::query(
        "UPDATE connectors SET user_preferences = $2, updated_at = $3 \
         WHERE id = $1 AND revoked = 0",
    )
    .bind(connector_id)
    .bind(serde_json::to_string(&preferences).unwrap_or_else(|_| "{}".to_string()))
    .bind(&now)
    .execute(pool)
    .await?;
    Ok(())
}

/// Persist a protocol capability set unless an equal/higher revision is stored.
/// Returns whether the write was accepted (false for a stale revision).
pub async fn update_protocol_capabilities(
    pool: &PgPool,
    connector_id: &str,
    capability_set: &Value,
) -> Result<bool, ApiError> {
    let revision = capability_set
        .get("revision")
        .and_then(Value::as_i64)
        .filter(|value| *value >= 0)
        .ok_or_else(|| {
            ApiError::unprocessable("capability_set.revision must be a non-negative integer")
        })?;
    let mut tx = pool.begin().await?;
    let exists: Option<String> =
        sqlx::query_scalar("SELECT id FROM connectors WHERE id = $1 AND revoked = 0 LIMIT 1")
            .bind(connector_id)
            .fetch_optional(&mut *tx)
            .await?;
    if exists.is_none() {
        return Err(ApiError::not_found("connector not found"));
    }
    let current: Option<i64> = sqlx::query_scalar(
        "SELECT revision FROM connector_protocol_capabilities WHERE connector_id = $1",
    )
    .bind(connector_id)
    .fetch_optional(&mut *tx)
    .await?;
    if current.is_some_and(|value| value > revision) {
        return Ok(false);
    }
    let now = crate::time::utc_now();
    sqlx::query(
        "INSERT INTO connector_protocol_capabilities (connector_id, revision, \
         capabilities_json, updated_at) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (connector_id) DO UPDATE SET revision = EXCLUDED.revision, \
         capabilities_json = EXCLUDED.capabilities_json, updated_at = EXCLUDED.updated_at",
    )
    .bind(connector_id)
    .bind(revision)
    .bind(serde_json::to_string(capability_set).unwrap_or_else(|_| "{}".to_string()))
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(true)
}
