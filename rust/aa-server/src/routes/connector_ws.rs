//! `GET /api/v2/connector/ws` — authenticated Connector transport.
//!
//! The Rust server accepts the same access-token Bearer header and
//! `X-Device-OS` header as the Python server, registers the connection, sends
//! `runtime.discover` right after the upgrade, persists returned runtime type
//! descriptors, reconciles active runtimes through `runtime.start` /
//! `runtime.stop`, and routes subsequent server→connector RPC responses back
//! to their waiting callers.

use crate::error::ApiError;
use crate::models::Notification;
use crate::repo::connector_rpc::{ConnectorOutbound, ConnectorRpcError};
use crate::repo::runtime_types;
use crate::routes::require_connector;
use crate::routes::runtime_control;
use crate::state::AppState;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::time::Duration;

const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(90);

pub async fn connector_ws(
    State(state): State<AppState>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let (connector_id, owner) = require_connector(&state, &headers).await?;
    let device_os = headers
        .get("x-device-os")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .map(str::to_lowercase)
        .filter(|value| matches!(value.as_str(), "macos" | "windows" | "linux"));
    Ok(upgrade.on_upgrade(move |socket| {
        handle_connector_socket(socket, state, connector_id, owner, device_os)
    }))
}

async fn handle_connector_socket(
    socket: WebSocket,
    state: AppState,
    connector_id: String,
    owner: String,
    device_os: Option<String>,
) {
    let (mut sink, mut stream) = socket.split();
    let (outbound_tx, mut outbound_rx) = tokio::sync::mpsc::channel::<ConnectorOutbound>(256);
    let connection = match state.connectors.register(&connector_id, outbound_tx).await {
        Ok(connection) => connection,
        Err(ConnectorRpcError::Duplicate) => {
            let _ = sink
                .send(Message::Close(Some(CloseFrame {
                    code: 4409,
                    reason: "connector id already connected".into(),
                })))
                .await;
            return;
        }
        Err(_) => {
            let _ = sink
                .send(Message::Close(Some(CloseFrame {
                    code: 1011,
                    reason: "connector registration failed".into(),
                })))
                .await;
            return;
        }
    };

    let now = crate::time::utc_now();
    let recorded = sqlx::query(
        "UPDATE connectors SET last_seen_at = $2, updated_at = $2, \
         device_os = COALESCE($3, device_os), status = 'online', \
         presence_connection_id = $4 WHERE id = $1 AND revoked = 0",
    )
    .bind(&connector_id)
    .bind(&now)
    .bind(&device_os)
    .bind(&connection.connection_id)
    .execute(&state.pool)
    .await;
    if let Err(error) = recorded {
        tracing::error!(connector_id = %connector_id, %error, "record connector connection failed");
    }

    if !state.connectors.mark_ready(&connection).await {
        let _ = sink
            .send(Message::Close(Some(CloseFrame {
                code: 4409,
                reason: "connector ownership was lost".into(),
            })))
            .await;
        return;
    }
    // Persisted running state cannot authorize requests to the new connector
    // process. Mark active, configured runtimes as reconnecting before
    // discovery so clients never mistake stale running/stopped rows for the
    // live state; reconciliation replaces this phase after runtime.start.
    mark_reconnecting(&state, &connector_id, &owner).await;
    // A connector coming online can drain queued messages immediately.
    state.wake_queue();

    let writer = {
        let mut sink = sink;
        tokio::spawn(async move {
            while let Some(outbound) = outbound_rx.recv().await {
                match outbound {
                    ConnectorOutbound::Text(text) => {
                        if sink.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    ConnectorOutbound::Pong(payload) => {
                        if sink.send(Message::Pong(payload.into())).await.is_err() {
                            break;
                        }
                    }
                    ConnectorOutbound::Close { code, reason } => {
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
        })
    };

    // Ask the Connector for its runtime inventory as soon as it is online,
    // then reconcile active runtimes against the refreshed descriptors.
    let discovery = {
        let state = state.clone();
        let connector_id = connector_id.clone();
        let owner = owner.clone();
        let connection_id = connection.connection_id.clone();
        tokio::spawn(async move {
            match state
                .connectors
                .send_request(
                    &connector_id,
                    "runtime.discover",
                    serde_json::json!({}),
                    DISCOVERY_TIMEOUT,
                )
                .await
            {
                Ok(response) => {
                    let descriptors: Vec<Value> = response
                        .get("runtimeTypes")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(crate::repo::runtime_types::valid_descriptor)
                        .collect();
                    if let Err(error) = crate::repo::runtime_types::replace_connector_runtime_types(
                        &state.pool,
                        &connector_id,
                        &descriptors,
                    )
                    .await
                    {
                        tracing::warn!(connector_id = %connector_id, %error, "persisting runtime discovery failed");
                    }
                }
                Err(error) => {
                    tracing::debug!(connector_id = %connector_id, %error, "runtime discovery failed");
                }
            }
            reconcile_active_runtimes(&state, &connector_id, &owner, &connection_id).await;
        })
    };

    let mut heartbeat = tokio::time::interval(state.connectors.heartbeat_timeout() / 2);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let sweep_state = state.clone();
    let sweep_connector = connector_id.clone();
    let reader = async {
        loop {
            let message = tokio::select! {
                message = stream.next() => match message {
                    Some(Ok(message)) => message,
                    _ => break,
                },
                _ = heartbeat.tick() => {
                    let _ = sweep_state.connectors.sweep_expired().await;
                    continue;
                }
            };
            match message {
                Message::Text(text) => {
                    let Ok(value) = serde_json::from_str::<Value>(text.as_str()) else {
                        continue;
                    };
                    connection.touch(crate::repo::connector_rpc::now_millis());
                    match value.get("type").and_then(Value::as_str) {
                        Some("response") => {
                            state
                                .connectors
                                .resolve_response(&connector_id, &value)
                                .await;
                        }
                        Some("notification") => {
                            let method = value
                                .get("method")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let params = value
                                .get("params")
                                .cloned()
                                .unwrap_or(serde_json::json!({}));
                            handle_connector_notification(
                                &state,
                                &connector_id,
                                &owner,
                                method,
                                params,
                            )
                            .await;
                        }
                        _ => {}
                    }
                }
                Message::Close(_) => break,
                Message::Ping(payload) => {
                    connection.touch(crate::repo::connector_rpc::now_millis());
                    let _ = connection
                        .sender
                        .send(ConnectorOutbound::Pong(payload.to_vec()))
                        .await;
                }
                _ => {}
            }
        }
    };

    reader.await;
    let _ = sweep_connector;

    state.connectors.unregister(&connection).await;
    discovery.abort();
    writer.abort();
    let now = crate::time::utc_now();
    let _ = sqlx::query(
        "UPDATE connectors SET last_seen_at = $2, updated_at = $2, \
         presence_connection_id = NULL WHERE id = $1 AND revoked = 0 \
         AND presence_connection_id = $3",
    )
    .bind(&connector_id)
    .bind(&now)
    .bind(&connection.connection_id)
    .execute(&state.pool)
    .await;
}

async fn connection_is_current(state: &AppState, connector_id: &str, connection_id: &str) -> bool {
    state
        .connectors
        .connection_for(connector_id)
        .await
        .is_some_and(|connection| connection.connection_id == connection_id)
}

/// Python `mark_reconnecting`: persisted running state cannot authorize
/// requests to a new Connector process. Park active, configured instances in
/// `starting` with the `reconnecting` phase until reconciliation replaces it
/// after `runtime.start`.
async fn mark_reconnecting(state: &AppState, connector_id: &str, owner: &str) {
    let runtimes = match runtime_types::list_runtimes(&state.pool, owner, connector_id).await {
        Ok(runtimes) => runtimes,
        Err(error) => {
            tracing::warn!(connector_id = %connector_id, %error, "listing runtimes for reconnect failed");
            return;
        }
    };
    for runtime in runtimes {
        if runtime.get("present").and_then(Value::as_bool) != Some(true)
            || runtime.get("active").and_then(Value::as_bool) != Some(true)
            || runtime.get("configured").and_then(Value::as_bool) != Some(true)
        {
            continue;
        }
        let runtime_id = runtime
            .get("runtimeId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if let Err(error) = runtime_control::update_status(
            state,
            connector_id,
            runtime_id,
            "starting",
            None,
            Some(&serde_json::json!({"stage": "reconnecting"})),
        )
        .await
        {
            tracing::warn!(
                connector_id = %connector_id,
                runtime_id = %runtime_id,
                %error,
                "marking runtime reconnecting failed"
            );
        }
    }
}

/// Python `reconcile_active`: after discovery, start every active configured
/// runtime and stop stale active flags. A failing runtime never aborts the
/// remaining ones.
async fn reconcile_active_runtimes(
    state: &AppState,
    connector_id: &str,
    owner: &str,
    connection_id: &str,
) {
    let listed = match runtime_types::list_runtimes(&state.pool, owner, connector_id).await {
        Ok(listed) => listed,
        Err(error) => {
            tracing::warn!(connector_id = %connector_id, %error, "listing runtimes for reconciliation failed");
            return;
        }
    };
    for listed_runtime in listed {
        if listed_runtime.get("present").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        if !connection_is_current(state, connector_id, connection_id).await {
            return;
        }
        let runtime_id = listed_runtime
            .get("runtimeId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let current =
            match runtime_types::get_runtime(&state.pool, owner, connector_id, runtime_id).await {
                Ok(current) => current,
                Err(error) => {
                    tracing::warn!(
                        connector_id = %connector_id,
                        runtime_id = %runtime_id,
                        %error,
                        "loading runtime for reconciliation failed"
                    );
                    continue;
                }
            };
        if current.get("present").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let active = current.get("active").and_then(Value::as_bool) == Some(true);
        if !active {
            let status = current
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            if matches!(status, "starting" | "running" | "stopping" | "unknown") {
                if let Err(error) =
                    runtime_control::stop_runtime(state, connector_id, runtime_id, &current, true)
                        .await
                {
                    tracing::warn!(
                        connector_id = %connector_id,
                        runtime_id = %runtime_id,
                        %error,
                        "reconciling inactive runtime stop failed"
                    );
                }
            }
            continue;
        }
        // `{}` is a valid config; only a missing/null config is unconfigured.
        if current.get("configured").and_then(Value::as_bool) != Some(true)
            || current.get("config").is_none_or(Value::is_null)
        {
            continue;
        }
        if let Err(error) =
            runtime_control::start_runtime(state, owner, connector_id, runtime_id, &current).await
        {
            tracing::warn!(
                connector_id = %connector_id,
                runtime_id = %runtime_id,
                %error,
                "active runtime reconciliation failed"
            );
        }
    }
}

async fn handle_connector_notification(
    state: &AppState,
    connector_id: &str,
    owner: &str,
    method: String,
    params: Value,
) {
    let notification = Notification { method, params };
    match crate::repo::ingest::ingest_notifications_with_wake(
        &state.pool,
        &state.hub,
        connector_id,
        owner,
        &[notification],
        Some(state.queue_wake.as_ref()),
    )
    .await
    {
        Ok(response) => {
            for rejected in response.rejected {
                tracing::debug!(
                    connector_id = %connector_id,
                    method = %rejected.method,
                    code = %rejected.code,
                    "connector ws notification rejected"
                );
            }
        }
        Err(error) => {
            tracing::debug!(connector_id = %connector_id, %error, "connector ws notification failed");
        }
    }
}
