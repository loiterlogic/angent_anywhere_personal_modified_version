use crate::error::ApiError;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
pub struct TicketScope {
    #[serde(default)]
    pub control: bool,
}

#[derive(Debug, Deserialize)]
pub struct TicketRequest {
    #[serde(rename = "clientId")]
    pub client_id: String,
    pub scope: TicketScope,
}

pub async fn create_ws_ticket(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<TicketRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if !payload.scope.control {
        return Err(ApiError::unprocessable(
            "control WebSocket ticket scope is required",
        ));
    }
    let (ticket, expires_at) = state.tickets.issue(&user_id, &payload.client_id, "control");
    Ok(Json(json!({
        "ticket": ticket,
        "expiresAt": expires_at,
        "serverTime": crate::time::utc_now(),
    })))
}

/// Room reserved for the frame wrapper and revision fields when sizing a
/// dashboard snapshot against the socket byte budget.
pub(crate) const DASHBOARD_FRAME_OVERHEAD: usize = 256;
