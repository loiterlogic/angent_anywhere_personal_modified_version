//! Session goal control (`/api/v2/sessions/{id}/goal`).
//!
//! Mirrors the Python `GoalService` / `GoalRepository` control path: the
//! Connector owns live goal state via `session.goal.get/execute/operation`;
//! the Server keeps operation receipts (idempotency + conflict detection) and
//! a fallback snapshot in `session_goal_state`. Goal history rows, timeline
//! markers, the event outbox and attachment validation are not migrated yet.

use crate::error::ApiError;
use crate::models::SessionView;
use crate::state::AppState;
use serde_json::{json, Value};
use sqlx::{PgPool, Row};

const GOAL_ACTIONS: [&str; 5] = ["set", "edit", "pause", "resume", "clear"];

fn scope_for(session: &SessionView) -> Value {
    json!({
        "sessionId": session.id,
        "runtime": session.runtime,
        "runtimeId": session.runtime_id,
        "externalSessionId": session.external_session_id,
        "controlAllowed": !session.archived,
    })
}

fn encode(value: &Value) -> String {
    aa_contract::canonical_json(value)
        .unwrap_or_else(|_| serde_json::to_string(value).unwrap_or_default())
}

pub fn request_fingerprint(request: &Value) -> String {
    crate::repo::auth::sha256_hex(encode(request).as_bytes())
}

fn conflict(code: &str, message: &str) -> ApiError {
    ApiError::coded(axum::http::StatusCode::CONFLICT, code, message)
}

async fn owned_session(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
) -> Result<SessionView, ApiError> {
    crate::repo::sessions::get_session(pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))
}

/// Stored fallback snapshot with private `_`-prefixed keys stripped.
async fn stored_state(pool: &PgPool, session_id: &str) -> Result<Option<Value>, ApiError> {
    let row = sqlx::query("SELECT payload, revision FROM session_goal_state WHERE session_id = $1")
        .bind(session_id)
        .fetch_optional(pool)
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let raw: String = row.get("payload");
    let revision: i64 = row.get("revision");
    let mut value = serde_json::from_str::<Value>(&raw).unwrap_or_else(|_| json!({}));
    if let Value::Object(map) = &mut value {
        map.retain(|key, _| !key.starts_with('_'));
        map.insert("freshness".into(), json!("stale"));
        map.insert("revision".into(), json!(revision));
        if let Some(capabilities) = map.get_mut("capabilities").and_then(Value::as_object_mut) {
            capabilities.insert("actions".into(), json!([]));
        }
    }
    Ok(Some(value))
}

async fn pending_operation(pool: &PgPool, session_id: &str) -> Result<Option<String>, ApiError> {
    let id: Option<String> = sqlx::query_scalar(
        "SELECT operation_id FROM goal_operations \
         WHERE session_id = $1 AND state IN ('reserved','dispatched','unknown') \
         ORDER BY created_at ASC LIMIT 1",
    )
    .bind(session_id)
    .fetch_optional(pool)
    .await?;
    Ok(id)
}

fn with_scope(mut state: Value, session: &SessionView) -> Value {
    if let Some(map) = state.as_object_mut() {
        map.insert("sessionId".into(), json!(session.id));
        map.insert("runtime".into(), json!(session.runtime));
        map.insert("runtimeId".into(), json!(session.runtime_id));
    }
    state
}

/// GET /sessions/{id}/goal
pub async fn read(state: &AppState, user_id: &str, session_id: &str) -> Result<Value, ApiError> {
    let session = owned_session(&state.pool, user_id, session_id).await?;
    let live = if state.connectors.is_online(&session.connector_id).await {
        state
            .connectors
            .send_request(
                &session.connector_id,
                "session.goal.get",
                scope_for(&session),
                std::time::Duration::from_secs(10),
            )
            .await
            .ok()
    } else {
        None
    };
    let mut value = match live {
        Some(raw) => {
            let value = with_scope(raw, &session);
            let observed_goal = value.get("goal").is_some_and(|goal| !goal.is_null());
            let observed_outcome = value
                .get("lastOutcome")
                .is_some_and(|outcome| !outcome.is_null());
            if observed_goal || observed_outcome {
                save_state_snapshot(&state.pool, &session, &value).await?
            } else {
                let mut value = value;
                if let Some(map) = value.as_object_mut() {
                    map.insert("revision".into(), json!(0));
                }
                value
            }
        }
        None => {
            let stored = stored_state(&state.pool, session_id).await?;
            let mut fallback = stored.clone().unwrap_or_else(|| json!({}));
            if let Some(map) = fallback.as_object_mut() {
                map.insert(
                    "freshness".into(),
                    json!(if stored.is_some() { "stale" } else { "unknown" }),
                );
                map.insert(
                    "capabilities".into(),
                    json!({
                        "supported": stored.is_some(),
                        "actions": [],
                        "reason": "goal_state_unavailable",
                    }),
                );
            }
            with_scope(fallback, &session)
        }
    };
    let pending = pending_operation(&state.pool, session_id).await?;
    if let Some(map) = value.as_object_mut() {
        map.insert("pendingOperationId".into(), json!(pending));
        if pending.is_some() || session.archived {
            if let Some(capabilities) = map.get_mut("capabilities").and_then(Value::as_object_mut) {
                capabilities.insert("actions".into(), json!([]));
            }
        }
    }
    Ok(value)
}

/// Persist a compact snapshot of live goal state (no goal history/markers).
async fn save_state_snapshot(
    pool: &PgPool,
    session: &SessionView,
    incoming: &Value,
) -> Result<Value, ApiError> {
    let mut tx = pool.begin().await?;
    let row = sqlx::query(
        "SELECT revision, binding_generation, source_epoch, source_revision, payload \
         FROM session_goal_state WHERE session_id = $1 FOR UPDATE",
    )
    .bind(&session.id)
    .fetch_optional(&mut *tx)
    .await?;
    let old: Option<Value> = row
        .as_ref()
        .and_then(|row| row.get::<String, _>("payload").parse::<Value>().ok());
    let previous_revision = row
        .as_ref()
        .map(|row| row.get::<i64, _>("revision"))
        .unwrap_or(0);
    let semantic = |value: &Value| {
        json!({
            "goal": value.get("goal").cloned().unwrap_or(Value::Null),
            "lastOutcome": value.get("lastOutcome").cloned().unwrap_or(Value::Null),
            "sourceEpoch": value.get("sourceEpoch").cloned().unwrap_or(json!("")),
            "sourceRevision": value.get("sourceRevision").cloned().unwrap_or(json!(0)),
        })
    };
    let mut updated = incoming.clone();
    let changed = old
        .as_ref()
        .is_none_or(|old| semantic(old) != semantic(&updated));
    let revision = previous_revision + i64::from(changed);
    if let Some(map) = updated.as_object_mut() {
        map.insert("revision".into(), json!(revision));
        let binding = json!([
            session.connector_id,
            session.runtime_id,
            session.external_session_id
        ]);
        map.insert("_binding".into(), binding);
    }
    let now = crate::time::utc_now();
    let source_epoch = updated
        .get("sourceEpoch")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let source_revision = updated
        .get("sourceRevision")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let binding_generation = updated
        .get("bindingGeneration")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let payload = encode(&updated);
    let current_goal_id = updated
        .get("goal")
        .and_then(|goal| goal.get("id"))
        .and_then(Value::as_str);
    let last_outcome_id = updated
        .get("lastOutcome")
        .and_then(|goal| goal.get("id"))
        .and_then(Value::as_str);
    // Outer-key constraints require goal history rows for referenced IDs.
    for goal in ["goal", "lastOutcome"]
        .iter()
        .filter_map(|key| updated.get(*key).filter(|value| !value.is_null()).cloned())
    {
        let goal_id = goal.get("id").and_then(Value::as_str).unwrap_or_default();
        let status = goal
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("active");
        let ended = if ["complete", "failed", "cleared", "replaced"].contains(&status) {
            goal.get("endedAt")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| Some(now.clone()))
        } else {
            None
        };
        sqlx::query(
            "INSERT INTO session_goals (session_id, goal_id, status, source_revision, payload, \
             created_at, updated_at, ended_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT (session_id, goal_id) DO UPDATE SET status = EXCLUDED.status, \
             source_revision = EXCLUDED.source_revision, payload = EXCLUDED.payload, \
             updated_at = EXCLUDED.updated_at, ended_at = EXCLUDED.ended_at",
        )
        .bind(&session.id)
        .bind(goal_id)
        .bind(status)
        .bind(source_revision)
        .bind(encode(&goal))
        .bind(now.clone())
        .bind(&now)
        .bind(ended.as_deref())
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "INSERT INTO session_goal_state (session_id, current_goal_id, last_outcome_goal_id, \
         revision, binding_generation, source_epoch, source_revision, payload, observed_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9) \
         ON CONFLICT (session_id) DO UPDATE SET current_goal_id = EXCLUDED.current_goal_id, \
         last_outcome_goal_id = EXCLUDED.last_outcome_goal_id, revision = EXCLUDED.revision, \
         binding_generation = EXCLUDED.binding_generation, source_epoch = EXCLUDED.source_epoch, \
         source_revision = EXCLUDED.source_revision, payload = EXCLUDED.payload, \
         observed_at = EXCLUDED.observed_at, updated_at = EXCLUDED.updated_at",
    )
    .bind(&session.id)
    .bind(current_goal_id)
    .bind(last_outcome_id)
    .bind(revision)
    .bind(binding_generation)
    .bind(&source_epoch)
    .bind(source_revision)
    .bind(&payload)
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut result = updated;
    if let Some(map) = result.as_object_mut() {
        map.retain(|key, _| !key.starts_with('_'));
    }
    Ok(result)
}

async fn save_operation_receipt(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    session_id: &str,
    result: &Value,
) -> Result<(), ApiError> {
    let outcome = result
        .get("outcome")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let state = match outcome {
        "applied" => "confirmed",
        "rejected" => "rejected",
        _ => "unknown",
    };
    let operation_id = result
        .get("operationId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let now = crate::time::utc_now();
    sqlx::query(
        "UPDATE goal_operations SET state = $3, result_payload = $4, updated_at = $5, \
         finished_at = CASE WHEN $3 IN ('confirmed','rejected') THEN $5 ELSE finished_at END \
         WHERE session_id = $1 AND operation_id = $2 AND state NOT IN ('confirmed','rejected')",
    )
    .bind(session_id)
    .bind(operation_id)
    .bind(state)
    .bind(encode(result))
    .bind(&now)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn save_operation_result(
    pool: &PgPool,
    session_id: &str,
    result: &Value,
) -> Result<(), ApiError> {
    let mut tx = pool.begin().await?;
    save_operation_receipt(&mut tx, session_id, result).await?;
    tx.commit().await?;
    Ok(())
}

/// Prepare the canonical request payload used for the idempotency fingerprint.
pub fn prepare_request(payload: &Value) -> Result<Value, ApiError> {
    let map = payload
        .as_object()
        .ok_or_else(|| ApiError::unprocessable("goal request must be an object"))?;
    let operation_id = map
        .get("operationId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty() && value.chars().count() <= 160)
        .ok_or_else(|| ApiError::unprocessable("operationId must be 1-160 characters"))?;
    let expected_revision = map
        .get("expectedRevision")
        .and_then(Value::as_i64)
        .filter(|value| *value >= 0)
        .ok_or_else(|| {
            ApiError::unprocessable("expectedRevision must be a non-negative integer")
        })?;
    let action = map
        .get("action")
        .and_then(Value::as_str)
        .filter(|value| GOAL_ACTIONS.contains(value))
        .ok_or_else(|| {
            ApiError::unprocessable("action must be set, edit, pause, resume or clear")
        })?;
    let objective = map
        .get("objective")
        .and_then(Value::as_str)
        .map(str::to_string);
    let attachments = map
        .get("attachments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut request = serde_json::Map::new();
    request.insert("operationId".into(), json!(operation_id));
    request.insert("expectedRevision".into(), json!(expected_revision));
    request.insert("action".into(), json!(action));
    if matches!(action, "set" | "edit") {
        let trimmed = objective.as_deref().unwrap_or("").trim();
        if trimmed.is_empty() {
            return Err(ApiError::unprocessable("goal objective is required"));
        }
        if trimmed.chars().count() > 2_097_152 {
            return Err(ApiError::unprocessable("goal objective is too long"));
        }
        request.insert("objective".into(), json!(trimmed));
    } else if objective.is_some() || !attachments.is_empty() {
        return Err(ApiError::unprocessable(
            "this goal action does not accept an objective or attachments",
        ));
    }
    if !attachments.is_empty() {
        return Err(ApiError::unprocessable(
            "goal attachments are not supported by the Rust server yet",
        ));
    }
    Ok(Value::Object(request))
}

/// POST /sessions/{id}/goal
pub async fn execute(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    payload: &Value,
) -> Result<Value, ApiError> {
    let session = owned_session(&state.pool, user_id, session_id).await?;
    let request = prepare_request(payload)?;
    let operation_id = request
        .get("operationId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let fingerprint = request_fingerprint(&request);

    // Replay an existing operation (same ID + same request).
    if let Some(row) = sqlx::query(
        "SELECT fingerprint, result_payload FROM goal_operations \
         WHERE session_id = $1 AND operation_id = $2",
    )
    .bind(session_id)
    .bind(&operation_id)
    .fetch_optional(&state.pool)
    .await?
    {
        let stored_fingerprint: String = row.get("fingerprint");
        if stored_fingerprint != fingerprint {
            return Err(conflict(
                "goal_operation_identity_conflict",
                "operationId was already used with a different request",
            ));
        }
        let result: Option<String> = row.get("result_payload");
        return Ok(result
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or_else(|| {
                json!({
                    "operationId": operation_id,
                    "ok": false,
                    "outcome": "unknown",
                    "code": "goal_outcome_unknown",
                })
            }));
    }
    if session.archived {
        return Err(conflict(
            "goal_control_not_allowed",
            "goal control is not allowed on an archived session",
        ));
    }

    // Reserve the operation under the session row lock.
    let mut tx = state.pool.begin().await?;
    let bound = sqlx::query(
        "SELECT connector_id, runtime_id, runtime, external_session_id, archived \
         FROM sessions WHERE id = $1 FOR UPDATE",
    )
    .bind(session_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ApiError::not_found("session not found"))?;
    let archived: i32 = bound.get("archived");
    if archived != 0 {
        return Err(conflict(
            "goal_control_not_allowed",
            "goal control is not allowed on an archived session",
        ));
    }
    let bound_connector: String = bound.get("connector_id");
    let bound_runtime_id: String = bound.get("runtime_id");
    let bound_runtime: String = bound.get("runtime");
    let bound_external: Option<String> = bound.get("external_session_id");
    if bound_connector != session.connector_id
        || bound_runtime_id != session.runtime_id
        || bound_runtime != session.runtime
        || bound_external != session.external_session_id
    {
        return Err(conflict("goal_binding_changed", "session binding changed"));
    }
    let existing = sqlx::query(
        "SELECT operation_id, fingerprint, result_payload FROM goal_operations \
         WHERE session_id = $1 AND operation_id = $2",
    )
    .bind(session_id)
    .bind(&operation_id)
    .fetch_optional(&mut *tx)
    .await?;
    if existing.is_some() {
        drop(tx);
        // Another request created it concurrently: replay/conflict again.
        return Box::pin(execute(state, user_id, session_id, payload)).await;
    }
    let state_row = sqlx::query(
        "SELECT revision, binding_generation FROM session_goal_state WHERE session_id = $1",
    )
    .bind(session_id)
    .fetch_optional(&mut *tx)
    .await?;
    let current_revision = state_row
        .as_ref()
        .map(|row| row.get::<i64, _>("revision"))
        .unwrap_or(0);
    let binding_generation = state_row
        .as_ref()
        .map(|row| row.get::<i64, _>("binding_generation"))
        .unwrap_or(0);
    let expected_revision = request
        .get("expectedRevision")
        .and_then(Value::as_i64)
        .unwrap_or(-1);
    if expected_revision != current_revision {
        return Err(conflict(
            "goal_revision_conflict",
            "goal state revision changed; reload and retry",
        ));
    }
    let pending: Option<String> = sqlx::query_scalar(
        "SELECT operation_id FROM goal_operations WHERE session_id = $1 \
         AND state IN ('reserved','dispatched','unknown') LIMIT 1",
    )
    .bind(session_id)
    .fetch_optional(&mut *tx)
    .await?;
    if pending.is_some() {
        return Err(conflict(
            "goal_operation_pending",
            "another goal operation is still pending",
        ));
    }
    let now = crate::time::utc_now();
    sqlx::query(
        "INSERT INTO goal_operations (session_id, operation_id, fingerprint, action, \
         expected_revision, binding_generation, state, request_payload, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, 'reserved', $7, $8, $8)",
    )
    .bind(session_id)
    .bind(&operation_id)
    .bind(&fingerprint)
    .bind(request["action"].as_str().unwrap_or("set"))
    .bind(expected_revision)
    .bind(binding_generation)
    .bind(encode(&request))
    .bind(&now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    // Ensure a known state exists before dispatching.
    let stored = stored_state(&state.pool, session_id).await?;
    let state_for_native = match stored {
        Some(value) => value,
        None => {
            let observed = read(state, user_id, session_id).await?;
            let fresh = observed.get("freshness").and_then(Value::as_str) == Some("fresh");
            if !fresh {
                let result = json!({
                    "operationId": operation_id,
                    "ok": false,
                    "outcome": "rejected",
                    "code": "goal_state_unavailable",
                });
                save_operation_result(&state.pool, session_id, &result).await?;
                return Ok(result);
            }
            save_state_snapshot(&state.pool, &session, &observed).await?
        }
    };
    let mut native = request.clone();
    if let Some(map) = native.as_object_mut() {
        map.insert(
            "sourceEpoch".into(),
            state_for_native
                .get("sourceEpoch")
                .cloned()
                .unwrap_or(json!("")),
        );
        map.insert(
            "sourceRevision".into(),
            state_for_native
                .get("sourceRevision")
                .cloned()
                .unwrap_or(json!(0)),
        );
    }
    sqlx::query(
        "UPDATE goal_operations SET state = 'dispatched', updated_at = $3 \
         WHERE session_id = $1 AND operation_id = $2 AND state = 'reserved'",
    )
    .bind(session_id)
    .bind(&operation_id)
    .bind(crate::time::utc_now())
    .execute(&state.pool)
    .await?;

    let mut execute_params = match scope_for(&session) {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    execute_params.insert("request".into(), native);
    let dispatched = state
        .connectors
        .send_request(
            &session.connector_id,
            "session.goal.execute",
            Value::Object(execute_params),
            std::time::Duration::from_secs(30),
        )
        .await;
    // Connector protocol: {scope fields..., request}; flatten scope fields.
    let result = match dispatched {
        Ok(mut raw) => {
            if raw.get("operationId").and_then(Value::as_str) != Some(operation_id.as_str()) {
                json!({
                    "operationId": operation_id,
                    "ok": false,
                    "outcome": "unknown",
                    "code": "goal_outcome_unknown",
                })
            } else {
                if raw.get("outcome").is_none() {
                    raw["outcome"] = json!("unknown");
                }
                raw
            }
        }
        Err(_) => json!({
            "operationId": operation_id,
            "ok": false,
            "outcome": "unknown",
            "code": "goal_outcome_unknown",
        }),
    };
    // Persist state if returned.
    if let Some(goal_state) = result
        .get("state")
        .cloned()
        .filter(|value| !value.is_null())
    {
        if let Ok(saved) = save_state_snapshot(&state.pool, &session, &goal_state).await {
            let mut result = result.clone();
            if let Some(map) = result.as_object_mut() {
                map.insert("state".into(), saved);
            }
            let mut tx = state.pool.begin().await?;
            save_operation_receipt(&mut tx, session_id, &result).await?;
            tx.commit().await?;
            return Ok(result);
        }
    }
    save_operation_result(&state.pool, session_id, &result).await?;
    Ok(result)
}

/// GET /sessions/{id}/goal/operations/{operation_id}
pub async fn operation(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    operation_id: &str,
) -> Result<Option<Value>, ApiError> {
    let session = owned_session(&state.pool, user_id, session_id).await?;
    let row = sqlx::query(
        "SELECT result_payload FROM goal_operations \
         WHERE session_id = $1 AND operation_id = $2",
    )
    .bind(session_id)
    .bind(operation_id)
    .fetch_optional(&state.pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let saved: Value = row
        .get::<Option<String>, _>("result_payload")
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or_else(|| {
            json!({
                "operationId": operation_id,
                "ok": false,
                "outcome": "unknown",
                "code": "goal_outcome_unknown",
            })
        });
    let outcome = saved
        .get("outcome")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if !matches!(outcome, "pending" | "unknown") {
        return Ok(Some(saved));
    }
    if !state.connectors.is_online(&session.connector_id).await {
        return Ok(Some(saved));
    }
    let mut params = scope_for(&session);
    if let Some(map) = params.as_object_mut() {
        map.insert("operationId".into(), json!(operation_id));
    }
    let fetched = state
        .connectors
        .send_request(
            &session.connector_id,
            "session.goal.operation",
            params,
            std::time::Duration::from_secs(10),
        )
        .await;
    let Ok(raw) = fetched else {
        return Ok(Some(saved));
    };
    let Some(operation) = raw
        .get("operation")
        .cloned()
        .filter(|value| !value.is_null())
    else {
        return Ok(Some(saved));
    };
    if operation.get("operationId").and_then(Value::as_str) != Some(operation_id) {
        return Ok(Some(saved));
    }
    let mut result = operation;
    if let Some(goal_state) = result
        .get("state")
        .cloned()
        .filter(|value| !value.is_null())
    {
        if let Ok(saved_state) = save_state_snapshot(&state.pool, &session, &goal_state).await {
            if let Some(map) = result.as_object_mut() {
                map.insert("state".into(), saved_state);
            }
        }
    }
    let mut tx = state.pool.begin().await?;
    save_operation_receipt(&mut tx, session_id, &result).await?;
    tx.commit().await?;
    Ok(Some(result))
}
