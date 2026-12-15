//! Wire models shared by the HTTP and WebSocket handlers.

use aa_contract::{TimelineItem, TimelineItemIn};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub id: String,
    pub connector_id: String,
    pub project_id: Option<String>,
    pub connector_status: String,
    pub runtime: String,
    pub runtime_id: String,
    pub runtime_type: Option<String>,
    pub runtime_name: Option<String>,
    pub runtime_type_display_name: Option<String>,
    pub external_session_id: Option<String>,
    pub kind: String,
    pub parent_session_id: Option<String>,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub status: String,
    pub pinned: bool,
    pub pinned_at: Option<String>,
    pub archived: bool,
    pub archived_at: Option<String>,
    pub user_archived: bool,
    pub source_availability: String,
    pub source_availability_reason: Option<String>,
    pub source_availability_updated_at: Option<String>,
    pub source_observation_origin: Option<String>,
    pub archive_source: Option<String>,
    pub unread: bool,
    pub last_read_seq: i64,
    pub latest_turn_end_seq: i64,
    pub last_synced_at: Option<String>,
    pub source_observed_at: Option<String>,
    pub last_activity_at: Option<String>,
    pub last_item_at: Option<String>,
    pub last_item_order_seq: Option<i32>,
    pub sort_at: Option<String>,
    pub updated_seq: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorView {
    pub id: String,
    pub user_id: String,
    pub name: String,
    pub connector_kind: String,
    pub device_os: Option<String>,
    pub status: String,
    pub last_seen_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
    pub id: String,
    pub user_id: String,
    pub connector_id: String,
    pub name: String,
    pub workspace_path: String,
    pub manually_created: bool,
    pub pinned: bool,
    pub pinned_at: Option<String>,
    pub active_session_count: i64,
    pub sidebar_session_counts: Value,
    pub last_activity_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Notification {
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct IngestRequest {
    pub notifications: Vec<Notification>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RejectedNotification {
    pub index: usize,
    pub method: String,
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_type: Option<String>,
    pub retryable: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestResponse {
    pub accepted: usize,
    pub rejected: Vec<RejectedNotification>,
    pub server_time: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    pub email: String,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub password_verifier: Option<String>,
    #[serde(default)]
    pub password_salt: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthResponse {
    pub user_id: String,
    pub email: Option<String>,
    pub email_verified: bool,
    pub display_name: String,
    pub role: String,
    pub access_token: String,
    pub token_type: &'static str,
    pub server_time: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMeResponse {
    pub user_id: String,
    pub email: Option<String>,
    pub email_verified: bool,
    pub display_name: String,
    pub role: String,
    pub disabled: bool,
    pub avatar: Option<String>,
    pub server_time: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthConfigResponse {
    pub email_verification_required: bool,
    pub needs_bootstrap: bool,
    pub registration_open: bool,
    pub oauth_registration_open: bool,
    pub oauth_enabled: bool,
    pub oauth_provider_label: Option<String>,
    pub password_reset_enabled: bool,
    pub setup_token_expires_at: Option<String>,
    pub server_time: String,
}

/// Serialize a TimelineItem exactly like Python's
/// `json.dumps(item.model_dump(exclude_none=True), sort_keys=True, separators=(",", ":"))`.
pub fn timeline_item_payload_json(item: &TimelineItem) -> Result<String, String> {
    let mut value = serde_json::to_value(item).map_err(|error| error.to_string())?;
    if let Value::Object(ref mut map) = value {
        map.retain(|_, entry| !entry.is_null());
    }
    aa_contract::canonical_json(&value).map_err(|error| error.to_string())
}

/// Serialize a TimelineItem for HTTP responses with nulls preserved, matching
/// `model_dump(mode="json")`.
pub fn timeline_item_wire_json(item: &TimelineItem) -> Result<Value, serde_json::Error> {
    serde_json::to_value(item)
}

pub fn timeline_item_from_payload(payload: &str) -> Option<TimelineItem> {
    serde_json::from_str::<TimelineItem>(payload)
        .ok()
        .or_else(|| {
            let value: Value = serde_json::from_str(payload).ok()?;
            serde_json::from_value::<TimelineItem>(value).ok()
        })
}

/// `updatedAt || completedAt || createdAt`, the value shown in session lists.
pub fn item_display_at(item: &TimelineItem) -> Option<String> {
    [
        item.updated_at.as_str(),
        item.completed_at.as_deref().unwrap_or(""),
        item.created_at.as_str(),
    ]
    .into_iter()
    .find(|value| !value.is_empty())
    .map(str::to_string)
}

pub fn blank_title(value: Option<&str>) -> bool {
    value
        .map(|title| title.chars().all(|character| character.is_whitespace()))
        .unwrap_or(true)
}

pub fn timeline_item_time(
    _item: &TimelineItemIn,
    created_at: &str,
    updated_at: &str,
    completed_at: Option<&str>,
) -> Option<String> {
    [Some(created_at), completed_at, Some(updated_at)]
        .into_iter()
        .flatten()
        .filter(|value| !value.is_empty())
        .max()
        .map(str::to_string)
}

pub fn empty_sidebar_counts() -> Value {
    json!({"active": 0, "archived": 0})
}

pub fn session_from_row(row: &SessionRow) -> SessionView {
    let archived = row.archived != 0;
    let title = row.title.clone().filter(|value| !value.trim().is_empty());
    let last_read_seq = row.last_read_seq;
    let latest_turn_end_seq = row.latest_turn_end_seq;
    let has_latest = row.latest_item_order_seq.is_some();
    let sort_at = row
        .sort_at
        .clone()
        .or_else(|| row.latest_item_at.clone())
        .or_else(|| row.last_activity_at.clone())
        .or_else(|| Some(row.created_at.clone()));
    let source_availability = match row.source_state.as_deref() {
        Some("visible") | Some("available") | None => "available",
        Some("hidden") | Some("unavailable") => "unavailable",
        Some("archived") => "archived",
        Some("deleted") => "deleted",
        Some("missing") => "missing",
        Some(_) => "unknown",
    };
    SessionView {
        id: row.id.clone(),
        connector_id: row.connector_id.clone(),
        project_id: row.project_id.clone(),
        connector_status: row.connector_status.clone(),
        runtime: row.runtime.clone(),
        runtime_id: row.runtime_id.clone(),
        runtime_type: Some(row.runtime.clone()),
        runtime_name: row.runtime_name.clone(),
        runtime_type_display_name: row.runtime_type_display_name.clone(),
        external_session_id: row.external_session_id.clone(),
        kind: row.kind.clone().unwrap_or_else(|| "chat".to_string()),
        parent_session_id: row.parent_session_id.clone(),
        title,
        cwd: row.cwd.clone(),
        status: row.status.clone(),
        pinned: row.pinned != 0,
        pinned_at: row.pinned_at.clone(),
        archived,
        archived_at: row.archived_at.clone(),
        user_archived: archived,
        source_availability: source_availability.to_string(),
        source_availability_reason: row.source_state_reason.clone(),
        source_availability_updated_at: row.source_state_at.clone(),
        source_observation_origin: row.source_observation_origin.clone(),
        archive_source: if archived {
            Some("user".to_string())
        } else {
            None
        },
        unread: latest_turn_end_seq > last_read_seq,
        last_read_seq,
        latest_turn_end_seq,
        last_synced_at: row.last_synced_at.clone(),
        source_observed_at: row.source_observed_at.clone(),
        last_activity_at: row.last_activity_at.clone(),
        last_item_at: if has_latest {
            row.latest_item_at.clone()
        } else {
            None
        },
        last_item_order_seq: if has_latest {
            row.latest_item_order_seq
        } else {
            None
        },
        sort_at,
        updated_seq: row.updated_seq,
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SessionRow {
    pub id: String,
    pub connector_id: String,
    pub project_id: Option<String>,
    pub connector_status: String,
    pub runtime: String,
    pub runtime_id: String,
    pub runtime_name: Option<String>,
    pub runtime_type_display_name: Option<String>,
    pub external_session_id: Option<String>,
    pub kind: Option<String>,
    pub parent_session_id: Option<String>,
    pub title: Option<String>,
    pub cwd: Option<String>,
    pub status: String,
    pub pinned: i32,
    pub pinned_at: Option<String>,
    pub archived: i32,
    pub archived_at: Option<String>,
    pub source_state: Option<String>,
    pub source_state_reason: Option<String>,
    pub source_state_at: Option<String>,
    pub source_observation_origin: Option<String>,
    pub last_read_seq: i64,
    pub latest_turn_end_seq: i64,
    pub last_synced_at: Option<String>,
    pub source_observed_at: Option<String>,
    pub last_activity_at: Option<String>,
    pub latest_item_at: Option<String>,
    pub latest_item_order_seq: Option<i32>,
    pub sort_at: Option<String>,
    pub updated_seq: i64,
    pub created_at: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use aa_contract::TimelineItem;
    use serde_json::json;

    fn sample_item() -> TimelineItem {
        TimelineItem {
            id: "item-1".into(),
            session_id: "sess-1".into(),
            item_type: "message".into(),
            status: "done".into(),
            role: Some("user".into()),
            content: json!({"text": "hello"}),
            source: json!({"runtime": "codex"}),
            order_seq: 1,
            revision: 1,
            content_hash: "sha256:abc".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:01Z".into(),
            completed_at: None,
            updated_seq: 3,
        }
    }

    #[test]
    fn payload_json_sorts_keys_and_omits_null_fields() {
        let payload = timeline_item_payload_json(&sample_item()).unwrap();
        assert!(!payload.contains("completedAt"));
        assert!(payload.starts_with("{\"content\":"));
        assert!(payload.contains("\"sessionId\":\"sess-1\""));
    }

    #[test]
    fn blank_titles_include_whitespace_only_strings() {
        assert!(blank_title(None));
        assert!(blank_title(Some("  \n\t")));
        assert!(!blank_title(Some("x")));
    }

    #[test]
    fn display_time_prefers_updated_at() {
        let item = sample_item();
        assert_eq!(
            item_display_at(&item).as_deref(),
            Some("2026-01-01T00:00:01Z")
        );
    }
}
