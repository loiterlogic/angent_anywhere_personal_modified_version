//! Session capability admission shared by session action routes.
//!
//! Mirrors Python `_require_session_action_capability`: ask the Connector for
//! the live `session.capabilities` fact set and require the requested
//! capability to be supported, available and allowed.

use crate::error::ApiError;
use crate::models::SessionView;
use crate::state::AppState;
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::time::Duration;

/// Ask the Connector for `session.capabilities` and return the capability list.
pub async fn read_session_capabilities(
    state: &AppState,
    session: &SessionView,
) -> Result<Vec<Value>, ApiError> {
    if !state.connectors.is_online(&session.connector_id).await {
        return Err(ApiError::coded(
            StatusCode::CONFLICT,
            "connector_offline",
            "connector is offline",
        ));
    }
    let mut params = json!({
        "sessionId": session.id,
        "runtime": session.runtime,
        "runtimeId": session.runtime_id,
    });
    if let Some(external) = session.external_session_id.as_deref() {
        if let Some(map) = params.as_object_mut() {
            map.insert("externalSessionId".into(), json!(external));
        }
    }
    let result = state
        .connectors
        .send_request(
            &session.connector_id,
            "session.capabilities",
            params,
            Duration::from_secs(10),
        )
        .await
        .map_err(capability_rpc_error)?;
    let capabilities = result
        .get("capabilitySet")
        .and_then(|set| set.get("capabilities"))
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ApiError::coded(
                StatusCode::BAD_GATEWAY,
                "invalid_capability_set",
                "connector did not return a capability set",
            )
        })?;
    Ok(capabilities.clone())
}

fn capability_rpc_error(error: crate::repo::connector_rpc::ConnectorRpcError) -> ApiError {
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

/// Require one capability id to be usable; otherwise 409 with the Python
/// message `session capability is unavailable: {id}`.
pub async fn require_session_capability(
    state: &AppState,
    session: &SessionView,
    capability_id: &str,
) -> Result<(), ApiError> {
    let capabilities = read_session_capabilities(state, session).await?;
    let usable = capabilities.iter().any(|capability| {
        capability.get("capabilityId").and_then(Value::as_str) == Some(capability_id)
            && capability.get("supported").and_then(Value::as_bool) == Some(true)
            && capability.get("available").and_then(Value::as_bool) == Some(true)
            && capability.get("allowed").and_then(Value::as_bool) == Some(true)
    });
    if !usable {
        return Err(ApiError::conflict(format!(
            "session capability is unavailable: {capability_id}"
        )));
    }
    Ok(())
}
