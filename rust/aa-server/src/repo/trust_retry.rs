//! Server-owned one-shot trust questions for `project_untrusted` rejections.
//!
//! The Connector already prompts interactively on interactive calls; when a
//! non-interactive caller (background queue dispatch) or a direct RPC rejects
//! with `project_untrusted`, Server persists one resolvable question card
//! (`project_untrusted_notice`) so the user can grant trust from the same
//! notice card and have Server retry the original operation once.

use crate::error::ApiError;
use crate::state::AppState;
use serde_json::{json, Map, Value};
use sqlx::Row;

pub async fn surface_project_untrusted(
    state: &AppState,
    session_id: &str,
    retry: Value,
) -> Result<(), ApiError> {
    let row = sqlx::query(
        "SELECT c.user_id, s.runtime, s.runtime_id, s.cwd FROM sessions s \
         JOIN connectors c ON c.id = s.connector_id WHERE s.id = $1",
    )
    .bind(session_id)
    .fetch_optional(&state.pool)
    .await?;
    let Some(row) = row else {
        return Ok(());
    };
    let user_id: String = row.get("user_id");
    let runtime: String = row.get("runtime");
    let runtime_id: String = row.get("runtime_id");
    let cwd = retry
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| row.get::<Option<String>, _>("cwd"))
        .unwrap_or_default();
    let notice = crate::repo::notices::project_untrusted_notice(
        session_id,
        &runtime,
        &runtime_id,
        &cwd,
        &retry,
    );
    let notice_id = notice["noticeId"].as_str().unwrap_or_default().to_string();
    let change = crate::repo::notices::put_server_notice(&state.pool, session_id, notice).await?;
    if change.is_some() {
        state.publish(crate::hub::HubEvent::RuntimeNoticeChanged {
            user_id: user_id.clone(),
            session_id: session_id.to_string(),
            notice_id,
        });
        state.publish(crate::hub::HubEvent::SessionCommitted {
            user_id,
            session_id: session_id.to_string(),
            seq: 0,
            item_ids: Vec::new(),
        });
    }
    Ok(())
}

fn decision_is_trust(action_id: &str, input_data: &Value) -> bool {
    match action_id {
        "approve" | "approved" | "allow" | "trust" | "approve_for_session" => return true,
        "reject" | "decline" | "deny" | "cancel" | "cancelled" => return false,
        _ => {}
    }
    let ids = input_data
        .pointer("/answers/q1/optionIds")
        .or_else(|| input_data.get("optionIds"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    ids.iter()
        .any(|v| matches!(v.as_str(), Some("trust" | "approve")))
}

fn apply_closed_fields(notice: &mut Value, status: &str, decision: &str) {
    if let Some(map) = notice.as_object_mut() {
        map.insert("status".into(), json!(status));
        map.insert("responseRequired".into(), json!(false));
        map.insert("blocking".into(), Value::Null);
        map.insert("actions".into(), json!([]));
        if let Some(context) = map.get_mut("context").and_then(Value::as_object_mut) {
            context.insert("inputStatus".into(), json!(status));
            context.insert("decision".into(), json!(decision));
        }
        if let Some(metadata) = map.get_mut("metadata").and_then(Value::as_object_mut) {
            metadata.insert("decision".into(), json!(decision));
        }
    }
}

fn apply_reopened_fields(notice: &mut Value, session_id: &str) {
    if let Some(map) = notice.as_object_mut() {
        map.insert("status".into(), json!("open"));
        map.insert("responseRequired".into(), json!(true));
        map.insert(
            "actions".into(),
            json!([
                {"actionId": "approve", "label": "允许信任并继续", "style": "primary"},
                {"actionId": "reject", "label": "拒绝", "style": "danger"},
            ]),
        );
        map.insert(
            "blocking".into(),
            json!({"scope": "session", "targetId": session_id}),
        );
    }
    if let Some(context) = notice.get_mut("context").and_then(Value::as_object_mut) {
        context.insert("inputStatus".into(), json!("pending"));
        if let Some(trust) = context.get_mut("trust").and_then(Value::as_object_mut) {
            trust.remove("decision");
        }
    }
}

async fn persist_and_broadcast(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    notice: Value,
) -> Result<(), ApiError> {
    let notice_id = notice["noticeId"].as_str().unwrap_or_default().to_string();
    crate::repo::notices::put_server_notice(&state.pool, session_id, notice).await?;
    state.publish(crate::hub::HubEvent::RuntimeNoticeChanged {
        user_id: user_id.to_string(),
        session_id: session_id.to_string(),
        notice_id,
    });
    Ok(())
}

/// Atomically claim an open Server-owned trust card (open -> resolving) so two
/// concurrent approves cannot both retry `session.create` / `session.send_message`.
/// Returns `None` when this notice is not a Server-owned trust card.
async fn claim_trust_card(
    state: &AppState,
    session_id: &str,
    notice_id: &str,
) -> Result<Option<Result<Value, Value>>, ApiError> {
    let mut tx = state.pool.begin().await?;
    sqlx::query("SELECT id FROM sessions WHERE id = $1 FOR UPDATE")
        .bind(session_id)
        .execute(&mut *tx)
        .await?;
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT payload_json FROM session_runtime_notices \
         WHERE session_id = $1 AND notice_id = $2 FOR UPDATE",
    )
    .bind(session_id)
    .bind(notice_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(raw) = raw else {
        tx.commit().await?;
        return Ok(None);
    };
    let mut notice: Value = serde_json::from_str(&raw).unwrap_or_else(|_| json!({}));
    if notice["context"]["trust"]["serverOwned"].as_bool() != Some(true) {
        tx.commit().await?;
        return Ok(None);
    }
    if notice.get("status").and_then(Value::as_str) == Some("open") {
        if let Some(map) = notice.as_object_mut() {
            map.insert("status".into(), json!("resolving"));
        }
        if let Some(context) = notice.get_mut("context").and_then(Value::as_object_mut) {
            context.insert("inputStatus".into(), json!("resolving"));
        }
        crate::repo::notices::put_server_notice_in_tx(&mut tx, session_id, &mut notice).await?;
        tx.commit().await?;
        Ok(Some(Ok(notice)))
    } else {
        tx.commit().await?;
        Ok(Some(Err(json!({
            "code": "interaction_stale",
            "message": "该信任问题已处理或正在处理中",
        }))))
    }
}

pub async fn handle_server_trust_respond(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    notice_id: &str,
    action_id: &str,
    input_data: &Value,
) -> Result<Option<Value>, ApiError> {
    let Some(claim) = claim_trust_card(state, session_id, notice_id).await? else {
        return Ok(None);
    };
    let mut notice = match claim {
        Ok(notice) => notice,
        Err(error) => return Ok(Some(json!({"ok": false, "error": error}))),
    };

    let trust = decision_is_trust(action_id, input_data);
    if !trust {
        apply_closed_fields(&mut notice, "cancelled", "rejected");
        persist_and_broadcast(state, user_id, session_id, notice).await?;
        return Ok(Some(json!({
            "ok": true,
            "result": {"resolved": true, "noticeId": notice_id, "decision": "rejected"},
            "error": null,
        })));
    }

    let retry = notice["context"]["trust"]["retry"].clone();
    let kind = retry.get("kind").and_then(Value::as_str).unwrap_or("send");
    let cwd = retry
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            notice["context"]["trust"]["cwd"]
                .as_str()
                .map(str::to_string)
        })
        .unwrap_or_default();

    match run_trust_retry(state, session_id, &notice, &retry, &cwd).await {
        Ok(result) => {
            if kind == "create" {
                if let Some(external) = result
                    .get("externalSessionId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    sqlx::query(
                        "UPDATE sessions SET external_session_id = $2, status = 'running', \
                         last_synced_at = $3 WHERE id = $1",
                    )
                    .bind(session_id)
                    .bind(external)
                    .bind(crate::time::utc_now())
                    .execute(&state.pool)
                    .await?;
                }
            }
            apply_closed_fields(&mut notice, "resolved", "trusted");
            persist_and_broadcast(state, user_id, session_id, notice).await?;
            Ok(Some(json!({
                "ok": true,
                "result": result,
                "error": null,
            })))
        }
        Err(error) => {
            let code = error
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("runtime_operation_failed")
                .to_string();
            let message = error
                .get("message")
                .cloned()
                .unwrap_or_else(|| json!("项目目录信任操作未完成"));
            if code == "project_untrusted" {
                // Keep card open so the user can retry once trust is fixed.
                apply_reopened_fields(&mut notice, session_id);
                persist_and_broadcast(state, user_id, session_id, notice).await?;
                return Ok(Some(json!({
                    "ok": false,
                    "error": {"code": code, "message": message},
                })));
            }
            apply_closed_fields(&mut notice, "failed", "failed");
            persist_and_broadcast(state, user_id, session_id, notice).await?;
            Ok(Some(json!({
                "ok": false,
                "error": {"code": code, "message": message},
            })))
        }
    }
}

async fn run_trust_retry(
    state: &AppState,
    session_id: &str,
    notice: &Value,
    retry: &Value,
    cwd: &str,
) -> Result<Value, Value> {
    let row = sqlx::query(
        "SELECT connector_id, runtime, runtime_id, external_session_id FROM sessions WHERE id = $1",
    )
    .bind(session_id)
    .fetch_one(&state.pool)
    .await
    .map_err(|error| json!({"code": "database_error", "message": error.to_string()}))?;
    let connector_id: String = row.get("connector_id");
    if !state.connectors.is_online(&connector_id).await {
        return Err(json!({"code": "connector_offline", "message": "connector is offline"}));
    }
    let kind = retry.get("kind").and_then(Value::as_str).unwrap_or("send");
    let mut params = Map::new();
    params.insert("sessionId".into(), json!(session_id));
    params.insert(
        "runtime".into(),
        notice
            .get("runtime")
            .filter(|v| v.is_string())
            .cloned()
            .unwrap_or_else(|| json!(row.get::<String, _>("runtime"))),
    );
    params.insert(
        "runtimeId".into(),
        notice
            .get("runtimeId")
            .filter(|v| v.is_string())
            .cloned()
            .unwrap_or_else(|| json!(row.get::<String, _>("runtime_id"))),
    );
    if let Some(external) = row
        .get::<Option<String>, _>("external_session_id")
        .filter(|s| !s.is_empty())
    {
        params.insert("externalSessionId".into(), json!(external));
    }
    params.insert(
        "content".into(),
        retry.get("content").cloned().unwrap_or_else(|| json!("")),
    );
    if !cwd.is_empty() {
        params.insert("cwd".into(), json!(cwd));
    }
    if let Some(client_message_id) = retry.get("clientMessageId").filter(|v| v.is_string()) {
        params.insert("clientMessageId".into(), client_message_id.clone());
    }
    params.insert("trustGrant".into(), json!(true));
    params.insert("interactive".into(), json!(false));
    let method = if kind == "create" {
        if let Some(title) = retry.get("title").filter(|v| v.is_string()) {
            params.insert("title".into(), title.clone());
        }
        "session.create"
    } else {
        "session.send_message"
    };
    state
        .connectors
        .send_request(
            &connector_id,
            method,
            Value::Object(params),
            std::time::Duration::from_secs(60),
        )
        .await
        .map_err(|error| {
            use crate::repo::connector_rpc::ConnectorRpcError;
            match error {
                ConnectorRpcError::Offline => {
                    json!({"code": "connector_offline", "message": "connector is offline"})
                }
                ConnectorRpcError::Timeout => {
                    json!({"code": "connector_timeout", "message": "connector RPC timed out"})
                }
                ConnectorRpcError::Remote { code, message } => {
                    json!({"code": code, "message": message})
                }
                other => json!({"code": "connector_error", "message": other.to_string()}),
            }
        })
}
