//! Connector timeline ingest with a single transaction per session.
//!
//! The transaction locks the session row, reserves consecutive revisions,
//! upserts timeline rows, projects the first user-message title, and refreshes
//! the session's latest-item summary. Subscribers are woken only after commit.

use crate::error::ApiError;
use crate::hub::{Hub, HubEvent};
use crate::models::{
    blank_title, item_display_at, timeline_item_payload_json, IngestResponse, Notification,
    RejectedNotification,
};
use aa_contract::TimelineItem;
use aa_core::{next_revision, truncate_title};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Row, Transaction};
use std::collections::{BTreeMap, HashMap, HashSet};

const PROTOCOL_MAX_REVISION: i64 = 9_007_199_254_740_991;
/// Largest single `timeline.sync` snapshot the Server applies in one
/// transaction. A multi-megabyte complete sync (thousands of thinking/tool
/// items) can outlast the Connector's delivery timeout; rejecting it as
/// non-retryable makes the Connector drop it instead of retrying the same
/// payload forever. Connectors that split complete syncs stay well below it.
const MAX_TIMELINE_SYNC_ITEMS: usize = 4_000;

#[derive(Debug, Clone)]
pub struct SessionChange {
    pub session_id: String,
    pub seq: i64,
    pub item_ids: Vec<String>,
}

#[derive(Debug)]
struct PreparedTimeline {
    index: usize,
    session_id: String,
    method: String,
    source_observed_at: Option<String>,
    complete: bool,
    snapshot_range: Option<(Option<i64>, Option<i64>)>,
    items: Vec<aa_contract::TimelineItemIn>,
}

fn rejection(
    index: usize,
    method: &str,
    code: &str,
    message: &str,
    retryable: bool,
) -> RejectedNotification {
    RejectedNotification {
        index,
        method: method.to_string(),
        code: code.to_string(),
        message: message.to_string(),
        error_type: Some("NotificationValidationError".to_string()),
        retryable,
    }
}

fn parse_item(value: &Value) -> Result<aa_contract::TimelineItemIn, String> {
    serde_json::from_value::<aa_contract::TimelineItemIn>(value.clone())
        .map_err(|error| error.to_string())
        .and_then(|item| {
            if item.id.trim().is_empty() {
                Err("timeline item id is required".to_string())
            } else if item.session_id.trim().is_empty() {
                Err("timeline item sessionId is required".to_string())
            } else {
                Ok(item)
            }
        })
}

/// Keep the last value per item ID while preserving first-occurrence order,
/// matching a Python dict comprehension.
fn latest_by_id_ordered(
    items: Vec<aa_contract::TimelineItemIn>,
) -> Vec<aa_contract::TimelineItemIn> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, aa_contract::TimelineItemIn> = HashMap::new();
    for item in items {
        if !map.contains_key(&item.id) {
            order.push(item.id.clone());
        }
        map.insert(item.id.clone(), item);
    }
    order.into_iter().filter_map(|id| map.remove(&id)).collect()
}

fn title_from_item(item: &TimelineItem) -> Option<String> {
    if item.item_type != "message" || item.role.as_deref() != Some("user") {
        return None;
    }
    let text = item.content.get("text")?.as_str()?;
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        None
    } else {
        Some(truncate_title(&collapsed))
    }
}

/// Match the Python ordering `(orderSeq, updatedSeq, id)` over stored rows.
fn project_title(items: &[TimelineItem]) -> Option<String> {
    let mut ordered: Vec<&TimelineItem> = items.iter().collect();
    ordered.sort_by(|left, right| {
        (left.order_seq, left.updated_seq, left.id.as_str()).cmp(&(
            right.order_seq,
            right.updated_seq,
            right.id.as_str(),
        ))
    });
    for item in ordered {
        if let Some(title) = title_from_item(item) {
            return Some(title);
        }
    }
    None
}

fn advisory_lock_key(session_id: &str) -> i64 {
    let digest = Sha256::digest(session_id.as_bytes());
    i64::from_be_bytes(digest[..8].try_into().expect("sha256 is 32 bytes"))
}

pub async fn ingest_notifications(
    pool: &PgPool,
    hub: &Hub,
    connector_id: &str,
    user_id: &str,
    notifications: &[Notification],
) -> Result<IngestResponse, ApiError> {
    ingest_notifications_with_wake(pool, hub, connector_id, user_id, notifications, None).await
}

/// Same as [`ingest_notifications`], optionally waking the queue dispatcher
/// when a session leaves a busy status or duplicates are ready to dispatch.
pub async fn ingest_notifications_with_wake(
    pool: &PgPool,
    hub: &Hub,
    connector_id: &str,
    user_id: &str,
    notifications: &[Notification],
    queue_wake: Option<&tokio::sync::Notify>,
) -> Result<IngestResponse, ApiError> {
    let mut accepted = 0usize;
    let mut rejected: Vec<RejectedNotification> = Vec::new();
    let mut timeline_groups: BTreeMap<String, Vec<PreparedTimeline>> = BTreeMap::new();
    let mut immediate_changes: Vec<SessionChange> = Vec::new();
    let mut notice_changes: Vec<crate::repo::notices::NoticeChange> = Vec::new();
    let mut usage_changes: Vec<String> = Vec::new();
    let mut queue_wake_needed = false;

    for (index, notification) in notifications.iter().enumerate() {
        match notification.method.as_str() {
            "connector.heartbeat" => {
                let connection_id = notification
                    .params
                    .get("connectionId")
                    .and_then(Value::as_str);
                crate::repo::auth::touch_connector(pool, connector_id, connection_id)
                    .await
                    .map_err(ApiError::from)?;
                accepted += 1;
            }
            "connector.preferencesUpdated" => {
                match crate::repo::connectors::update_preferences(
                    pool,
                    connector_id,
                    notification.params.clone(),
                )
                .await
                {
                    Ok(()) => accepted += 1,
                    Err(error) => rejected.push(rejection(
                        index,
                        "connector.preferencesUpdated",
                        "preferences_update_failed",
                        &error.to_string(),
                        true,
                    )),
                }
            }
            "protocol.capabilitiesUpdated" => {
                match crate::repo::connectors::update_protocol_capabilities(
                    pool,
                    connector_id,
                    &notification.params,
                )
                .await
                {
                    Ok(_) => accepted += 1,
                    Err(error) => rejected.push(rejection(
                        index,
                        "protocol.capabilitiesUpdated",
                        "capabilities_update_failed",
                        &error.to_string(),
                        false,
                    )),
                }
            }
            "runtime.statusChanged" => {
                match apply_runtime_status(pool, connector_id, &notification.params).await {
                    Ok(()) => accepted += 1,
                    Err(error) => rejected.push(rejection(
                        index,
                        "runtime.statusChanged",
                        "runtime_status_failed",
                        &error,
                        true,
                    )),
                }
            }
            "session.state.updated" => {
                match apply_session_state_updated(pool, connector_id, &notification.params).await {
                    Ok((change, should_wake)) => {
                        queue_wake_needed |= should_wake;
                        immediate_changes.push(change);
                        accepted += 1;
                    }
                    Err(error) => rejected.push(rejection(
                        index,
                        "session.state.updated",
                        "session_state_failed",
                        &error,
                        true,
                    )),
                }
            }
            "session.turnEnded" => {
                match apply_turn_ended(pool, connector_id, &notification.params).await {
                    Ok((change, should_wake)) => {
                        queue_wake_needed |= should_wake;
                        immediate_changes.push(change);
                        accepted += 1;
                    }
                    Err(error) => rejected.push(rejection(
                        index,
                        "session.turnEnded",
                        "session_turn_end_failed",
                        &error,
                        true,
                    )),
                }
            }
            "session.meta.upsert" | "session.updated" => {
                match apply_session_meta_upsert(pool, connector_id, &notification.params).await {
                    Ok(change) => {
                        immediate_changes.push(change);
                        accepted += 1;
                    }
                    Err(error) => rejected.push(rejection(
                        index,
                        &notification.method,
                        "session_meta_failed",
                        &error,
                        true,
                    )),
                }
            }
            "session.source.updated" => {
                match apply_session_source_updated(pool, connector_id, &notification.params).await {
                    Ok(change) => {
                        immediate_changes.push(change);
                        accepted += 1;
                    }
                    Err(error) => rejected.push(rejection(
                        index,
                        "session.source.updated",
                        "session_source_failed",
                        &error,
                        true,
                    )),
                }
            }
            "session.inventory.begin" => {
                accepted += 1;
            }
            "session.inventory.complete" => {
                match apply_session_inventory_complete(pool, connector_id, &notification.params)
                    .await
                {
                    Ok(changes) => {
                        immediate_changes.extend(changes);
                        accepted += 1;
                    }
                    Err(error) => rejected.push(rejection(
                        index,
                        "session.inventory.complete",
                        "session_inventory_failed",
                        &error,
                        true,
                    )),
                }
            }
            "session.usage.updated" | "runtime.usage.updated" => {
                match crate::repo::notices::apply_usage_notification(
                    pool,
                    connector_id,
                    &notification.params,
                )
                .await
                {
                    Ok(change) => {
                        if let Some(change) = change {
                            usage_changes.push(change.session_id);
                        }
                        accepted += 1;
                    }
                    Err(error) => rejected.push(rejection(
                        index,
                        &notification.method,
                        "usage_update_failed",
                        &error,
                        true,
                    )),
                }
            }
            "notice.upsert" | "runtime.notice.updated" => {
                match crate::repo::notices::apply_notification(
                    pool,
                    connector_id,
                    &notification.params,
                )
                .await
                {
                    Ok(change) => {
                        if let Some(change) = change {
                            notice_changes.push(change);
                        }
                        accepted += 1;
                    }
                    Err(error) => rejected.push(rejection(
                        index,
                        &notification.method,
                        "notice_update_failed",
                        &error,
                        true,
                    )),
                }
            }
            "runtime.capability.updated"
            | "session.capability.updated"
            | "runtime.catalog.updated"
            | "catalog.model.update"
            | "catalog.permission.update"
            | "planning.observed"
            | "session.planning.updated"
            | "session.goal.updated" => {
                match crate::repo::runtime_projections::ingest_method(
                    pool,
                    hub,
                    user_id,
                    connector_id,
                    &notification.method,
                    &notification.params,
                )
                .await
                {
                    Ok(_) => accepted += 1,
                    Err(error) => rejected.push(rejection(
                        index,
                        &notification.method,
                        "projection_update_failed",
                        &error,
                        true,
                    )),
                }
            }
            "timeline.sync" | "timeline.itemUpsert" => {
                match prepare_timeline_notification(
                    pool,
                    connector_id,
                    index,
                    &notification.method,
                    &notification.params,
                )
                .await
                {
                    Ok(prepared) => {
                        timeline_groups
                            .entry(prepared.session_id.clone())
                            .or_default()
                            .push(prepared);
                    }
                    Err(error) => rejected.push(error),
                }
            }
            other => rejected.push(rejection(
                index,
                other,
                "not_implemented_v3",
                "notification method is not migrated to aa-server yet",
                false,
            )),
        }
    }

    let mut changes: Vec<SessionChange> = Vec::new();
    for (session_id, group) in timeline_groups {
        match apply_session_group(pool, &session_id, &group).await {
            Ok(mut group_changes) => {
                accepted += group.len();
                changes.append(&mut group_changes);
            }
            Err(error) => {
                tracing::error!(session_id = %session_id, error = %error, "timeline group rejected");
                for prepared in &group {
                    rejected.push(rejection(
                        prepared.index,
                        &prepared.method,
                        "ingest_failed",
                        "timeline transaction failed; retry with the same item IDs",
                        true,
                    ));
                }
            }
        }
    }
    rejected.sort_by_key(|entry| entry.index);

    // Wake subscribers only after the transaction committed.
    for change in immediate_changes.iter().chain(changes.iter()) {
        hub.publish(HubEvent::SessionCommitted {
            user_id: user_id.to_string(),
            session_id: change.session_id.clone(),
            seq: change.seq,
            item_ids: change.item_ids.clone(),
        });
    }

    for change in notice_changes {
        hub.publish(HubEvent::RuntimeNoticeChanged {
            user_id: user_id.to_string(),
            session_id: change.session_id,
            notice_id: change.notice_id,
        });
    }

    for session_id in usage_changes {
        hub.publish(HubEvent::RuntimeUsageChanged {
            user_id: user_id.to_string(),
            session_id,
        });
    }

    if queue_wake_needed {
        if let Some(wake) = queue_wake {
            wake.notify_one();
        }
    }

    Ok(IngestResponse {
        accepted,
        rejected,
        server_time: crate::time::utc_now(),
    })
}

async fn prepare_timeline_notification(
    pool: &PgPool,
    connector_id: &str,
    index: usize,
    method: &str,
    params: &Value,
) -> Result<PreparedTimeline, RejectedNotification> {
    let requested_session_id = params
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            rejection(
                index,
                method,
                "invalid_params",
                "sessionId is required",
                false,
            )
        })?;
    let snapshot_range = match params.get("snapshotRange") {
        None | Some(Value::Null) => None,
        Some(Value::Object(range)) => {
            let bound = |key: &str| -> Result<Option<i64>, RejectedNotification> {
                match range.get(key) {
                    None | Some(Value::Null) => Ok(None),
                    Some(Value::Number(number)) => number
                        .as_i64()
                        .filter(|value| {
                            *value >= -9_007_199_254_740_991 && *value <= 9_007_199_254_740_991
                        })
                        .map(Some)
                        .ok_or_else(|| {
                            rejection(
                                index,
                                method,
                                "invalid_snapshot_range",
                                &format!("snapshotRange.{key} must be a safe integer or null"),
                                false,
                            )
                        }),
                    Some(_) => Err(rejection(
                        index,
                        method,
                        "invalid_snapshot_range",
                        &format!("snapshotRange.{key} must be an integer or null"),
                        false,
                    )),
                }
            };
            let after = bound("afterOrderSeq")?;
            let through = bound("throughOrderSeq")?;
            if let (Some(after), Some(through)) = (after, through) {
                if after > through {
                    return Err(rejection(
                        index,
                        method,
                        "invalid_snapshot_range",
                        "snapshotRange.afterOrderSeq must not exceed throughOrderSeq",
                        false,
                    ));
                }
            }
            Some((after, through))
        }
        Some(_) => {
            return Err(rejection(
                index,
                method,
                "invalid_snapshot_range",
                "snapshotRange must be an object",
                false,
            ))
        }
    };
    let source_observed_at = params
        .get("sourceObservedAt")
        .and_then(Value::as_str)
        .map(str::to_string);

    let items: Vec<aa_contract::TimelineItemIn> = if method == "timeline.sync" {
        let raw_items = params
            .get("items")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                rejection(
                    index,
                    method,
                    "invalid_params",
                    "items must be an array",
                    false,
                )
            })?;
        if raw_items.len() > MAX_TIMELINE_SYNC_ITEMS {
            return Err(rejection(
                index,
                method,
                "timeline_sync_too_large",
                &format!(
                    "timeline.sync carries {} items; split it into batches of at most {}",
                    raw_items.len(),
                    MAX_TIMELINE_SYNC_ITEMS
                ),
                false,
            ));
        }
        raw_items
            .iter()
            .map(parse_item)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| rejection(index, method, "invalid_timeline_item", &error, false))?
    } else {
        let raw_item = params
            .get("item")
            .ok_or_else(|| rejection(index, method, "invalid_params", "item is required", false))?;
        let item = parse_item(raw_item)
            .map_err(|error| rejection(index, method, "invalid_timeline_item", &error, false))?;
        if matches!(item.item_type.as_str(), "turn.start" | "turn.end") {
            return Err(rejection(
                index,
                method,
                "unsupported_timeline_marker",
                "turn lifecycle markers must use dedicated session notifications",
                false,
            ));
        }
        vec![item]
    };

    let external_session_id = items.iter().find_map(|item| {
        item.source
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    });
    let runtime = params.get("runtime").and_then(Value::as_str);
    let runtime_id = params.get("runtimeId").and_then(Value::as_str);

    let session_id = resolve_session(
        pool,
        connector_id,
        requested_session_id,
        external_session_id.as_deref(),
        runtime,
        runtime_id,
    )
    .await
    .map_err(|error| rejection(index, method, "session_not_found", &error, false))?;

    let mut items = items;
    for item in &mut items {
        item.session_id = session_id.clone();
    }

    Ok(PreparedTimeline {
        index,
        session_id,
        method: method.to_string(),
        source_observed_at,
        complete: method == "timeline.sync"
            && params.get("complete").and_then(Value::as_bool) == Some(true),
        snapshot_range,
        items,
    })
}

async fn resolve_session(
    pool: &PgPool,
    connector_id: &str,
    session_id: &str,
    external_session_id: Option<&str>,
    runtime: Option<&str>,
    runtime_id: Option<&str>,
) -> Result<String, String> {
    let direct: Option<String> =
        sqlx::query_scalar("SELECT id FROM sessions WHERE id = $1 AND connector_id = $2 LIMIT 1")
            .bind(session_id)
            .bind(connector_id)
            .fetch_optional(pool)
            .await
            .map_err(|error| error.to_string())?;
    if let Some(id) = direct {
        return Ok(id);
    }
    if let Some(external) = external_session_id {
        let found: Option<String> = sqlx::query_scalar(
            "SELECT id FROM sessions WHERE connector_id = $1 AND external_session_id = $2 \
             AND ($3::text IS NULL OR runtime = $3) AND ($4::text IS NULL OR runtime_id = $4) \
             ORDER BY created_at ASC LIMIT 1",
        )
        .bind(connector_id)
        .bind(external)
        .bind(runtime)
        .bind(runtime_id)
        .fetch_optional(pool)
        .await
        .map_err(|error| error.to_string())?;
        if let Some(id) = found {
            return Ok(id);
        }
    }
    Err(format!(
        "session {session_id} is not bound to this connector"
    ))
}

struct LockedSession {
    seq: i64,
    seq_allocated_high: i64,
    title: Option<String>,
    title_source: Option<String>,
}

async fn lock_session(
    tx: &mut Transaction<'_, Postgres>,
    session_id: &str,
) -> Result<Option<LockedSession>, sqlx::Error> {
    let row = sqlx::query(
        "SELECT seq, seq_allocated_high, title, title_source FROM sessions \
         WHERE id = $1 FOR UPDATE",
    )
    .bind(session_id)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.map(|row| LockedSession {
        seq: row.get("seq"),
        seq_allocated_high: row.get("seq_allocated_high"),
        title: row.get("title"),
        title_source: row.get("title_source"),
    }))
}

async fn reserve_revisions(
    tx: &mut Transaction<'_, Postgres>,
    session_id: &str,
    session: &mut LockedSession,
    count: i64,
    source_observed_at: Option<&str>,
) -> Result<i64, String> {
    if count <= 0 {
        return Err("revision count must be positive".to_string());
    }
    let floor = session.seq.max(session.seq_allocated_high);
    if floor > PROTOCOL_MAX_REVISION - count {
        return Err("session revision exceeds the protocol limit".to_string());
    }
    let next_seq = floor + count;
    let now = crate::time::utc_now();
    let seq: i64 = sqlx::query_scalar(
        "UPDATE sessions SET seq = $2, updated_seq = $2, seq_allocated_high = $2, \
         updated_at = $3, \
         last_read_seq = CASE WHEN latest_turn_end_seq <= last_read_seq THEN $2 ELSE last_read_seq END, \
         source_observed_at = COALESCE($4, source_observed_at) \
         WHERE id = $1 RETURNING seq",
    )
    .bind(session_id)
    .bind(next_seq)
    .bind(now)
    .bind(source_observed_at)
    .fetch_one(&mut **tx)
    .await
    .map_err(|error| error.to_string())?;
    session.seq = seq;
    session.seq_allocated_high = seq;
    Ok(seq - count + 1)
}

async fn touch_source_observed_at(
    tx: &mut Transaction<'_, Postgres>,
    session_id: &str,
    source_observed_at: Option<&str>,
) -> Result<(), sqlx::Error> {
    if let Some(value) = source_observed_at {
        sqlx::query("UPDATE sessions SET source_observed_at = $2 WHERE id = $1")
            .bind(session_id)
            .bind(value)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

async fn read_existing(
    tx: &mut Transaction<'_, Postgres>,
    session_id: &str,
    ids: &[String],
) -> Result<HashMap<String, TimelineItem>, String> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query(
        "SELECT id, payload_json FROM timeline_items WHERE session_id = $1 AND id = ANY($2)",
    )
    .bind(session_id)
    .bind(ids.to_vec())
    .fetch_all(&mut **tx)
    .await
    .map_err(|error| error.to_string())?;
    let mut out = HashMap::new();
    for row in rows {
        let payload: String = row.get("payload_json");
        if let Some(item) = crate::models::timeline_item_from_payload(&payload) {
            out.insert(item.id.clone(), item);
        }
    }
    Ok(out)
}

async fn read_all_timeline(
    tx: &mut Transaction<'_, Postgres>,
    session_id: &str,
) -> Result<Vec<TimelineItem>, String> {
    let rows = sqlx::query(
        "SELECT payload_json FROM timeline_items WHERE session_id = $1 ORDER BY order_seq, updated_seq, id",
    )
    .bind(session_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(|error| error.to_string())?;
    let mut items = Vec::new();
    for row in rows {
        let payload: String = row.get("payload_json");
        items.push(
            crate::models::timeline_item_from_payload(&payload)
                .ok_or_else(|| "stored timeline payload is invalid".to_string())?,
        );
    }
    Ok(items)
}

async fn upsert_item(
    tx: &mut Transaction<'_, Postgres>,
    item: &TimelineItem,
) -> Result<(), String> {
    let payload = timeline_item_payload_json(item)?;
    let item_time = [
        Some(item.created_at.as_str()),
        item.completed_at.as_deref(),
        Some(item.updated_at.as_str()),
    ]
    .into_iter()
    .flatten()
    .filter(|value| !value.is_empty())
    .max()
    .map(str::to_string);
    sqlx::query(
        "INSERT INTO timeline_items \
         (session_id, id, type, status, role, order_seq, updated_seq, item_time, payload_json) \
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) \
         ON CONFLICT (session_id, id) DO UPDATE SET \
           type = EXCLUDED.type, status = EXCLUDED.status, role = EXCLUDED.role, \
           order_seq = EXCLUDED.order_seq, updated_seq = EXCLUDED.updated_seq, \
           item_time = EXCLUDED.item_time, payload_json = EXCLUDED.payload_json \
         WHERE EXCLUDED.updated_seq >= timeline_items.updated_seq",
    )
    .bind(&item.session_id)
    .bind(&item.id)
    .bind(&item.item_type)
    .bind(&item.status)
    .bind(&item.role)
    .bind(item.order_seq)
    .bind(item.updated_seq)
    .bind(item_time)
    .bind(payload)
    .execute(&mut **tx)
    .await
    .map_err(|error| error.to_string())?;
    Ok(())
}

async fn refresh_session_latest(
    tx: &mut Transaction<'_, Postgres>,
    session_id: &str,
) -> Result<(), String> {
    let newest = sqlx::query(
        "SELECT id, item_time, order_seq, updated_seq, payload_json FROM timeline_items \
         WHERE session_id = $1 \
         ORDER BY COALESCE(item_time, '') DESC, order_seq DESC, updated_seq DESC LIMIT 1",
    )
    .bind(session_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|error| error.to_string())?;
    match newest {
        None => {
            sqlx::query(
                "UPDATE sessions SET latest_item_id = NULL, latest_item_time = NULL, \
                 latest_item_order_seq = NULL, latest_item_updated_seq = NULL, latest_item_at = NULL \
                 WHERE id = $1",
            )
            .bind(session_id)
            .execute(&mut **tx)
            .await
            .map_err(|error| error.to_string())?;
        }
        Some(row) => {
            let id: String = row.get("id");
            let item_time: Option<String> = row.get("item_time");
            let order_seq: i32 = row.get("order_seq");
            let updated_seq: i64 = row.get("updated_seq");
            let payload: String = row.get("payload_json");
            let display_at = crate::models::timeline_item_from_payload(&payload)
                .and_then(|item| item_display_at(&item));
            sqlx::query(
                "UPDATE sessions SET latest_item_id = $2, latest_item_time = $3, \
                 latest_item_order_seq = $4, latest_item_updated_seq = $5, latest_item_at = $6 \
                 WHERE id = $1",
            )
            .bind(session_id)
            .bind(id)
            .bind(item_time)
            .bind(order_seq)
            .bind(updated_seq)
            .bind(display_at)
            .execute(&mut **tx)
            .await
            .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

async fn project_title_if_blank(
    tx: &mut Transaction<'_, Postgres>,
    session: &mut LockedSession,
    session_id: &str,
    changed: &[TimelineItem],
) -> Result<(), sqlx::Error> {
    if !blank_title(session.title.as_deref()) || session.title_source.as_deref() == Some("user") {
        return Ok(());
    }
    let Some(title) = project_title(changed) else {
        return Ok(());
    };
    sqlx::query(
        "UPDATE sessions SET title = $2, title_source = NULL WHERE id = $1 \
         AND (title IS NULL OR regexp_replace(title, '\\s', '', 'g') = '') \
         AND (title_source IS NULL OR title_source <> 'user')",
    )
    .bind(session_id)
    .bind(title.clone())
    .execute(&mut **tx)
    .await?;
    session.title = Some(title);
    session.title_source = None;
    Ok(())
}

fn normalize_item(
    incoming: &aa_contract::TimelineItemIn,
    existing: Option<&TimelineItem>,
    order_seq: i32,
    updated_seq: i64,
    now: &str,
) -> TimelineItem {
    let revision = match existing {
        Some(current) => next_revision(incoming, Some(&current_with_revision(current))),
        None => incoming.revision,
    };
    let created_at = incoming
        .created_at
        .clone()
        .or_else(|| existing.map(|item| item.created_at.clone()))
        .unwrap_or_else(|| now.to_string());
    let updated_at = incoming
        .updated_at
        .clone()
        .unwrap_or_else(|| now.to_string());
    TimelineItem {
        id: incoming.id.clone(),
        session_id: incoming.session_id.clone(),
        item_type: incoming.item_type.clone(),
        status: incoming.status.clone(),
        role: incoming.role.clone(),
        content: incoming.content.clone(),
        source: incoming.source.clone(),
        order_seq,
        revision,
        content_hash: incoming.content_hash.clone(),
        created_at,
        updated_at,
        completed_at: incoming.completed_at.clone(),
        updated_seq,
    }
}

fn current_with_revision(item: &TimelineItem) -> TimelineItem {
    item.clone()
}

async fn max_order_seq(
    tx: &mut Transaction<'_, Postgres>,
    session_id: &str,
) -> Result<i32, String> {
    let value: Option<i32> =
        sqlx::query_scalar("SELECT MAX(order_seq) FROM timeline_items WHERE session_id = $1")
            .bind(session_id)
            .fetch_one(&mut **tx)
            .await
            .map_err(|error| error.to_string())?;
    Ok(value.unwrap_or(0))
}

async fn apply_session_group(
    pool: &PgPool,
    session_id: &str,
    group: &[PreparedTimeline],
) -> Result<Vec<SessionChange>, String> {
    let mut tx = pool.begin().await.map_err(|error| error.to_string())?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(advisory_lock_key(session_id))
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    let mut session = lock_session(&mut tx, session_id)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "session not found".to_string())?;

    let mut changes = Vec::new();
    for prepared in group {
        match prepared.method.as_str() {
            "timeline.itemUpsert" => {
                let incoming = prepared
                    .items
                    .first()
                    .ok_or_else(|| "timeline item is missing".to_string())?;
                let existing =
                    read_existing(&mut tx, session_id, std::slice::from_ref(&incoming.id)).await?;
                let current = existing.get(&incoming.id);
                let unchanged = current
                    .map(|item| item.content_hash == incoming.content_hash)
                    .unwrap_or(false);
                touch_source_observed_at(
                    &mut tx,
                    session_id,
                    prepared.source_observed_at.as_deref(),
                )
                .await
                .map_err(|error| error.to_string())?;
                if unchanged && prepared.source_observed_at.is_none() {
                    continue;
                }
                if unchanged {
                    continue;
                }
                let first_updated = reserve_revisions(
                    &mut tx,
                    session_id,
                    &mut session,
                    1,
                    prepared.source_observed_at.as_deref(),
                )
                .await?;
                let order_seq = match current {
                    Some(item) => item.order_seq,
                    None => max_order_seq(&mut tx, session_id).await?.saturating_add(1),
                };
                let now = crate::time::utc_now();
                let item = normalize_item(incoming, current, order_seq, first_updated, &now);
                upsert_item(&mut tx, &item).await?;
                let changed_items = vec![item.clone()];
                project_title_if_blank(&mut tx, &mut session, session_id, &changed_items)
                    .await
                    .map_err(|error| error.to_string())?;
                refresh_session_latest(&mut tx, session_id).await?;
                changes.push(SessionChange {
                    session_id: session_id.to_string(),
                    seq: session.seq,
                    item_ids: vec![item.id.clone()],
                });
            }
            "timeline.sync" if prepared.snapshot_range.is_some() => {
                let (after, through) = prepared.snapshot_range.unwrap_or((None, None));
                let current_items = read_all_timeline(&mut tx, session_id).await?;
                let current_by_id: HashMap<&str, &TimelineItem> = current_items
                    .iter()
                    .map(|item| (item.id.as_str(), item))
                    .collect();
                let incoming = latest_by_id_ordered(prepared.items.clone());
                let incoming_ids: HashSet<&str> =
                    incoming.iter().map(|item| item.id.as_str()).collect();
                let removed: Vec<String> = current_items
                    .iter()
                    .filter(|item| {
                        after.is_none_or(|value| i64::from(item.order_seq) > value)
                            && through.is_none_or(|value| i64::from(item.order_seq) <= value)
                            && !incoming_ids.contains(item.id.as_str())
                    })
                    .map(|item| item.id.clone())
                    .collect();
                let changed_inputs: Vec<aa_contract::TimelineItemIn> = incoming
                    .iter()
                    .filter(|item| {
                        current_by_id
                            .get(item.id.as_str())
                            .map(|existing| {
                                existing.content_hash != item.content_hash
                                    || existing.order_seq != item.order_seq
                            })
                            .unwrap_or(true)
                    })
                    .cloned()
                    .collect();
                touch_source_observed_at(
                    &mut tx,
                    session_id,
                    prepared.source_observed_at.as_deref(),
                )
                .await
                .map_err(|error| error.to_string())?;
                if changed_inputs.is_empty() && removed.is_empty() {
                    continue;
                }
                let reset = !removed.is_empty()
                    || changed_inputs.iter().any(|item| {
                        current_by_id
                            .get(item.id.as_str())
                            .is_some_and(|existing| existing.order_seq != item.order_seq)
                    });
                let count = changed_inputs.len().max(1) as i64;
                let first_updated = reserve_revisions(
                    &mut tx,
                    session_id,
                    &mut session,
                    count,
                    prepared.source_observed_at.as_deref(),
                )
                .await?;
                if reset {
                    let reset_seq = first_updated + count - 1;
                    sqlx::query("UPDATE sessions SET timeline_reset_seq = $2 WHERE id = $1")
                        .bind(session_id)
                        .bind(reset_seq)
                        .execute(&mut *tx)
                        .await
                        .map_err(|error| error.to_string())?;
                }
                let now = crate::time::utc_now();
                let mut normalized = Vec::with_capacity(changed_inputs.len());
                for (offset, item) in changed_inputs.iter().enumerate() {
                    let existing = current_by_id.get(item.id.as_str()).copied();
                    let row = normalize_item(
                        item,
                        existing,
                        item.order_seq,
                        first_updated + offset as i64,
                        &now,
                    );
                    upsert_item(&mut tx, &row).await?;
                    normalized.push(row);
                }
                for id in &removed {
                    sqlx::query("DELETE FROM timeline_items WHERE session_id = $1 AND id = $2")
                        .bind(session_id)
                        .bind(id)
                        .execute(&mut *tx)
                        .await
                        .map_err(|error| error.to_string())?;
                }
                project_title_if_blank(&mut tx, &mut session, session_id, &normalized)
                    .await
                    .map_err(|error| error.to_string())?;
                refresh_session_latest(&mut tx, session_id).await?;
                changes.push(SessionChange {
                    session_id: session_id.to_string(),
                    seq: session.seq,
                    item_ids: normalized.into_iter().map(|item| item.id).collect(),
                });
            }
            "timeline.sync" if prepared.complete => {
                let current_items = read_all_timeline(&mut tx, session_id).await?;
                let current_by_id: HashMap<&str, &TimelineItem> = current_items
                    .iter()
                    .map(|item| (item.id.as_str(), item))
                    .collect();
                let incoming = latest_by_id_ordered(prepared.items.clone());
                let unchanged = {
                    let incoming_ids: HashSet<&str> =
                        incoming.iter().map(|item| item.id.as_str()).collect();
                    current_by_id.len() == incoming_ids.len()
                        && current_by_id.keys().all(|id| incoming_ids.contains(id))
                        && incoming.iter().all(|item| {
                            current_by_id
                                .get(item.id.as_str())
                                .map(|existing| {
                                    existing.content_hash == item.content_hash
                                        && existing.order_seq == item.order_seq
                                })
                                .unwrap_or(false)
                        })
                };
                touch_source_observed_at(
                    &mut tx,
                    session_id,
                    prepared.source_observed_at.as_deref(),
                )
                .await
                .map_err(|error| error.to_string())?;
                if unchanged {
                    continue;
                }
                let updated_seq = reserve_revisions(
                    &mut tx,
                    session_id,
                    &mut session,
                    1,
                    prepared.source_observed_at.as_deref(),
                )
                .await?;
                sqlx::query("UPDATE sessions SET timeline_reset_seq = $2 WHERE id = $1")
                    .bind(session_id)
                    .bind(updated_seq)
                    .execute(&mut *tx)
                    .await
                    .map_err(|error| error.to_string())?;
                let now = crate::time::utc_now();
                let mut normalized = Vec::with_capacity(incoming.len());
                for item in &incoming {
                    if let Some(existing) = current_by_id.get(item.id.as_str()) {
                        if existing.content_hash == item.content_hash
                            && existing.order_seq == item.order_seq
                        {
                            normalized.push((*existing).clone());
                            continue;
                        }
                    }
                    let existing = current_by_id.get(item.id.as_str()).copied();
                    let row = normalize_item(item, existing, item.order_seq, updated_seq, &now);
                    upsert_item(&mut tx, &row).await?;
                    normalized.push(row);
                }
                let incoming_ids: HashSet<&str> =
                    incoming.iter().map(|item| item.id.as_str()).collect();
                let removed: Vec<String> = current_items
                    .iter()
                    .filter(|item| !incoming_ids.contains(item.id.as_str()))
                    .map(|item| item.id.clone())
                    .collect();
                for id in &removed {
                    sqlx::query("DELETE FROM timeline_items WHERE session_id = $1 AND id = $2")
                        .bind(session_id)
                        .bind(id)
                        .execute(&mut *tx)
                        .await
                        .map_err(|error| error.to_string())?;
                }
                project_title_if_blank(&mut tx, &mut session, session_id, &normalized)
                    .await
                    .map_err(|error| error.to_string())?;
                refresh_session_latest(&mut tx, session_id).await?;
                changes.push(SessionChange {
                    session_id: session_id.to_string(),
                    seq: session.seq,
                    item_ids: normalized.into_iter().map(|item| item.id).collect(),
                });
            }
            "timeline.sync" => {
                let incoming = latest_by_id_ordered(prepared.items.clone());
                let ids: Vec<String> = incoming.iter().map(|item| item.id.clone()).collect();
                let existing = read_existing(&mut tx, session_id, &ids).await?;
                let changed_inputs: Vec<aa_contract::TimelineItemIn> = incoming
                    .into_iter()
                    .filter(|item| {
                        existing
                            .get(&item.id)
                            .map(|current| current.content_hash != item.content_hash)
                            .unwrap_or(true)
                    })
                    .collect();
                touch_source_observed_at(
                    &mut tx,
                    session_id,
                    prepared.source_observed_at.as_deref(),
                )
                .await
                .map_err(|error| error.to_string())?;
                if changed_inputs.is_empty() {
                    continue;
                }
                let first_updated = reserve_revisions(
                    &mut tx,
                    session_id,
                    &mut session,
                    changed_inputs.len() as i64,
                    prepared.source_observed_at.as_deref(),
                )
                .await?;
                let mut max_order = max_order_seq(&mut tx, session_id).await?;
                let now = crate::time::utc_now();
                let mut changed_rows = Vec::with_capacity(changed_inputs.len());
                for (index, item) in changed_inputs.iter().enumerate() {
                    let current = existing.get(&item.id);
                    let order_seq = match current {
                        Some(row) => row.order_seq,
                        None => {
                            let next = if item.order_seq > max_order {
                                item.order_seq
                            } else {
                                max_order.saturating_add(1)
                            };
                            max_order = max_order.max(next);
                            next
                        }
                    };
                    let row = normalize_item(
                        item,
                        current,
                        order_seq,
                        first_updated + index as i64,
                        &now,
                    );
                    upsert_item(&mut tx, &row).await?;
                    changed_rows.push(row);
                }
                project_title_if_blank(&mut tx, &mut session, session_id, &changed_rows)
                    .await
                    .map_err(|error| error.to_string())?;
                refresh_session_latest(&mut tx, session_id).await?;
                changes.push(SessionChange {
                    session_id: session_id.to_string(),
                    seq: session.seq,
                    item_ids: changed_rows.into_iter().map(|item| item.id).collect(),
                });
            }
            other => return Err(format!("unexpected timeline method {other}")),
        }
    }

    tx.commit().await.map_err(|error| error.to_string())?;
    Ok(changes)
}

fn notification_str<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn source_state_str<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params
        .get("sourceState")
        .and_then(|value| value.get(key))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn session_runtime_identity(params: &Value) -> (String, String) {
    let runtime = notification_str(params, "runtime")
        .unwrap_or("codex")
        .to_string();
    let runtime_id = notification_str(params, "runtimeId")
        .unwrap_or(&runtime)
        .to_string();
    (runtime, runtime_id)
}

fn session_meta_kind(params: &Value) -> (Option<&'static str>, Option<&str>) {
    let metadata = params.get("metadata");
    let subagent = metadata
        .and_then(|value| value.get("subagent"))
        .and_then(Value::as_bool)
        == Some(true)
        || params
            .get("sourceState")
            .and_then(|value| value.get("reason"))
            .and_then(Value::as_str)
            == Some("subagent");
    let parent = metadata
        .and_then(|value| value.get("parentSession"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty());
    (subagent.then_some("subagent"), parent)
}

/// Resolve the server session id for a connector notification, creating a
/// minimal imported row when the connector announces a session the server has
/// not seen yet. Existing rows owned by another connector are rejected.
pub(crate) async fn resolve_or_create_connector_session(
    pool: &PgPool,
    connector_id: &str,
    params: &Value,
) -> Result<String, String> {
    let requested_id = notification_str(params, "sessionId")
        .ok_or_else(|| "session notification requires sessionId".to_string())?;
    let external = notification_str(params, "externalSessionId");
    let (runtime, runtime_id) = session_runtime_identity(params);

    let existing: Option<(String, String)> =
        sqlx::query_as("SELECT id, connector_id FROM sessions WHERE id = $1")
            .bind(requested_id)
            .fetch_optional(pool)
            .await
            .map_err(|error| error.to_string())?;
    if let Some((id, owner)) = existing {
        if owner != connector_id {
            return Err("session belongs to another connector".to_string());
        }
        return Ok(id);
    }
    if let Some(external_id) = external {
        let found: Option<String> = sqlx::query_scalar(
            "SELECT id FROM sessions WHERE connector_id = $1 AND runtime_id = $2 \
             AND external_session_id = $3 ORDER BY created_at ASC LIMIT 1",
        )
        .bind(connector_id)
        .bind(&runtime_id)
        .bind(external_id)
        .fetch_optional(pool)
        .await
        .map_err(|error| error.to_string())?;
        if let Some(id) = found {
            return Ok(id);
        }
    }

    let owner: Option<String> =
        sqlx::query_scalar("SELECT user_id FROM connectors WHERE id = $1 AND revoked = 0 LIMIT 1")
            .bind(connector_id)
            .fetch_optional(pool)
            .await
            .map_err(|error| error.to_string())?;
    if owner.is_none() {
        return Err("connector is not active".to_string());
    }

    let (kind, parent) = session_meta_kind(params);
    let now = crate::time::utc_now();
    let title = notification_str(params, "title");
    let cwd = notification_str(params, "cwd");
    let workspace =
        crate::repo::projects::ensure_project_for_workspace(pool, connector_id, cwd, &now).await?;
    let (project_id, cwd) = match workspace {
        Some((project_id, cleaned_path)) => (Some(project_id), Some(cleaned_path)),
        None => (None, None),
    };
    sqlx::query(
        "INSERT INTO sessions (id, connector_id, project_id, runtime, runtime_id, origin, \
         external_session_id, title, cwd, status, sort_at, seq, seq_allocated_high, \
         updated_seq, created_at, updated_at, kind, parent_external_session_id) \
         VALUES ($1, $2, $3, $4, $5, 'connector_import', $6, $7, $8, 'idle', $9, 0, 0, 0, \
         $9, $9, $10, $11)",
    )
    .bind(requested_id)
    .bind(connector_id)
    .bind(project_id)
    .bind(&runtime)
    .bind(&runtime_id)
    .bind(external)
    .bind(title)
    .bind(cwd)
    .bind(&now)
    .bind(kind.unwrap_or("chat"))
    .bind(parent)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;
    Ok(requested_id.to_string())
}

async fn apply_session_meta_upsert(
    pool: &PgPool,
    connector_id: &str,
    params: &Value,
) -> Result<SessionChange, String> {
    let session_id = resolve_or_create_connector_session(pool, connector_id, params).await?;
    let (runtime, _) = session_runtime_identity(params);
    let metadata = params.get("metadata").cloned().unwrap_or(Value::Null);
    let (kind, parent) = session_meta_kind(params);
    let availability = params
        .get("sourceState")
        .and_then(|value| value.get("availability"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            if runtime == "dsh" {
                let hidden = metadata.get("hidden").and_then(Value::as_bool) == Some(true)
                    || metadata.get("localArchived").and_then(Value::as_bool) == Some(true)
                    || metadata.get("local_deleted").and_then(Value::as_bool) == Some(true)
                    || params.get("resumable").and_then(Value::as_bool) == Some(false);
                Some(if hidden { "hidden" } else { "visible" }.to_string())
            } else if metadata.get("localDeleted").and_then(Value::as_bool) == Some(true) {
                Some("deleted".to_string())
            } else if metadata.get("hidden").and_then(Value::as_bool) == Some(true)
                || metadata.get("localArchived").and_then(Value::as_bool) == Some(true)
            {
                Some("archived".to_string())
            } else {
                None
            }
        });
    let title = notification_str(params, "title");
    let requested_cwd = notification_str(params, "cwd");
    let external = notification_str(params, "externalSessionId");
    let last_synced = notification_str(params, "lastSyncedAt");
    let source_observed = notification_str(params, "sourceObservedAt");
    let last_activity = notification_str(params, "lastActivityAt");
    let source_reason = source_state_str(params, "reason");
    let source_origin = source_state_str(params, "observationOrigin");
    let now = crate::time::utc_now();
    let cwd_provided = requested_cwd.is_some();
    let workspace = crate::repo::projects::ensure_project_for_workspace(
        pool,
        connector_id,
        requested_cwd,
        &now,
    )
    .await?;
    let (project_id, normalized_cwd) = match workspace {
        Some((project_id, cleaned_path)) => (Some(project_id), Some(cleaned_path)),
        None => (None, None),
    };
    sqlx::query(
        "UPDATE sessions SET \
         title = CASE WHEN $2::text IS NOT NULL AND COALESCE(title_source, '') <> 'user' \
           THEN $2 ELSE title END, \
         title_source = CASE WHEN $2::text IS NOT NULL AND COALESCE(title_source, '') <> 'user' \
           THEN 'connector' ELSE title_source END, \
         cwd = CASE WHEN $14::boolean THEN $3::text ELSE cwd END, \
         project_id = CASE WHEN $14::boolean THEN $15::text ELSE project_id END, \
         external_session_id = COALESCE($4, external_session_id), \
         last_synced_at = COALESCE($5, last_synced_at), \
         source_observed_at = COALESCE($6, source_observed_at), \
         last_activity_at = COALESCE($7, last_activity_at), \
         sort_at = COALESCE($7, sort_at), \
         kind = COALESCE($8, kind), \
         parent_external_session_id = COALESCE($9, parent_external_session_id), \
         source_state = CASE WHEN $10::text IS NULL THEN source_state \
           WHEN archived = 1 AND $10::text NOT IN ('archived', 'deleted', 'missing') \
             THEN source_state ELSE $10::text END, \
         source_state_reason = CASE WHEN $10::text IS NOT NULL \
           AND NOT (archived = 1 AND $10::text NOT IN ('archived', 'deleted', 'missing')) \
           THEN $12::text ELSE source_state_reason END, \
         source_observation_origin = CASE WHEN $10::text IS NOT NULL \
           AND NOT (archived = 1 AND $10::text NOT IN ('archived', 'deleted', 'missing')) \
           THEN $13::text ELSE source_observation_origin END, \
         source_state_at = CASE WHEN $10::text IS NOT NULL \
           AND NOT (archived = 1 AND $10::text NOT IN ('archived', 'deleted', 'missing')) \
           THEN $11 ELSE source_state_at END, \
         source_changed_seq = CASE WHEN $10::text IS NOT NULL \
           AND NOT (archived = 1 AND $10::text NOT IN ('archived', 'deleted', 'missing')) \
           THEN nextval('session_source_change_seq') ELSE source_changed_seq END, \
         archived = CASE WHEN $10::text IN ('archived', 'deleted', 'missing') \
           AND COALESCE($8, kind) <> 'subagent' AND archived = 0 \
           AND COALESCE(source_state, '') IN ('', 'visible', 'available') \
           THEN 1 ELSE archived END, \
         archived_at = CASE WHEN $10::text IN ('archived', 'deleted', 'missing') \
           AND COALESCE($8, kind) <> 'subagent' \
           AND (archived = 1 OR (archived = 0 \
             AND COALESCE(source_state, '') IN ('', 'visible', 'available'))) \
           THEN COALESCE(archived_at, $11) ELSE archived_at END, \
         updated_at = $11 WHERE id = $1",
    )
    .bind(&session_id)
    .bind(title)
    .bind(normalized_cwd.as_deref())
    .bind(external)
    .bind(last_synced)
    .bind(source_observed)
    .bind(last_activity)
    .bind(kind)
    .bind(parent)
    .bind(availability)
    .bind(&now)
    .bind(source_reason)
    .bind(source_origin)
    .bind(cwd_provided)
    .bind(project_id.as_deref())
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;
    let seq: i64 = sqlx::query_scalar("SELECT updated_seq FROM sessions WHERE id = $1")
        .bind(&session_id)
        .fetch_one(pool)
        .await
        .map_err(|error| error.to_string())?;
    Ok(SessionChange {
        session_id,
        seq,
        item_ids: Vec::new(),
    })
}

const SESSION_SOURCE_STATES: &[&str] = &[
    "available",
    "archived",
    "unavailable",
    "deleted",
    "missing",
    "unknown",
    "visible",
    "hidden",
];

async fn update_session_source_state(
    pool: &PgPool,
    connector_id: &str,
    session_id: &str,
    availability: &str,
    reason: Option<&str>,
    observed_at: Option<&str>,
    origin: &str,
) -> Result<i64, String> {
    if !SESSION_SOURCE_STATES.contains(&availability) {
        return Err("invalid session source availability".to_string());
    }
    let now = crate::time::utc_now();
    sqlx::query(
        "UPDATE sessions SET \
         source_state = CASE WHEN archived = 1 \
           AND $2 NOT IN ('archived', 'deleted', 'missing') THEN source_state ELSE $2 END, \
         source_state_reason = CASE WHEN archived = 1 \
           AND $2 NOT IN ('archived', 'deleted', 'missing') THEN source_state_reason ELSE $3 END, \
         source_state_at = CASE WHEN archived = 1 \
           AND $2 NOT IN ('archived', 'deleted', 'missing') THEN source_state_at ELSE COALESCE($4, $7) END, \
         source_observation_origin = CASE WHEN archived = 1 \
           AND $2 NOT IN ('archived', 'deleted', 'missing') THEN source_observation_origin ELSE $5 END, \
         source_observed_at = COALESCE($4, source_observed_at), \
         source_changed_seq = CASE WHEN archived = 1 \
           AND $2 NOT IN ('archived', 'deleted', 'missing') THEN source_changed_seq \
           ELSE nextval('session_source_change_seq') END, \
         archived = CASE WHEN $2 = 'archived' \
           AND COALESCE(source_state, '') IN ('', 'visible', 'available') \
           AND archived = 0 THEN 1 ELSE archived END, \
         archived_at = CASE WHEN $2 = 'archived' \
           AND (archived = 1 OR (COALESCE(source_state, '') IN ('', 'visible', 'available') \
             AND archived = 0)) \
           THEN COALESCE(archived_at, $4, $7) ELSE archived_at END, \
         updated_at = $7 \
         WHERE id = $1 AND connector_id = $6 AND kind <> 'subagent'",
    )
    .bind(session_id)
    .bind(availability)
    .bind(reason)
    .bind(observed_at)
    .bind(origin)
    .bind(connector_id)
    .bind(&now)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;
    let seq: i64 = sqlx::query_scalar("SELECT updated_seq FROM sessions WHERE id = $1")
        .bind(session_id)
        .fetch_optional(pool)
        .await
        .map_err(|error| error.to_string())?
        .unwrap_or(0);
    Ok(seq)
}

async fn apply_session_source_updated(
    pool: &PgPool,
    connector_id: &str,
    params: &Value,
) -> Result<SessionChange, String> {
    let session_id = resolve_or_create_connector_session(pool, connector_id, params).await?;
    let availability = notification_str(params, "availability")
        .ok_or_else(|| "session.source.updated requires availability".to_string())?;
    let reason = notification_str(params, "reason");
    let observed_at = notification_str(params, "observedAt");
    let origin = notification_str(params, "observationOrigin").unwrap_or("event");
    let seq = update_session_source_state(
        pool,
        connector_id,
        &session_id,
        availability,
        reason,
        observed_at,
        origin,
    )
    .await?;
    Ok(SessionChange {
        session_id,
        seq,
        item_ids: Vec::new(),
    })
}

/// One `session.inventory.complete` entry that needs a row written.
struct InventoryObservation {
    session_id: String,
    availability: String,
    reason: Option<String>,
    observed_at: Option<String>,
}

async fn apply_session_inventory_complete(
    pool: &PgPool,
    connector_id: &str,
    params: &Value,
) -> Result<Vec<SessionChange>, String> {
    let (runtime, runtime_id) = session_runtime_identity(params);
    let sessions = params
        .get("sessions")
        .and_then(Value::as_array)
        .ok_or_else(|| "session.inventory.complete requires sessions".to_string())?;
    if sessions.len() > 10_000 {
        return Err("too many session inventory entries".to_string());
    }
    // One read for the whole scan: the previous per-entry lookup issued two
    // statements per session, which made a full DSH inventory (hundreds of
    // rows) outlast the reverse proxy's request timeout.
    // Match either the exact runtime instance or (for lightweight archive-only
    // reports that may not know the instance id) the same runtime type.
    let rows = sqlx::query(
        "SELECT id, external_session_id, runtime, runtime_id, source_state, \
         source_state_reason, source_observation_origin, archived FROM sessions \
         WHERE connector_id = $1 AND (runtime_id = $2 OR runtime = $3)",
    )
    .bind(connector_id)
    .bind(&runtime_id)
    .bind(&runtime)
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;
    let mut by_id: HashMap<String, (String, Option<String>, Option<String>, i32)> = HashMap::new();
    let mut by_external: HashMap<String, String> = HashMap::new();
    let mut by_external_type: HashMap<String, String> = HashMap::new();
    for row in &rows {
        let id: String = row.get("id");
        let external: Option<String> = row.get("external_session_id");
        let row_runtime: String = row.get("runtime");
        let row_runtime_id: String = row.get("runtime_id");
        let state: String = row.get("source_state");
        let reason: Option<String> = row.get("source_state_reason");
        let origin: Option<String> = row.get("source_observation_origin");
        let archived: i32 = row.get("archived");
        if let Some(external) = external.filter(|value| !value.is_empty()) {
            if row_runtime_id == runtime_id {
                by_external
                    .entry(external.clone())
                    .or_insert_with(|| id.clone());
            }
            if row_runtime == runtime {
                by_external_type
                    .entry(external)
                    .or_insert_with(|| id.clone());
            }
        }
        by_id.insert(id, (state, reason, origin, archived));
    }

    let mut observation_by_session: HashMap<String, InventoryObservation> = HashMap::new();
    for entry in sessions {
        let Some(entry) = entry.as_object() else {
            continue;
        };
        let entry_session_id = entry
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        let external = entry
            .get("externalSessionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        let session_id = entry_session_id
            .and_then(|value| by_id.contains_key(value).then(|| value.to_string()))
            .or_else(|| {
                external.and_then(|value| {
                    by_external
                        .get(value)
                        .or_else(|| by_external_type.get(value))
                        .cloned()
                })
            });
        let Some(session_id) = session_id else {
            continue;
        };
        let source = entry.get("sourceState");
        let (availability, reason, observed_at) =
            if let Some(value) = source.and_then(Value::as_str) {
                (Some(value), None, None)
            } else {
                let object = source.and_then(Value::as_object);
                (
                    object
                        .and_then(|map| map.get("availability"))
                        .and_then(Value::as_str),
                    object
                        .and_then(|map| map.get("reason"))
                        .and_then(Value::as_str),
                    object
                        .and_then(|map| map.get("observedAt"))
                        .and_then(Value::as_str),
                )
            };
        let Some(availability) = availability else {
            continue;
        };
        if !SESSION_SOURCE_STATES.contains(&availability) {
            return Err("invalid session source availability".to_string());
        }
        let stored = by_id.get(&session_id);
        let archived = stored.is_some_and(|row| row.3 != 0);
        let archive_observation = matches!(availability, "archived" | "deleted" | "missing");
        // A native archive cannot be overridden by a stale active observation
        // from another runtime page or a manual archive.
        if archived && !archive_observation {
            continue;
        }
        // An observation that matches the stored row writes nothing, so
        // source_state_at keeps recording the last real change instead of the
        // last scan that confirmed it.
        if let Some((state, stored_reason, origin, _)) = stored {
            if state == availability
                && stored_reason.as_deref() == reason
                && origin.as_deref() == Some("inventory")
            {
                continue;
            }
        }
        let observation = InventoryObservation {
            session_id: session_id.clone(),
            availability: availability.to_string(),
            reason: reason.map(str::to_string),
            observed_at: observed_at.map(str::to_string),
        };
        let replace = observation_by_session
            .get(&session_id)
            .map(|existing| {
                archive_observation
                    || !matches!(
                        existing.availability.as_str(),
                        "archived" | "deleted" | "missing"
                    )
            })
            .unwrap_or(true);
        if replace {
            observation_by_session.insert(session_id, observation);
        }
    }
    let observations: Vec<InventoryObservation> = observation_by_session.into_values().collect();
    if observations.is_empty() {
        return Ok(Vec::new());
    }

    let now = crate::time::utc_now();
    let ids: Vec<String> = observations
        .iter()
        .map(|entry| entry.session_id.clone())
        .collect();
    let availabilities: Vec<String> = observations
        .iter()
        .map(|entry| entry.availability.clone())
        .collect();
    let reasons: Vec<Option<String>> = observations
        .iter()
        .map(|entry| entry.reason.clone())
        .collect();
    let observed_ats: Vec<Option<String>> = observations
        .iter()
        .map(|entry| entry.observed_at.clone())
        .collect();
    let updated = sqlx::query(
        "UPDATE sessions s SET \
           source_state = CASE WHEN s.archived = 1 \
             AND u.availability NOT IN ('archived', 'deleted', 'missing') \
             THEN s.source_state ELSE u.availability END, \
           source_state_reason = CASE WHEN s.archived = 1 \
             AND u.availability NOT IN ('archived', 'deleted', 'missing') \
             THEN s.source_state_reason ELSE u.reason END, \
           source_state_at = CASE WHEN s.archived = 1 \
             AND u.availability NOT IN ('archived', 'deleted', 'missing') \
             THEN s.source_state_at ELSE COALESCE(u.observed_at, $4) END, \
           source_observation_origin = CASE WHEN s.archived = 1 \
             AND u.availability NOT IN ('archived', 'deleted', 'missing') \
             THEN s.source_observation_origin ELSE 'inventory' END, \
           source_observed_at = COALESCE(u.observed_at, s.source_observed_at), \
           source_changed_seq = CASE WHEN s.archived = 1 \
             AND u.availability NOT IN ('archived', 'deleted', 'missing') \
             THEN s.source_changed_seq ELSE nextval('session_source_change_seq') END, \
           archived = CASE WHEN u.availability = 'archived' \
             AND COALESCE(s.source_state, '') IN ('', 'visible', 'available') \
             AND s.archived = 0 THEN 1 ELSE s.archived END, \
           archived_at = CASE WHEN u.availability = 'archived' \
             AND (s.archived = 1 OR (COALESCE(s.source_state, '') IN ('', 'visible', 'available') \
               AND s.archived = 0)) \
             THEN COALESCE(s.archived_at, u.observed_at, $4) ELSE s.archived_at END, \
           updated_at = $4 \
         FROM UNNEST($1::text[], $2::text[], $3::text[], $5::text[]) \
           AS u(session_id, availability, reason, observed_at) \
         WHERE s.id = u.session_id AND s.connector_id = $6 AND s.kind <> 'subagent' \
         RETURNING s.id, s.updated_seq",
    )
    .bind(&ids)
    .bind(&availabilities)
    .bind(&reasons)
    .bind(&now)
    .bind(&observed_ats)
    .bind(connector_id)
    .fetch_all(pool)
    .await
    .map_err(|error| error.to_string())?;
    Ok(updated
        .into_iter()
        .map(|row| SessionChange {
            session_id: row.get("id"),
            seq: row.get("updated_seq"),
            item_ids: Vec::new(),
        })
        .collect())
}

async fn apply_session_state_updated(
    pool: &PgPool,
    connector_id: &str,
    params: &Value,
) -> Result<(SessionChange, bool), String> {
    let session_id = resolve_or_create_connector_session(pool, connector_id, params).await?;
    let event_run_id = notification_str(params, "runId");
    let incoming_status = notification_str(params, "status").unwrap_or("idle");
    // A late finish/idle/error from an older run must not overwrite the active
    // run that has since replaced it. A "running" notification with a new id
    // is authoritative: the Connector started a replacement run.
    if incoming_status != "running" {
        if let Some(event_run_id) = event_run_id {
            let current: Option<String> =
                sqlx::query_scalar("SELECT run_id FROM session_active_runs WHERE session_id = $1")
                    .bind(&session_id)
                    .fetch_optional(pool)
                    .await
                    .map_err(|error| error.to_string())?
                    .flatten();
            if current
                .as_deref()
                .is_some_and(|current| current != event_run_id)
            {
                let seq: i64 = sqlx::query_scalar("SELECT updated_seq FROM sessions WHERE id = $1")
                    .bind(&session_id)
                    .fetch_one(pool)
                    .await
                    .map_err(|error| error.to_string())?;
                return Ok((
                    SessionChange {
                        session_id,
                        seq,
                        item_ids: Vec::new(),
                    },
                    false,
                ));
            }
        }
    }
    let status = match notification_str(params, "status") {
        Some(
            value @ ("idle" | "waiting" | "pending" | "running" | "stopping" | "waiting_approval"
            | "error" | "blocked"),
        ) => value,
        Some(_) => "idle",
        None => "idle",
    };
    let (runtime, runtime_id) = session_runtime_identity(params);
    let external = notification_str(params, "externalSessionId");
    let now = crate::time::utc_now();
    let mut tx = pool.begin().await.map_err(|error| error.to_string())?;
    sqlx::query("UPDATE sessions SET status = $2, updated_at = $3 WHERE id = $1")
        .bind(&session_id)
        .bind(status)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    let run_id = notification_str(params, "runId");
    if status == "running" {
        // UPDATE preserves a known run id when an older Connector omits it;
        // a changed non-null value starts the new run's identity.
        sqlx::query(
            "INSERT INTO session_active_runs (session_id, runtime, runtime_id, \
             external_session_id, run_id, status, started_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, 'running', $6, $6) \
             ON CONFLICT (session_id) DO UPDATE SET runtime = EXCLUDED.runtime, \
             runtime_id = EXCLUDED.runtime_id, \
             external_session_id = EXCLUDED.external_session_id, \
             run_id = COALESCE(EXCLUDED.run_id, session_active_runs.run_id), \
             status = EXCLUDED.status, updated_at = EXCLUDED.updated_at",
        )
        .bind(&session_id)
        .bind(&runtime)
        .bind(&runtime_id)
        .bind(external)
        .bind(run_id)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    } else if status == "idle" || status == "error" {
        sqlx::query("DELETE FROM session_active_runs WHERE session_id = $1")
            .bind(&session_id)
            .execute(&mut *tx)
            .await
            .map_err(|error| error.to_string())?;
    } else {
        // Waiting states keep the run id so a stop can target the same run.
        sqlx::query(
            "UPDATE session_active_runs SET status = $2, updated_at = $3 WHERE session_id = $1",
        )
        .bind(&session_id)
        .bind(status)
        .bind(&now)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    }
    let seq: i64 = sqlx::query_scalar("SELECT updated_seq FROM sessions WHERE id = $1")
        .bind(&session_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    tx.commit().await.map_err(|error| error.to_string())?;
    Ok((
        SessionChange {
            session_id,
            seq,
            item_ids: Vec::new(),
        },
        status == "idle" || status == "error",
    ))
}

async fn apply_turn_ended(
    pool: &PgPool,
    connector_id: &str,
    params: &Value,
) -> Result<(SessionChange, bool), String> {
    let session_id = resolve_or_create_connector_session(pool, connector_id, params).await?;
    if let Some(event_run_id) = notification_str(params, "runId") {
        let current: Option<String> =
            sqlx::query_scalar("SELECT run_id FROM session_active_runs WHERE session_id = $1")
                .bind(&session_id)
                .fetch_optional(pool)
                .await
                .map_err(|error| error.to_string())?
                .flatten();
        if current
            .as_deref()
            .is_some_and(|current| current != event_run_id)
        {
            let seq: i64 = sqlx::query_scalar("SELECT updated_seq FROM sessions WHERE id = $1")
                .bind(&session_id)
                .fetch_one(pool)
                .await
                .map_err(|error| error.to_string())?;
            return Ok((
                SessionChange {
                    session_id,
                    seq,
                    item_ids: Vec::new(),
                },
                false,
            ));
        }
    }
    let outcome = notification_str(params, "outcome")
        .ok_or_else(|| "session.turnEnded requires outcome".to_string())?;
    if !matches!(
        outcome,
        "completed" | "interrupted" | "cancelled" | "failed"
    ) {
        return Err(
            "session.turnEnded outcome must be completed, interrupted, cancelled, or failed"
                .to_string(),
        );
    }
    let source_event_id = notification_str(params, "sourceEventId");
    let source_observed = notification_str(params, "sourceObservedAt");
    let now = crate::time::utc_now();
    let mut tx = pool.begin().await.map_err(|error| error.to_string())?;

    if let Some(event_id) = source_event_id {
        let digest = format!(
            "{:x}",
            Sha256::digest(
                serde_json::to_string(&serde_json::json!([outcome, source_observed]))
                    .unwrap_or_default()
                    .as_bytes()
            )
        );
        let inserted = sqlx::query(
            "INSERT INTO session_runtime_event_receipts \
             (session_id, source_event_id, event_digest) VALUES ($1, $2, $3) \
             ON CONFLICT (session_id, source_event_id) DO NOTHING",
        )
        .bind(&session_id)
        .bind(event_id)
        .bind(&digest)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
        if inserted.rows_affected() == 0 {
            let existing: Option<String> = sqlx::query_scalar(
                "SELECT event_digest FROM session_runtime_event_receipts \
                 WHERE session_id = $1 AND source_event_id = $2",
            )
            .bind(&session_id)
            .bind(event_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|error| error.to_string())?;
            if existing.as_deref() != Some(digest.as_str()) {
                return Err("source event identity conflict".to_string());
            }
            let seq: i64 = sqlx::query_scalar("SELECT updated_seq FROM sessions WHERE id = $1")
                .bind(&session_id)
                .fetch_one(&mut *tx)
                .await
                .map_err(|error| error.to_string())?;
            tx.commit().await.map_err(|error| error.to_string())?;
            return Ok((
                SessionChange {
                    session_id,
                    seq,
                    item_ids: Vec::new(),
                },
                false,
            ));
        }
    }

    let row: Option<(i64, i64)> =
        sqlx::query_as("SELECT seq, seq_allocated_high FROM sessions WHERE id = $1 FOR UPDATE")
            .bind(&session_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|error| error.to_string())?;
    let Some((seq, allocated_high)) = row else {
        return Err("session not found".to_string());
    };
    let next_seq = seq.max(allocated_high) + 1;
    let status = if outcome == "failed" { "error" } else { "idle" };
    sqlx::query(
        "UPDATE sessions SET seq = $2, updated_seq = $2, seq_allocated_high = $2, \
         latest_turn_end_seq = $2, status = $3, \
         source_observed_at = COALESCE($4, source_observed_at), updated_at = $5 \
         WHERE id = $1",
    )
    .bind(&session_id)
    .bind(next_seq)
    .bind(status)
    .bind(source_observed)
    .bind(&now)
    .execute(&mut *tx)
    .await
    .map_err(|error| error.to_string())?;
    sqlx::query("DELETE FROM session_active_runs WHERE session_id = $1")
        .bind(&session_id)
        .execute(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    tx.commit().await.map_err(|error| error.to_string())?;
    Ok((
        SessionChange {
            session_id,
            seq: next_seq,
            item_ids: Vec::new(),
        },
        true,
    ))
}

async fn apply_runtime_status(
    pool: &PgPool,
    connector_id: &str,
    params: &Value,
) -> Result<(), String> {
    let runtime_id = params
        .get("runtimeId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "runtime.statusChanged requires runtimeId".to_string())?;
    let status = params
        .get("status")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "runtime.statusChanged requires status".to_string())?;
    if !matches!(
        status,
        "stopped"
            | "discovering"
            | "available"
            | "unavailable"
            | "validating"
            | "starting"
            | "running"
            | "stopping"
            | "error"
            | "unknown"
    ) {
        return Err(format!("unsupported runtime status: {status}"));
    }
    let error_json = params
        .get("error")
        .filter(|value| !value.is_null())
        .map(|value| serde_json::to_string(value).unwrap_or_else(|_| "null".to_string()));
    let phase_json = params
        .get("phase")
        .filter(|value| !value.is_null())
        .map(|value| serde_json::to_string(value).unwrap_or_else(|_| "null".to_string()));
    let now = crate::time::utc_now();
    sqlx::query(
        "UPDATE device_runtimes SET status = $3, error_json = $4, phase_json = $5, \
         updated_at = $6 WHERE connector_id = $1 AND runtime_id = $2",
    )
    .bind(connector_id)
    .bind(runtime_id)
    .bind(status)
    .bind(error_json)
    .bind(phase_json)
    .bind(&now)
    .execute(pool)
    .await
    .map_err(|error| error.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(id: &str, order_seq: i32, role: &str, text: &str) -> aa_contract::TimelineItemIn {
        aa_contract::TimelineItemIn {
            id: id.to_string(),
            session_id: "sess-1".to_string(),
            item_type: "message".to_string(),
            status: "done".to_string(),
            role: Some(role.to_string()),
            content: json!({"text": text}),
            source: json!({"runtime": "codex"}),
            order_seq,
            revision: 1,
            content_hash: format!("sha256:{id}"),
            created_at: None,
            updated_at: None,
            completed_at: None,
        }
    }

    #[test]
    fn ordered_dedupe_keeps_first_position_and_last_value() {
        let first = item("a", 1, "user", "old");
        let second = item("b", 2, "assistant", "b");
        let third = item("a", 1, "user", "new");
        let merged = latest_by_id_ordered(vec![first, second, third]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].id, "a");
        assert_eq!(merged[0].content["text"], "new");
        assert_eq!(merged[1].id, "b");
    }

    fn stored(id: &str, order_seq: i32, role: &str, text: &str, updated_seq: i64) -> TimelineItem {
        let incoming = item(id, order_seq, role, text);
        TimelineItem {
            id: incoming.id,
            session_id: incoming.session_id,
            item_type: incoming.item_type,
            status: incoming.status,
            role: incoming.role,
            content: incoming.content,
            source: incoming.source,
            order_seq: incoming.order_seq,
            revision: incoming.revision,
            content_hash: incoming.content_hash,
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            completed_at: None,
            updated_seq,
        }
    }

    #[test]
    fn title_projection_uses_the_first_user_message() {
        let items = vec![
            stored("assistant", 0, "assistant", "ignored", 1),
            stored("user-2", 2, "user", "later", 2),
            stored("user-1", 1, "user", "  hello \n world  ", 3),
        ];
        assert_eq!(project_title(&items).as_deref(), Some("hello world"));
    }

    #[test]
    fn latest_item_uses_updated_at_first() {
        let mut row = TimelineItem {
            id: "i".into(),
            session_id: "s".into(),
            item_type: "message".into(),
            status: "done".into(),
            role: None,
            content: json!({}),
            source: json!({}),
            order_seq: 1,
            revision: 1,
            content_hash: "sha256:x".into(),
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:02Z".into(),
            completed_at: Some("2026-01-01T00:00:03Z".into()),
            updated_seq: 1,
        };
        assert_eq!(
            item_display_at(&row).as_deref(),
            Some("2026-01-01T00:00:02Z")
        );
        row.updated_at = "2026-01-01T00:00:01Z".into();
        assert_eq!(
            item_display_at(&row).as_deref(),
            Some("2026-01-01T00:00:01Z")
        );
    }
}
