//! Session runtime state, catalogs and selection updates.
//!
//! Mirrors Python `read_runtime_state_live`, `session.modelCatalog` /
//! `session.permissionCatalog` and `SessionRunService.update_session_selections`:
//! the runtime owns live session state via `session.state`,
//! `runtime.modelCatalog`, `runtime.permissionCatalog` and
//! `session.selections.update`; the Server authenticates, validates the
//! runtime instance is running and returns the merged view.

use crate::error::ApiError;
use crate::models::SessionView;
use crate::repo::capabilities::require_session_capability;
use crate::state::AppState;
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::time::Duration;

const RUNTIME_TIMEOUT: Duration = Duration::from_secs(10);
const CATALOG_TIMEOUT: Duration = Duration::from_secs(30);
const SELECTION_TIMEOUT: Duration = Duration::from_secs(30);

fn conflict(message: &str) -> ApiError {
    ApiError::coded(StatusCode::CONFLICT, "session_conflict", message)
}

fn upstream(message: &str) -> ApiError {
    ApiError::coded(
        StatusCode::BAD_GATEWAY,
        "session_run_upstream_error",
        message,
    )
}

/// Session-scoped RPC params (`sessionId`, `runtime`, `runtimeId`, optional
/// `externalSessionId`).
pub fn session_scope(session: &SessionView) -> serde_json::Map<String, Value> {
    let mut params = serde_json::Map::new();
    params.insert("sessionId".into(), json!(session.id));
    params.insert("runtime".into(), json!(session.runtime));
    params.insert("runtimeId".into(), json!(session.runtime_id));
    if let Some(external) = session.external_session_id.as_deref() {
        params.insert("externalSessionId".into(), json!(external));
    }
    params
}

/// DB-derived runtime state, used when the live runtime is unavailable.
pub async fn state_from_session(
    pool: &sqlx::PgPool,
    session: &SessionView,
) -> Result<Value, ApiError> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT created_at, updated_at FROM sessions WHERE id = $1")
            .bind(&session.id)
            .fetch_optional(pool)
            .await?;
    let run_id: Option<String> =
        sqlx::query_scalar("SELECT run_id FROM session_active_runs WHERE session_id = $1")
            .bind(&session.id)
            .fetch_optional(pool)
            .await?
            .flatten();
    let now = crate::time::utc_now();
    let (created_at, updated_at) = row.unwrap_or((now.clone(), now));
    Ok(json!({
        "sessionId": session.id,
        "runtime": session.runtime,
        "runtimeId": session.runtime_id,
        "runtimeType": session.runtime_type.clone().unwrap_or_else(|| session.runtime.clone()),
        "externalSessionId": session.external_session_id,
        "status": session.status,
        "runId": run_id,
        "selections": {},
        "statusReason": Value::Null,
        "error": Value::Null,
        "metadata": {},
        "updatedSeq": session.updated_seq,
        "createdAt": created_at,
        "updatedAt": updated_at,
    }))
}

/// Build the runtime state from a `session.state` result, checking that the
/// runtime did not change the session binding.
fn state_from_rpc(session: &SessionView, raw: &Value) -> Result<Value, ApiError> {
    let Some(map) = raw.as_object() else {
        return Err(upstream("runtime state must be an object"));
    };
    for (field, expected) in [
        ("sessionId", session.id.as_str()),
        ("runtime", session.runtime.as_str()),
        ("runtimeId", session.runtime_id.as_str()),
    ] {
        if let Some(returned) = map.get(field).and_then(Value::as_str) {
            if returned != expected {
                return Err(upstream(&format!(
                    "connector returned {field} that does not match the session binding"
                )));
            }
        }
    }
    let now = crate::time::utc_now();
    let status = map
        .get("status")
        .and_then(Value::as_str)
        .filter(|value| {
            [
                "idle",
                "waiting",
                "pending",
                "running",
                "stopping",
                "waiting_approval",
                "error",
                "blocked",
            ]
            .contains(value)
        })
        .unwrap_or("idle");
    let selections = map
        .get("selections")
        .filter(|value| value.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    Ok(json!({
        "sessionId": session.id,
        "runtime": session.runtime,
        "runtimeId": session.runtime_id,
        "runtimeType": session.runtime_type.clone().unwrap_or_else(|| session.runtime.clone()),
        "externalSessionId": map
            .get("externalSessionId")
            .and_then(Value::as_str)
            .or(session.external_session_id.as_deref()),
        "status": status,
        "runId": map.get("runId").and_then(Value::as_str),
        "selections": selections,
        "statusReason": map.get("statusReason").cloned().unwrap_or(Value::Null),
        "error": map.get("error").filter(|value| value.is_object()).cloned().unwrap_or(Value::Null),
        "metadata": map.get("metadata").filter(|value| value.is_object()).cloned().unwrap_or_else(|| json!({})),
        "updatedSeq": session.updated_seq,
        "createdAt": now,
        "updatedAt": now,
    }))
}

async fn update_session_status(
    state: &AppState,
    session: &SessionView,
    status: &str,
) -> Result<SessionView, ApiError> {
    sqlx::query("UPDATE sessions SET status = $2 WHERE id = $1")
        .bind(&session.id)
        .bind(status)
        .execute(&state.pool)
        .await?;
    Ok(session.clone())
}

/// Read the live runtime state when the Connector is online; otherwise fall
/// back to the persisted session status.
pub async fn read_live(
    state: &AppState,
    user_id: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    let session = crate::repo::sessions::get_session(&state.pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    if state.connectors.is_online(&session.connector_id).await {
        // An active runtime bound to this session must be running before
        // `session.state` can answer; a restarted Connector has no records
        // for imported sessions until the runtime is (re)started.
        if ensure_session_runtime_running(state, user_id, &session)
            .await
            .is_err()
        {
            return state_from_session(&state.pool, &session).await;
        }
        let params = Value::Object(session_scope(&session));
        if let Ok(result) = state
            .connectors
            .send_request(
                &session.connector_id,
                "session.state",
                params,
                RUNTIME_TIMEOUT,
            )
            .await
        {
            if let Some(raw) = result.get("state").filter(|value| value.is_object()) {
                let view = state_from_rpc(&session, raw)?;
                let status = view
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("idle")
                    .to_string();
                let mut session = update_session_status(state, &session, &status).await?;
                session.updated_seq =
                    crate::repo::sessions::get_session_seq(&state.pool, session_id)
                        .await?
                        .unwrap_or(session.updated_seq);
                let mut view = view;
                let stored_run: Option<String> = sqlx::query_scalar(
                    "SELECT run_id FROM session_active_runs WHERE session_id = $1",
                )
                .bind(&session.id)
                .fetch_optional(&state.pool)
                .await?
                .flatten();
                if let Some(map) = view.as_object_mut() {
                    map.insert("updatedSeq".into(), json!(session.updated_seq));
                    if map
                        .get("runId")
                        .map(|value| value.is_null())
                        .unwrap_or(true)
                    {
                        map.insert("runId".into(), json!(stored_run));
                    }
                }
                return Ok(view);
            }
        }
    }
    state_from_session(&state.pool, &session).await
}

/// Reconcile persisted `sessions.status` for sessions that look busy: ask the
/// Connector for the live `session.state` and write back a terminal status
/// when the runtime no longer reports an active one. A Connector turn can
/// finish while its `session.state.updated` / `session.turnEnded`
/// notifications never reach the Server (network drop, Connector restart),
/// leaving the dashboard stuck on "running" until someone opens the session.
pub async fn reconcile_active_statuses(
    state: &AppState,
    user_id: &str,
    sessions: &mut [SessionView],
) {
    for session in sessions.iter_mut() {
        if !matches!(
            session.status.as_str(),
            "running" | "waiting" | "pending" | "waiting_approval" | "stopping"
        ) {
            continue;
        }
        if !state.connectors.is_online(&session.connector_id).await {
            continue;
        }
        let params = Value::Object(session_scope(session));
        let Ok(result) = state
            .connectors
            .send_request(
                &session.connector_id,
                "session.state",
                params,
                RUNTIME_TIMEOUT,
            )
            .await
        else {
            continue;
        };
        let Some(live) = result.get("state").filter(|value| value.is_object()) else {
            continue;
        };
        let status = live.get("status").and_then(Value::as_str).unwrap_or("idle");
        if is_active_status(status) {
            continue;
        }
        if update_session_status(state, session, status).await.is_ok() {
            session.status = status.to_string();
            state.publish(crate::hub::HubEvent::SessionCommitted {
                user_id: user_id.to_string(),
                session_id: session.id.clone(),
                seq: session.updated_seq,
                item_ids: Vec::new(),
            });
        }
    }
}

fn is_active_status(status: &str) -> bool {
    matches!(
        status,
        "running" | "waiting" | "pending" | "waiting_approval" | "stopping"
    )
}

/// `GET /api/v2/sessions/{id}/runtime/state`
pub async fn runtime_state(
    state: &AppState,
    user_id: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    Ok(json!({
        "state": read_live(state, user_id, session_id).await?,
        "serverTime": crate::time::utc_now(),
    }))
}

/// Snapshot runtime state without any Connector RPC (persisted status only).
pub async fn snapshot_state(
    state: &AppState,
    user_id: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    let session = crate::repo::sessions::get_session(&state.pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    state_from_session(&state.pool, &session).await
}

/// Read the live runtime capability set (`session.capabilities`).
pub async fn capabilities(
    state: &AppState,
    user_id: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    let session = crate::repo::sessions::get_session(&state.pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    if !state.connectors.is_online(&session.connector_id).await {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "connector_offline",
            "connector is offline",
        ));
    }
    let params = Value::Object(session_scope(&session));
    let result = state
        .connectors
        .send_request(
            &session.connector_id,
            "session.capabilities",
            params,
            RUNTIME_TIMEOUT,
        )
        .await
        .map_err(capability_error)?;
    let mut capability_set = result
        .get("capabilitySet")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(|| {
            ApiError::coded(
                StatusCode::BAD_GATEWAY,
                "invalid_capability_set",
                "connector did not return a capability set",
            )
        })?;
    synthesize_session_capabilities(
        &session.runtime,
        &session.runtime_id,
        &session.connector_id,
        &session.id,
        session.archived,
        &mut capability_set,
    );
    Ok(json!({
        "connectorId": session.connector_id,
        "capabilitySet": capability_set,
        "serverTime": crate::time::utc_now(),
    }))
}

/// The Server owns the message queue, so `session.queue` is derived from the
/// runtime's `session.send_message` capability instead of being reported by
/// the Connector. See `docs/api/session-message-queue.md`.
pub(crate) fn synthesize_session_capabilities(
    runtime: &str,
    runtime_id: &str,
    connector_id: &str,
    session_id: &str,
    archived: bool,
    capability_set: &mut Value,
) {
    let Some(object) = capability_set.as_object_mut() else {
        return;
    };
    let capabilities = object.entry("capabilities").or_insert_with(|| json!([]));
    if !capabilities.is_array() {
        *capabilities = json!([]);
    }
    let send_supported = capabilities.as_array().is_some_and(|items| {
        items.iter().any(|capability| {
            capability.get("capabilityId").and_then(Value::as_str) == Some("session.send_message")
                && capability.get("supported").and_then(Value::as_bool) == Some(true)
        })
    });
    let available = send_supported && !archived;
    let unavailable_reason = if !send_supported {
        Some("runtime_unsupported")
    } else if archived {
        Some("session_archived")
    } else {
        None
    };
    let list = capabilities
        .as_array_mut()
        .expect("capabilities is an array");
    list.retain(|capability| {
        capability.get("capabilityId").and_then(Value::as_str) != Some("session.queue")
    });
    let mut queue = json!({
        "capabilityId": "session.queue",
        "version": "1",
        "scope": "session",
        "runtime": runtime,
        "runtimeId": runtime_id,
        "connectorId": connector_id,
        "sessionId": session_id,
        "supported": send_supported,
        "available": available,
        "allowed": true,
        "metadata": {"maxItems": crate::repo::queue::MAX_ITEMS},
    });
    if let Some(reason) = unavailable_reason {
        queue["unavailableReason"] = json!(reason);
    }
    list.push(queue);
}

fn capability_error(error: crate::repo::connector_rpc::ConnectorRpcError) -> ApiError {
    use crate::repo::connector_rpc::ConnectorRpcError;
    match error {
        ConnectorRpcError::Offline | ConnectorRpcError::OfflineReason(_) => ApiError::coded(
            StatusCode::CONFLICT,
            "connector_offline",
            "connector is offline",
        ),
        ConnectorRpcError::Timeout => ApiError::coded(
            StatusCode::GATEWAY_TIMEOUT,
            "runtime_capabilities_timeout",
            "connector session capabilities request timed out",
        ),
        ConnectorRpcError::Remote { code, message } => {
            ApiError::coded(StatusCode::BAD_GATEWAY, &code, &message)
        }
        ConnectorRpcError::Duplicate => ApiError::coded(
            StatusCode::BAD_GATEWAY,
            "connector_error",
            "connector is already connected",
        ),
    }
}

/// Make sure a runtime instance is active and running when the session is
/// bound to a named instance (`runtimeId != runtime`). Mirrors
/// `DeviceRuntimeService.ensure_session_routable`.
pub async fn ensure_runtime_running(
    state: &AppState,
    user_id: &str,
    connector_id: &str,
    runtime: &str,
    runtime_id: &str,
) -> Result<(), ApiError> {
    if runtime_id == runtime {
        return Ok(());
    }
    let instance =
        crate::repo::runtime_types::get_runtime(&state.pool, user_id, connector_id, runtime_id)
            .await
            .map_err(|error| {
                if error.status == StatusCode::NOT_FOUND {
                    ApiError::coded(
                        StatusCode::NOT_FOUND,
                        "runtime_not_found",
                        "runtime not found",
                    )
                } else {
                    error
                }
            })?;
    if instance.get("runtimeType").and_then(Value::as_str) != Some(runtime) {
        return Err(ApiError::conflict("runtime instance type mismatch"));
    }
    crate::routes::runtime_control::ensure_active_running(state, user_id, connector_id, runtime_id)
        .await?;
    Ok(())
}

/// Convenience wrapper for session-scoped callers.
pub async fn ensure_session_runtime_running(
    state: &AppState,
    user_id: &str,
    session: &SessionView,
) -> Result<(), ApiError> {
    ensure_runtime_running(
        state,
        user_id,
        &session.connector_id,
        &session.runtime,
        &session.runtime_id,
    )
    .await
}

// ---------------------------------------------------------------------------
// Runtime catalogs
// ---------------------------------------------------------------------------

async fn catalog(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    method: &str,
) -> Result<Value, ApiError> {
    let session = crate::repo::sessions::get_session(&state.pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    ensure_session_runtime_running(state, user_id, &session).await?;
    if !state.connectors.is_online(&session.connector_id).await {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "connector_offline",
            "connector is offline",
        ));
    }
    let mut params = session_scope(&session);
    params.insert("limit".into(), json!(200));
    let result = state
        .connectors
        .send_request(
            &session.connector_id,
            method,
            Value::Object(params),
            CATALOG_TIMEOUT,
        )
        .await
        .map_err(|error| match error {
            crate::repo::connector_rpc::ConnectorRpcError::Offline => {
                conflict("connector is offline")
            }
            crate::repo::connector_rpc::ConnectorRpcError::Remote { code, message } => {
                ApiError::coded(StatusCode::BAD_GATEWAY, &code, &message)
            }
            other => upstream(&other.to_string()),
        })?;
    let catalog = result
        .get("catalog")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(|| {
            ApiError::coded(
                StatusCode::BAD_GATEWAY,
                "invalid_runtime_catalog",
                "connector returned an invalid runtime response",
            )
        })?;
    Ok(json!({
        "catalog": catalog,
        "serverTime": crate::time::utc_now(),
    }))
}

/// `GET /api/v2/sessions/{id}/runtime/catalogs/model`
pub async fn model_catalog(
    state: &AppState,
    user_id: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    catalog(state, user_id, session_id, "runtime.modelCatalog").await
}

/// `GET /api/v2/sessions/{id}/runtime/catalogs/permission`
pub async fn permission_catalog(
    state: &AppState,
    user_id: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    catalog(state, user_id, session_id, "runtime.permissionCatalog").await
}

// ---------------------------------------------------------------------------
// Selections
// ---------------------------------------------------------------------------

/// Validate and normalize a `{selections: {...}}` patch.
pub fn validate_selections(payload: &Value) -> Result<Value, ApiError> {
    let Some(map) = payload.as_object() else {
        return Err(ApiError::unprocessable("payload must be an object"));
    };
    if map.keys().any(|key| key != "selections") {
        return Err(ApiError::unprocessable("payload contains unknown fields"));
    }
    let Some(selections) = map.get("selections").and_then(Value::as_object) else {
        return Err(ApiError::unprocessable(
            "selections must be an object with at least one entry",
        ));
    };
    if selections.is_empty() || selections.len() > 32 {
        return Err(ApiError::unprocessable(
            "selections must contain 1 to 32 entries",
        ));
    }
    for (key, value) in selections {
        if key.is_empty() || key.chars().count() > 64 {
            return Err(ApiError::unprocessable("selection key is invalid"));
        }
        if !value.is_null() && value.as_str().is_none() {
            return Err(ApiError::unprocessable(
                "selection value must be a string or null",
            ));
        }
    }
    Ok(Value::Object(selections.clone()))
}

/// `PATCH /api/v2/sessions/{id}/runtime/selections`
pub async fn update_selections(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    selections: &Value,
) -> Result<Value, ApiError> {
    let session = crate::repo::sessions::get_session(&state.pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    if !state.connectors.is_online(&session.connector_id).await {
        return Err(conflict("connector is offline"));
    }
    let keys = selections
        .as_object()
        .map(|map| map.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    if keys.iter().any(|key| key == "model") {
        require_session_capability(state, &session, "catalog.model").await?;
    }
    if keys.iter().any(|key| key == "permission") {
        require_session_capability(state, &session, "catalog.permission").await?;
    }
    ensure_session_runtime_running(state, user_id, &session).await?;
    let mut params = session_scope(&session);
    params.insert("selections".into(), selections.clone());
    let result = state
        .connectors
        .send_request(
            &session.connector_id,
            "session.selections.update",
            Value::Object(params),
            SELECTION_TIMEOUT,
        )
        .await
        .map_err(|error| match error {
            crate::repo::connector_rpc::ConnectorRpcError::Offline => {
                conflict("connector is offline")
            }
            crate::repo::connector_rpc::ConnectorRpcError::Remote { code, message } => {
                upstream(if message.is_empty() { &code } else { &message })
            }
            other => upstream(&other.to_string()),
        })?;
    if result.get("ok").and_then(Value::as_bool) == Some(false) {
        let message = result
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| result.get("code").and_then(Value::as_str))
            .unwrap_or("runtime rejected selection update");
        return Err(upstream(message));
    }
    let state_value = match result.get("state").filter(|value| value.is_object()) {
        Some(raw) => {
            // The runtime state view must not change the session binding.
            let mut view = state_from_rpc(&session, raw)?;
            if let Some(map) = view.as_object_mut() {
                map.insert(
                    "selections".into(),
                    raw.get("selections")
                        .filter(|value| value.is_object())
                        .cloned()
                        .unwrap_or_else(|| selections.clone()),
                );
            }
            view
        }
        None => {
            let mut view = state_from_session(&state.pool, &session).await?;
            if let Some(map) = view.as_object_mut() {
                map.insert("selections".into(), selections.clone());
            }
            view
        }
    };
    state.publish(crate::hub::HubEvent::SessionCommitted {
        user_id: user_id.to_string(),
        session_id: session_id.to_string(),
        seq: session.updated_seq,
        item_ids: Vec::new(),
    });
    Ok(json!({
        "ok": true,
        "state": state_value,
        "connectorResult": result,
        "serverTime": crate::time::utc_now(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capability_set(capabilities: Value) -> Value {
        json!({"revision": 3, "capabilities": capabilities})
    }

    fn queue_capability(set: &Value) -> &Value {
        set["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .find(|capability| capability["capabilityId"] == json!("session.queue"))
            .expect("session.queue capability")
    }

    #[test]
    fn queue_capability_is_synthesized_from_send_support() {
        let mut set = capability_set(json!([
            {"capabilityId": "session.send_message", "supported": true, "available": false, "allowed": true}
        ]));
        synthesize_session_capabilities("codex", "codex", "conn_1", "sess_1", false, &mut set);
        let queue = queue_capability(&set);
        assert_eq!(queue["supported"], json!(true));
        assert_eq!(queue["available"], json!(true));
        assert_eq!(queue["allowed"], json!(true));
        assert_eq!(queue["scope"], json!("session"));
        assert_eq!(queue["metadata"]["maxItems"], json!(20));
        assert!(queue.get("unavailableReason").is_none());
        assert_eq!(set["revision"], json!(3));
    }

    #[test]
    fn queue_capability_is_unavailable_when_archived_or_unsupported() {
        let mut archived = capability_set(json!([
            {"capabilityId": "session.send_message", "supported": true, "available": false, "allowed": true}
        ]));
        synthesize_session_capabilities("codex", "codex", "conn_1", "sess_1", true, &mut archived);
        let queue = queue_capability(&archived);
        assert_eq!(queue["supported"], json!(true));
        assert_eq!(queue["available"], json!(false));
        assert_eq!(queue["unavailableReason"], json!("session_archived"));

        let mut unsupported = capability_set(json!([
            {"capabilityId": "session.send_message", "supported": false, "available": true, "allowed": true}
        ]));
        synthesize_session_capabilities("dsh", "dsh", "conn_1", "sess_2", false, &mut unsupported);
        let queue = queue_capability(&unsupported);
        assert_eq!(queue["supported"], json!(false));
        assert_eq!(queue["available"], json!(false));
        assert_eq!(queue["unavailableReason"], json!("runtime_unsupported"));
    }

    #[test]
    fn queue_capability_replaces_any_connector_reported_entry() {
        let mut set = capability_set(json!([
            {"capabilityId": "session.send_message", "supported": true, "available": true, "allowed": true},
            {"capabilityId": "session.queue", "supported": false, "available": false, "allowed": false}
        ]));
        synthesize_session_capabilities("codex", "codex", "conn_1", "sess_1", false, &mut set);
        let entries: Vec<&Value> = set["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|capability| capability["capabilityId"] == json!("session.queue"))
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["available"], json!(true));
    }
}
