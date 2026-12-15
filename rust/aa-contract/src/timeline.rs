//! Wire types for the stable public protocol.
//!
//! These types intentionally keep string tags open for forward compatibility:
//! unknown runtime timeline kinds must survive a round trip on older clients.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PROTOCOL_VERSION_V3: &str = "3.0";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventEnvelope {
    pub protocol_version: String,
    pub event_id: String,
    pub sequence: i64,
    pub cursor: String,
    #[serde(rename = "type")]
    pub event_type: String,
    pub session_id: String,
    pub emitted_at: String,
    #[serde(default)]
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ErrorEnvelope {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub retryable: bool,
    #[serde(default)]
    pub details: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TimelineSource {
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub item_id: Option<String>,
    #[serde(default)]
    pub item_type: Option<String>,
    #[serde(default)]
    pub event: Option<String>,
    #[serde(default)]
    pub derived_key: Option<String>,
    #[serde(default)]
    pub client_message_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TimelineItemIn {
    pub id: String,
    pub session_id: String,
    #[serde(rename = "type")]
    pub item_type: String,
    pub status: String,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default = "empty_object")]
    pub content: Value,
    #[serde(default = "empty_object")]
    pub source: Value,
    pub order_seq: i32,
    #[serde(default = "default_revision")]
    pub revision: i64,
    pub content_hash: String,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub completed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TimelineItem {
    pub id: String,
    pub session_id: String,
    #[serde(rename = "type")]
    pub item_type: String,
    pub status: String,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default = "empty_object")]
    pub content: Value,
    #[serde(default = "empty_object")]
    pub source: Value,
    pub order_seq: i32,
    #[serde(default = "default_revision")]
    pub revision: i64,
    pub content_hash: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub completed_at: Option<String>,
    pub updated_seq: i64,
}

impl From<&TimelineItem> for TimelineItemIn {
    fn from(item: &TimelineItem) -> Self {
        Self {
            id: item.id.clone(),
            session_id: item.session_id.clone(),
            item_type: item.item_type.clone(),
            status: item.status.clone(),
            role: item.role.clone(),
            content: item.content.clone(),
            source: item.source.clone(),
            order_seq: item.order_seq,
            revision: item.revision,
            content_hash: item.content_hash.clone(),
            created_at: Some(item.created_at.clone()),
            updated_at: Some(item.updated_at.clone()),
            completed_at: item.completed_at.clone(),
        }
    }
}

fn empty_object() -> Value {
    Value::Object(Default::default())
}

fn default_revision() -> i64 {
    1
}

impl TimelineItemIn {
    pub fn new(
        id: impl Into<String>,
        session_id: impl Into<String>,
        item_type: impl Into<String>,
        status: impl Into<String>,
        order_seq: i32,
        content: Value,
        content_hash: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            session_id: session_id.into(),
            item_type: item_type.into(),
            status: status.into(),
            role: None,
            content,
            source: empty_object(),
            order_seq,
            revision: 1,
            content_hash: content_hash.into(),
            created_at: None,
            updated_at: None,
            completed_at: None,
        }
    }
}
