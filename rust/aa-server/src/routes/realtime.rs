use crate::error::ApiError;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::Json;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::time::Duration;

#[derive(Debug, Deserialize)]
pub struct TicketScope {
    #[serde(rename = "sessionId")]
    pub session_id: Option<String>,
    #[serde(default)]
    pub dashboard: bool,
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
    let scope = match (
        payload.scope.session_id.as_deref(),
        payload.scope.dashboard,
        payload.scope.control,
    ) {
        (Some(session_id), false, false) => {
            if crate::repo::sessions::get_session(&state.pool, &user_id, session_id)
                .await?
                .is_none()
            {
                return Err(ApiError::not_found("session not found"));
            }
            session_id.to_string()
        }
        (None, true, false) => "dashboard".to_string(),
        (None, false, true) => "control".to_string(),
        _ => {
            return Err(ApiError::unprocessable(
                "exactly one WebSocket ticket scope is required",
            ))
        }
    };
    let (ticket, expires_at) = state.tickets.issue(&user_id, &payload.client_id, &scope);
    Ok(Json(json!({
        "ticket": ticket,
        "expiresAt": expires_at,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct DashboardQuery {
    pub ticket: Option<String>,
    pub mode: Option<String>,
}

const DASHBOARD_DELTA_PROTOCOL: &str = "delta-v1";

pub async fn dashboard_ws(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<DashboardQuery>,
    upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let user_id = if let Some(ticket_value) = query.ticket.as_deref() {
        let ticket = state
            .tickets
            .consume(ticket_value, "dashboard")
            .ok_or_else(|| ApiError::unauthorized("invalid ticket"))?;
        ticket.user_id
    } else {
        require_user(&state, &headers).await?
    };
    let delta = query.mode.as_deref() == Some(DASHBOARD_DELTA_PROTOCOL);
    Ok(upgrade.on_upgrade(move |socket| handle_dashboard_socket(socket, state, user_id, delta)))
}

async fn handle_dashboard_socket(socket: WebSocket, state: AppState, user_id: String, delta: bool) {
    state.hub.add_connection();
    let (mut sink, mut stream) = socket.split();
    let mut receiver = state.hub.subscribe();
    let max_bytes = state.config.max_ws_message_bytes;
    let mut revision: i64 = 0;

    match build_initial_snapshot(&state, &user_id, delta, &mut revision).await {
        Ok(snapshot) => {
            if send_json(&mut sink, &state, max_bytes, &snapshot)
                .await
                .is_err()
            {
                state.hub.remove_connection();
                return;
            }
        }
        Err(error) => {
            tracing::error!(error = %error, "dashboard snapshot failed");
            let _ = sink.send(Message::Close(None)).await;
            state.hub.remove_connection();
            return;
        }
    }

    let mut keepalive = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(15),
        Duration::from_secs(15),
    );
    keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => {}
                }
            }
            received = receiver.recv() => {
                let mut ids: BTreeSet<String> = BTreeSet::new();
                match received {
                    Ok(crate::hub::HubEvent::SessionCommitted { user_id: owner, session_id, .. }) => {
                        if owner != user_id { continue; }
                        ids.insert(session_id);
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        state.hub.record_lag();
                        crate::metrics::ServerMetrics::incr(&state.metrics.ws_lag_total);
                        if send_dashboard_snapshot(&mut sink, &state, &user_id, delta, &mut revision, max_bytes).await.is_err() { break; }
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
                // Drain hints that arrived while this one was being handled.
                while let Ok(event) = receiver.try_recv() {
                    let crate::hub::HubEvent::SessionCommitted { user_id: owner, session_id, .. } = event;
                    if owner == user_id {
                        ids.insert(session_id);
                    }
                }
                if ids.is_empty() { continue; }
                let message = if delta {
                    let id_list: Vec<String> = ids.into_iter().collect();
                    match crate::repo::dashboard::delta(
                        &state.pool,
                        &user_id,
                        &id_list,
                        state.config.max_dashboard_delta_bytes,
                    ).await {
                        Ok(Some(mut payload)) => {
                            revision += 1;
                            payload["dashboardProtocol"] = json!(DASHBOARD_DELTA_PROTOCOL);
                            payload["revision"] = json!(revision);
                            Some(payload)
                        }
                        Ok(None) => None,
                        Err(error) => {
                            tracing::error!(error = %error, "dashboard delta failed");
                            None
                        }
                    }
                } else {
                    None
                };
                let outgoing = match message {
                    Some(payload) => payload,
                    None => {
                        if send_dashboard_snapshot(&mut sink, &state, &user_id, delta, &mut revision, max_bytes).await.is_err() { break; }
                        continue;
                    }
                };
                if send_json(&mut sink, &state, max_bytes, &outgoing).await.is_err() { break; }
            }
            _ = keepalive.tick() => {
                let message = json!({"type": "keepalive", "serverTime": crate::time::utc_now()});
                if send_json(&mut sink, &state, max_bytes, &message).await.is_err() { break; }
            }
        }
    }
    state.hub.remove_connection();
}

async fn build_initial_snapshot(
    state: &AppState,
    user_id: &str,
    delta: bool,
    revision: &mut i64,
) -> Result<Value, ApiError> {
    let mut snapshot = crate::repo::dashboard::snapshot(&state.pool, user_id).await?;
    if delta {
        *revision += 1;
        snapshot["dashboardProtocol"] = json!(DASHBOARD_DELTA_PROTOCOL);
        snapshot["revision"] = json!(*revision);
    }
    Ok(snapshot)
}

async fn send_dashboard_snapshot(
    sink: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    state: &AppState,
    user_id: &str,
    delta: bool,
    revision: &mut i64,
    max_bytes: usize,
) -> Result<(), ()> {
    let snapshot = build_initial_snapshot(state, user_id, delta, revision)
        .await
        .map_err(|_| ())?;
    send_json(sink, state, max_bytes, &snapshot).await
}

async fn send_json(
    sink: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    state: &AppState,
    max_bytes: usize,
    value: &Value,
) -> Result<(), ()> {
    let text = serde_json::to_string(value).map_err(|_| ())?;
    if text.len() > max_bytes {
        let _ = sink
            .send(Message::Close(Some(CloseFrame {
                code: 1009,
                reason: "message exceeds byte budget".into(),
            })))
            .await;
        return Err(());
    }
    let len = text.len();
    sink.send(Message::Text(text.into()))
        .await
        .map_err(|_| ())?;
    state.hub.record_bytes(len);
    Ok(())
}
