//! Pure protocol/domain logic shared by Server, Connector and generated clients.
//!
//! Nothing in this crate performs IO or owns state: callers pass immutable
//! values and receive deterministic results that can be replayed in tests.

use aa_contract::canonical::canonical_json;
use aa_contract::{domain_digest, sha256_hex, TimelineItem, TimelineItemIn};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const DERIVED_SESSION_TITLE_MAX_CHARS: usize = 48;

/// Legacy content hash, kept byte-for-byte compatible with stored records.
///
/// It mirrors `connector.runtime_protocol.timeline.timeline_content_hash`
/// and the DSH timeline projection in `aa-connector/src/runtime/dsh.rs` for
/// well-formed JSON.
pub fn timeline_content_hash_legacy(
    item_type: &str,
    status: &str,
    role: Option<&str>,
    content: &Value,
) -> Result<String, aa_contract::CanonicalError> {
    let payload = json!({
        "type": item_type,
        "status": status,
        "role": role,
        "content": content,
    });
    let encoded = canonical_json(&payload)?;
    Ok(format!("sha256:{}", sha256_hex(encoded.as_bytes())))
}

/// v3 content hash with an explicit protocol domain separator.
pub fn timeline_content_hash_v3(
    item_type: &str,
    status: &str,
    role: Option<&str>,
    content: &Value,
) -> Result<String, aa_contract::CanonicalError> {
    let payload = json!({
        "type": item_type,
        "status": status,
        "role": role,
        "content": content,
    });
    let encoded = canonical_json(&payload)?;
    Ok(domain_digest("aa.timeline.v3", &encoded))
}

/// Keep the last value for each stable item ID, matching an incremental batch.
pub fn latest_by_id(items: &[TimelineItemIn]) -> BTreeMap<String, TimelineItemIn> {
    let mut by_id = BTreeMap::new();
    for item in items {
        by_id.insert(item.id.clone(), item.clone());
    }
    by_id
}

/// Deterministic read ordering for a materialized session timeline.
pub fn sort_timeline(items: &mut [TimelineItem]) {
    items.sort_by(|left, right| {
        (left.order_seq, left.updated_seq, left.id.as_str()).cmp(&(
            right.order_seq,
            right.updated_seq,
            right.id.as_str(),
        ))
    });
}

/// Monotonic per-item revision rule used by the Server and reducer.
pub fn next_revision(incoming: &TimelineItemIn, existing: Option<&TimelineItem>) -> i64 {
    match existing {
        None => incoming.revision,
        Some(current) => incoming.revision.max(current.revision + 1),
    }
}

/// Whether an incoming item has the same identity state as the stored one.
pub fn item_state_unchanged(existing: &TimelineItem, incoming: &TimelineItemIn) -> bool {
    existing.content_hash == incoming.content_hash
}

/// First user-message title projection, matching the Server's 48-char rule.
pub fn derive_session_title(items: &[TimelineItemIn]) -> Option<String> {
    let mut ordered: Vec<&TimelineItemIn> = items.iter().collect();
    ordered.sort_by(|left, right| {
        (left.order_seq, left.id.as_str()).cmp(&(right.order_seq, right.id.as_str()))
    });
    for item in ordered {
        if item.item_type != "message" || item.role.as_deref() != Some("user") {
            continue;
        }
        let Some(text) = item.content.get("text").and_then(Value::as_str) else {
            continue;
        };
        let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            continue;
        }
        return Some(truncate_title(&collapsed));
    }
    None
}

pub fn truncate_title(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= DERIVED_SESSION_TITLE_MAX_CHARS {
        return text.to_string();
    }
    let prefix: String = chars
        .into_iter()
        .take(DERIVED_SESSION_TITLE_MAX_CHARS)
        .collect();
    format!("{}...", prefix.trim_end())
}

/// Produce the stable cursor token for a per-session sequence.
pub fn session_cursor(seq: u64) -> String {
    format!("seq:{seq}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message_item(id: &str, order_seq: i32, role: &str, text: &str) -> TimelineItemIn {
        let mut item = TimelineItemIn::new(
            id,
            "session-1",
            "message",
            "done",
            order_seq,
            json!({"text": text}),
            "sha256:test",
        );
        item.role = Some(role.to_string());
        item
    }

    #[test]
    fn legacy_hash_matches_plugin_golden_vector() {
        let content = json!({"text": "a👇b 中文"});
        let hash = timeline_content_hash_legacy("message", "done", Some("assistant"), &content)
            .expect("hash");
        assert_eq!(
            hash,
            "sha256:3eb87e69d00155d99a798cfabc947b72cfe5ce6af12bfeff753c708d69e3adca"
        );
    }

    #[test]
    fn canonical_json_sorts_nested_keys_and_keeps_unicode_literal() {
        let value = json!({
            "z": [3, 2, 1],
            "a": {"β": "中文", "a": true},
            "type": "message"
        });
        assert_eq!(
            canonical_json(&value).expect("canonical"),
            "{\"a\":{\"a\":true,\"β\":\"中文\"},\"type\":\"message\",\"z\":[3,2,1]}"
        );
    }

    #[test]
    fn v3_hash_is_domain_separated_from_legacy_hash() {
        let content = json!({"text": "hello"});
        let legacy =
            timeline_content_hash_legacy("message", "done", Some("assistant"), &content).unwrap();
        let v3 = timeline_content_hash_v3("message", "done", Some("assistant"), &content).unwrap();
        assert!(legacy.starts_with("sha256:"));
        assert!(v3.starts_with("sha256:"));
        assert_ne!(legacy, v3);
    }

    #[test]
    fn latest_by_id_keeps_the_last_value_in_a_batch() {
        let first = message_item("same-id", 1, "assistant", "partial");
        let second = message_item("same-id", 1, "assistant", "complete");
        let merged = latest_by_id(&[first, second]);
        assert_eq!(merged["same-id"].content["text"], "complete");
    }

    #[test]
    fn title_projection_uses_earliest_user_message_and_truncates_on_char_boundaries() {
        let items = vec![
            message_item("assistant-first", 0, "assistant", "ignored"),
            message_item("second-user", 2, "user", "later"),
            message_item(
                "first-user",
                1,
                "user",
                "  Fix   the build\nwith unicode 👇 中文 and a very long suffix that exceeds the limit  ",
            ),
        ];
        let title = derive_session_title(&items).expect("title");
        assert!(title.starts_with("Fix the build with unicode 👇 中文"));
        assert!(title.ends_with("..."));
        assert!(title.chars().count() <= DERIVED_SESSION_TITLE_MAX_CHARS + 3);
    }

    #[test]
    fn empty_whitespace_message_does_not_create_a_title() {
        let items = vec![message_item("empty", 1, "user", " \n\t ")];
        assert_eq!(derive_session_title(&items), None);
    }

    #[test]
    fn next_revision_never_decreases_and_advances_existing_items() {
        let incoming = message_item("item", 1, "assistant", "new");
        let existing = TimelineItem {
            id: "item".into(),
            session_id: "session-1".into(),
            item_type: "message".into(),
            status: "inProgress".into(),
            role: Some("assistant".into()),
            content: json!({"text": "old"}),
            source: json!({}),
            order_seq: 1,
            revision: 4,
            content_hash: "sha256:old".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            completed_at: None,
            updated_seq: 10,
        };
        assert_eq!(next_revision(&incoming, Some(&existing)), 5);
        let mut advanced = incoming.clone();
        advanced.revision = 9;
        assert_eq!(next_revision(&advanced, Some(&existing)), 9);
        let mut newer = existing.clone();
        newer.revision = 12;
        assert_eq!(next_revision(&incoming, Some(&newer)), 13);
    }
}
