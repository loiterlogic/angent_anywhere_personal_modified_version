//! Durable event recovery for the per-session WebSocket.

use crate::error::ApiError;
use crate::models::{timeline_item_wire_json, SessionView};
use crate::repo::sessions::{
    get_session, get_session_seq, get_timeline_reset_seq, list_timeline_since,
};
use aa_contract::TimelineItem;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;

pub const DEFAULT_RECOVERY_LIMIT: i64 = 2_000;

pub fn parse_event_cursor(cursor: &str) -> Result<i64, ApiError> {
    let value = cursor
        .strip_prefix("seq:")
        .ok_or_else(|| ApiError::unprocessable("invalid event cursor"))?;
    if value.is_empty()
        || !value.bytes().all(|byte| byte.is_ascii_digit())
        || (value.len() > 1 && value.starts_with('0'))
    {
        return Err(ApiError::unprocessable("invalid event cursor"));
    }
    value
        .parse::<i64>()
        .map_err(|_| ApiError::unprocessable("invalid event cursor"))
}

pub fn event_cursor(sequence: i64) -> String {
    format!("seq:{sequence}")
}

/// Deterministic event identity. The Python server's exact hash input depends
/// on `json.dumps` spacing; clients treat the ID as opaque, and the canonical
/// form here is stable across Rust processes.
pub fn runtime_notice_updated_event(session_id: &str, notice: Value) -> Value {
    let sequence = notice
        .get("updatedSeq")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    protocol_event(
        session_id,
        sequence,
        "runtime.notice.updated",
        json!({"notice": notice}),
    )
}

pub fn runtime_notice_snapshot_event(session_id: &str, notices: &[Value]) -> Value {
    let sequence = notices
        .iter()
        .filter_map(|notice| notice.get("updatedSeq").and_then(Value::as_i64))
        .max()
        .unwrap_or(0);
    protocol_event(
        session_id,
        sequence,
        "runtime.notice.snapshot",
        json!({"notices": notices}),
    )
}

/// Live context usage event on the session channel. Not part of the durable
/// sequence; `sequence` is the session's current sequence for cursor shape.
pub fn runtime_usage_updated_event(session_id: &str, sequence: i64, usage: &Value) -> Value {
    let updated_at = usage
        .get("updatedAt")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let snapshot = usage.get("usage").cloned().unwrap_or(Value::Null);
    protocol_event(
        session_id,
        sequence,
        aa_contract::display::USAGE_EVENT_TYPE,
        aa_contract::display::usage_event_payload(session_id, &snapshot, updated_at),
    )
}

pub fn runtime_queue_updated_event(session_id: &str, sequence: i64, queue: &Value) -> Value {
    protocol_event(
        session_id,
        sequence,
        "runtime.queue.updated",
        json!({"queue": queue}),
    )
}

pub fn protocol_event(session_id: &str, sequence: i64, event_type: &str, payload: Value) -> Value {
    let canonical_payload = json!([event_type, payload]);
    let canonical = aa_contract::canonical_json(&canonical_payload)
        .unwrap_or_else(|_| canonical_payload.to_string());
    let digest = Sha256::digest(canonical.as_bytes());
    let mut hash = String::new();
    for byte in &digest[..6] {
        hash.push_str(&format!("{byte:02x}"));
    }
    json!({
        "protocolVersion": "3.0",
        "eventId": format!("evt_{sequence}_{hash}"),
        "sequence": sequence,
        "cursor": event_cursor(sequence),
        "type": event_type,
        "sessionId": session_id,
        "emittedAt": crate::time::utc_now(),
        "payload": payload,
    })
}

pub fn timeline_events(session_id: &str, items: &[TimelineItem]) -> Result<Vec<Value>, ApiError> {
    let mut events = Vec::with_capacity(items.len());
    for item in items {
        if item.updated_seq <= 0 {
            continue;
        }
        let item_value =
            timeline_item_wire_json(item).map_err(|error| ApiError::internal(error.to_string()))?;
        let event_type = if item.revision > 1 {
            "timeline.item_updated"
        } else {
            "timeline.item_created"
        };
        events.push(protocol_event(
            session_id,
            item.updated_seq,
            event_type,
            json!({"item": item_value}),
        ));
    }
    Ok(events)
}

/// Stored capability facts carry a connector clock and can be older than live
/// pushes. Recovery skips them while the connector is online; the client then
/// re-reads live capabilities over HTTP. Offline sessions keep the projection
/// because no live read can succeed.
async fn projection_events(
    pool: &PgPool,
    session_id: &str,
    sequence: i64,
    connector_online: bool,
) -> Result<Vec<Value>, ApiError> {
    let mut events = Vec::new();
    for projection in crate::repo::runtime_projections::list_for_session(pool, session_id).await? {
        let Some(event) =
            crate::repo::runtime_projections::to_event(session_id, sequence, &projection)
        else {
            continue;
        };
        if connector_online
            && event.get("type").and_then(Value::as_str) == Some("runtime.capability.updated")
        {
            continue;
        }
        events.push(event);
    }
    Ok(events)
}

pub async fn recover(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
    after: &str,
) -> Result<Value, ApiError> {
    let after_sequence = parse_event_cursor(after)?;
    let session = get_session(pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    let current_sequence = get_session_seq(pool, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    let reset_sequence = get_timeline_reset_seq(pool, session_id).await?.unwrap_or(0);
    let connector_online = session.connector_status == "online";

    if after_sequence > current_sequence || after_sequence < reset_sequence {
        return Ok(snapshot_required(current_sequence.max(reset_sequence)));
    }

    if after_sequence == current_sequence {
        let mut events = vec![protocol_event(
            session_id,
            current_sequence,
            "session.meta.updated",
            json!({"session": session}),
        )];
        let notices = crate::repo::notices::list_for_session(pool, session_id).await?;
        if !notices.is_empty() {
            events.push(runtime_notice_snapshot_event(session_id, &notices));
        }
        let queue = crate::repo::queue::read_queue(pool, user_id, session_id).await?;
        if queue.get("revision").and_then(Value::as_i64).unwrap_or(0) > 0 {
            events.push(runtime_queue_updated_event(
                session_id,
                current_sequence,
                &queue,
            ));
        }
        events
            .extend(projection_events(pool, session_id, current_sequence, connector_online).await?);
        return Ok(json!({
            "events": events,
            "nextCursor": event_cursor(current_sequence),
            "snapshotRequired": false,
            "serverTime": crate::time::utc_now(),
        }));
    }

    let (items, has_more) =
        list_timeline_since(pool, session_id, after_sequence, DEFAULT_RECOVERY_LIMIT).await?;
    if has_more {
        return Ok(snapshot_required(current_sequence));
    }
    let mut events = timeline_events(session_id, &items)?;
    if session.updated_seq > after_sequence {
        events.push(protocol_event(
            session_id,
            session.updated_seq,
            "session.meta.updated",
            json!({"session": session_value(&session)}),
        ));
    }
    let notices = crate::repo::notices::list_for_session(pool, session_id).await?;
    if !notices.is_empty() {
        events.push(runtime_notice_snapshot_event(session_id, &notices));
    }
    let queue = crate::repo::queue::read_queue(pool, user_id, session_id).await?;
    if queue.get("revision").and_then(Value::as_i64).unwrap_or(0) > 0 {
        events.push(runtime_queue_updated_event(
            session_id,
            current_sequence,
            &queue,
        ));
    }
    events.extend(projection_events(pool, session_id, current_sequence, connector_online).await?);
    events.sort_by_key(|event| {
        event
            .get("sequence")
            .and_then(Value::as_i64)
            .unwrap_or_default()
    });

    Ok(json!({
        "events": events,
        "nextCursor": event_cursor(current_sequence),
        "snapshotRequired": false,
        "serverTime": crate::time::utc_now(),
    }))
}

fn session_value(session: &SessionView) -> Value {
    serde_json::to_value(session).unwrap_or(Value::Null)
}

fn snapshot_required(sequence: i64) -> Value {
    json!({
        "events": [],
        "nextCursor": event_cursor(sequence),
        "snapshotRequired": true,
        "serverTime": crate::time::utc_now(),
    })
}

pub fn subscribed_event(session_id: &str, sequence: i64, client_id: &str) -> Value {
    protocol_event(
        session_id,
        sequence,
        "session.subscribed",
        json!({"clientId": client_id, "eventCursor": event_cursor(sequence)}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_parsing_is_strict() {
        assert_eq!(parse_event_cursor("seq:0").unwrap(), 0);
        assert_eq!(parse_event_cursor("seq:42").unwrap(), 42);
        assert!(parse_event_cursor("42").is_err());
        assert!(parse_event_cursor("seq:01").is_err());
        assert!(parse_event_cursor("seq:-1").is_err());
    }

    #[test]
    fn event_ids_are_stable_for_identical_payloads() {
        let first = protocol_event("s", 5, "timeline.item_created", json!({"a": 1}));
        let second = protocol_event("s", 5, "timeline.item_created", json!({"a": 1}));
        assert_eq!(first["eventId"], second["eventId"]);
        assert_eq!(first["cursor"], "seq:5");
        assert_eq!(first["protocolVersion"], "3.0");
    }
}
