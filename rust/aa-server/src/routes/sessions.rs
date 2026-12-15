use crate::error::ApiError;
use crate::repo::events::{
    event_cursor, parse_event_cursor, protocol_event, DEFAULT_RECOVERY_LIMIT,
};
use crate::routes::require_user;
use crate::state::AppState;
use crate::tickets::TicketManager;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::Json;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub archived: Option<bool>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

pub async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let (sessions, has_more, next_cursor) = crate::repo::sessions::list_sessions(
        &state.pool,
        &user_id,
        query.archived.unwrap_or(false),
        query.limit.unwrap_or(100),
        query.cursor.as_deref(),
    )
    .await?;
    Ok(Json(json!({
        "sessions": sessions,
        "hasMore": has_more,
        "nextCursor": next_cursor,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn list_inventory(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let sessions = crate::repo::sessions::list_session_inventory(&state.pool, &user_id).await?;
    Ok(Json(json!({
        "sessions": sessions,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn meta(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let session = crate::repo::sessions::get_session(&state.pool, &user_id, &session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    Ok(Json(json!({
        "session": session,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct TimelineQuery {
    #[serde(rename = "afterSeq")]
    pub after_seq: Option<i64>,
    #[serde(rename = "beforeOrderSeq")]
    pub before_order_seq: Option<i32>,
    pub mode: Option<String>,
    pub limit: Option<i64>,
}

pub async fn timeline(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Query(query): Query<TimelineQuery>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if crate::repo::sessions::get_session(&state.pool, &user_id, &session_id)
        .await?
        .is_none()
    {
        return Err(ApiError::not_found("session not found"));
    }
    let mode = query.mode.as_deref().unwrap_or("latest");
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let (items, has_more) = match mode {
        "latest" => {
            crate::repo::sessions::list_timeline_latest(&state.pool, &session_id, limit).await?
        }
        "history" => {
            let before = query.before_order_seq.ok_or_else(|| {
                ApiError::unprocessable("beforeOrderSeq is required for history mode")
            })?;
            if before < 1 {
                return Err(ApiError::unprocessable("beforeOrderSeq must be positive"));
            }
            crate::repo::sessions::list_timeline_before_order_seq(
                &state.pool,
                &session_id,
                before,
                limit,
            )
            .await?
        }
        "changes" => {
            let after = query.after_seq.unwrap_or(0).max(0);
            crate::repo::sessions::list_timeline_since(&state.pool, &session_id, after, limit)
                .await?
        }
        _ => {
            return Err(ApiError::unprocessable(
                "mode must be latest, history or changes",
            ))
        }
    };
    let next_seq = crate::repo::sessions::get_session_seq(&state.pool, &session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    Ok(Json(json!({
        "sessionId": session_id,
        "items": items
            .iter()
            .map(crate::models::timeline_item_wire_json)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| ApiError::internal(error.to_string()))?,
        "nextSeq": next_seq,
        "hasMore": has_more,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    pub after: Option<String>,
}

pub async fn events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Query(query): Query<EventsQuery>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let after = query.after.unwrap_or_else(|| "seq:0".to_string());
    let recovery = crate::repo::events::recover(&state.pool, &user_id, &session_id, &after).await?;
    Ok(Json(recovery))
}

#[derive(Debug, Deserialize)]
pub struct SnapshotQuery {
    pub limit: Option<i64>,
    pub mode: Option<String>,
}

pub async fn snapshot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Query(query): Query<SnapshotQuery>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let Some(session) =
        crate::repo::sessions::get_session(&state.pool, &user_id, &session_id).await?
    else {
        return Err(ApiError::not_found("session not found"));
    };
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let (items, has_more) =
        crate::repo::sessions::list_timeline_latest(&state.pool, &session_id, limit).await?;
    let next_seq = crate::repo::sessions::get_session_seq(&state.pool, &session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    let items = items
        .iter()
        .map(crate::models::timeline_item_wire_json)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| ApiError::internal(error.to_string()))?;
    let timeline = json!({
        "items": items,
        "nextSeq": next_seq,
        "hasMore": has_more,
    });
    if query.mode.as_deref() == Some("history") {
        return Ok(Json(json!({
            "mode": "history",
            "session": session,
            "timeline": timeline,
            "eventCursor": event_cursor(next_seq),
            "serverTime": crate::time::utc_now(),
        })));
    }
    // Data-plane snapshot: timeline + session are authoritative. Capability,
    // catalog, notice and queue projections are served by the Python control
    // plane until Phase 3 migrates them; return empty compatible sets.
    Ok(Json(json!({
        "goalState": null,
        "session": session,
        "state": null,
        "timeline": timeline,
        "approvals": [],
        "notices": [],
        "effectiveCapabilities": {"revision": 0, "capabilities": []},
        "runtimeCapabilities": {"revision": 0, "capabilities": []},
        "catalogs": {},
        "queue": null,
        "eventCursor": event_cursor(next_seq),
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct SessionWsQuery {
    pub ticket: Option<String>,
    pub after: Option<String>,
}

/// `GET /api/v2/sessions/{id}/ws` — scoped subscription to committed revisions.
pub async fn session_ws(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Query(query): Query<SessionWsQuery>,
    upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let (user_id, client_id) = if let Some(ticket_value) = query.ticket.as_deref() {
        let ticket = state
            .tickets
            .consume(ticket_value, &session_id)
            .ok_or_else(|| ApiError::unauthorized("invalid ticket"))?;
        (ticket.user_id, ticket.client_id)
    } else {
        let user_id = require_user(&state, &headers).await?;
        (user_id, "v3-bearer".to_string())
    };
    if crate::repo::sessions::get_session(&state.pool, &user_id, &session_id)
        .await?
        .is_none()
    {
        return Err(ApiError::not_found("session not found"));
    }
    let after = query.after.clone();
    Ok(upgrade.on_upgrade(move |socket| {
        handle_session_socket(socket, state, session_id, user_id, client_id, after)
    }))
}

async fn handle_session_socket(
    socket: WebSocket,
    state: AppState,
    session_id: String,
    _user_id: String,
    client_id: String,
    after: Option<String>,
) {
    state.hub.add_connection();
    let (mut sink, mut stream) = socket.split();
    let mut receiver = state.hub.subscribe();
    let max_bytes = state.config.max_ws_message_bytes;
    let current_seq = match crate::repo::sessions::get_session_seq(&state.pool, &session_id).await {
        Ok(Some(seq)) => seq,
        _ => {
            let _ = sink.send(Message::Close(None)).await;
            state.hub.remove_connection();
            return;
        }
    };
    let reset_seq = crate::repo::sessions::get_timeline_reset_seq(&state.pool, &session_id)
        .await
        .ok()
        .flatten()
        .unwrap_or(0);
    let mut last_sent_seq = current_seq;

    let mut initial_messages: Vec<Value> = Vec::new();
    match after.as_deref() {
        None => {
            initial_messages.push(crate::repo::events::subscribed_event(
                &session_id,
                current_seq,
                &client_id,
            ));
        }
        Some(cursor) => match parse_event_cursor(cursor) {
            Ok(after_seq) if after_seq <= current_seq && after_seq >= reset_seq => {
                match crate::repo::sessions::list_timeline_since(
                    &state.pool,
                    &session_id,
                    after_seq,
                    DEFAULT_RECOVERY_LIMIT,
                )
                .await
                {
                    Ok((items, has_more)) if !has_more => {
                        if let Ok(events) =
                            crate::repo::events::timeline_events(&session_id, &items)
                        {
                            initial_messages.extend(events);
                        }
                    }
                    _ => {
                        initial_messages.push(protocol_event(
                            &session_id,
                            current_seq,
                            "session.snapshotRequired",
                            json!({"nextCursor": event_cursor(current_seq)}),
                        ));
                    }
                }
            }
            _ => {
                initial_messages.push(protocol_event(
                    &session_id,
                    current_seq,
                    "session.snapshotRequired",
                    json!({"nextCursor": event_cursor(current_seq)}),
                ));
            }
        },
    }

    for message in initial_messages {
        if send_json(&mut sink, &state, max_bytes, &message)
            .await
            .is_err()
        {
            state.hub.remove_connection();
            return;
        }
    }

    let mut keepalive = tokio::time::interval_at(
        tokio::time::Instant::now() + std::time::Duration::from_secs(15),
        std::time::Duration::from_secs(15),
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
                let event = match received {
                    Ok(event) => event,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        state.hub.record_lag();
                        crate::metrics::ServerMetrics::incr(&state.metrics.ws_lag_total);
                        let current = crate::repo::sessions::get_session_seq(&state.pool, &session_id).await.ok().flatten().unwrap_or(last_sent_seq);
                        let message = protocol_event(&session_id, current, "session.snapshotRequired", json!({"nextCursor": event_cursor(current)}));
                        if send_json(&mut sink, &state, max_bytes, &message).await.is_err() { break; }
                        last_sent_seq = current;
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                };
                let crate::hub::HubEvent::SessionCommitted { session_id: changed, seq, .. } = event;
                if changed != session_id || seq <= last_sent_seq {
                    continue;
                }
                let result = crate::repo::sessions::list_timeline_since(
                    &state.pool,
                    &session_id,
                    last_sent_seq,
                    DEFAULT_RECOVERY_LIMIT,
                ).await;
                let Ok((items, has_more)) = result else { continue; };
                if has_more {
                    let current = crate::repo::sessions::get_session_seq(&state.pool, &session_id).await.ok().flatten().unwrap_or(seq);
                    let message = protocol_event(&session_id, current, "session.snapshotRequired", json!({"nextCursor": event_cursor(current)}));
                    if send_json(&mut sink, &state, max_bytes, &message).await.is_err() { break; }
                    last_sent_seq = current;
                    continue;
                }
                let Ok(events) = crate::repo::events::timeline_events(&session_id, &items) else { continue; };
                for message in events {
                    if send_json(&mut sink, &state, max_bytes, &message).await.is_err() { break; }
                }
                if let Ok(Some(session)) = crate::repo::sessions::get_session_unscoped(&state.pool, &session_id).await {
                    // Ownership is fixed at subscribe time; only session fields are needed here.
                    if session.updated_seq > last_sent_seq {
                        let message = protocol_event(
                            &session_id,
                            session.updated_seq,
                            "session.meta.updated",
                            json!({"session": session}),
                        );
                        if send_json(&mut sink, &state, max_bytes, &message).await.is_err() { break; }
                    }
                    last_sent_seq = last_sent_seq.max(session.updated_seq).max(seq);
                } else {
                    last_sent_seq = last_sent_seq.max(seq);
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

async fn send_json(
    sink: &mut futures_util::stream::SplitSink<WebSocket, Message>,
    state: &AppState,
    max_bytes: usize,
    value: &Value,
) -> Result<(), ()> {
    let text = serde_json::to_string(value).map_err(|_| ())?;
    if text.len() > max_bytes {
        let _ = sink
            .send(Message::Close(Some(axum::extract::ws::CloseFrame {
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

pub fn ticket_response(ticket: String, expires_at: String) -> Json<Value> {
    Json(json!({
        "ticket": ticket,
        "expiresAt": expires_at,
        "serverTime": crate::time::utc_now(),
    }))
}

#[allow(dead_code)]
pub fn unused_marker(_: &TicketManager) {}

// ---------------------------------------------------------------------------
// Mutations: rename/pin/archive and bulk archive/read
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct SessionPatchRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub pinned: Option<bool>,
    #[serde(default)]
    pub archived: Option<bool>,
}

fn validate_ids(ids: &[String]) -> Result<(), ApiError> {
    if ids.is_empty() {
        return Err(ApiError::unprocessable(
            "ids must contain at least one session id",
        ));
    }
    if ids.len() > 200 {
        return Err(ApiError::unprocessable(
            "ids must contain at most 200 session ids",
        ));
    }
    Ok(())
}

pub async fn patch_meta(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<SessionPatchRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if crate::repo::sessions::get_session(&state.pool, &user_id, &session_id)
        .await?
        .is_none()
    {
        return Err(ApiError::not_found("session not found"));
    }
    let mut current = None;
    if let Some(title) = payload.title.as_deref() {
        current = crate::repo::sessions::rename_session(&state.pool, &user_id, &session_id, title)
            .await?;
        if current.is_none() {
            return Err(ApiError::not_found("session not found"));
        }
    }
    if let Some(pinned) = payload.pinned {
        current =
            crate::repo::sessions::set_session_pinned(&state.pool, &user_id, &session_id, pinned)
                .await?;
        if current.is_none() {
            return Err(ApiError::not_found("session not found"));
        }
    }
    if let Some(archived) = payload.archived {
        current = crate::repo::sessions::set_session_archived(
            &state.pool,
            &user_id,
            &session_id,
            archived,
        )
        .await?;
        if current.is_none() {
            return Err(ApiError::not_found("session not found"));
        }
    }
    let session = match current {
        Some(session) => session,
        None => crate::repo::sessions::get_session(&state.pool, &user_id, &session_id)
            .await?
            .ok_or_else(|| ApiError::not_found("session not found"))?,
    };
    if payload.title.is_some() || payload.pinned.is_some() || payload.archived.is_some() {
        state.publish(crate::hub::HubEvent::SessionCommitted {
            user_id: user_id.clone(),
            session_id: session_id.clone(),
            seq: session.updated_seq,
            item_ids: Vec::new(),
        });
    }
    Ok(Json(json!({
        "session": session,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn archive_many(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(ids): Json<Vec<String>>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    validate_ids(&ids)?;
    let (sessions, not_found) =
        crate::repo::sessions::bulk_set_archived(&state.pool, &user_id, &ids, true).await?;
    publish_session_changes(&state, &user_id, &sessions);
    Ok(Json(json!({
        "sessions": sessions,
        "notFound": not_found,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn unarchive_many(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(ids): Json<Vec<String>>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    validate_ids(&ids)?;
    let (sessions, not_found) =
        crate::repo::sessions::bulk_set_archived(&state.pool, &user_id, &ids, false).await?;
    publish_session_changes(&state, &user_id, &sessions);
    Ok(Json(json!({
        "sessions": sessions,
        "notFound": not_found,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn mark_read_many(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(ids): Json<Vec<String>>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    validate_ids(&ids)?;
    let (sessions, not_found) =
        crate::repo::sessions::bulk_mark_read(&state.pool, &user_id, &ids).await?;
    publish_session_changes(&state, &user_id, &sessions);
    Ok(Json(json!({
        "sessions": sessions,
        "notFound": not_found,
        "serverTime": crate::time::utc_now(),
    })))
}

fn publish_session_changes(
    state: &AppState,
    user_id: &str,
    sessions: &[crate::models::SessionView],
) {
    for session in sessions {
        state.publish(crate::hub::HubEvent::SessionCommitted {
            user_id: user_id.to_string(),
            session_id: session.id.clone(),
            seq: session.updated_seq,
            item_ids: Vec::new(),
        });
    }
}

// ---------------------------------------------------------------------------
// Runtime send / steer / interrupt
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageCreateRequest {
    pub content: String,
    #[serde(default)]
    pub client_message_id: Option<String>,
}

pub async fn runtime_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<MessageCreateRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let result = crate::repo::sessions::send_runtime_message(
        &state,
        &user_id,
        &session_id,
        &payload.content,
        payload.client_message_id.as_deref(),
    )
    .await?;
    Ok(Json(json!({"ok": true, "result": result, "error": null})))
}

pub async fn runtime_steer(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<MessageCreateRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let result = crate::repo::sessions::steer_runtime_session(
        &state,
        &user_id,
        &session_id,
        &payload.content,
        payload.client_message_id.as_deref(),
    )
    .await?;
    Ok(Json(json!({"ok": true, "result": result, "error": null})))
}

pub async fn runtime_interrupt(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let result =
        crate::repo::sessions::interrupt_runtime_session(&state, &user_id, &session_id).await?;
    Ok(Json(json!({"ok": true, "result": result, "error": null})))
}

#[derive(Debug, Deserialize)]
pub struct SubagentsQuery {
    #[serde(default)]
    pub archived: Option<bool>,
    #[serde(default)]
    pub limit: Option<i64>,
}

pub async fn subagents(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let subagents =
        crate::repo::sessions::list_subagents(&state.pool, &user_id, &session_id).await?;
    Ok(Json(json!({
        "subagents": subagents,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn runtime_state(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        crate::repo::sessions::runtime_state(&state.pool, &user_id, &session_id).await?,
    ))
}

pub async fn runtime_capabilities(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        crate::repo::sessions::runtime_capabilities(&state.pool, &user_id, &session_id).await?,
    ))
}
