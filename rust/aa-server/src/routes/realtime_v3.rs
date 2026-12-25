//! Multiplexed v3 control WebSocket: one connection carries the dashboard and
//! any number of session channels.

use crate::error::ApiError;
use crate::hub::{Hub, HubEvent};
use crate::models::SessionView;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};

const DEFAULT_SESSION_REPLAY_LIMIT: i64 = 2_000;
const V3_PROTOCOL: &str = "v3";
const OUTBOUND_CAPACITY: usize = 1024;
const SUBSCRIBE_DONE_CAPACITY: usize = 64;
const HUB_BATCH_LIMIT: usize = 128;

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

/// Frames produced by the reader/subscription tasks are serialized by a
/// dedicated writer task so a slow socket write never blocks reads or hub
/// event processing.
enum Outbound {
    Text(String),
    Close(u16, String),
}

#[derive(Debug)]
struct SubscribeDone {
    session_id: String,
    generation: u64,
    last_seq: Option<i64>,
}

struct SessionDeltaOutcome {
    delivered: bool,
    latest: Option<SessionView>,
}

async fn enqueue_json(
    tx: &mpsc::Sender<Outbound>,
    max_bytes: usize,
    value: &Value,
) -> Result<(), ()> {
    let text = serde_json::to_string(value).map_err(|_| ())?;
    if text.len() > max_bytes {
        let _ = tx
            .send(Outbound::Close(
                1009,
                "message exceeds byte budget".to_string(),
            ))
            .await;
        return Err(());
    }
    tx.send(Outbound::Text(text)).await.map_err(|_| ())
}

async fn wrap_send(
    tx: &mpsc::Sender<Outbound>,
    max_bytes: usize,
    kind: &str,
    channel: &str,
    payload: &Value,
) -> Result<(), ()> {
    enqueue_json(
        tx,
        max_bytes,
        &json!({"type": kind, "channel": channel, "payload": payload}),
    )
    .await
}

/// Reconcile stale active statuses inside a dashboard snapshot before it
/// reaches the client. The snapshot is cached on the Connector epoch, so a
/// stuck "running" would otherwise be re-sent on every reconnect.
pub(crate) async fn reconcile_snapshot_statuses(
    state: &AppState,
    user_id: &str,
    snapshot: &mut Value,
) {
    let Some(sessions) = snapshot.get_mut("sessions").and_then(Value::as_array_mut) else {
        return;
    };
    let mut views: Vec<SessionView> = sessions
        .iter()
        .filter_map(|row| serde_json::from_value::<SessionView>(row.clone()).ok())
        .collect();
    if views.is_empty() {
        return;
    }
    crate::repo::session_runtime::reconcile_active_statuses(state, user_id, &mut views).await;
    for row in sessions.iter_mut() {
        let Some(id) = row.get("id").and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        if let Some(view) = views.iter().find(|view| view.id == id) {
            row["status"] = json!(view.status);
        }
    }
}

async fn send_dashboard_snapshot(
    tx: &mpsc::Sender<Outbound>,
    state: &AppState,
    user_id: &str,
    max_bytes: usize,
    revision: &mut i64,
) -> bool {
    let budget = max_bytes
        .saturating_sub(crate::routes::realtime::DASHBOARD_FRAME_OVERHEAD)
        .max(1);
    match crate::repo::dashboard::snapshot_shared(
        &state.pool,
        &state.hub,
        &state.dashboard_snapshot_cache,
        user_id,
        budget,
    )
    .await
    {
        Ok(mut snapshot) => {
            crate::routes::realtime_v3::reconcile_snapshot_statuses(state, user_id, &mut snapshot)
                .await;
            *revision += 1;
            snapshot["dashboardProtocol"] = json!("delta-v1");
            snapshot["revision"] = json!(*revision);
            wrap_send(tx, max_bytes, "snapshot", "dashboard", &snapshot)
                .await
                .is_ok()
        }
        Err(error) => {
            tracing::warn!(%error, "v3 dashboard snapshot failed");
            let _ = wrap_send(
                tx,
                max_bytes,
                "error",
                "dashboard",
                &json!({"code": "unavailable", "message": "dashboard snapshot failed"}),
            )
            .await;
            false
        }
    }
}

async fn send_snapshot_required(
    tx: &mpsc::Sender<Outbound>,
    max_bytes: usize,
    session_id: &str,
    sequence: i64,
) -> Result<(), ()> {
    let channel = format!("session:{session_id}");
    let event = crate::repo::events::protocol_event(
        session_id,
        sequence,
        "session.snapshotRequired",
        json!({"nextCursor": crate::repo::events::event_cursor(sequence)}),
    );
    wrap_send(tx, max_bytes, "event", &channel, &event).await
}

async fn send_channel_error(
    tx: &mpsc::Sender<Outbound>,
    max_bytes: usize,
    channel: &str,
    code: &str,
    message: &str,
) -> Result<(), ()> {
    wrap_send(
        tx,
        max_bytes,
        "error",
        channel,
        &json!({"code": code, "message": message}),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn send_session_replay(
    tx: &mpsc::Sender<Outbound>,
    state: &AppState,
    session_id: &str,
    user_id: &str,
    after: Option<&str>,
    client_id: &str,
    connector_online: bool,
    max_bytes: usize,
) -> Result<Option<i64>, ()> {
    let channel = format!("session:{session_id}");
    let current = match crate::repo::sessions::get_session_seq(&state.pool, session_id).await {
        Ok(Some(sequence)) => sequence,
        Ok(None) => {
            send_channel_error(
                tx,
                max_bytes,
                &channel,
                "session_not_found",
                "session not found",
            )
            .await?;
            return Ok(None);
        }
        Err(error) => {
            tracing::warn!(%error, %session_id, "v3 session sequence lookup failed");
            send_channel_error(
                tx,
                max_bytes,
                &channel,
                "unavailable",
                "session sequence lookup failed",
            )
            .await?;
            return Ok(None);
        }
    };
    let subscribed = crate::repo::events::subscribed_event(session_id, current, client_id);
    wrap_send(tx, max_bytes, "event", &channel, &subscribed).await?;
    // RuntimeLive notices are not part of the durable sequence. Send the
    // current projection once per subscription (and after every replay) so a
    // reconnected client sees pending approvals without waiting for a change.
    let notices = crate::repo::notices::list_for_session(&state.pool, session_id)
        .await
        .unwrap_or_default();
    if !notices.is_empty() {
        let event = crate::repo::events::runtime_notice_snapshot_event(session_id, &notices);
        wrap_send(tx, max_bytes, "event", &channel, &event).await?;
    }
    if let Ok(Some(usage)) = crate::repo::notices::usage_for_session(&state.pool, session_id).await
    {
        let event = crate::repo::events::runtime_usage_updated_event(session_id, current, &usage);
        wrap_send(tx, max_bytes, "event", &channel, &event).await?;
    }
    // Persisted Runtime projections are live facts: replay the latest
    // capability, catalog, planning and goal state once on subscribe so a
    // reconnecting client does not miss pushes sent while it was offline.
    match crate::repo::runtime_projections::list_for_session(&state.pool, session_id).await {
        Ok(projections) => {
            for projection in projections {
                if let Some(event) =
                    crate::repo::runtime_projections::to_event(session_id, current, &projection)
                {
                    if connector_online
                        && event.get("type").and_then(Value::as_str)
                            == Some("runtime.capability.updated")
                    {
                        continue;
                    }
                    wrap_send(tx, max_bytes, "event", &channel, &event).await?;
                }
            }
        }
        Err(error) => {
            tracing::warn!(%error, %session_id, "v3 projection snapshot lookup failed");
            send_snapshot_required(tx, max_bytes, session_id, current).await?;
        }
    }
    let Some(cursor) = after else {
        // Initial subscription has no recovery response, so include the
        // current live queue projection once when it has ever existed.
        match crate::repo::queue::read_queue(&state.pool, user_id, session_id).await {
            Ok(queue) if queue.get("revision").and_then(Value::as_i64).unwrap_or(0) > 0 => {
                let event =
                    crate::repo::events::runtime_queue_updated_event(session_id, current, &queue);
                wrap_send(tx, max_bytes, "event", &channel, &event).await?;
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, %session_id, "v3 queue projection lookup failed");
                send_snapshot_required(tx, max_bytes, session_id, current).await?;
            }
        }
        return Ok(Some(current));
    };
    match crate::repo::events::recover(&state.pool, user_id, session_id, cursor).await {
        Ok(value) if value.get("snapshotRequired").and_then(Value::as_bool) == Some(true) => {
            send_snapshot_required(tx, max_bytes, session_id, current).await?;
            Ok(Some(current))
        }
        Ok(value) => {
            if let Some(events) = value.get("events").and_then(Value::as_array) {
                for event in events {
                    wrap_send(tx, max_bytes, "event", &channel, event).await?;
                }
            }
            let next = value
                .get("nextCursor")
                .and_then(Value::as_str)
                .and_then(|cursor| crate::repo::events::parse_event_cursor(cursor).ok())
                .unwrap_or(current);
            Ok(Some(next))
        }
        Err(error) => {
            tracing::warn!(%error, %session_id, "v3 session recovery failed; requesting snapshot");
            send_snapshot_required(tx, max_bytes, session_id, current).await?;
            Ok(Some(current))
        }
    }
}

/// Best-effort cursor for a snapshot hint. A database error is never treated
/// as a missing session; the caller's known cursor is used and the failure is
/// logged instead of silently swallowed.
async fn snapshot_cursor(state: &AppState, session_id: &str, fallback: i64, context: &str) -> i64 {
    match crate::repo::sessions::get_session_seq(&state.pool, session_id).await {
        Ok(value) => value.unwrap_or(fallback),
        Err(error) => {
            tracing::warn!(%error, %session_id, %context, "v3 session cursor lookup failed");
            fallback
        }
    }
}

/// Push everything committed for one subscribed session after its cursor.
///
/// The cursor only advances to events that were actually written to the
/// socket. If the session head is ahead of the data we could deliver (a new
/// commit landed between the timeline read and the metadata read), the loop
/// catches up instead of moving the cursor past undelivered timeline items.
/// Resets, oversized replays, and failed reads all ask the client to rebuild
/// from an authoritative snapshot.
///
/// The latest authorized session view is returned so the dashboard delta can
/// reuse it instead of issuing a second query for the same commit.
async fn push_session_delta(
    tx: &mpsc::Sender<Outbound>,
    state: &AppState,
    target: &str,
    channel: &mut SessionChannel,
    max_bytes: usize,
) -> SessionDeltaOutcome {
    let channel_name = format!("session:{target}");
    for _ in 0..4 {
        let since = channel.last_seq;
        let reset = match crate::repo::sessions::get_timeline_reset_seq(&state.pool, target).await {
            Ok(value) => value.unwrap_or(0),
            Err(error) => {
                tracing::warn!(%error, %target, "v3 timeline reset lookup failed");
                let delivered =
                    send_snapshot_required_and_cursor(tx, state, max_bytes, target, channel, since)
                        .await;
                return SessionDeltaOutcome {
                    delivered,
                    latest: None,
                };
            }
        };
        if reset > since {
            let current = snapshot_cursor(state, target, reset, "reset").await;
            let delivered =
                send_snapshot_required_and_cursor(tx, state, max_bytes, target, channel, current)
                    .await;
            return SessionDeltaOutcome {
                delivered,
                latest: None,
            };
        }
        // Session timeline deltas are immutable per committed sequence and
        // cursor; connections waking up for the same hub epoch share one
        // query and one event conversion instead of each rebuilding them.
        let (items, events, has_more) = match state
            .session_delta_cache
            .timeline_since(
                &state.pool,
                state.hub.epoch(),
                target,
                since,
                DEFAULT_SESSION_REPLAY_LIMIT,
            )
            .await
        {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!(%error, %target, "v3 timeline query failed");
                let current = snapshot_cursor(state, target, since, "timeline query failed").await;
                let delivered = send_snapshot_required_and_cursor(
                    tx, state, max_bytes, target, channel, current,
                )
                .await;
                return SessionDeltaOutcome {
                    delivered,
                    latest: None,
                };
            }
        };
        if has_more {
            let current = snapshot_cursor(state, target, since, "timeline overflow").await;
            let delivered =
                send_snapshot_required_and_cursor(tx, state, max_bytes, target, channel, current)
                    .await;
            return SessionDeltaOutcome {
                delivered,
                latest: None,
            };
        }
        let mut delivered = channel.last_seq;
        for event in events {
            if wrap_send(tx, max_bytes, "event", &channel_name, &event)
                .await
                .is_err()
            {
                return SessionDeltaOutcome {
                    delivered: false,
                    latest: None,
                };
            }
            delivered = delivered.max(
                event
                    .get("sequence")
                    .and_then(Value::as_i64)
                    .unwrap_or(delivered),
            );
        }
        channel.last_seq = delivered;
        match crate::repo::sessions::get_session_unscoped(&state.pool, target).await {
            Ok(Some(session)) => {
                if session.updated_seq <= delivered {
                    return SessionDeltaOutcome {
                        delivered: true,
                        latest: Some(session),
                    };
                }
                if items.is_empty() {
                    // No timeline row carries this revision, so it is a
                    // metadata-only change. Deliver it and advance only after
                    // the write succeeds.
                    let event = crate::repo::events::protocol_event(
                        target,
                        session.updated_seq,
                        "session.meta.updated",
                        json!({"session": session}),
                    );
                    if wrap_send(tx, max_bytes, "event", &channel_name, &event)
                        .await
                        .is_err()
                    {
                        return SessionDeltaOutcome {
                            delivered: false,
                            latest: None,
                        };
                    }
                    channel.last_seq = session.updated_seq;
                    return SessionDeltaOutcome {
                        delivered: true,
                        latest: Some(session),
                    };
                }
                // Timeline rows landed after the read. Fetch the missing
                // committed rows on the next iteration instead of advancing
                // the cursor to the head.
                continue;
            }
            Ok(None) => {
                let current =
                    snapshot_cursor(state, target, delivered, "session disappeared").await;
                let delivered = send_snapshot_required_and_cursor(
                    tx, state, max_bytes, target, channel, current,
                )
                .await;
                return SessionDeltaOutcome {
                    delivered,
                    latest: None,
                };
            }
            Err(error) => {
                tracing::warn!(%error, %target, "v3 session metadata lookup failed");
                let current =
                    snapshot_cursor(state, target, delivered, "metadata lookup failed").await;
                let delivered = send_snapshot_required_and_cursor(
                    tx, state, max_bytes, target, channel, current,
                )
                .await;
                return SessionDeltaOutcome {
                    delivered,
                    latest: None,
                };
            }
        }
    }
    let current = snapshot_cursor(state, target, channel.last_seq, "replay limit").await;
    let delivered =
        send_snapshot_required_and_cursor(tx, state, max_bytes, target, channel, current).await;
    SessionDeltaOutcome {
        delivered,
        latest: None,
    }
}

async fn send_snapshot_required_and_cursor(
    tx: &mpsc::Sender<Outbound>,
    _state: &AppState,
    max_bytes: usize,
    session_id: &str,
    channel: &mut SessionChannel,
    sequence: i64,
) -> bool {
    // The snapshotRequired event tells the client to rebuild from an
    // authoritative snapshot; align the live cursor so the next commit does
    // not replay already-deleted rows.
    channel.last_seq = sequence.max(channel.last_seq);
    send_snapshot_required(tx, max_bytes, session_id, sequence)
        .await
        .is_ok()
}

#[derive(Default)]
struct HubBatch {
    committed: BTreeMap<String, i64>,
    notices: Vec<(String, String)>,
    queue_changed: BTreeSet<String>,
    projections: BTreeMap<String, BTreeSet<String>>,
    usage_changed: BTreeSet<String>,
    lagged: bool,
    closed: bool,
}

fn absorb_hub_event(owner_id: &str, event: HubEvent, batch: &mut HubBatch) {
    match event {
        HubEvent::SessionCommitted {
            user_id,
            session_id,
            seq,
            ..
        } => {
            if user_id == owner_id {
                batch
                    .committed
                    .entry(session_id)
                    .and_modify(|last| *last = (*last).max(seq))
                    .or_insert(seq);
            }
        }
        HubEvent::RuntimeNoticeChanged {
            user_id,
            session_id,
            notice_id,
        } => {
            if user_id == owner_id {
                batch.notices.push((session_id, notice_id));
            }
        }
        HubEvent::SessionQueueChanged {
            user_id,
            session_id,
        } => {
            if user_id == owner_id {
                batch.queue_changed.insert(session_id);
            }
        }
        HubEvent::RuntimeProjectionChanged {
            user_id,
            session_id,
            kind,
        } => {
            if user_id == owner_id {
                batch
                    .projections
                    .entry(session_id)
                    .or_default()
                    .insert(kind);
            }
        }
        HubEvent::RuntimeUsageChanged {
            user_id,
            session_id,
        } => {
            if user_id == owner_id {
                batch.usage_changed.insert(session_id);
            }
        }
    }
}

fn collect_hub_batch(
    receiver: &mut broadcast::Receiver<HubEvent>,
    owner_id: &str,
    first: Result<HubEvent, broadcast::error::RecvError>,
    hub: &Hub,
) -> HubBatch {
    let mut batch = HubBatch::default();
    match first {
        Ok(event) => absorb_hub_event(owner_id, event, &mut batch),
        Err(broadcast::error::RecvError::Lagged(_)) => {
            hub.record_lag();
            batch.lagged = true;
            return batch;
        }
        Err(broadcast::error::RecvError::Closed) => {
            batch.closed = true;
            return batch;
        }
    }
    let mut drained = 0;
    while drained < HUB_BATCH_LIMIT {
        match receiver.try_recv() {
            Ok(event) => {
                absorb_hub_event(owner_id, event, &mut batch);
                drained += 1;
            }
            Err(broadcast::error::TryRecvError::Empty) => break,
            Err(broadcast::error::TryRecvError::Lagged(_)) => {
                hub.record_lag();
                batch.lagged = true;
                break;
            }
            Err(broadcast::error::TryRecvError::Closed) => {
                batch.closed = true;
                break;
            }
        }
    }
    batch
}

async fn handle_control(
    socket: WebSocket,
    state: AppState,
    owner_id: String,
    default_client_id: String,
) {
    state.hub.add_connection();
    let (mut sink, mut stream) = socket.split();
    let mut receiver = state.hub.subscribe();
    let max_bytes = state.config.max_ws_message_bytes;
    let (tx, mut outbound) = mpsc::channel::<Outbound>(OUTBOUND_CAPACITY);
    let writer_state = state.clone();
    let mut writer = tokio::spawn(async move {
        while let Some(frame) = outbound.recv().await {
            match frame {
                Outbound::Text(text) => {
                    let len = text.len();
                    if sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                    writer_state.hub.record_bytes(len);
                }
                Outbound::Close(code, reason) => {
                    let _ = sink
                        .send(Message::Close(Some(CloseFrame {
                            code,
                            reason: reason.into(),
                        })))
                        .await;
                    break;
                }
            }
        }
    });
    let mut dashboard = false;
    let mut dashboard_revision: i64 = 0;
    let mut sessions: HashMap<String, SessionChannel> = HashMap::new();
    let mut session_generations: HashMap<String, u64> = HashMap::new();
    let mut session_tasks: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
    let mut next_generation: u64 = 0;
    let (subscribe_done_tx, mut subscribe_done_rx) =
        mpsc::channel::<SubscribeDone>(SUBSCRIBE_DONE_CAPACITY);

    let ready = json!({
        "type": "realtime.ready",
        "protocol": V3_PROTOCOL,
        "connectionId": format!("rtc_{}", crate::repo::accounts::random_salt()),
        "serverTime": crate::time::utc_now(),
    });
    if enqueue_json(&tx, max_bytes, &ready).await.is_err() {
        writer.abort();
        let _ = writer.await;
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
            _ = &mut writer => {
                break;
            }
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
                            if !send_dashboard_snapshot(&tx, &state, &owner_id, max_bytes, &mut dashboard_revision).await {
                                break;
                            }
                        } else if let Some(session_id) = channel.strip_prefix("session:") {
                            let client_id = value
                                .get("clientId")
                                .and_then(Value::as_str)
                                .unwrap_or(&default_client_id)
                                .to_string();
                            let after = value.get("cursor").and_then(Value::as_str).map(str::to_string);
                            let session_id = session_id.to_string();
                            next_generation += 1;
                            let generation = next_generation;
                            session_generations.insert(session_id.clone(), generation);
                            if let Some(previous) = session_tasks.remove(&session_id) {
                                previous.abort();
                            }
                            let task_state = state.clone();
                            let task_tx = tx.clone();
                            let task_done = subscribe_done_tx.clone();
                            let owner = owner_id.clone();
                            let channel_name = format!("session:{session_id}");
                            let task_session_id = session_id.clone();
                            let task = tokio::spawn(async move {
                                let connector_online = match crate::repo::sessions::get_session(
                                    &task_state.pool,
                                    &owner,
                                    &task_session_id,
                                )
                                .await
                                {
                                    Ok(Some(session)) => session.connector_status == "online",
                                    Ok(None) => {
                                        let _ = send_channel_error(
                                            &task_tx,
                                            max_bytes,
                                            &channel_name,
                                            "session_not_found",
                                            "session not found",
                                        )
                                        .await;
                                        return;
                                    }
                                    Err(error) => {
                                        tracing::warn!(%error, %task_session_id, "v3 session ownership lookup failed");
                                        let _ = send_channel_error(
                                            &task_tx,
                                            max_bytes,
                                            &channel_name,
                                            "unavailable",
                                            "session lookup failed",
                                        )
                                        .await;
                                        return;
                                    }
                                };
                                if let Ok(last_seq) = send_session_replay(
                                    &task_tx,
                                    &task_state,
                                    &task_session_id,
                                    &owner,
                                    after.as_deref(),
                                    &client_id,
                                    connector_online,
                                    max_bytes,
                                )
                                .await
                                {
                                    let _ = task_done
                                        .send(SubscribeDone {
                                            session_id: task_session_id,
                                            generation,
                                            last_seq,
                                        })
                                        .await;
                                }
                            });
                            session_tasks.insert(session_id, task);
                        }
                    }
                    Some("unsubscribe") => {
                        if let Some(channel) = value.get("channel").and_then(Value::as_str) {
                            if channel == "dashboard" {
                                dashboard = false;
                            } else if let Some(session_id) = channel.strip_prefix("session:") {
                                session_generations.remove(session_id);
                                if let Some(task) = session_tasks.remove(session_id) {
                                    task.abort();
                                }
                                sessions.remove(session_id);
                            }
                        }
                    }
                    Some("ping") => {
                        let sent = enqueue_json(&tx, max_bytes, &json!({
                            "type": "pong",
                            "serverTime": crate::time::utc_now(),
                        })).await.is_ok();
                        if !sent {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            completed = subscribe_done_rx.recv() => {
                let Some(completed) = completed else { continue; };
                if session_generations.get(&completed.session_id) != Some(&completed.generation) {
                    continue;
                }
                session_tasks.remove(&completed.session_id);
                let Some(last_seq) = completed.last_seq else { continue; };
                sessions.insert(completed.session_id.clone(), SessionChannel { last_seq });
                if let Some(channel) = sessions.get_mut(&completed.session_id) {
                    let outcome = push_session_delta(&tx, &state, &completed.session_id, channel, max_bytes).await;
                    if !outcome.delivered {
                        break;
                    }
                }
            }
            received = receiver.recv() => {
                let batch = collect_hub_batch(&mut receiver, &owner_id, received, &state.hub);
                if batch.closed { break; }
                if batch.lagged {
                    if dashboard
                        && !send_dashboard_snapshot(&tx, &state, &owner_id, max_bytes, &mut dashboard_revision).await
                    {
                        break;
                    }
                    let mut send_failed = false;
                    for (session_id, channel) in sessions.iter_mut() {
                        let current = snapshot_cursor(&state, session_id, channel.last_seq, "hub lag").await;
                        channel.last_seq = current;
                        if send_snapshot_required(&tx, max_bytes, session_id, current)
                            .await
                            .is_err()
                        {
                            send_failed = true;
                            break;
                        }
                    }
                    if send_failed { break; }
                    continue;
                }
                if !batch.notices.is_empty() {
                    let mut by_session: BTreeMap<String, Vec<String>> = BTreeMap::new();
                    for (session_id, notice_id) in batch.notices {
                        by_session.entry(session_id).or_default().push(notice_id);
                    }
                    let mut send_failed = false;
                    for (session_id, notice_ids) in by_session {
                        if !sessions.contains_key(&session_id) { continue; }
                        let Ok(notices) =
                            crate::repo::notices::list_for_session(&state.pool, &session_id).await
                        else {
                            continue;
                        };
                        for notice_id in notice_ids {
                            let Some(notice) = notices.iter().find(|notice| {
                                notice.get("noticeId").and_then(Value::as_str)
                                    == Some(notice_id.as_str())
                            }) else {
                                continue;
                            };
                            let event = crate::repo::events::runtime_notice_updated_event(
                                &session_id,
                                notice.clone(),
                            );
                            if wrap_send(
                                &tx,
                                max_bytes,
                                "event",
                                &format!("session:{session_id}"),
                                &event,
                            )
                            .await
                            .is_err()
                            {
                                send_failed = true;
                                break;
                            }
                        }
                        if send_failed { break; }
                    }
                    if send_failed { break; }
                }
                if !batch.usage_changed.is_empty() {
                    let mut send_failed = false;
                    for session_id in batch.usage_changed {
                        if !sessions.contains_key(&session_id) {
                            continue;
                        }
                        let Ok(Some(usage)) =
                            crate::repo::notices::usage_for_session(&state.pool, &session_id).await
                        else {
                            continue;
                        };
                        let current =
                            snapshot_cursor(&state, &session_id, 0, "usage event").await;
                        let event = crate::repo::events::runtime_usage_updated_event(
                            &session_id,
                            current,
                            &usage,
                        );
                        if wrap_send(
                            &tx,
                            max_bytes,
                            "event",
                            &format!("session:{session_id}"),
                            &event,
                        )
                        .await
                        .is_err()
                        {
                            send_failed = true;
                            break;
                        }
                    }
                    if send_failed { break; }
                }
                if !batch.queue_changed.is_empty() {
                    let mut send_failed = false;
                    for session_id in batch.queue_changed {
                        if !sessions.contains_key(&session_id) {
                            continue;
                        }
                        let queue =
                            match crate::repo::queue::read_queue(&state.pool, &owner_id, &session_id)
                                .await
                            {
                                Ok(queue) => queue,
                                Err(error) => {
                                    tracing::warn!(%error, %session_id, "v3 queue projection read failed");
                                    let current = snapshot_cursor(
                                        &state,
                                        &session_id,
                                        0,
                                        "queue projection failed",
                                    )
                                    .await;
                                    if send_snapshot_required(
                                        &tx,
                                        max_bytes,
                                        &session_id,
                                        current,
                                    )
                                    .await
                                    .is_err()
                                    {
                                        send_failed = true;
                                        break;
                                    }
                                    continue;
                                }
                            };
                        if queue.get("revision").and_then(Value::as_i64).unwrap_or(0) <= 0 {
                            continue;
                        }
                        let current = snapshot_cursor(
                            &state,
                            &session_id,
                            0,
                            "queue projection event",
                        )
                        .await;
                        let event = crate::repo::events::runtime_queue_updated_event(
                            &session_id,
                            current,
                            &queue,
                        );
                        if wrap_send(
                            &tx,
                            max_bytes,
                            "event",
                            &format!("session:{session_id}"),
                            &event,
                        )
                        .await
                        .is_err()
                        {
                            send_failed = true;
                            break;
                        }
                    }
                    if send_failed { break; }
                }
                if !batch.projections.is_empty() {
                    let mut send_failed = false;
                    for (session_id, kinds) in batch.projections {
                        if !sessions.contains_key(&session_id) { continue; }
                        let current = snapshot_cursor(&state, &session_id, 0, "projection event").await;
                        for kind in kinds {
                            let payload = match crate::repo::runtime_projections::latest(
                                &state.pool,
                                &session_id,
                                &kind,
                            )
                            .await
                            {
                                Ok(Some(payload)) => payload,
                                Ok(None) => continue,
                                Err(error) => {
                                    tracing::warn!(%error, %session_id, "v3 projection lookup failed");
                                    send_failed = send_snapshot_required(
                                        &tx,
                                        max_bytes,
                                        &session_id,
                                        current,
                                    )
                                    .await
                                    .is_err();
                                    break;
                                }
                            };
                            let Some(event) = crate::repo::runtime_projections::to_event(
                                &session_id,
                                current,
                                &payload,
                            ) else {
                                continue;
                            };
                            if wrap_send(
                                &tx,
                                max_bytes,
                                "event",
                                &format!("session:{session_id}"),
                                &event,
                            )
                            .await
                            .is_err()
                            {
                                send_failed = true;
                                break;
                            }
                        }
                        if send_failed { break; }
                    }
                    if send_failed { break; }
                }
                if batch.committed.is_empty() { continue; }
                let single_seq = if batch.committed.len() == 1 {
                    batch.committed.values().next().copied()
                } else {
                    None
                };
                let committed: Vec<String> = batch.committed.into_keys().collect();
                // Deliver the currently viewed session(s) before the dashboard work so
                // dashboard projection cannot delay the active conversation.
                let mut send_failed = false;
                let mut dashboard_latest: Option<SessionView> = None;
                for target in &committed {
                    let Some(channel) = sessions.get_mut(target) else { continue; };
                    let outcome = push_session_delta(&tx, &state, target, channel, max_bytes).await;
                    if !outcome.delivered {
                        send_failed = true;
                        break;
                    }
                    if let Some(session) = outcome.latest.as_ref() {
                        state.dashboard_snapshot_cache.put_session_view(&owner_id, session);
                    }
                    if committed.len() == 1 {
                        dashboard_latest = outcome.latest;
                    }
                }
                if send_failed { break; }
                if dashboard {
                    let delta = if committed.len() == 1 {
                        match dashboard_latest.as_ref() {
                            Some(session) => crate::repo::dashboard::delta_from_session(
                                session,
                                state.config.max_dashboard_delta_bytes,
                            ),
                            None => match crate::repo::dashboard::delta_for_session_cached(
                                &state.pool,
                                &state.dashboard_snapshot_cache,
                                &owner_id,
                                &committed[0],
                                single_seq.unwrap_or(0),
                                state.config.max_dashboard_delta_bytes,
                            )
                            .await
                            {
                                Ok(value) => value,
                                Err(error) => {
                                    tracing::warn!(%error, "v3 dashboard delta failed");
                                    None
                                }
                            },
                        }
                    } else {
                        match crate::repo::dashboard::delta(
                            &state.pool,
                            &owner_id,
                            &committed,
                            state.config.max_dashboard_delta_bytes,
                        )
                        .await
                        {
                            Ok(value) => value,
                            Err(error) => {
                                tracing::warn!(%error, "v3 dashboard delta failed");
                                None
                            }
                        }
                    };
                    match delta {
                        Some(mut payload) => {
                            dashboard_revision += 1;
                            payload["dashboardProtocol"] = json!("delta-v1");
                            payload["revision"] = json!(dashboard_revision);
                            if wrap_send(&tx, max_bytes, "delta", "dashboard", &payload)
                                .await
                                .is_err()
                            {
                                break;
                            }
                        }
                        None => {
                            if !send_dashboard_snapshot(
                                &tx,
                                &state,
                                &owner_id,
                                max_bytes,
                                &mut dashboard_revision,
                            )
                            .await
                            {
                                break;
                            }
                        }
                    }
                }
            }
            _ = keepalive.tick() => {
                let message = json!({"type": "keepalive", "serverTime": crate::time::utc_now()});
                if enqueue_json(&tx, max_bytes, &message).await.is_err() { break; }
            }
        }
    }
    for (_, task) in session_tasks {
        task.abort();
    }
    drop(tx);
    drop(subscribe_done_tx);
    writer.abort();
    let _ = writer.await;
    state.hub.remove_connection();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn committed(user: &str, session: &str) -> HubEvent {
        HubEvent::SessionCommitted {
            user_id: user.to_string(),
            session_id: session.to_string(),
            seq: 1,
            item_ids: Vec::new(),
        }
    }

    #[tokio::test]
    async fn hub_batch_merges_repeated_sessions_and_ignores_other_users() {
        let hub = Hub::new(32);
        let mut receiver = hub.subscribe();
        hub.publish(committed("u1", "s1"));
        hub.publish(committed("u1", "s1"));
        hub.publish(committed("u1", "s2"));
        hub.publish(committed("u2", "other"));
        hub.publish(HubEvent::RuntimeNoticeChanged {
            user_id: "u1".to_string(),
            session_id: "s1".to_string(),
            notice_id: "n1".to_string(),
        });
        let first = receiver.recv().await.expect("first hint");
        let batch = collect_hub_batch(&mut receiver, "u1", Ok(first), &hub);
        assert_eq!(
            batch.committed.keys().cloned().collect::<BTreeSet<_>>(),
            BTreeSet::from(["s1".to_string(), "s2".to_string()])
        );
        assert_eq!(batch.notices.len(), 1);
        assert!(batch.queue_changed.is_empty());
        assert!(!batch.lagged && !batch.closed);
    }
}
