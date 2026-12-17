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
        "state": crate::repo::session_runtime::snapshot_state(
            &state,
            &user_id,
            &session_id,
        )
        .await
        .unwrap_or(Value::Null),
        "timeline": timeline,
        "approvals": [],
        "notices": [],
        "effectiveCapabilities": {"revision": 0, "capabilities": []},
        "runtimeCapabilities": {"revision": 0, "capabilities": []},
        "catalogs": {},
        "queue": crate::repo::queue::read_queue(&state.pool, &user_id, &session_id)
            .await
            .unwrap_or(serde_json::Value::Null),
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
    #[serde(default)]
    pub queue: Option<String>,
}

pub async fn runtime_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<MessageCreateRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if payload.content.is_empty() {
        return Err(ApiError::unprocessable("content must not be empty"));
    }
    if !matches!(
        payload.queue.as_deref(),
        None | Some("never") | Some("auto") | Some("interrupt")
    ) {
        return Err(ApiError::unprocessable(
            "queue must be auto, interrupt or never",
        ));
    }
    let session = crate::repo::sessions::get_session(&state.pool, &user_id, &session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    let busy = crate::repo::queue::is_busy_status(&session.status);
    let queue_mode = payload.queue.as_deref();
    if matches!(queue_mode, Some("auto") | Some("interrupt"))
        && (busy || crate::repo::queue::has_items(&state.pool, &session_id).await?)
    {
        let at_head = queue_mode == Some("interrupt");
        let client_message_id = payload
            .client_message_id
            .clone()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| format!("queue_{}", crate::repo::accounts::random_hex(16)));
        let (item, queue, _created) = crate::repo::queue::enqueue(
            &state.pool,
            &session_id,
            &user_id,
            &client_message_id,
            &payload.content,
            at_head,
        )
        .await?;
        state.wake_queue();
        return Ok(Json(json!({
            "ok": true,
            "result": {
                "delivery": "queued",
                "item": item,
                "queuePosition": item["position"],
                "queue": queue,
            },
            "error": null,
        })));
    }
    if busy {
        return Err(ApiError::coded(
            axum::http::StatusCode::CONFLICT,
            "session_busy",
            &format!("session is {}", session.status),
        ));
    }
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
        crate::repo::session_runtime::runtime_state(&state, &user_id, &session_id).await?,
    ))
}

pub async fn runtime_capabilities(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        crate::repo::session_runtime::capabilities(&state, &user_id, &session_id).await?,
    ))
}

// ---------------------------------------------------------------------------
// Runtime commands, notices and sync
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct RuntimeCommandsQuery {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
}

pub async fn runtime_commands_list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Query(query): Query<RuntimeCommandsQuery>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let mut extra = serde_json::Map::new();
    extra.insert(
        "limit".to_string(),
        json!(query.limit.unwrap_or(100).clamp(1, 1000)),
    );
    if let Some(query) = query.query {
        if query.len() > 4096 {
            return Err(ApiError::unprocessable("query is too long"));
        }
        extra.insert("query".to_string(), json!(query));
    }
    let (result, _session) = crate::repo::sessions::forward_session_rpc(
        &state,
        &user_id,
        &session_id,
        "session.commands",
        extra,
        std::time::Duration::from_secs(30),
    )
    .await?;
    let commands = result
        .get("commands")
        .filter(|value| value.is_array())
        .cloned()
        .ok_or_else(|| {
            ApiError::coded(
                axum::http::StatusCode::BAD_GATEWAY,
                "invalid_command_catalog",
                "connector did not return a command list",
            )
        })?;
    Ok(Json(json!({
        "commands": commands,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
pub struct SessionCommandRequest {
    #[serde(default)]
    pub operation_id: Option<String>,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub raw: Option<String>,
}

fn unknown_command(command: &str) -> Value {
    json!({
        "command": command,
        "ok": false,
        "code": "command_outcome_unknown",
        "message": "Command outcome is unknown. Refresh session state before taking further action.",
        "result": {"executionState": "unknown", "retryable": false},
        "serverTime": crate::time::utc_now(),
    })
}

pub async fn runtime_command_execute(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<SessionCommandRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    if payload.command.is_empty() || payload.command.len() > 64 {
        return Err(ApiError::unprocessable("command is required"));
    }
    if payload.args.len() > 32 {
        return Err(ApiError::unprocessable(
            "args must contain at most 32 items",
        ));
    }
    let mut extra = serde_json::Map::new();
    extra.insert("command".to_string(), json!(payload.command));
    extra.insert("args".to_string(), json!(payload.args));
    if let Some(raw) = payload.raw {
        extra.insert("raw".to_string(), json!(raw));
    }
    let result = match crate::repo::sessions::forward_session_rpc(
        &state,
        &user_id,
        &session_id,
        "session.command.execute",
        extra,
        std::time::Duration::from_secs(30),
    )
    .await
    {
        Ok((result, _)) => result,
        Err(error) => {
            if matches!(
                error.status,
                axum::http::StatusCode::CONFLICT | axum::http::StatusCode::GATEWAY_TIMEOUT
            ) {
                return Ok(Json(unknown_command(&payload.command)));
            }
            return Err(error);
        }
    };
    let valid_result = result.get("command").and_then(Value::as_str)
        == Some(payload.command.as_str())
        && result.get("ok").and_then(Value::as_bool).is_some()
        && result.get("result").is_some_and(Value::is_object);
    if !valid_result {
        return Ok(Json(unknown_command(&payload.command)));
    }
    Ok(Json(json!({
        "command": payload.command,
        "ok": result["ok"],
        "code": result.get("code").cloned().unwrap_or(Value::Null),
        "message": result.get("message").cloned().unwrap_or(Value::Null),
        "result": result["result"],
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn runtime_notices(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let (result, _session) = crate::repo::sessions::forward_session_rpc(
        &state,
        &user_id,
        &session_id,
        "session.notices",
        serde_json::Map::new(),
        std::time::Duration::from_secs(30),
    )
    .await?;
    let notices = result
        .get("notices")
        .filter(|value| value.is_array())
        .cloned()
        .ok_or_else(|| {
            ApiError::coded(
                axum::http::StatusCode::BAD_GATEWAY,
                "invalid_runtime_notices",
                "connector did not return runtime notices",
            )
        })?;
    Ok(Json(json!({
        "notices": notices,
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InteractionRespondRequest {
    pub action_id: String,
    #[serde(default)]
    pub input: Option<Value>,
}

pub async fn runtime_notice_respond(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, notice_id)): Path<(String, String)>,
    Json(payload): Json<InteractionRespondRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let mut extra = serde_json::Map::new();
    extra.insert("noticeId".to_string(), json!(notice_id));
    extra.insert("actionId".to_string(), json!(payload.action_id));
    extra.insert(
        "inputData".to_string(),
        payload.input.unwrap_or_else(|| json!({})),
    );
    let result = match crate::repo::sessions::forward_session_rpc(
        &state,
        &user_id,
        &session_id,
        "interaction.respond",
        extra,
        std::time::Duration::from_secs(30),
    )
    .await
    {
        Ok((result, _)) => result,
        Err(error) => {
            if error.status == axum::http::StatusCode::CONFLICT {
                return Ok(Json(json!({
                    "ok": false,
                    "result": null,
                    "error": {
                        "code": "conflict",
                        "message": error.detail,
                    },
                })));
            }
            return Err(error);
        }
    };
    if result.get("ok").and_then(Value::as_bool) == Some(false) {
        return Ok(Json(json!({
            "ok": false,
            "result": result,
            "error": {
                "code": result.get("code").and_then(Value::as_str).unwrap_or("runtime_operation_failed"),
                "message": result.get("message").and_then(Value::as_str).unwrap_or("Runtime did not accept the response."),
            },
        })));
    }
    Ok(Json(json!({"ok": true, "result": result, "error": null})))
}

pub async fn sync_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let session = crate::repo::sessions::get_session(&state.pool, &user_id, &session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    if !state.connectors.is_online(&session.connector_id).await {
        return Err(crate::repo::sessions::runtime_conflict(
            "connector is offline",
        ));
    }
    if session.external_session_id.is_none() {
        return Err(crate::repo::sessions::runtime_conflict(
            "session has no external runtime id",
        ));
    }
    let (result, _) = crate::repo::sessions::forward_session_rpc(
        &state,
        &user_id,
        &session_id,
        "session.sync",
        serde_json::Map::new(),
        std::time::Duration::from_secs(60),
    )
    .await?;
    Ok(Json(json!({"ok": true, "result": result, "error": null})))
}

/// `GET /api/v2/sessions/{id}/runtime/catalogs/model`
pub async fn runtime_model_catalog(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        crate::repo::session_runtime::model_catalog(&state, &user_id, &session_id).await?,
    ))
}

/// `GET /api/v2/sessions/{id}/runtime/catalogs/permission`
pub async fn runtime_permission_catalog(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        crate::repo::session_runtime::permission_catalog(&state, &user_id, &session_id).await?,
    ))
}

/// `PATCH /api/v2/sessions/{id}/runtime/selections`
pub async fn patch_runtime_selections(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let selections = crate::repo::session_runtime::validate_selections(&payload)?;
    Ok(Json(
        crate::repo::session_runtime::update_selections(&state, &user_id, &session_id, &selections)
            .await?,
    ))
}

/// `POST /api/v2/sessions` — create a session bound to a known external id.
pub async fn create_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        crate::repo::session_create::create(&state, &user_id, &payload).await?,
    ))
}

/// `POST /api/v2/sessions/create-and-start` — create and start a new session.
pub async fn create_and_start_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        crate::repo::session_create::create_and_start(&state, &user_id, &payload).await?,
    ))
}
