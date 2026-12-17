//! Multiplexed v3 control WebSocket: one connection carries the dashboard and
//! any number of session channels. Existing v2 endpoints remain unchanged for
//! older clients.

use crate::error::ApiError;
use crate::hub::HubEvent;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

const DEFAULT_SESSION_REPLAY_LIMIT: i64 = 500;
const V3_PROTOCOL: &str = "v3";

#[derive(Debug, Deserialize)]
pub struct ControlQuery {
    pub ticket: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
}

pub async fn control_ws(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ControlQuery>,
    upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let (user_id, client_id) = if let Some(ticket_value) = query.ticket.as_deref() {
        let ticket = state
            .tickets
            .consume(ticket_value, "control")
            .ok_or_else(|| ApiError::unauthorized("invalid ticket"))?;
        (ticket.user_id, ticket.client_id)
    } else {
        (
            require_user(&state, &headers).await?,
            query
                .client_id
                .clone()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "v3-bearer".to_string()),
        )
    };
    Ok(upgrade.on_upgrade(move |socket| handle_control(socket, state, user_id, client_id)))
}

struct SessionChannel {
    last_seq: i64,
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

async fn wrap_send(
    sink: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    state: &AppState,
    max_bytes: usize,
    kind: &str,
    channel: &str,
    payload: &Value,
) -> Result<(), ()> {
    send_json(
        sink,
        state,
        max_bytes,
        &json!({"type": kind, "channel": channel, "payload": payload}),
    )
    .await
}

async fn send_dashboard_snapshot(
    sink: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    state: &AppState,
    user_id: &str,
    max_bytes: usize,
    revision: &mut i64,
) {
    match crate::repo::dashboard::snapshot(&state.pool, user_id).await {
        Ok(mut snapshot) => {
            *revision += 1;
            snapshot["dashboardProtocol"] = json!("delta-v1");
            snapshot["revision"] = json!(*revision);
            let _ = wrap_send(sink, state, max_bytes, "snapshot", "dashboard", &snapshot).await;
        }
        Err(error) => {
            tracing::warn!(%error, "v3 dashboard snapshot failed");
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn send_session_replay(
    sink: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    state: &AppState,
    session_id: &str,
    user_id: &str,
    after: Option<&str>,
    client_id: &str,
    max_bytes: usize,
    last_seq: &mut i64,
) -> Result<(), ()> {
    let channel = format!("session:{session_id}");
    let current = crate::repo::sessions::get_session_seq(&state.pool, session_id)
        .await
        .ok()
        .flatten()
        .unwrap_or(0);
    *last_seq = current;
    if let Some(cursor) = after {
        let recovered =
            crate::repo::events::recover(&state.pool, user_id, session_id, cursor).await;
        match recovered {
            Ok(value) if value.get("snapshotRequired").and_then(Value::as_bool) == Some(true) => {
                wrap_send(
                    sink,
                    state,
                    max_bytes,
                    "event",
                    &channel,
                    &crate::repo::events::protocol_event(
                        session_id,
                        current,
                        "session.snapshotRequired",
                        json!({"nextCursor": crate::repo::events::event_cursor(current)}),
                    ),
                )
                .await?;
                return Ok(());
            }
            Ok(value) => {
                if let Some(events) = value.get("events").and_then(Value::as_array) {
                    for event in events {
                        wrap_send(sink, state, max_bytes, "event", &channel, event).await?;
                    }
                }
                return Ok(());
            }
            Err(_) => {}
        }
    }
    let subscribed = crate::repo::events::subscribed_event(session_id, current, client_id);
    wrap_send(sink, state, max_bytes, "event", &channel, &subscribed).await
}

async fn handle_control(
    socket: WebSocket,
    state: AppState,
    user_id: String,
    default_client_id: String,
) {
    state.hub.add_connection();
    let (mut sink, mut stream) = socket.split();
    let mut receiver = state.hub.subscribe();
    let max_bytes = state.config.max_ws_message_bytes;
    let mut dashboard = false;
    let mut dashboard_revision: i64 = 0;
    let mut sessions: HashMap<String, SessionChannel> = HashMap::new();

    let ready = json!({
        "type": "realtime.ready",
        "protocol": V3_PROTOCOL,
        "connectionId": format!("rtc_{}", crate::repo::accounts::random_salt()),
        "serverTime": crate::time::utc_now(),
    });
    if send_json(&mut sink, &state, max_bytes, &ready)
        .await
        .is_err()
    {
        state.hub.remove_connection();
        return;
    }

    let mut keepalive = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(15),
        Duration::from_secs(15),
    );
    keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            incoming = stream.next() => {
                let Some(Ok(message)) = incoming else { break; };
                let Message::Text(text) = message else {
                    if matches!(message, Message::Close(_)) { break; }
                    continue;
                };
                let Ok(value) = serde_json::from_str::<Value>(text.as_str()) else { continue; };
                match value.get("type").and_then(Value::as_str) {
                    Some("subscribe") => {
                        let Some(channel) = value.get("channel").and_then(Value::as_str) else { continue; };
                        if channel == "dashboard" {
                            dashboard = true;
                            send_dashboard_snapshot(&mut sink, &state, &user_id, max_bytes, &mut dashboard_revision).await;
                        } else if let Some(session_id) = channel.strip_prefix("session:") {
                            let owned = crate::repo::sessions::get_session(&state.pool, &user_id, session_id)
                                .await
                                .ok()
                                .flatten();
                            if owned.is_none() {
                                let _ = wrap_send(
                                    &mut sink,
                                    &state,
                                    max_bytes,
                                    "error",
                                    channel,
                                    &json!({"code": "session_not_found", "message": "session not found"}),
                                )
                                .await;
                                continue;
                            }
                            let client_id = value
                                .get("clientId")
                                .and_then(Value::as_str)
                                .unwrap_or(&default_client_id)
                                .to_string();
                            let after = value.get("cursor").and_then(Value::as_str).map(str::to_string);
                            let mut last_seq = 0;
                            let result = send_session_replay(
                                &mut sink,
                                &state,
                                session_id,
                                &user_id,
                                after.as_deref(),
                                &client_id,
                                max_bytes,
                                &mut last_seq,
                            ).await;
                            if result.is_err() { break; }
                            let _ = client_id;
                            sessions.insert(session_id.to_string(), SessionChannel { last_seq });
                        }
                    }
                    Some("unsubscribe") => {
                        if let Some(channel) = value.get("channel").and_then(Value::as_str) {
                            if channel == "dashboard" {
                                dashboard = false;
                            } else if let Some(session_id) = channel.strip_prefix("session:") {
                                sessions.remove(session_id);
                            }
                        }
                    }
                    Some("ping") => {
                        let _ = send_json(&mut sink, &state, max_bytes, &json!({
                            "type": "pong",
                            "serverTime": crate::time::utc_now(),
                        })).await;
                    }
                    _ => {}
                }
            }
            received = receiver.recv() => {
                let event = match received {
                    Ok(event) => event,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        state.hub.record_lag();
                        if dashboard {
                            send_dashboard_snapshot(&mut sink, &state, &user_id, max_bytes, &mut dashboard_revision).await;
                        }
                        for (session_id, channel) in sessions.iter_mut() {
                            let current = crate::repo::sessions::get_session_seq(&state.pool, session_id)
                                .await.ok().flatten().unwrap_or(channel.last_seq);
                            channel.last_seq = current;
                            let event = crate::repo::events::protocol_event(
                                session_id,
                                current,
                                "session.snapshotRequired",
                                json!({"nextCursor": crate::repo::events::event_cursor(current)}),
                            );
                            if wrap_send(&mut sink, &state, max_bytes, "event", &format!("session:{session_id}"), &event).await.is_err() {
                                state.hub.remove_connection();
                                return;
                            }
                        }
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                };
                let HubEvent::SessionCommitted { user_id: owner, session_id, seq, .. } = event;
                if owner != user_id { continue; }
                let mut changed_dashboard = false;
                let mut touched: BTreeSet<String> = BTreeSet::new();
                if dashboard {
                    changed_dashboard = true;
                    touched.insert(session_id.clone());
                }
                if sessions.contains_key(&session_id) {
                    touched.insert(session_id.clone());
                }
                if changed_dashboard {
                    if let Ok(Some(mut payload)) = crate::repo::dashboard::delta(
                        &state.pool,
                        &user_id,
                        std::slice::from_ref(&session_id),
                        state.config.max_dashboard_delta_bytes,
                    ).await {
                        dashboard_revision += 1;
                        payload["dashboardProtocol"] = json!("delta-v1");
                        payload["revision"] = json!(dashboard_revision);
                        if wrap_send(&mut sink, &state, max_bytes, "delta", "dashboard", &payload).await.is_err() { break; }
                    } else {
                        send_dashboard_snapshot(&mut sink, &state, &user_id, max_bytes, &mut dashboard_revision).await;
                    }
                }
                let _ = seq;
                for target in touched {
                    let Some(channel) = sessions.get_mut(&target) else { continue; };
                    let since = channel.last_seq;
                    let Ok((items, has_more)) = crate::repo::sessions::list_timeline_since(
                        &state.pool,
                        &target,
                        since,
                        DEFAULT_SESSION_REPLAY_LIMIT,
                    ).await else { continue; };
                    let channel_name = format!("session:{target}");
                    if has_more {
                        let current = crate::repo::sessions::get_session_seq(&state.pool, &target)
                            .await.ok().flatten().unwrap_or(since);
                        channel.last_seq = current;
                        let event = crate::repo::events::protocol_event(
                            &target,
                            current,
                            "session.snapshotRequired",
                            json!({"nextCursor": crate::repo::events::event_cursor(current)}),
                        );
                        if wrap_send(&mut sink, &state, max_bytes, "event", &channel_name, &event).await.is_err() { break; }
                        continue;
                    }
                    if let Ok(events) = crate::repo::events::timeline_events(&target, &items) {
                        let mut failed = false;
                        for event in events {
                            if wrap_send(&mut sink, &state, max_bytes, "event", &channel_name, &event).await.is_err() {
                                failed = true;
                                break;
                            }
                        }
                        if failed { break; }
                    }
                    if let Ok(Some(session)) = crate::repo::sessions::get_session_unscoped(&state.pool, &target).await {
                        if session.updated_seq > channel.last_seq {
                            let event = crate::repo::events::protocol_event(
                                &target,
                                session.updated_seq,
                                "session.meta.updated",
                                json!({"session": session}),
                            );
                            if wrap_send(&mut sink, &state, max_bytes, "event", &channel_name, &event).await.is_err() { break; }
                        }
                        channel.last_seq = channel.last_seq.max(session.updated_seq);
                    }
                    channel.last_seq = channel.last_seq.max(seq);
                }
            }
            _ = keepalive.tick() => {
                let message = json!({"type": "keepalive", "serverTime": crate::time::utc_now()});
                if send_json(&mut sink, &state, max_bytes, &message).await.is_err() { break; }
            }
        }
    }
    state.hub.remove_connection();
}
