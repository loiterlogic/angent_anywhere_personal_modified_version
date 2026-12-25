//! Background dispatcher for the server-owned session message queue.
//!
//! Leadership is a PostgreSQL session advisory lock so multiple aa-server
//! processes never race to dispatch the same queue. Enqueue and session-idle
//! events call [`AppState::wake_queue`] for immediate dispatch; the periodic
//! tick is only a recovery sweep for missed wakes and stale `sending` rows.
//! The row-level `queued -> sending` transition remains the final guard.

use crate::state::AppState;
use futures_util::FutureExt;
use sqlx::{Connection, PgConnection};
use std::collections::{HashSet, VecDeque};
use std::time::Duration;
use tokio::task::JoinSet;

const SWEEP_INTERVAL: Duration = Duration::from_secs(30);
const STALE_SEND_SECONDS: i64 = 120;
/// Matches the dedicated `session_send_pool` so waiting dispatch tasks do not
/// queue on connection acquisition behind a slow session.
const MAX_CONCURRENT_DISPATCH: usize = 4;
// Queue dispatch is an interactive session write and shares its Server RPC
// budget with the direct send path.
const DISPATCH_TIMEOUT: Duration = crate::repo::sessions::SESSION_WRITE_RPC_TIMEOUT;
const QUEUE_LEADER_LOCK_ID: i64 = 0x4141_5155_4555_4501;

/// Spawn the leader loop. Returns the join handle for tests.
pub fn spawn(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(SWEEP_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut leader: Option<PgConnection> = None;
        let mut pending: VecDeque<String> = VecDeque::new();
        let mut in_flight: HashSet<String> = HashSet::new();
        let mut tasks: JoinSet<(String, Result<bool, String>)> = JoinSet::new();
        loop {
            if leader.is_none() {
                match acquire_leadership(&state).await {
                    Ok(Some(connection)) => {
                        tracing::info!("queue dispatcher acquired PostgreSQL leadership lock");
                        leader = Some(connection);
                        refresh_pending(&state, &mut pending, &in_flight).await;
                        interval.reset();
                    }
                    Ok(None) => {
                        // Another instance owns dispatch; retry after a short pause.
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        continue;
                    }
                    Err(error) => {
                        tracing::warn!(%error, "queue dispatcher leadership acquisition failed");
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        continue;
                    }
                }
            }
            if leader.is_some() {
                while in_flight.len() < MAX_CONCURRENT_DISPATCH {
                    let Some(session_id) = pending.pop_front() else {
                        break;
                    };
                    if !in_flight.insert(session_id.clone()) {
                        continue;
                    }
                    let task_state = state.clone();
                    tasks.spawn(async move {
                        let result =
                            std::panic::AssertUnwindSafe(drain_once(&task_state, &session_id))
                                .catch_unwind()
                                .await
                                .unwrap_or_else(|_| Err("queue dispatch panicked".to_string()));
                        (session_id, result)
                    });
                }
            }
            tokio::select! {
                joined = tasks.join_next(), if !tasks.is_empty() => {
                    match joined {
                        Some(Ok((session_id, result))) => {
                            in_flight.remove(&session_id);
                            if let Err(error) = result {
                                tracing::debug!(%session_id, %error, "queue drain failed");
                            }
                        }
                        Some(Err(error)) => {
                            tracing::warn!(%error, "queue dispatch task failed");
                        }
                        None => {}
                    }
                }
                _ = state.queue_wake.notified() => {
                    if leader.is_some() {
                        refresh_pending(&state, &mut pending, &in_flight).await;
                    }
                }
                _ = interval.tick() => {
                    // The advisory lock lives on this connection. Verify it is
                    // still alive before using leadership after an idle period.
                    let alive = match leader.as_mut() {
                        Some(connection) => {
                            sqlx::query_scalar::<_, i32>("SELECT 1")
                                .fetch_one(&mut *connection)
                                .await
                                .is_ok()
                        }
                        None => false,
                    };
                    if !alive {
                        tracing::warn!("queue dispatcher lost PostgreSQL leadership connection");
                        leader = None;
                        continue;
                    }
                    refresh_pending(&state, &mut pending, &in_flight).await;
                }
            }
        }
    })
}

async fn acquire_leadership(state: &AppState) -> Result<Option<PgConnection>, sqlx::Error> {
    let mut connection = PgConnection::connect(&state.config.database_url).await?;
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(QUEUE_LEADER_LOCK_ID)
        .fetch_one(&mut connection)
        .await?;
    if locked {
        Ok(Some(connection))
    } else {
        Ok(None)
    }
}

async fn refresh_pending(
    state: &AppState,
    pending: &mut VecDeque<String>,
    in_flight: &HashSet<String>,
) {
    if let Ok(failed) = crate::repo::queue::fail_stale_sends(&state.pool, STALE_SEND_SECONDS).await
    {
        for session_id in failed {
            publish_queue(state, &session_id).await;
        }
    }
    let sessions = match crate::repo::queue::list_sessions_with_queue(&state.pool, 500).await {
        Ok(sessions) => sessions,
        Err(error) => {
            tracing::warn!(%error, "queue sweep failed to list sessions");
            return;
        }
    };
    for session_id in sessions {
        if !in_flight.contains(&session_id) && !pending.contains(&session_id) {
            pending.push_back(session_id);
        }
    }
}

/// One dispatch attempt for a session: send the head when the session is idle.
pub async fn drain_once(state: &AppState, session_id: &str) -> Result<bool, String> {
    let Some(send_lock) =
        crate::repo::queue::SessionSendLock::try_acquire(&state.session_send_pool, session_id)
            .await
            .map_err(|error| error.to_string())?
    else {
        // Another sender owns this session. Retry shortly instead of waiting
        // for the periodic recovery sweep.
        let wake = state.queue_wake.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            wake.notify_one();
        });
        return Ok(false);
    };
    let outcome = drain_once_locked(state, session_id).await;
    if let Err(error) = send_lock.release().await {
        tracing::warn!(%error, "queue dispatcher failed to release session gate");
    }
    outcome
}

async fn drain_once_locked(state: &AppState, session_id: &str) -> Result<bool, String> {
    let Some(head) = crate::repo::queue::head(&state.pool, session_id)
        .await
        .map_err(|error| error.to_string())?
    else {
        return Ok(false);
    };
    let session = crate::repo::sessions::get_session_unscoped(&state.pool, session_id)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "session not found".to_string())?;
    if session.archived {
        let _ = crate::repo::queue::clear_queue_unowned(&state.pool, session_id).await;
        publish_queue(state, session_id).await;
        return Ok(false);
    }
    if head.status != "queued" {
        return Ok(false);
    }
    if !state.connectors.is_online(&session.connector_id).await {
        return Ok(false);
    }
    if head.interrupt_requested && head.status == "queued" {
        // Ask the runtime to stop the current turn once per message; if the
        // interrupt fails, keep the message as an ordinary queue entry.
        let attempted =
            crate::repo::queue::mark_interrupt_attempted(&state.pool, session_id, &head.message_id)
                .await
                .map_err(|error| error.to_string())?;
        if attempted {
            let mut params = serde_json::Map::new();
            params.insert("sessionId".into(), serde_json::json!(session_id));
            params.insert("runtime".into(), serde_json::json!(session.runtime));
            params.insert("runtimeId".into(), serde_json::json!(session.runtime_id));
            if let Some(external) = session.external_session_id.as_deref() {
                params.insert("externalSessionId".into(), serde_json::json!(external));
            }
            let interrupted = state
                .connectors
                .send_request(
                    &session.connector_id,
                    "session.interrupt",
                    serde_json::Value::Object(params),
                    DISPATCH_TIMEOUT,
                )
                .await;
            if interrupted.is_err() {
                let _ =
                    crate::repo::queue::cancel_interrupt(&state.pool, session_id, &head.message_id)
                        .await;
                publish_queue(state, session_id).await;
            }
        }
    }
    if !matches!(session.status.as_str(), "idle" | "error") {
        publish_queue(state, session_id).await;
        return Ok(false);
    }
    if session.status == "error" && !head.resume_requested {
        publish_queue(state, session_id).await;
        return Ok(false);
    }
    let owner = format!("dispatch_{}", crate::repo::accounts::random_hex(12));
    if !crate::repo::queue::claim_head(&state.pool, session_id, &head.message_id, &owner)
        .await
        .map_err(|error| error.to_string())?
    {
        return Ok(false);
    }
    publish_queue(state, session_id).await;
    let mut params = serde_json::Map::new();
    params.insert("sessionId".into(), serde_json::json!(session_id));
    params.insert("runtime".into(), serde_json::json!(session.runtime));
    params.insert("runtimeId".into(), serde_json::json!(session.runtime_id));
    params.insert("content".into(), serde_json::json!(head.content));
    params.insert(
        "clientMessageId".into(),
        serde_json::json!(head.client_message_id),
    );
    if let Some(cwd) = session.cwd.as_deref() {
        params.insert("cwd".into(), serde_json::json!(cwd));
    }
    if let Some(external) = session.external_session_id.as_deref() {
        params.insert("externalSessionId".into(), serde_json::json!(external));
    }
    let stored_attachments: Vec<serde_json::Value> =
        serde_json::from_str(&head.attachments_json).unwrap_or_default();
    if !stored_attachments.is_empty() {
        let file_ids = crate::repo::attachments::file_ids_from_payloads(&stored_attachments);
        let records = match crate::repo::attachments::resolve(state, session_id, &file_ids).await {
            Ok(records) => records,
            Err(error) => {
                let _ = crate::repo::queue::fail_item(
                    &state.pool,
                    session_id,
                    &head.message_id,
                    Some(&owner),
                    "attachment_not_found",
                    &error.to_string(),
                )
                .await;
                publish_queue(state, session_id).await;
                return Ok(false);
            }
        };
        params.insert(
            "attachments".into(),
            serde_json::json!(crate::repo::attachments::connector_payloads(
                session_id, &records
            )),
        );
        params.insert(
            "timelineAttachments".into(),
            serde_json::json!(crate::repo::attachments::timeline_payloads(&records)),
        );
    }
    let result = state
        .connectors
        .send_request(
            &session.connector_id,
            "session.send_message",
            serde_json::Value::Object(params),
            DISPATCH_TIMEOUT,
        )
        .await;
    match result {
        Ok(_) => {
            let _ =
                crate::repo::queue::finish_item(&state.pool, session_id, &head.message_id, &owner)
                    .await;
            // Mark the session busy immediately; the connector's authoritative
            // session.state.updated can refine the status while the turn runs.
            let _ = sqlx::query(
                "UPDATE sessions SET status = 'running', updated_at = $2 \
                 WHERE id = $1 AND status IN ('idle', 'error')",
            )
            .bind(session_id)
            .bind(crate::time::utc_now())
            .execute(&state.pool)
            .await;
            publish_queue(state, session_id).await;
            Ok(true)
        }
        Err(crate::repo::connector_rpc::ConnectorRpcError::Offline) => {
            let _ = crate::repo::queue::release_claim(
                &state.pool,
                session_id,
                &head.message_id,
                &owner,
            )
            .await;
            publish_queue(state, session_id).await;
            Ok(false)
        }
        Err(crate::repo::connector_rpc::ConnectorRpcError::Remote { code, message })
            if code == "project_untrusted" =>
        {
            let _ = crate::repo::queue::fail_item(
                &state.pool,
                session_id,
                &head.message_id,
                Some(&owner),
                "project_untrusted",
                &message,
            )
            .await;
            if let Err(error) = crate::repo::trust_retry::surface_project_untrusted(
                state,
                session_id,
                serde_json::json!({
                    "kind": "send",
                    "content": head.content,
                    "clientMessageId": head.client_message_id,
                    "cwd": session.cwd.as_deref(),
                }),
            )
            .await
            {
                tracing::warn!(%error, %session_id, "failed to persist project_untrusted card");
            }
            publish_queue(state, session_id).await;
            Ok(false)
        }
        Err(error) => {
            let _ = crate::repo::queue::fail_item(
                &state.pool,
                session_id,
                &head.message_id,
                Some(&owner),
                "queue_dispatch_failed",
                &error.to_string(),
            )
            .await;
            publish_queue(state, session_id).await;
            Ok(false)
        }
    }
}

/// Wake session subscribers so clients can fetch the updated queue projection.
async fn publish_queue(state: &AppState, session_id: &str) {
    let Ok(Some(session)) =
        crate::repo::sessions::get_session_unscoped(&state.pool, session_id).await
    else {
        return;
    };
    let Some(user_id) = crate::repo::auth::connector_owner(&state.pool, &session.connector_id)
        .await
        .ok()
        .flatten()
    else {
        return;
    };
    state.publish(crate::hub::HubEvent::SessionQueueChanged {
        user_id: user_id.clone(),
        session_id: session_id.to_string(),
    });
    // Keep the existing dashboard/session commit hint for the dispatcher's
    // status update while the queue projection travels on its own event.
    state.publish(crate::hub::HubEvent::SessionCommitted {
        user_id,
        session_id: session_id.to_string(),
        seq: session.updated_seq,
        item_ids: Vec::new(),
    });
}
