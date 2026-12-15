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
