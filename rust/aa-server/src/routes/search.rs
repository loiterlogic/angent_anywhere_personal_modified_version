//! `GET /api/v2/search` — global session/message/task search.
//!
//! Message search uses the expression index created by `0003_v3_search_messages.sql`
//! (message text only, not tool output) for substring matching. Every query joins
//! through `connectors` so revoked devices and another user's data can never leak
//! into results.

use crate::error::ApiError;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub q: Option<String>,
    #[serde(default)]
    pub types: Option<String>,
    #[serde(default)]
    pub limit: Option<i64>,
}

fn escape_like(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    for ch in value.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out
}

fn snippet(text: &str, max_chars: usize) -> String {
    let mut value: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        value.push('…');
    }
    value
}

pub async fn search(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let term = query.q.unwrap_or_default().trim().to_string();
    if term.is_empty() {
        return Err(ApiError::unprocessable("q is required"));
    }
    if term.chars().count() > 200 {
        return Err(ApiError::unprocessable("q is too long"));
    }
    let limit = query.limit.unwrap_or(20).clamp(1, 50);
    let requested: Vec<String> = query
        .types
        .as_deref()
        .unwrap_or("sessions,messages,tasks")
        .split(',')
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
        .collect();
    if requested
        .iter()
        .any(|value| !matches!(value.as_str(), "sessions" | "messages" | "tasks"))
    {
        return Err(ApiError::unprocessable(
            "types must contain sessions, messages or tasks",
        ));
    }
    let pattern = format!("%{}%", escape_like(&term));

    let mut sessions = Vec::new();
    if requested.iter().any(|value| value == "sessions") {
        let rows = sqlx::query(
            "SELECT s.id, s.title, s.runtime, s.runtime_id, s.status, s.updated_seq, \
             s.updated_at, c.name AS connector_name \
             FROM sessions s JOIN connectors c ON c.id = s.connector_id \
             WHERE c.user_id = $1 AND c.revoked = 0 AND s.archived = 0 \
             AND s.kind = 'chat' AND s.title ILIKE $2 ESCAPE '\\' \
             ORDER BY s.updated_at DESC, s.id DESC LIMIT $3",
        )
        .bind(&user_id)
        .bind(&pattern)
        .bind(limit)
        .fetch_all(&state.pool)
        .await?;
        sessions = rows
            .iter()
            .map(|row| {
                json!({
                    "id": row.get::<String, _>("id"),
                    "title": row.get::<Option<String>, _>("title"),
                    "runtime": row.get::<String, _>("runtime"),
                    "runtimeId": row.get::<String, _>("runtime_id"),
                    "status": row.get::<String, _>("status"),
                    "updatedSeq": row.get::<i64, _>("updated_seq"),
                    "updatedAt": row.get::<Option<String>, _>("updated_at"),
                    "connectorName": row.get::<String, _>("connector_name"),
                })
            })
            .collect();
    }

    let mut messages = Vec::new();
    if requested.iter().any(|value| value == "messages") {
        let rows = sqlx::query(
            "SELECT ti.session_id, ti.id AS item_id, ti.role, ti.order_seq, ti.updated_seq, \
             ti.payload_json AS payload_json, \
             s.title AS session_title, s.runtime, s.updated_at AS session_updated_at \
             FROM timeline_items ti \
             JOIN sessions s ON s.id = ti.session_id \
             JOIN connectors c ON c.id = s.connector_id \
             WHERE c.user_id = $1 AND c.revoked = 0 AND s.archived = 0 AND s.kind = 'chat' \
             AND ti.type = 'message' \
             AND (CASE WHEN strpos(ti.payload_json, '\\u0000') > 0 THEN '' \
                  ELSE ti.payload_json::jsonb -> 'content' ->> 'text' END) ILIKE $2 ESCAPE '\\' \
             ORDER BY ti.updated_seq DESC, ti.item_time DESC LIMIT $3",
        )
        .bind(&user_id)
        .bind(&pattern)
        .bind(limit)
        .fetch_all(&state.pool)
        .await?;
        messages = rows
            .iter()
            .map(|row| {
                let raw: String = row.get::<String, _>("payload_json");
                let text = serde_json::from_str::<Value>(&raw)
                    .ok()
                    .and_then(|value| value.get("content").cloned())
                    .and_then(|content| {
                        content
                            .get("text")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .unwrap_or(raw);
                json!({
                    "sessionId": row.get::<String, _>("session_id"),
                    "itemId": row.get::<String, _>("item_id"),
                    "role": row.get::<Option<String>, _>("role"),
                    "orderSeq": row.get::<i32, _>("order_seq"),
                    "updatedSeq": row.get::<i64, _>("updated_seq"),
                    "sessionTitle": row.get::<Option<String>, _>("session_title"),
                    "runtime": row.get::<String, _>("runtime"),
                    "snippet": snippet(&text, 160),
                })
            })
            .collect();
    }

    let mut tasks = Vec::new();
    if requested.iter().any(|value| value == "tasks") {
        let rows = sqlx::query(
            "SELECT id, title, prompt, state, priority, updated_at FROM tasks \
             WHERE user_id = $1 AND (title ILIKE $2 ESCAPE '\\' OR prompt ILIKE $2 ESCAPE '\\') \
             ORDER BY updated_at DESC, id DESC LIMIT $3",
        )
        .bind(&user_id)
        .bind(&pattern)
        .bind(limit)
        .fetch_all(&state.pool)
        .await?;
        tasks = rows
            .iter()
            .map(|row| {
                let prompt: String = row.get("prompt");
                json!({
                    "id": row.get::<String, _>("id"),
                    "title": row.get::<String, _>("title"),
                    "snippet": snippet(&prompt, 160),
                    "state": row.get::<String, _>("state"),
                    "priority": row.get::<String, _>("priority"),
                    "updatedAt": row.get::<Option<String>, _>("updated_at"),
                })
            })
            .collect();
    }

    Ok(Json(json!({
        "query": term,
        "sessions": sessions,
        "messages": messages,
        "tasks": tasks,
        "serverTime": crate::time::utc_now(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_like_wildcards() {
        assert_eq!(escape_like("50%_a\\b"), "50\\%\\_a\\\\b");
        assert_eq!(snippet("abcdef", 3), "abc…");
    }
}
