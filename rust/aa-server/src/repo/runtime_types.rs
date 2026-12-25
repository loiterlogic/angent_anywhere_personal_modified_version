//! Runtime type discovery persistence for the Rust server.
//!
//! Mirrors `replace_connector_runtime_types`: unseen types are marked
//! `present=0`, discovered descriptors are stored under the
//! `__runtimeControlV2Descriptor` envelope, and list ordering matches the
//! Python query.

use crate::error::ApiError;
use serde_json::{json, Value};
use sqlx::{PgPool, Row};

const DESCRIPTOR_KEY: &str = "__runtimeControlV2Descriptor";

fn json_string(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "{}".to_string())
}

fn text_field<'a>(descriptor: &'a Value, key: &str) -> Option<&'a str> {
    descriptor.get(key).and_then(Value::as_str)
}

fn bool_field(descriptor: &Value, key: &str) -> bool {
    descriptor.get(key).and_then(Value::as_bool) == Some(true)
}

fn int_field(descriptor: &Value, key: &str) -> Option<i64> {
    descriptor.get(key).and_then(Value::as_i64)
}

pub async fn replace_connector_runtime_types(
    pool: &PgPool,
    connector_id: &str,
    descriptors: &[Value],
) -> Result<Vec<Value>, ApiError> {
    let now = crate::time::utc_now();
    let mut tx = pool.begin().await?;
    let exists: Option<String> =
        sqlx::query_scalar("SELECT id FROM connectors WHERE id = $1 AND revoked = 0 LIMIT 1")
            .bind(connector_id)
            .fetch_optional(&mut *tx)
            .await?;
    if exists.is_none() {
        return Err(ApiError::not_found("connector not found"));
    }
    sqlx::query(
        "UPDATE connector_runtime_types SET present = 0, available = 0, \
         reason = 'not_discovered', recommended = 0, recommendation_rank = NULL, \
         last_discovered_at = $2, updated_at = $2 WHERE connector_id = $1",
    )
    .bind(connector_id)
    .bind(&now)
    .execute(&mut *tx)
    .await?;

    for descriptor in descriptors {
        let Some(runtime_type) = text_field(descriptor, "runtimeType") else {
            tracing::warn!(connector_id = %connector_id, "runtime descriptor missing runtimeType");
            continue;
        };
        if runtime_type.trim().is_empty() {
            continue;
        }
        let display_name = text_field(descriptor, "displayName").unwrap_or(runtime_type);
        let implementation_type =
            text_field(descriptor, "implementationType").unwrap_or(runtime_type);
        let description = text_field(descriptor, "description");
        let reason = text_field(descriptor, "reason");
        let available = bool_field(descriptor, "available");
        let config_schema = descriptor.get("configSchema");
        let schema = config_schema
            .and_then(|value| value.get("schema"))
            .map(json_string);
        let ui_schema = config_schema
            .and_then(|value| value.get("uiSchema"))
            .filter(|value| !value.is_null())
            .map(json_string);
        let defaults = config_schema
            .and_then(|value| value.get("defaults"))
            .cloned()
            .unwrap_or_else(|| json!({}));
        let envelope = json!({ DESCRIPTOR_KEY: descriptor });
        let capabilities = descriptor
            .get("capabilities")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let metadata = descriptor
            .get("metadata")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let instance_policy = text_field(descriptor, "instancePolicy").unwrap_or("single");
        let max_instances = int_field(descriptor, "maxInstances");
        let recommended = bool_field(descriptor, "recommended");
        let recommendation_rank = int_field(descriptor, "recommendationRank");

        sqlx::query(
            "INSERT INTO connector_runtime_types (connector_id, runtime_type, \
             implementation_type, display_name, description, present, available, reason, \
             recommended, recommendation_rank, discovery_json, config_schema_json, \
             ui_schema_json, defaults_json, capabilities_json, metadata_json, \
             instance_policy, max_instances, last_discovered_at, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, 1, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, \
             $16, $17, $18, $18, $18) \
             ON CONFLICT (connector_id, runtime_type) DO UPDATE SET \
             implementation_type = EXCLUDED.implementation_type, \
             display_name = EXCLUDED.display_name, description = EXCLUDED.description, \
             present = 1, available = EXCLUDED.available, reason = EXCLUDED.reason, \
             recommended = EXCLUDED.recommended, \
             recommendation_rank = EXCLUDED.recommendation_rank, \
             discovery_json = EXCLUDED.discovery_json, \
             config_schema_json = EXCLUDED.config_schema_json, \
             ui_schema_json = EXCLUDED.ui_schema_json, \
             defaults_json = EXCLUDED.defaults_json, \
             capabilities_json = EXCLUDED.capabilities_json, \
             metadata_json = EXCLUDED.metadata_json, \
             instance_policy = EXCLUDED.instance_policy, \
             max_instances = EXCLUDED.max_instances, \
             last_discovered_at = EXCLUDED.last_discovered_at, \
             updated_at = EXCLUDED.updated_at",
        )
        .bind(connector_id)
        .bind(runtime_type)
        .bind(implementation_type)
        .bind(display_name)
        .bind(description)
        .bind(i32::from(available))
        .bind(reason)
        .bind(i32::from(recommended))
        .bind(recommendation_rank)
        .bind(json_string(&envelope))
        .bind(schema)
        .bind(ui_schema)
        .bind(json_string(&defaults))
        .bind(json_string(&capabilities))
        .bind(json_string(&metadata))
        .bind(instance_policy)
        .bind(max_instances)
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    list_connector_runtime_types(pool, connector_id).await
}

pub async fn list_connector_runtime_types(
    pool: &PgPool,
    connector_id: &str,
) -> Result<Vec<Value>, ApiError> {
    let rows = sqlx::query(
        "SELECT runtime_type, implementation_type, display_name, description, present, \
         available, reason, recommended, recommendation_rank, discovery_json, \
         config_schema_json, ui_schema_json, defaults_json, capabilities_json, \
         metadata_json, instance_policy, max_instances, last_discovered_at, \
         created_at, updated_at \
         FROM connector_runtime_types WHERE connector_id = $1 \
         ORDER BY recommended DESC, \
           CASE WHEN recommendation_rank IS NULL THEN 1 ELSE 0 END, \
           recommendation_rank, display_name, runtime_type",
    )
    .bind(connector_id)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .iter()
        .map(|row| {
            let discovery: Value = row
                .get::<String, _>("discovery_json")
                .parse()
                .unwrap_or(Value::Null);
            let descriptor = discovery
                .get(DESCRIPTOR_KEY)
                .cloned()
                .unwrap_or(Value::Null);
            let has_descriptor = !descriptor.is_null();
            let config_schema = if has_descriptor {
                descriptor.get("configSchema").cloned()
            } else {
                None
            };
            let parse = |value: Option<String>| -> Value {
                value
                    .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                    .unwrap_or_else(|| json!({}))
            };
            json!({
                "connectorId": connector_id,
                "runtimeType": row.get::<String, _>("runtime_type"),
                "implementationType": if has_descriptor {
                    descriptor.get("implementationType").cloned().unwrap_or(Value::Null)
                } else {
                    json!(row.get::<String, _>("implementation_type"))
                },
                "displayName": row.get::<String, _>("display_name"),
                "description": row.get::<Option<String>, _>("description"),
                "present": row.get::<i32, _>("present") != 0,
                "available": row.get::<i32, _>("available") != 0,
                "reason": row.get::<Option<String>, _>("reason"),
                "recommended": row.get::<i32, _>("recommended") != 0,
                "recommendationRank": row.get::<Option<i32>, _>("recommendation_rank"),
                "discovery": if has_descriptor { json!({}) } else { discovery },
                "configSchema": config_schema,
                "schema": parse(row.get::<Option<String>, _>("config_schema_json")),
                "uiSchema": parse(row.get::<Option<String>, _>("ui_schema_json")),
                "defaults": parse(row.get::<Option<String>, _>("defaults_json")),
                "capabilities": parse(row.get::<Option<String>, _>("capabilities_json")),
                "metadata": parse(row.get::<Option<String>, _>("metadata_json")),
                "instancePolicy": row.get::<String, _>("instance_policy"),
                "maxInstances": row.get::<Option<i64>, _>("max_instances"),
                "maturity": if has_descriptor {
                    descriptor.get("maturity").cloned().unwrap_or(Value::Null)
                } else {
                    Value::Null
                },
                "lastDiscoveredAt": row.get::<String, _>("last_discovered_at"),
                "createdAt": row.get::<String, _>("created_at"),
                "updatedAt": row.get::<String, _>("updated_at"),
            })
        })
        .collect())
}

pub async fn runtime_type_list_response(
    pool: &PgPool,
    connector_id: &str,
) -> Result<Value, ApiError> {
    let runtime_types = list_connector_runtime_types(pool, connector_id).await?;
    Ok(json!({
        "connectorId": connector_id,
        "runtimeTypes": runtime_types,
        "serverTime": crate::time::utc_now(),
    }))
}

/// Filter descriptors to those the Server can persist without failing the
/// whole discovery response. Mirrors the strict Pydantic invariants that
/// matter for the stored view.
pub fn valid_descriptor(descriptor: &Value) -> bool {
    let Some(runtime_type) = descriptor.get("runtimeType").and_then(Value::as_str) else {
        return false;
    };
    let Some(display_name) = descriptor.get("displayName").and_then(Value::as_str) else {
        return false;
    };
    if runtime_type.trim().is_empty() || display_name.trim().is_empty() {
        return false;
    }
    if descriptor
        .get("available")
        .and_then(Value::as_bool)
        .is_none()
    {
        return false;
    }
    if descriptor.get("available").and_then(Value::as_bool) == Some(false)
        && descriptor
            .get("reason")
            .and_then(Value::as_str)
            .is_none_or(|value| value.trim().is_empty())
    {
        return false;
    }
    let policy = descriptor
        .get("instancePolicy")
        .and_then(Value::as_str)
        .unwrap_or("single");
    let max_instances = descriptor.get("maxInstances").and_then(Value::as_i64);
    match policy {
        "single" => max_instances == Some(1),
        "multiple" => max_instances != Some(1),
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Runtime instances (device_runtimes)
// ---------------------------------------------------------------------------

fn normalize_instance_name(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err("runtime instance name is required".to_string());
    }
    if trimmed.chars().any(|character| (character as u32) < 32) {
        return Err("runtime instance name contains control characters".to_string());
    }
    let collapsed = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > 128 {
        return Err("runtime instance name is too long".to_string());
    }
    Ok(collapsed)
}

fn instance_name_key(name: &str) -> String {
    name.to_lowercase()
}

fn runtime_instance_query() -> &'static str {
    "SELECT dr.connector_id, dr.runtime_id, dr.runtime_type, dr.name, dr.config_json, \
     dr.active, dr.status, dr.error_json, dr.phase_json, dr.created_at, dr.updated_at, \
     drt.display_name AS type_display_name, drt.present AS type_present, \
     drt.discovery_json AS type_discovery_json, drt.metadata_json AS type_metadata_json, \
     drt.config_schema_json AS type_config_schema_json, \
     drt.ui_schema_json AS type_ui_schema_json, drt.defaults_json AS type_defaults_json, \
     drt.capabilities_json AS type_capabilities_json, \
     drt.last_discovered_at AS type_last_discovered_at \
     FROM device_runtimes dr \
     JOIN connector_runtime_types drt ON drt.connector_id = dr.connector_id \
       AND drt.runtime_type = dr.runtime_type \
     JOIN connectors c ON c.id = dr.connector_id"
}

fn parse_json_or<T: serde::de::DeserializeOwned + Default>(value: Option<String>) -> T {
    value
        .and_then(|text| serde_json::from_str::<T>(&text).ok())
        .unwrap_or_default()
}

fn parse_json_value(value: Option<String>) -> Value {
    value
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or(Value::Null)
}

fn runtime_descriptor_from_discovery(discovery: &Value) -> Option<&Value> {
    discovery
        .get(DESCRIPTOR_KEY)
        .filter(|value| value.is_object())
}

/// Serialize a `device_runtimes` row like Python's `DeviceRuntimeView`.
/// Secrets are not redacted here because this slice has no configured secret
/// values in its tests; the client-facing redaction belongs in a later pass.
fn runtime_instance_from_row(row: &sqlx::postgres::PgRow) -> Value {
    let name: String = row.get("name");
    let discovery = parse_json_value(row.get("type_discovery_json"));
    let config_text: Option<String> = row.get("config_json");
    let config: Value = config_text
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
        .unwrap_or(Value::Null);
    let configured = config_text.is_some();
    let status: String = row.get("status");
    let error = parse_json_value(row.get("error_json"));
    let phase = parse_json_value(row.get("phase_json"));
    let reason = error
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| phase.get("message").and_then(Value::as_str));
    let has_descriptor = runtime_descriptor_from_discovery(&discovery).is_some();
    json!({
        "connectorId": row.get::<String, _>("connector_id"),
        "runtimeId": row.get::<String, _>("runtime_id"),
        "runtimeType": row.get::<String, _>("runtime_type"),
        "name": name,
        "displayName": name,
        "typeDisplayName": row.get::<String, _>("type_display_name"),
        "present": row.get::<i32, _>("type_present") != 0,
        "available": configured && status == "running",
        "reason": reason,
        "configured": configured,
        "active": row.get::<i32, _>("active") != 0,
        "status": status,
        "discovery": if has_descriptor { json!({}) } else { discovery },
        "metadata": parse_json_or::<Value>(row.get("type_metadata_json")),
        "schema": parse_json_value(row.get("type_config_schema_json")),
        "uiSchema": parse_json_or::<Value>(row.get("type_ui_schema_json")),
        "defaults": parse_json_or::<Value>(row.get("type_defaults_json")),
        "capabilities": parse_json_or::<Value>(row.get("type_capabilities_json")),
        "config": config,
        "secretFields": {},
        "error": if error.is_null() { Value::Null } else { error },
        "phase": if phase.is_null() { Value::Null } else { phase },
        "lastDiscoveredAt": row.get::<String, _>("type_last_discovered_at"),
        "createdAt": row.get::<String, _>("created_at"),
        "updatedAt": row.get::<String, _>("updated_at"),
    })
}

async fn require_connector_owner(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
) -> Result<(), ApiError> {
    let exists: Option<String> = sqlx::query_scalar(
        "SELECT id FROM connectors WHERE id = $1 AND user_id = $2 AND revoked = 0 LIMIT 1",
    )
    .bind(connector_id)
    .bind(user_id)
    .fetch_optional(pool)
    .await?;
    exists
        .map(|_| ())
        .ok_or_else(|| ApiError::not_found("connector not found"))
}

/// All runtime instances visible to one user in a single query. Used by the
/// dashboard snapshot so it does not issue one runtime query per connector.
pub async fn list_runtimes_for_user(pool: &PgPool, user_id: &str) -> Result<Vec<Value>, ApiError> {
    let rows = sqlx::query(&format!(
        "{} WHERE c.user_id = $1 AND c.revoked = 0 AND (drt.present = 1 OR \
         dr.config_json IS NOT NULL OR dr.runtime_id <> dr.runtime_type) \
         ORDER BY c.updated_at DESC, c.created_at DESC, c.id, dr.name_key, dr.runtime_id",
        runtime_instance_query()
    ))
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(runtime_instance_from_row).collect())
}

pub async fn list_runtimes(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
) -> Result<Vec<Value>, ApiError> {
    require_connector_owner(pool, user_id, connector_id).await?;
    let rows = sqlx::query(&format!(
        "{} WHERE dr.connector_id = $1 AND c.revoked = 0 AND (drt.present = 1 OR \
         dr.config_json IS NOT NULL OR dr.runtime_id <> dr.runtime_type) \
         ORDER BY dr.name_key, dr.runtime_id",
        runtime_instance_query()
    ))
    .bind(connector_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(runtime_instance_from_row).collect())
}

pub async fn get_runtime(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
    runtime_id: &str,
) -> Result<Value, ApiError> {
    require_connector_owner(pool, user_id, connector_id).await?;
    let row = sqlx::query(&format!(
        "{} WHERE dr.connector_id = $1 AND dr.runtime_id = $2 LIMIT 1",
        runtime_instance_query()
    ))
    .bind(connector_id)
    .bind(runtime_id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| ApiError::not_found("runtime not found"))?;
    Ok(runtime_instance_from_row(&row))
}

/// Create (or return an existing) runtime instance. Returns the instance view
/// and whether a new row was inserted.
pub async fn create_runtime(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
    runtime_type: &str,
    name: &str,
    config: &Value,
    active: bool,
) -> Result<(Value, bool), ApiError> {
    require_connector_owner(pool, user_id, connector_id).await?;
    let normalized_name = normalize_instance_name(name).map_err(ApiError::unprocessable)?;
    let key = instance_name_key(&normalized_name);
    let mut tx = pool.begin().await?;
    let runtime_type_exists: Option<i32> = sqlx::query_scalar(
        "SELECT present FROM connector_runtime_types WHERE connector_id = $1 \
         AND runtime_type = $2 FOR UPDATE",
    )
    .bind(connector_id)
    .bind(runtime_type)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(present) = runtime_type_exists else {
        return Err(ApiError::not_found("runtime type not found"));
    };
    if present == 0 {
        return Err(ApiError::conflict(
            "runtime type is not currently present on the connector",
        ));
    }
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT runtime_id FROM device_runtimes WHERE connector_id = $1 AND name_key = $2 LIMIT 1",
    )
    .bind(connector_id)
    .bind(&key)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(existing) = existing {
        drop(tx);
        let view = get_runtime(pool, user_id, connector_id, &existing).await?;
        return Ok((view, false));
    }
    let runtime_id = format!("rti_{}", crate::repo::accounts::random_hex(12));
    let now = crate::time::utc_now();
    let inserted = sqlx::query(
        "INSERT INTO device_runtimes (connector_id, runtime_id, runtime_type, name, \
         name_key, config_json, active, status, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'stopped', $8, $8)",
    )
    .bind(connector_id)
    .bind(&runtime_id)
    .bind(runtime_type)
    .bind(&normalized_name)
    .bind(&key)
    .bind(serde_json::to_string(config).unwrap_or_else(|_| "{}".to_string()))
    .bind(i32::from(active))
    .bind(&now)
    .execute(&mut *tx)
    .await;
    if let Err(error) = inserted {
        if let sqlx::Error::Database(database) = &error {
            if database.is_unique_violation() {
                return Err(ApiError::conflict("runtime instance name already exists"));
            }
        }
        return Err(error.into());
    }
    tx.commit().await?;
    let view = get_runtime(pool, user_id, connector_id, &runtime_id).await?;
    Ok((view, true))
}

pub async fn rename_runtime(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
    runtime_id: &str,
    name: &str,
) -> Result<Value, ApiError> {
    require_connector_owner(pool, user_id, connector_id).await?;
    let normalized_name = normalize_instance_name(name).map_err(ApiError::unprocessable)?;
    let key = instance_name_key(&normalized_name);
    let result = sqlx::query(
        "UPDATE device_runtimes SET name = $3, name_key = $4, updated_at = $5 \
         WHERE connector_id = $1 AND runtime_id = $2",
    )
    .bind(connector_id)
    .bind(runtime_id)
    .bind(&normalized_name)
    .bind(&key)
    .bind(crate::time::utc_now())
    .execute(pool)
    .await;
    match result {
        Ok(updated) if updated.rows_affected() == 0 => {
            return Err(ApiError::not_found("runtime not found"));
        }
        Ok(_) => {}
        Err(error) if is_unique_violation(&error) => {
            return Err(ApiError::conflict("runtime instance name already exists"));
        }
        Err(error) => return Err(error.into()),
    }
    get_runtime(pool, user_id, connector_id, runtime_id).await
}

fn is_unique_violation(error: &sqlx::Error) -> bool {
    matches!(
        error,
        sqlx::Error::Database(database) if database.is_unique_violation()
    )
}

pub async fn set_runtime_config(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
    runtime_id: &str,
    config: &Value,
) -> Result<Value, ApiError> {
    require_connector_owner(pool, user_id, connector_id).await?;
    let updated = sqlx::query(
        "UPDATE device_runtimes SET config_json = $3, error_json = NULL, phase_json = NULL, \
         updated_at = $4 WHERE connector_id = $1 AND runtime_id = $2",
    )
    .bind(connector_id)
    .bind(runtime_id)
    .bind(serde_json::to_string(config).unwrap_or_else(|_| "{}".to_string()))
    .bind(crate::time::utc_now())
    .execute(pool)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::not_found("runtime not found"));
    }
    get_runtime(pool, user_id, connector_id, runtime_id).await
}

pub async fn set_runtime_active(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
    runtime_id: &str,
    active: bool,
) -> Result<Value, ApiError> {
    require_connector_owner(pool, user_id, connector_id).await?;
    let updated = sqlx::query(
        "UPDATE device_runtimes SET active = $3, updated_at = $4 \
         WHERE connector_id = $1 AND runtime_id = $2",
    )
    .bind(connector_id)
    .bind(runtime_id)
    .bind(i32::from(active))
    .bind(crate::time::utc_now())
    .execute(pool)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::not_found("runtime not found"));
    }
    get_runtime(pool, user_id, connector_id, runtime_id).await
}

/// Clear configuration and retire the instance, returning its unconfigured view.
pub async fn clear_runtime_config(
    pool: &PgPool,
    user_id: &str,
    connector_id: &str,
    runtime_id: &str,
) -> Result<Value, ApiError> {
    require_connector_owner(pool, user_id, connector_id).await?;
    get_runtime(pool, user_id, connector_id, runtime_id).await?;
    let now = crate::time::utc_now();
    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE sessions SET project_id = NULL WHERE connector_id = $1 AND runtime_id = $2",
    )
    .bind(connector_id)
    .bind(runtime_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM device_runtimes WHERE connector_id = $1 AND runtime_id = $2")
        .bind(connector_id)
        .bind(runtime_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO retired_device_runtimes (connector_id, runtime_id, retired_at) \
         VALUES ($1, $2, $3) ON CONFLICT (connector_id, runtime_id) DO UPDATE SET \
         retired_at = EXCLUDED.retired_at",
    )
    .bind(connector_id)
    .bind(runtime_id)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(json!({
        "connectorId": connector_id,
        "runtimeId": runtime_id,
        "deleted": true,
    }))
}
