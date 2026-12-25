//! Persisted live Runtime projections pushed by the Connector.
//!
//! The Connector owns capability sets, model/permission catalogs, planning
//! state and goal state. It may push complete projections (`*.updated` /
//! `planning.observed`); the Server keeps the latest revision per
//! `(session_id, kind)` and forwards it as a live v3 event without advancing
//! the durable session sequence. Clients still read authoritative live
//! values over RPC, but a push now reaches already-connected sessions and a
//! reconnecting client sees the last projection in its snapshot too.

use crate::error::ApiError;
use crate::hub::HubEvent;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::time::Duration;

pub const KIND_CAPABILITY: &str = "capability";
pub const KIND_MODEL_CATALOG: &str = "model_catalog";
pub const KIND_PERMISSION_CATALOG: &str = "permission_catalog";
pub const KIND_PLANNING: &str = "planning";
pub const KIND_GOAL: &str = "goal";

const PROJECTION_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// One normalized push ready for persistence and fan-out.
pub struct ProjectionUpdate {
    pub kind: &'static str,
    pub event_type: &'static str,
    pub payload: Value,
    pub revision: i64,
}

fn value_revision(value: &Value) -> Option<i64> {
    value
        .get("revision")
        .and_then(Value::as_i64)
        .or_else(|| value.get("updatedSeq").and_then(Value::as_i64))
}

fn non_empty_object(value: Option<&Value>) -> Option<Value> {
    value.filter(|candidate| candidate.is_object()).cloned()
}

fn with_type(mut state: Value, type_name: &str) -> Value {
    if let Some(map) = state.as_object_mut() {
        map.insert("type".into(), json!(type_name));
    }
    state
}

/// Normalize one Connector ingest notification into a projection update.
/// Returns `None` when the method is not a projection method or carries no
/// recognizable content (the caller still accepts the notification).
pub fn parse_notification(method: &str, params: &Value) -> Option<ProjectionUpdate> {
    match method {
        "runtime.capability.updated" | "session.capability.updated" => {
            let set = non_empty_object(params.get("capabilitySet"))
                .or_else(|| {
                    non_empty_object(params.get("capabilities")).map(|list| {
                        json!({
                            "revision": params.get("revision").cloned().unwrap_or(json!(0)),
                            "capabilities": list,
                        })
                    })
                })
                .or_else(|| {
                    params
                        .get("capabilities")
                        .and_then(Value::as_array)
                        .map(|list| {
                            json!({
                                "revision": params.get("revision").cloned().unwrap_or(json!(0)),
                                "capabilities": list,
                            })
                        })
                })?;
            let revision = value_revision(&set).unwrap_or(0);
            Some(ProjectionUpdate {
                kind: KIND_CAPABILITY,
                event_type: "runtime.capability.updated",
                payload: json!({"capabilitySet": set}),
                revision,
            })
        }
        "runtime.catalog.updated" | "catalog.model.update" | "catalog.permission.update" => {
            let raw = non_empty_object(params.get("catalog"))
                .or_else(|| non_empty_object(params.get("modelCatalog")))
                .or_else(|| non_empty_object(params.get("permissionCatalog")))?;
            let kind_tag = params
                .get("catalogType")
                .and_then(Value::as_str)
                .or_else(|| {
                    params
                        .get("catalog")
                        .and_then(|catalog| catalog.get("catalogType"))
                        .and_then(Value::as_str)
                })
                .unwrap_or(match method {
                    "catalog.model.update" | "catalog.permission.update" => {
                        if method == "catalog.model.update" {
                            "model"
                        } else {
                            "permission"
                        }
                    }
                    _ => {
                        if raw.get("models").is_some() {
                            "model"
                        } else if raw.get("permissions").is_some() {
                            "permission"
                        } else {
                            "model"
                        }
                    }
                });
            let permission = kind_tag.eq_ignore_ascii_case("permission");
            let revision = value_revision(&raw).unwrap_or(0);
            Some(ProjectionUpdate {
                kind: if permission {
                    KIND_PERMISSION_CATALOG
                } else {
                    KIND_MODEL_CATALOG
                },
                event_type: "runtime.catalog.updated",
                payload: json!({
                    "catalogType": if permission { "permission" } else { "model" },
                    "catalog": raw,
                }),
                revision,
            })
        }
        "planning.observed" | "session.planning.updated" => {
            let state = non_empty_object(params.get("state"))
                .or_else(|| non_empty_object(params.get("planning")))
                .or_else(|| non_empty_object(Some(params)))?;
            let state = with_type(state, "planning.state.updated");
            let revision = value_revision(&state).unwrap_or(0);
            Some(ProjectionUpdate {
                kind: KIND_PLANNING,
                event_type: "planning.state.updated",
                payload: json!({"state": state}),
                revision,
            })
        }
        "session.goal.updated" => {
            let state = non_empty_object(params.get("state"))
                .or_else(|| non_empty_object(params.get("goal")))
                .or_else(|| non_empty_object(Some(params)))?;
            let state = with_type(state, "goal.state.updated");
            let revision = value_revision(&state).unwrap_or(0);
            Some(ProjectionUpdate {
                kind: KIND_GOAL,
                event_type: "goal.state.updated",
                payload: json!({"state": state}),
                revision,
            })
        }
        _ => None,
    }
}

async fn apply_update(
    pool: &PgPool,
    connector_id: &str,
    params: &Value,
    update: ProjectionUpdate,
) -> Result<Option<(String, Value)>, String> {
    let session_id =
        crate::repo::ingest::resolve_or_create_connector_session(pool, connector_id, params)
            .await?;
    let now = crate::time::utc_now();
    let mut tx = pool.begin().await.map_err(|error| error.to_string())?;
    sqlx::query("SELECT id FROM sessions WHERE id = $1 FOR UPDATE")
        .bind(&session_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT revision FROM session_runtime_projections \
         WHERE session_id = $1 AND kind = $2 FOR UPDATE",
    )
    .bind(&session_id)
    .bind(update.kind)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|error| error.to_string())?;
    if existing.is_some_and(|existing| update.revision < existing) {
        tx.commit().await.map_err(|error| error.to_string())?;
        return Ok(None);
    }
    let mut payload = update.payload.clone();
    let stored_revision = update.revision.max(existing.unwrap_or(0)).max(1);
    if let Some(map) = payload.as_object_mut() {
        map.insert("revision".into(), json!(stored_revision));
    }
    if update.kind == KIND_PLANNING || update.kind == KIND_GOAL {
        // Keep the persisted state's own revision in sync with the projection
        // row so the read endpoints and the live event agree.
        if let Some(state) = payload.get_mut("state").and_then(Value::as_object_mut) {
            state.insert("revision".into(), json!(stored_revision));
        }
    }
    let encoded = aa_contract::canonical_json(&payload).unwrap_or_else(|_| payload.to_string());
    sqlx::query(
        "INSERT INTO session_runtime_projections \
         (session_id, kind, revision, payload_json, updated_at) VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (session_id, kind) DO UPDATE SET revision = EXCLUDED.revision, \
         payload_json = EXCLUDED.payload_json, updated_at = EXCLUDED.updated_at",
    )
    .bind(&session_id)
    .bind(update.kind)
    .bind(stored_revision)
    .bind(&encoded)
    .bind(&now)
    .execute(&mut *tx)
    .await
    .map_err(|error| error.to_string())?;
    tx.commit().await.map_err(|error| error.to_string())?;
    Ok(Some((session_id, payload)))
}

fn payload_kind(payload: &Value) -> Option<&'static str> {
    if payload.get("capabilitySet").is_some() {
        Some(KIND_CAPABILITY)
    } else if payload.get("catalogType").is_some() {
        match payload.get("catalogType").and_then(Value::as_str) {
            Some("permission") => Some(KIND_PERMISSION_CATALOG),
            _ => Some(KIND_MODEL_CATALOG),
        }
    } else {
        match payload
            .get("state")
            .and_then(|state| state.get("type"))
            .and_then(Value::as_str)
        {
            Some("planning.state.updated") => Some(KIND_PLANNING),
            Some("goal.state.updated") => Some(KIND_GOAL),
            _ => None,
        }
    }
}

/// Persist a projection notification and publish its Hub hint. Returns the
/// session id when the notification was consumed as a projection.
pub async fn ingest_method(
    pool: &PgPool,
    hub: &crate::hub::Hub,
    user_id: &str,
    connector_id: &str,
    method: &str,
    params: &Value,
) -> Result<Option<String>, String> {
    let Some(mut update) = parse_notification(method, params) else {
        return Ok(None);
    };
    if method == "catalog.model.update" {
        update.kind = KIND_MODEL_CATALOG;
    } else if method == "catalog.permission.update" {
        update.kind = KIND_PERMISSION_CATALOG;
    }
    let Some((session_id, payload)) = apply_update(pool, connector_id, params, update).await?
    else {
        return Ok(None);
    };
    let kind = match (method, payload.get("catalogType").and_then(Value::as_str)) {
        ("catalog.model.update", _) => KIND_MODEL_CATALOG,
        ("catalog.permission.update", _) => KIND_PERMISSION_CATALOG,
        (_, Some("permission")) => KIND_PERMISSION_CATALOG,
        (_, Some("model")) => KIND_MODEL_CATALOG,
        _ => payload_kind(&payload).unwrap_or(KIND_CAPABILITY),
    };
    hub.publish(HubEvent::RuntimeProjectionChanged {
        user_id: user_id.to_string(),
        session_id: session_id.clone(),
        kind: kind.to_string(),
    });
    Ok(Some(session_id))
}

/// Latest projection for one session and kind.
pub async fn latest(
    pool: &PgPool,
    session_id: &str,
    kind: &str,
) -> Result<Option<Value>, ApiError> {
    let row: Option<String> = sqlx::query_scalar(
        "SELECT payload_json FROM session_runtime_projections \
         WHERE session_id = $1 AND kind = $2 LIMIT 1",
    )
    .bind(session_id)
    .bind(kind)
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(|text| serde_json::from_str::<Value>(&text).ok()))
}

/// All live projections for one session, in a stable kind order.
pub async fn list_for_session(pool: &PgPool, session_id: &str) -> Result<Vec<Value>, ApiError> {
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT kind, payload_json, revision FROM session_runtime_projections \
         WHERE session_id = $1 ORDER BY kind ASC",
    )
    .bind(session_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(kind, payload, revision)| {
            let mut value: Value = serde_json::from_str(&payload).ok()?;
            if let Some(map) = value.as_object_mut() {
                map.insert("revision".into(), json!(revision));
                map.insert("kind".into(), json!(kind));
            }
            Some(value)
        })
        .collect())
}

/// Build the v3 live event for one persisted projection.
pub fn to_event(session_id: &str, sequence: i64, payload: &Value) -> Option<Value> {
    let kind = payload_kind(payload)?;
    let event_type = match kind {
        KIND_CAPABILITY => "runtime.capability.updated",
        KIND_MODEL_CATALOG | KIND_PERMISSION_CATALOG => "runtime.catalog.updated",
        KIND_PLANNING => "planning.state.updated",
        KIND_GOAL => "goal.state.updated",
        _ => return None,
    };
    let body = match kind {
        KIND_CAPABILITY => json!({"capabilitySet": payload.get("capabilitySet")}),
        KIND_MODEL_CATALOG | KIND_PERMISSION_CATALOG => json!({
            "catalogType": payload.get("catalogType"),
            "catalog": payload.get("catalog"),
        }),
        KIND_PLANNING | KIND_GOAL => json!({"state": payload.get("state")}),
        _ => return None,
    };
    Some(crate::repo::events::protocol_event(
        session_id, sequence, event_type, body,
    ))
}

/// Drop projections untouched for longer than the TTL.
pub async fn prune_expired(pool: &PgPool) -> Result<u64, sqlx::Error> {
    let cutoff = crate::time::format_utc(chrono::Utc::now() - PROJECTION_TTL);
    let result = sqlx::query("DELETE FROM session_runtime_projections WHERE updated_at < $1")
        .bind(cutoff)
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_notification_normalizes_capability_set() {
        let update = parse_notification(
            "session.capability.updated",
            &json!({
                "sessionId": "s1",
                "capabilitySet": {"revision": 4, "capabilities": [{"capabilityId": "session.send_message"}]}
            }),
        )
        .unwrap();
        assert_eq!(update.kind, KIND_CAPABILITY);
        assert_eq!(update.event_type, "runtime.capability.updated");
        assert_eq!(update.revision, 4);
        assert_eq!(update.payload["capabilitySet"]["revision"], json!(4));
    }

    #[test]
    fn planning_and_goal_notifications_keep_state_type() {
        let planning = parse_notification(
            "session.planning.updated",
            &json!({"sessionId": "s1", "revision": 2, "effectiveMode": "plan"}),
        )
        .unwrap();
        assert_eq!(planning.kind, KIND_PLANNING);
        assert_eq!(
            planning.payload["state"]["type"],
            json!("planning.state.updated")
        );
        let goal = parse_notification(
            "session.goal.updated",
            &json!({"sessionId": "s1", "state": {"revision": 3, "goal": null}}),
        )
        .unwrap();
        assert_eq!(goal.kind, KIND_GOAL);
        assert_eq!(goal.payload["state"]["type"], json!("goal.state.updated"));
        assert_eq!(goal.revision, 3);
    }

    #[test]
    fn catalog_notifications_pick_model_or_permission() {
        let model = parse_notification(
            "catalog.model.update",
            &json!({"sessionId": "s1", "catalog": {"revision": 1, "models": []}}),
        )
        .unwrap();
        assert_eq!(model.kind, KIND_MODEL_CATALOG);
        let permission = parse_notification(
            "runtime.catalog.updated",
            &json!({"sessionId": "s1", "catalogType": "permission", "catalog": {"revision": 2, "permissions": []}}),
        )
        .unwrap();
        assert_eq!(permission.kind, KIND_PERMISSION_CATALOG);
        assert_eq!(permission.payload["catalogType"], json!("permission"));
    }

    #[test]
    fn live_event_uses_projection_payload() {
        let payload = json!({"revision": 2, "capabilitySet": {"revision": 2, "capabilities": []}});
        let event = to_event("s1", 7, &payload).unwrap();
        assert_eq!(event["type"], json!("runtime.capability.updated"));
        assert_eq!(event["sequence"], json!(7));
        assert_eq!(event["payload"]["capabilitySet"]["revision"], json!(2));
    }
}
