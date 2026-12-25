use crate::error::ApiError;
use crate::repo::events::event_cursor;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::Json;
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
    let (mut sessions, has_more, next_cursor) = crate::repo::sessions::list_sessions(
        &state.pool,
        &user_id,
        query.archived.unwrap_or(false),
        query.limit.unwrap_or(100),
        query.cursor.as_deref(),
    )
    .await?;
    crate::repo::session_runtime::reconcile_active_statuses(&state, &user_id, &mut sessions).await;
    Ok(Json(json!({
        "sessions": sessions,
        "hasMore": has_more,
        "nextCursor": next_cursor,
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
        "notices": crate::repo::notices::list_for_session(&state.pool, &session_id).await?,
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
    #[serde(default)]
    pub attachments: Vec<crate::repo::attachments::AttachmentRefInput>,
}

const MESSAGE_OPERATION_LEASE: std::time::Duration = std::time::Duration::from_secs(120);

fn may_have_executed(error: &ApiError) -> bool {
    if error.status == axum::http::StatusCode::GATEWAY_TIMEOUT {
        return true;
    }
    error
        .detail
        .get("code")
        .and_then(Value::as_str)
        .is_some_and(|code| matches!(code, "connector_timeout" | "outcome_unknown"))
}

async fn finish_message_operation(
    state: &AppState,
    session_id: &str,
    client_message_id: &str,
    owner: &str,
    result: Result<Value, ApiError>,
) -> Result<Value, ApiError> {
    match result {
        Ok(body) => {
            // A nested `result.ok=false` is a runtime rejection: nothing ran,
            // so drop the receipt and let the user retry the same key.
            let rejected = body
                .get("result")
                .and_then(|result| result.get("ok"))
                .and_then(Value::as_bool)
                == Some(false);
            let stored = if rejected {
                crate::repo::message_operations::fail_known(
                    &state.pool,
                    session_id,
                    client_message_id,
                    owner,
                )
                .await
                .map(|_| ())
            } else {
                crate::repo::message_operations::complete(
                    &state.pool,
                    session_id,
                    client_message_id,
                    owner,
                    200,
                    &body,
                )
                .await
                .map(|_| ())
            };
            if let Err(error) = stored {
                tracing::error!(%error, %session_id, "failed to store accepted message operation");
            }
            Ok(body)
        }
        Err(error) => {
            let stored = if may_have_executed(&error) {
                crate::repo::message_operations::release_unknown(
                    &state.pool,
                    session_id,
                    client_message_id,
                    owner,
                )
                .await
            } else {
                crate::repo::message_operations::fail_known(
                    &state.pool,
                    session_id,
                    client_message_id,
                    owner,
                )
                .await
            };
            if let Err(store_error) = stored {
                tracing::error!(%store_error, %session_id, "failed to update message operation");
            }
            Err(error)
        }
    }
}

/// Run a runtime send/steer under `clientMessageId` idempotency. The dispatch
/// future runs in a detached task so a timed-out client cannot cancel the RPC
/// halfway and leave an executed operation without a receipt.
#[allow(clippy::too_many_arguments)]
async fn run_idempotent_message(
    state: AppState,
    session_id: String,
    method: &'static str,
    content: &str,
    queue: Option<&str>,
    client_message_id: Option<&str>,
    attachment_ids: &[String],
    dispatch: impl std::future::Future<Output = Result<Value, ApiError>> + Send + 'static,
) -> Result<Json<Value>, ApiError> {
    let Some(client_message_id) = client_message_id.filter(|value| !value.is_empty()) else {
        return Ok(Json(dispatch.await?));
    };
    let hash =
        crate::repo::message_operations::request_hash(method, content, queue, attachment_ids);
    match crate::repo::message_operations::begin(
        &state.pool,
        &session_id,
        client_message_id,
        method,
        &hash,
        MESSAGE_OPERATION_LEASE,
    )
    .await?
    {
        crate::repo::message_operations::BeginOutcome::Accepted { body, .. } => Ok(Json(body)),
        crate::repo::message_operations::BeginOutcome::Conflict => Err(ApiError::coded(
            axum::http::StatusCode::CONFLICT,
            "idempotency_key_conflict",
            "clientMessageId was already used with a different request",
        )),
        crate::repo::message_operations::BeginOutcome::InProgress => Err(ApiError::coded(
            axum::http::StatusCode::CONFLICT,
            "message_in_progress",
            "the message is already being sent",
        )),
        crate::repo::message_operations::BeginOutcome::Proceed { owner } => {
            let task_state = state.clone();
            let task_session = session_id.clone();
            let task_client_id = client_message_id.to_string();
            let task_owner = owner.clone();
            let task = tokio::spawn(async move {
                let result = dispatch.await;
                finish_message_operation(
                    &task_state,
                    &task_session,
                    &task_client_id,
                    &task_owner,
                    result,
                )
                .await
            });
            match task.await {
                Ok(result) => Ok(Json(result?)),
                Err(error) => {
                    if let Err(store_error) = crate::repo::message_operations::release_unknown(
                        &state.pool,
                        &session_id,
                        client_message_id,
                        &owner,
                    )
                    .await
                    {
                        tracing::error!(%store_error, %session_id, "failed to release message operation");
                    }
                    tracing::error!(%error, %session_id, "message dispatch task failed");
                    Err(ApiError::internal("message dispatch failed"))
                }
            }
        }
    }
}

async fn dispatch_runtime_message(
    state: AppState,
    user_id: String,
    session_id: String,
    content: String,
    queue_mode: Option<String>,
    client_message_id: Option<String>,
    attachments: Vec<crate::repo::attachments::AttachmentRecord>,
) -> Result<Value, ApiError> {
    let send_lock =
        crate::repo::queue::SessionSendLock::try_acquire(&state.session_send_pool, &session_id)
            .await?;
    let session =
        match crate::repo::sessions::get_session(&state.pool, &user_id, &session_id).await? {
            Some(session) => session,
            None => {
                drop(send_lock);
                return Err(ApiError::not_found("session not found"));
            }
        };
    let busy = crate::repo::queue::is_busy_status(&session.status);
    let queue_mode = queue_mode.as_deref();
    if queue_mode.is_some_and(|mode| matches!(mode, "auto" | "interrupt"))
        && (send_lock.is_none()
            || busy
            || crate::repo::queue::has_items(&state.pool, &session_id).await?)
    {
        drop(send_lock);
        let at_head = queue_mode == Some("interrupt");
        let client_message_id = client_message_id
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| format!("queue_{}", crate::repo::accounts::random_hex(16)));
        let (item, queue, _created) = crate::repo::queue::enqueue(
            &state.pool,
            &session_id,
            &user_id,
            &client_message_id,
            &content,
            at_head,
            &crate::repo::attachments::timeline_payloads(&attachments),
        )
        .await?;
        state.publish(crate::hub::HubEvent::SessionQueueChanged {
            user_id: user_id.clone(),
            session_id: session_id.clone(),
        });
        state.wake_queue();
        return Ok(json!({
            "ok": true,
            "result": {
                "delivery": "queued",
                "item": item,
                "queuePosition": item["position"],
                "queue": queue,
            },
            "error": null,
        }));
    }
    let Some(send_lock) = send_lock else {
        return Err(ApiError::coded(
            axum::http::StatusCode::CONFLICT,
            "session_busy",
            "another message is being sent to this session",
        ));
    };
    if busy {
        send_lock.release().await?;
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
        &content,
        client_message_id.as_deref(),
        &attachments,
    )
    .await;
    send_lock.release().await?;
    let result = result?;
    Ok(json!({"ok": true, "result": result, "error": null}))
}

async fn dispatch_runtime_steer(
    state: AppState,
    user_id: String,
    session_id: String,
    content: String,
    client_message_id: Option<String>,
    attachments: Vec<crate::repo::attachments::AttachmentRecord>,
) -> Result<Value, ApiError> {
    let send_lock =
        crate::repo::queue::SessionSendLock::try_acquire(&state.session_send_pool, &session_id)
            .await?
            .ok_or_else(|| {
                ApiError::coded(
                    axum::http::StatusCode::CONFLICT,
                    "session_busy",
                    "another message is being sent to this session",
                )
            })?;
    let result = crate::repo::sessions::steer_runtime_session(
        &state,
        &user_id,
        &session_id,
        &content,
        client_message_id.as_deref(),
        &attachments,
    )
    .await;
    send_lock.release().await?;
    let result = result?;
    Ok(json!({"ok": true, "result": result, "error": null}))
}

pub async fn runtime_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<MessageCreateRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let attachment_ids: Vec<String> = payload
        .attachments
        .iter()
        .map(|attachment| attachment.file_id.clone())
        .collect();
    if payload.content.is_empty() && attachment_ids.is_empty() {
        return Err(ApiError::unprocessable(
            "content or attachments is required",
        ));
    }
    if !matches!(
        payload.queue.as_deref(),
        None | Some("never") | Some("auto") | Some("interrupt")
    ) {
        return Err(ApiError::unprocessable(
            "queue must be auto, interrupt or never",
        ));
    }
    if crate::repo::sessions::get_session(&state.pool, &user_id, &session_id)
        .await?
        .is_none()
    {
        return Err(ApiError::not_found("session not found"));
    }
    let attachments =
        crate::repo::attachments::resolve(&state, &session_id, &attachment_ids).await?;
    let client_message_id = payload
        .client_message_id
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let dispatch = dispatch_runtime_message(
        state.clone(),
        user_id,
        session_id.clone(),
        payload.content.clone(),
        payload.queue.clone(),
        client_message_id.clone(),
        attachments,
    );
    run_idempotent_message(
        state,
        session_id,
        "send",
        &payload.content,
        payload.queue.as_deref(),
        client_message_id.as_deref(),
        &attachment_ids,
        dispatch,
    )
    .await
}

pub async fn runtime_steer(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<MessageCreateRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let attachment_ids: Vec<String> = payload
        .attachments
        .iter()
        .map(|attachment| attachment.file_id.clone())
        .collect();
    if payload.content.is_empty() && attachment_ids.is_empty() {
        return Err(ApiError::unprocessable(
            "content or attachments is required",
        ));
    }
    if crate::repo::sessions::get_session(&state.pool, &user_id, &session_id)
        .await?
        .is_none()
    {
        return Err(ApiError::not_found("session not found"));
    }
    let attachments =
        crate::repo::attachments::resolve(&state, &session_id, &attachment_ids).await?;
    let client_message_id = payload
        .client_message_id
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let dispatch = dispatch_runtime_steer(
        state.clone(),
        user_id,
        session_id.clone(),
        payload.content.clone(),
        client_message_id.clone(),
        attachments,
    );
    run_idempotent_message(
        state,
        session_id,
        "steer",
        &payload.content,
        None,
        client_message_id.as_deref(),
        &attachment_ids,
        dispatch,
    )
    .await
}

pub async fn runtime_interrupt(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let expected_run_id = if body.is_empty() {
        None
    } else {
        let value: Value = serde_json::from_slice(&body)
            .map_err(|_| ApiError::unprocessable("interrupt body must be JSON"))?;
        value
            .get("expectedRunId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let result = crate::repo::sessions::interrupt_runtime_session(
        &state,
        &user_id,
        &session_id,
        expected_run_id.as_deref(),
    )
    .await?;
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

pub async fn runtime_usage(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    // Ownership check: other users' sessions are indistinguishable from
    // missing ones; an owned session with no reported usage returns null.
    crate::repo::sessions::get_session(&state.pool, &user_id, &session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    // Stable shape (docs/api/session-run-targets.md, `aa_contract::display`):
    // `usage` is the snapshot itself (`contextTokens` / `contextWindow` /
    // `model` at the top of `usage`) or null when nothing was reported yet.
    let stored = crate::repo::notices::usage_for_session(&state.pool, &session_id).await?;
    let usage = stored
        .as_ref()
        .and_then(|payload| payload.get("usage"))
        .filter(|value| value.is_object())
        .cloned();
    let updated_at = stored
        .as_ref()
        .and_then(|payload| payload.get("updatedAt"))
        .cloned()
        .unwrap_or(Value::Null);
    Ok(Json(json!({
        "sessionId": session_id,
        "usage": usage,
        "updatedAt": updated_at,
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn runtime_notice_respond(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((session_id, notice_id)): Path<(String, String)>,
    Json(payload): Json<InteractionRespondRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let input_data = payload.input.clone().unwrap_or_else(|| json!({}));
    if let Some(response) = crate::repo::trust_retry::handle_server_trust_respond(
        &state,
        &user_id,
        &session_id,
        &notice_id,
        &payload.action_id,
        &input_data,
    )
    .await?
    {
        return Ok(Json(response));
    }
    let mut extra = serde_json::Map::new();
    extra.insert("noticeId".to_string(), json!(notice_id));
    extra.insert("actionId".to_string(), json!(payload.action_id));
    extra.insert("inputData".to_string(), input_data);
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
    // Claude transcripts are the source of truth for a Claude session's
    // existence: when the Connector reports the full local transcript list
    // and this session's external id is missing from it, the source is gone.
    if session.runtime == "claude" {
        if let (Some(external), Some(ids)) = (
            session.external_session_id.as_deref(),
            result.get("transcripts").and_then(Value::as_array),
        ) {
            if !ids.iter().any(|id| id.as_str() == Some(external)) {
                if let Ok(seq) = sqlx::query_scalar::<_, i64>(
                    "UPDATE sessions SET source_state = 'missing', \
                     source_state_reason = 'claude.transcript missing', \
                     source_state_at = $2, source_observation_origin = 'session.sync', \
                     archived = CASE WHEN archived = 0 AND kind <> 'subagent' THEN 1 ELSE archived END, \
                     archived_at = COALESCE(archived_at, $2), updated_at = $2 WHERE id = $1 \
                     RETURNING updated_seq",
                )
                .bind(&session_id)
                .bind(crate::time::utc_now())
                .fetch_optional(&state.pool)
                .await
                {
                    if let Some(seq) = seq {
                        state.publish(crate::hub::HubEvent::SessionCommitted {
                            user_id: user_id.clone(),
                            session_id: session_id.clone(),
                            seq,
                            item_ids: Vec::new(),
                        });
                    }
                }
            }
        }
    }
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
