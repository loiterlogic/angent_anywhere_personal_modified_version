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
    let mut accepted = 0usize;
    let mut rejected: Vec<RejectedNotification> = Vec::new();
    let mut timeline_groups: BTreeMap<String, Vec<PreparedTimeline>> = BTreeMap::new();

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
    for change in &changes {
        hub.publish(HubEvent::SessionCommitted {
            user_id: user_id.to_string(),
            session_id: change.session_id.clone(),
            seq: change.seq,
            item_ids: change.item_ids.clone(),
        });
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
    if params
        .get("snapshotRange")
        .is_some_and(|value| !value.is_null())
    {
        return Err(rejection(
            index,
            method,
            "unsupported_snapshot_range",
            "paged snapshotRange is not migrated to aa-server yet",
            false,
        ));
    }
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
