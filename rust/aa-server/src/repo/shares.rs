//! Public session shares (`/api/v2/sessions/{id}/shares`,
//! `/api/v2/public/shares/{share_id}`).
//!
//! A share stores a frozen snapshot of the session header and selected
//! timeline items plus the attachment IDs it is allowed to expose. Attachment
//! bytes live on the Connector, so only the snapshot read/create half of the
//! Python feature is migrated here.

use crate::error::ApiError;
use crate::state::AppState;
use serde_json::{json, Value};
use sqlx::Row;

fn attachment_file_ids(items: &[Value]) -> Vec<String> {
    fn visit(node: &Value, found: &mut std::collections::BTreeSet<String>) {
        match node {
            Value::Object(map) => {
                if let Some(file_id) = map.get("fileId").and_then(Value::as_str) {
                    if file_id.starts_with("file_") {
                        found.insert(file_id.to_string());
                    }
                }
                for nested in map.values() {
                    visit(nested, found);
                }
            }
            Value::Array(items) => {
                for nested in items {
                    visit(nested, found);
                }
            }
            _ => {}
        }
    }
    let mut found = std::collections::BTreeSet::new();
    for item in items {
        visit(item, &mut found);
    }
    found.into_iter().collect()
}

async fn all_timeline_items(state: &AppState, session_id: &str) -> Result<Vec<Value>, ApiError> {
    let rows = sqlx::query(
        "SELECT payload_json FROM timeline_items WHERE session_id = $1 \
         ORDER BY order_seq ASC, updated_seq ASC, id ASC",
    )
    .bind(session_id)
    .fetch_all(&state.pool)
    .await?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            let text: String = row.get("payload_json");
            serde_json::from_str::<Value>(&text).ok()
        })
        .collect())
}

pub async fn create(
    state: &AppState,
    user_id: &str,
    session_id: &str,
    scope: &str,
    item_ids: &[String],
) -> Result<Value, ApiError> {
    if !matches!(scope, "session" | "message") {
        return Err(ApiError::unprocessable("scope must be session or message"));
    }
    if item_ids.len() > 100 {
        return Err(ApiError::unprocessable(
            "itemIds must contain at most 100 items",
        ));
    }
    let unique: std::collections::HashSet<&String> = item_ids.iter().collect();
    if unique.len() != item_ids.len() {
        return Err(ApiError::unprocessable(
            "itemIds must not contain duplicates",
        ));
    }
    if scope == "message" && item_ids.is_empty() {
        return Err(ApiError::unprocessable(
            "itemIds is required when sharing a reply",
        ));
    }
    if scope == "session" && !item_ids.is_empty() {
        return Err(ApiError::unprocessable(
            "itemIds must be empty when sharing a session",
        ));
    }
    let session = crate::repo::sessions::get_session(&state.pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    let timeline = all_timeline_items(state, session_id).await?;
    let selected: Vec<Value> = if scope == "message" {
        let requested: std::collections::HashSet<&str> =
            item_ids.iter().map(String::as_str).collect();
        let mut found = std::collections::HashSet::new();
        for item in &timeline {
            if let Some(id) = item.get("id").and_then(Value::as_str) {
                if requested.contains(id) {
                    found.insert(id.to_string());
                }
            }
        }
        for requested_id in item_ids {
            if !found.contains(requested_id) {
                return Err(ApiError::not_found("timeline item not found"));
            }
        }
        timeline
            .iter()
            .filter(|item| {
                item.get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| requested.contains(id))
            })
            .cloned()
            .collect()
    } else {
        timeline.clone()
    };
    if selected.is_empty() {
        return Err(ApiError::unprocessable("there is no content to share"));
    }
    if scope == "message" {
        for item in &selected {
            let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
            let role = item.get("role").and_then(Value::as_str).unwrap_or("");
            if kind != "message" || role != "assistant" {
                return Err(ApiError::unprocessable(
                    "a reply share may only contain assistant messages",
                ));
            }
        }
    }
    let items: Vec<Value> = selected;
    let snapshot = json!({
        "session": {
            "id": session.id,
            "title": session.title,
            "runtime": session.runtime,
            "runtimeName": session.runtime_name,
            "cwd": session.cwd,
        },
        "items": items,
    });
    let allowed = attachment_file_ids(&items);
    let share_id = format!("shr_{}", crate::repo::accounts::random_hex(24));
    let now = crate::time::utc_now();
    sqlx::query(
        "INSERT INTO session_shares (id, user_id, session_id, scope, snapshot_json, \
         allowed_file_ids_json, created_at) VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&share_id)
    .bind(user_id)
    .bind(session_id)
    .bind(scope)
    .bind(serde_json::to_string(&snapshot).unwrap_or_else(|_| "{}".to_string()))
    .bind(serde_json::to_string(&allowed).unwrap_or_else(|_| "[]".to_string()))
    .bind(&now)
    .execute(&state.pool)
    .await?;
    Ok(json!({
        "shareId": share_id,
        "scope": scope,
        "createdAt": now,
    }))
}

pub async fn public_share(state: &AppState, share_id: &str) -> Result<Value, ApiError> {
    let row = sqlx::query(
        "SELECT id, scope, snapshot_json, allowed_file_ids_json, created_at \
         FROM session_shares WHERE id = $1",
    )
    .bind(share_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| ApiError::not_found("share not found"))?;
    let snapshot: Value = row
        .get::<String, _>("snapshot_json")
        .parse()
        .map_err(|_| ApiError::internal("invalid share snapshot"))?;
    let session = snapshot
        .get("session")
        .cloned()
        .ok_or_else(|| ApiError::internal("invalid share snapshot"))?;
    let items: Vec<Value> = snapshot
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(json!({
        "shareId": row.get::<String, _>("id"),
        "scope": row.get::<String, _>("scope"),
        "session": session,
        "items": items,
        "createdAt": row.get::<String, _>("created_at"),
        "serverTime": crate::time::utc_now(),
    }))
}

/// List the attachment IDs embedded in a share's snapshot.
pub async fn allowed_file_ids(state: &AppState, share_id: &str) -> Result<Vec<String>, ApiError> {
    let raw: Option<String> =
        sqlx::query_scalar("SELECT allowed_file_ids_json FROM session_shares WHERE id = $1")
            .bind(share_id)
            .fetch_optional(&state.pool)
            .await?;
    let raw = raw.ok_or_else(|| ApiError::not_found("share not found"))?;
    let ids: Vec<String> =
        serde_json::from_str(&raw).map_err(|_| ApiError::internal("invalid share snapshot"))?;
    Ok(ids)
}
