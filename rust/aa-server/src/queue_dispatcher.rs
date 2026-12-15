//! Background dispatcher for the server-owned session message queue.
//!
//! When a session becomes idle, the head queued message is claimed
//! (`queued` → `sending`) and sent through the Connector WebSocket as a normal
//! `session.send_message`. Failures mark the row `failed` with the error; the
//! user decides whether to retry. A message whose dispatcher vanished is turned
//! into a failure by the sweep instead of being resent.

use crate::state::AppState;
use std::time::Duration;

const SWEEP_INTERVAL: Duration = Duration::from_secs(30);
const STALE_SEND_SECONDS: i64 = 120;
const DISPATCH_TIMEOUT: Duration = Duration::from_secs(30);

/// Spawn the periodic sweep and wake loop. Returns the join handle for tests.
pub fn spawn(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(SWEEP_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            let sessions =
                match crate::repo::queue::list_sessions_with_queue(&state.pool, 500).await {
                    Ok(sessions) => sessions,
                    Err(error) => {
                        tracing::warn!(%error, "queue sweep failed to list sessions");
                        continue;
                    }
                };
            if let Ok(failed) =
                crate::repo::queue::fail_stale_sends(&state.pool, STALE_SEND_SECONDS).await
            {
                for session_id in failed {
                    publish_queue(&state, &session_id).await;
                }
            }
            for session_id in sessions {
                if let Err(error) = drain_once(&state, &session_id).await {
                    tracing::debug!(%session_id, %error, "queue drain failed");
                }
            }
        }
    })
}

/// One dispatch attempt for a session: send the head when the session is idle.
pub async fn drain_once(state: &AppState, session_id: &str) -> Result<bool, String> {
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

/// Wake Dashboard/session subscribers so clients can fetch the new queue.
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
    state.publish(crate::hub::HubEvent::SessionCommitted {
        user_id,
        session_id: session_id.to_string(),
        seq: session.updated_seq,
        item_ids: Vec::new(),
    });
}
