//! Session and timeline reads. Every list is a single SQL statement; fixed
//! query counts are asserted by the integration tests.

use crate::error::ApiError;
use crate::models::{session_from_row, timeline_item_from_payload, SessionRow, SessionView};
use aa_contract::TimelineItem;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{json, Value};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Postgres, QueryBuilder, Row};
use std::time::Duration;

/// Budget for interactive session writes (send / steer / interrupt). The
/// Android client's read timeout and the Connector's runtime acknowledgement
/// budget are intentionally larger / smaller around this value.
pub const SESSION_WRITE_RPC_TIMEOUT: Duration = Duration::from_secs(60);

const SORT_AT_EXPR: &str = "COALESCE(GREATEST(NULLIF(s.latest_item_time, ''), NULLIF(s.last_activity_at, '')), s.sort_at, s.created_at)";

fn session_select_prefix() -> String {
    format!(
        "SELECT s.id, s.connector_id, s.project_id, c.status AS connector_status, \
         s.runtime, s.runtime_id, dr.name AS runtime_name, \
         crt.display_name AS runtime_type_display_name, s.external_session_id, \
         s.kind, parent.id AS parent_session_id, s.title, s.cwd, s.status, \
         s.pinned, s.pinned_at, s.archived, s.archived_at, s.source_state, \
         s.source_state_reason, s.source_state_at, s.source_observation_origin, \
         s.last_read_seq, s.latest_turn_end_seq, s.last_synced_at, \
         s.source_observed_at, s.last_activity_at, s.latest_item_at, \
         s.latest_item_order_seq, {SORT_AT_EXPR} AS sort_at, s.updated_seq, \
         s.created_at \
         FROM sessions s \
         JOIN connectors c ON c.id = s.connector_id \
         LEFT JOIN device_runtimes dr ON dr.connector_id = s.connector_id \
           AND dr.runtime_id = s.runtime_id \
         LEFT JOIN connector_runtime_types crt ON crt.connector_id = s.connector_id \
           AND crt.runtime_type = s.runtime \
         LEFT JOIN LATERAL ( \
           SELECT p.id FROM sessions p \
           WHERE p.connector_id = s.connector_id \
             AND p.runtime_id = s.runtime_id \
             AND p.external_session_id = s.parent_external_session_id \
             AND p.external_session_id IS NOT NULL \
           ORDER BY p.created_at ASC LIMIT 1 \
         ) parent ON true"
    )
}

#[derive(Debug, Clone)]
pub struct SessionCursor {
    pub pinned: i32,
    pub sort_at: String,
    pub order_seq: i64,
    pub updated_seq: i64,
    pub session_id: String,
}

pub fn encode_session_cursor(row: &SessionRow) -> String {
    let payload = format!(
        "{{\"v\":1,\"p\":{},\"s\":{},\"o\":{},\"u\":{},\"i\":{}}}",
        if row.pinned != 0 { 1 } else { 0 },
        Value::String(row.sort_at.clone().unwrap_or_default()),
        row.latest_item_order_seq.map(i64::from).unwrap_or(-1),
        row.updated_seq,
        Value::String(row.id.clone()),
    );
    URL_SAFE_NO_PAD.encode(payload.as_bytes())
}

pub fn decode_session_cursor(cursor: &str) -> Result<SessionCursor, ApiError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(cursor)
        .map_err(|_| ApiError::bad_request("invalid session cursor"))?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| ApiError::bad_request("invalid session cursor"))?;
    let version = value.get("v").and_then(Value::as_i64);
    let pinned = value.get("p").and_then(Value::as_i64);
    let sort_at = value.get("s").and_then(Value::as_str).map(str::to_string);
    let order_seq = value.get("o").and_then(Value::as_i64);
    let updated_seq = value.get("u").and_then(Value::as_i64);
    let session_id = value.get("i").and_then(Value::as_str).map(str::to_string);
    match (version, pinned, sort_at, order_seq, updated_seq, session_id) {
        (
            Some(1),
            Some(pinned @ (0 | 1)),
            Some(sort_at),
            Some(order_seq),
            Some(updated_seq),
            Some(session_id),
        ) if !session_id.is_empty() => Ok(SessionCursor {
            pinned: pinned as i32,
            sort_at,
            order_seq,
            updated_seq,
            session_id,
        }),
        _ => Err(ApiError::bad_request("invalid session cursor")),
    }
}

pub async fn list_sessions(
    pool: &PgPool,
    user_id: &str,
    archived: bool,
    limit: i64,
    cursor: Option<&str>,
) -> Result<(Vec<SessionView>, bool, Option<String>), ApiError> {
    list_sessions_page(pool, user_id, archived, limit, cursor, None).await
}

pub async fn list_sessions_page(
    pool: &PgPool,
    user_id: &str,
    archived: bool,
    limit: i64,
    cursor: Option<&str>,
    project_id: Option<&str>,
) -> Result<(Vec<SessionView>, bool, Option<String>), ApiError> {
    let limit = limit.clamp(1, 100);
    let parsed_cursor = match cursor {
        Some(value) => Some(decode_session_cursor(value)?),
        None => None,
    };
    let mut builder: QueryBuilder<Postgres> = QueryBuilder::new(session_select_prefix());
    builder.push(" WHERE c.revoked = 0 AND c.user_id = ");
    builder.push_bind(user_id.to_string());
    builder.push(" AND s.archived = ");
    builder.push_bind(if archived { 1 } else { 0 });
    builder.push(" AND s.kind <> 'subagent'");
    if let Some(project_id) = project_id {
        builder.push(" AND s.project_id = ");
        builder.push_bind(project_id.to_string());
    }
    if let Some(cursor) = &parsed_cursor {
        builder.push(" AND (s.pinned < ");
        builder.push_bind(cursor.pinned);
        builder.push(" OR (s.pinned = ");
        builder.push_bind(cursor.pinned);
        builder.push(format!(" AND {SORT_AT_EXPR} < "));
        builder.push_bind(cursor.sort_at.clone());
        builder.push(") OR (s.pinned = ");
        builder.push_bind(cursor.pinned);
        builder.push(format!(" AND {SORT_AT_EXPR} = "));
        builder.push_bind(cursor.sort_at.clone());
        builder.push(" AND COALESCE(s.latest_item_order_seq, -1) < ");
        builder.push_bind(cursor.order_seq);
        builder.push(") OR (s.pinned = ");
        builder.push_bind(cursor.pinned);
        builder.push(format!(" AND {SORT_AT_EXPR} = "));
        builder.push_bind(cursor.sort_at.clone());
        builder.push(" AND COALESCE(s.latest_item_order_seq, -1) = ");
        builder.push_bind(cursor.order_seq);
        builder.push(" AND s.updated_seq < ");
        builder.push_bind(cursor.updated_seq);
        builder.push(") OR (s.pinned = ");
        builder.push_bind(cursor.pinned);
        builder.push(format!(" AND {SORT_AT_EXPR} = "));
        builder.push_bind(cursor.sort_at.clone());
        builder.push(" AND COALESCE(s.latest_item_order_seq, -1) = ");
        builder.push_bind(cursor.order_seq);
        builder.push(" AND s.updated_seq = ");
        builder.push_bind(cursor.updated_seq);
        builder.push(" AND s.id < ");
        builder.push_bind(cursor.session_id.clone());
        builder.push("))");
    }
    builder.push(format!(
        " ORDER BY s.pinned DESC, {SORT_AT_EXPR} DESC, COALESCE(s.latest_item_order_seq, -1) DESC, \
         s.updated_seq DESC, s.id DESC LIMIT "
    ));
    builder.push_bind(limit + 1);
    let rows: Vec<SessionRow> = builder
        .build_query_as::<SessionRow>()
        .fetch_all(pool)
        .await?;
    let has_more = rows.len() as i64 > limit;
    let page: Vec<SessionRow> = rows.into_iter().take(limit as usize).collect();
    let next_cursor = if has_more {
        page.last().map(encode_session_cursor)
    } else {
        None
    };
    Ok((
        page.iter().map(session_from_row).collect(),
        has_more,
        next_cursor,
    ))
}

pub async fn list_sessions_by_ids(
    pool: &PgPool,
    user_id: &str,
    ids: &[String],
) -> Result<Vec<SessionView>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut builder: QueryBuilder<Postgres> = QueryBuilder::new(session_select_prefix());
    builder.push(" WHERE c.revoked = 0 AND c.user_id = ");
    builder.push_bind(user_id.to_string());
    builder.push(" AND s.kind <> 'subagent' AND s.id = ANY(");
    builder.push_bind(ids.to_vec());
    builder.push(")");
    let rows: Vec<SessionRow> = builder
        .build_query_as::<SessionRow>()
        .fetch_all(pool)
        .await?;
    Ok(rows.iter().map(session_from_row).collect())
}

pub async fn get_session_unscoped(
    pool: &PgPool,
    session_id: &str,
) -> Result<Option<SessionView>, sqlx::Error> {
    let mut builder: QueryBuilder<Postgres> = QueryBuilder::new(session_select_prefix());
    builder.push(" WHERE s.id = ");
    builder.push_bind(session_id.to_string());
    builder.push(" LIMIT 1");
    let row: Option<SessionRow> = builder
        .build_query_as::<SessionRow>()
        .fetch_optional(pool)
        .await?;
    Ok(row.as_ref().map(session_from_row))
}

pub async fn get_session(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
) -> Result<Option<SessionView>, sqlx::Error> {
    let mut builder: QueryBuilder<Postgres> = QueryBuilder::new(session_select_prefix());
    builder.push(" WHERE c.revoked = 0 AND c.user_id = ");
    builder.push_bind(user_id.to_string());
    builder.push(" AND s.id = ");
    builder.push_bind(session_id.to_string());
    builder.push(" LIMIT 1");
    let row: Option<SessionRow> = builder
        .build_query_as::<SessionRow>()
        .fetch_optional(pool)
        .await?;
    Ok(row.as_ref().map(session_from_row))
}

pub async fn get_session_seq(pool: &PgPool, session_id: &str) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT seq FROM sessions WHERE id = $1")
        .bind(session_id)
        .fetch_optional(pool)
        .await
}

pub async fn get_timeline_reset_seq(
    pool: &PgPool,
    session_id: &str,
) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar("SELECT timeline_reset_seq FROM sessions WHERE id = $1")
        .bind(session_id)
        .fetch_optional(pool)
        .await
}

fn parse_items(rows: Vec<PgRow>) -> Result<Vec<TimelineItem>, ApiError> {
    let mut items = Vec::with_capacity(rows.len());
    for row in rows {
        let payload: String = row.try_get("payload_json").map_err(ApiError::from)?;
        let item = timeline_item_from_payload(&payload)
            .ok_or_else(|| ApiError::internal("stored timeline payload is invalid"))?;
        items.push(item);
    }
    Ok(items)
}

pub async fn list_timeline_latest(
    pool: &PgPool,
    session_id: &str,
    limit: i64,
) -> Result<(Vec<TimelineItem>, bool), ApiError> {
    let rows = sqlx::query(
        "SELECT payload_json FROM timeline_items WHERE session_id = $1 \
         ORDER BY order_seq DESC, updated_seq DESC, id DESC LIMIT $2",
    )
    .bind(session_id)
    .bind(limit + 1)
    .fetch_all(pool)
    .await?;
    let has_more = rows.len() as i64 > limit;
    let mut items = parse_items(rows.into_iter().take(limit as usize).collect())?;
    items.sort_by(|left, right| {
        (left.order_seq, left.updated_seq, left.id.as_str()).cmp(&(
            right.order_seq,
            right.updated_seq,
            right.id.as_str(),
        ))
    });
    Ok((items, has_more))
}

pub async fn list_timeline_before_order_seq(
    pool: &PgPool,
    session_id: &str,
    before_order_seq: i32,
    limit: i64,
) -> Result<(Vec<TimelineItem>, bool), ApiError> {
    let rows = sqlx::query(
        "SELECT payload_json FROM timeline_items WHERE session_id = $1 AND order_seq < $2 \
         ORDER BY order_seq DESC, updated_seq DESC, id DESC LIMIT $3",
    )
    .bind(session_id)
    .bind(before_order_seq)
    .bind(limit + 1)
    .fetch_all(pool)
    .await?;
    let has_more = rows.len() as i64 > limit;
    let mut items = parse_items(rows.into_iter().take(limit as usize).collect())?;
    items.sort_by(|left, right| {
        (left.order_seq, left.updated_seq, left.id.as_str()).cmp(&(
            right.order_seq,
            right.updated_seq,
            right.id.as_str(),
        ))
    });
    Ok((items, has_more))
}

pub async fn list_timeline_since(
    pool: &PgPool,
    session_id: &str,
    after_seq: i64,
    limit: i64,
) -> Result<(Vec<TimelineItem>, bool), ApiError> {
    let rows = sqlx::query(
        "SELECT payload_json FROM timeline_items WHERE session_id = $1 AND updated_seq > $2 \
         ORDER BY updated_seq ASC, id ASC LIMIT $3",
    )
    .bind(session_id)
    .bind(after_seq)
    .bind(limit + 1)
    .fetch_all(pool)
    .await?;
    let has_more = rows.len() as i64 > limit;
    let items = parse_items(rows.into_iter().take(limit as usize).collect())?;
    Ok((items, has_more))
}

/// Rename a session; an empty title is rejected like Python's ValueError.
pub async fn rename_session(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
    title: &str,
) -> Result<Option<SessionView>, ApiError> {
    let cleaned = title.trim();
    if cleaned.is_empty() {
        return Err(ApiError::unprocessable("title must not be empty"));
    }
    if cleaned.chars().count() > 255 {
        return Err(ApiError::unprocessable(
            "title must be at most 255 characters",
        ));
    }
    let now = crate::time::utc_now();
    let result = sqlx::query(
        "UPDATE sessions SET title = $3, title_source = 'user', updated_at = $4          WHERE id = $1 AND connector_id IN (SELECT id FROM connectors WHERE user_id = $2 AND revoked = 0)",
    )
    .bind(session_id)
    .bind(user_id)
    .bind(cleaned)
    .bind(&now)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Ok(None);
    }
    get_session(pool, user_id, session_id)
        .await
        .map_err(ApiError::from)
}

pub async fn set_session_pinned(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
    pinned: bool,
) -> Result<Option<SessionView>, ApiError> {
    let now = crate::time::utc_now();
    let result = sqlx::query(
        "UPDATE sessions SET pinned = $3, pinned_at = $4, updated_at = $5          WHERE id = $1 AND connector_id IN (SELECT id FROM connectors WHERE user_id = $2 AND revoked = 0)",
    )
    .bind(session_id)
    .bind(user_id)
    .bind(i32::from(pinned))
    .bind(pinned.then_some(now.as_str()))
    .bind(&now)
    .execute(pool)
    .await?;
    if result.rows_affected() == 0 {
        return Ok(None);
    }
    get_session(pool, user_id, session_id)
        .await
        .map_err(ApiError::from)
}

/// Manual archive/unarchive: clears `dsh_archive_legacy` and drops archived_at
/// when unarchiving, matching Python's `_manual_archive_values`.
pub async fn set_session_archived(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
    archived: bool,
) -> Result<Option<SessionView>, ApiError> {
    if get_session(pool, user_id, session_id).await?.is_none() {
        return Ok(None);
    }
    let kind: Option<String> = sqlx::query_scalar("SELECT kind FROM sessions WHERE id = $1")
        .bind(session_id)
        .fetch_optional(pool)
        .await?
        .flatten();
    if kind.as_deref() == Some("subagent") {
        return Ok(None);
    }
    let now = crate::time::utc_now();
    sqlx::query(
        "UPDATE sessions SET archived = $2, archived_at = $3, dsh_archive_legacy = 0,          updated_at = $4 WHERE id = $1",
    )
    .bind(session_id)
    .bind(i32::from(archived))
    .bind(archived.then_some(now.as_str()))
    .bind(&now)
    .execute(pool)
    .await?;
    get_session(pool, user_id, session_id)
        .await
        .map_err(ApiError::from)
}

fn dedupe_ordered(ids: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut ordered = Vec::with_capacity(ids.len());
    for id in ids {
        if seen.insert(id.clone()) {
            ordered.push(id.clone());
        }
    }
    ordered
}

async fn owned_visible_ids(
    pool: &PgPool,
    user_id: &str,
    ordered: &[String],
) -> Result<Vec<String>, ApiError> {
    let rows = sqlx::query(
        "SELECT s.id FROM sessions s JOIN connectors c ON c.id = s.connector_id          WHERE s.id = ANY($2) AND s.kind <> 'subagent' AND c.revoked = 0 AND c.user_id = $1",
    )
    .bind(user_id)
    .bind(ordered.to_vec())
    .fetch_all(pool)
    .await?;
    let owned: std::collections::HashSet<String> =
        rows.iter().map(|row| row.get::<String, _>("id")).collect();
    Ok(ordered
        .iter()
        .filter(|id| owned.contains(*id))
        .cloned()
        .collect())
}

/// Bulk archive/unarchive; returns (updated sessions in request order, not found).
pub async fn bulk_set_archived(
    pool: &PgPool,
    user_id: &str,
    session_ids: &[String],
    archived: bool,
) -> Result<(Vec<SessionView>, Vec<String>), ApiError> {
    let ordered = dedupe_ordered(session_ids);
    if ordered.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let owned = owned_visible_ids(pool, user_id, &ordered).await?;
    if !owned.is_empty() {
        let now = crate::time::utc_now();
        sqlx::query(
            "UPDATE sessions SET archived = $2, archived_at = $3, dsh_archive_legacy = 0,              updated_at = $4 WHERE id = ANY($1)",
        )
        .bind(&owned)
        .bind(i32::from(archived))
        .bind(archived.then_some(now.as_str()))
        .bind(&now)
        .execute(pool)
        .await?;
    }
    let owned_set: std::collections::HashSet<&str> = owned.iter().map(String::as_str).collect();
    let not_found: Vec<String> = ordered
        .iter()
        .filter(|id| !owned_set.contains(id.as_str()))
        .cloned()
        .collect();
    let sessions = list_sessions_by_ids(pool, user_id, &owned).await?;
    let by_id: std::collections::HashMap<&str, &SessionView> = sessions
        .iter()
        .map(|session| (session.id.as_str(), session))
        .collect();
    let ordered_views = owned
        .iter()
        .filter_map(|id| by_id.get(id.as_str()).map(|session| (*session).clone()))
        .collect();
    Ok((ordered_views, not_found))
}

/// Mark sessions read by copying `updated_seq` into `last_read_seq`.
pub async fn bulk_mark_read(
    pool: &PgPool,
    user_id: &str,
    session_ids: &[String],
) -> Result<(Vec<SessionView>, Vec<String>), ApiError> {
    let ordered = dedupe_ordered(session_ids);
    if ordered.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let owned = owned_visible_ids(pool, user_id, &ordered).await?;
    if !owned.is_empty() {
        let now = crate::time::utc_now();
        sqlx::query(
            "UPDATE sessions SET last_read_seq = updated_seq, updated_at = $2              WHERE id = ANY($1)",
        )
        .bind(&owned)
        .bind(&now)
        .execute(pool)
        .await?;
    }
    let owned_set: std::collections::HashSet<&str> = owned.iter().map(String::as_str).collect();
    let not_found: Vec<String> = ordered
        .iter()
        .filter(|id| !owned_set.contains(id.as_str()))
        .cloned()
        .collect();
    let sessions = list_sessions_by_ids(pool, user_id, &owned).await?;
    let by_id: std::collections::HashMap<&str, &SessionView> = sessions
        .iter()
        .map(|session| (session.id.as_str(), session))
        .collect();
    let ordered_views = owned
        .iter()
        .filter_map(|id| by_id.get(id.as_str()).map(|session| (*session).clone()))
        .collect();
    Ok((ordered_views, not_found))
}

/// Manual archive all sessions matching a project/connector scope.
/// Returns affected session views in no particular order.
pub async fn archive_scope(
    pool: &PgPool,
    user_id: &str,
    owner_column: &str,
    owner_id: &str,
    archived: bool,
    scope: &str,
) -> Result<(Vec<SessionView>, String), ApiError> {
    let scope_filter = match scope {
        "active" => Some(" AND s.archived = 0"),
        "archived" => Some(" AND s.archived = 1"),
        "all" => None,
        other => return Err(ApiError::unprocessable(format!("invalid scope: {other}"))),
    };
    let owner_filter = match owner_column {
        "project" => "s.project_id = $1",
        "connector" => "s.connector_id = $1 AND s.kind <> 'subagent'",
        _ => return Err(ApiError::internal("unsupported archive scope")),
    };
    let ownership_sql = if owner_column == "project" {
        "SELECT id FROM projects WHERE id = $1 AND user_id = $2 LIMIT 1"
    } else {
        "SELECT id FROM connectors WHERE id = $1 AND user_id = $2 AND revoked = 0 LIMIT 1"
    };
    let mut tx = pool.begin().await?;
    let owned: Option<String> = sqlx::query_scalar(ownership_sql)
        .bind(owner_id)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?;
    if owned.is_none() {
        let label = if owner_column == "project" {
            "project"
        } else {
            "connector"
        };
        return Err(ApiError::not_found(format!("{label} not found")));
    }
    let mut target_sql = format!("SELECT s.id FROM sessions s WHERE {owner_filter}");
    if let Some(filter) = scope_filter {
        target_sql.push_str(filter);
    }
    let target_ids: Vec<String> = sqlx::query_scalar(&target_sql)
        .bind(owner_id)
        .fetch_all(&mut *tx)
        .await?;
    let now = crate::time::utc_now();
    if !target_ids.is_empty() {
        sqlx::query(
            "UPDATE sessions SET archived = $2, archived_at = $3, dsh_archive_legacy = 0, \
             updated_at = $4 WHERE id = ANY($1)",
        )
        .bind(&target_ids)
        .bind(i32::from(archived))
        .bind(archived.then_some(now.as_str()))
        .bind(&now)
        .execute(&mut *tx)
        .await?;
    }
    if archived && owner_column == "project" {
        sqlx::query("UPDATE projects SET manually_created = FALSE, updated_at = $2 WHERE id = $1")
            .bind(owner_id)
            .bind(&now)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    let label = if archived { "archived" } else { "unarchived" };
    if target_ids.is_empty() {
        return Ok((Vec::new(), label.to_string()));
    }
    let sessions = list_sessions_by_ids(pool, user_id, &target_ids).await?;
    Ok((sessions, label.to_string()))
}

// ---------------------------------------------------------------------------
// Runtime message / interrupt / steer forwarding
// ---------------------------------------------------------------------------

/// Build the connector RPC params shared by session.send_message/session.steer.
fn runtime_params(
    session: &SessionView,
    content: Option<&str>,
    client_message_id: Option<&str>,
) -> Value {
    let mut params = serde_json::Map::new();
    params.insert("sessionId".to_string(), json!(session.id));
    params.insert("runtime".to_string(), json!(session.runtime));
    params.insert("runtimeId".to_string(), json!(session.runtime_id));
    if let Some(content) = content {
        params.insert("content".to_string(), json!(content));
    }
    if let Some(cwd) = session.cwd.as_deref() {
        params.insert("cwd".to_string(), json!(cwd));
    }
    if let Some(external) = session.external_session_id.as_deref() {
        params.insert("externalSessionId".to_string(), json!(external));
    }
    if let Some(client_message_id) = client_message_id.filter(|value| !value.is_empty()) {
        params.insert("clientMessageId".to_string(), json!(client_message_id));
    }
    Value::Object(params)
}

fn runtime_rpc_response(
    session: &SessionView,
    method: &str,
    params: Value,
    result: Result<Value, ApiError>,
) -> Result<Value, ApiError> {
    let _ = (session, method, params);
    result
}

fn session_conflict(message: impl Into<String>) -> ApiError {
    ApiError::coded(
        axum::http::StatusCode::CONFLICT,
        "session_conflict",
        &message.into(),
    )
}

/// Forward one runtime command after the ownership, archive and online checks.
#[allow(clippy::too_many_arguments)]
async fn session_rpc(
    state: &crate::state::AppState,
    user_id: &str,
    session_id: &str,
    method: &str,
    content: Option<&str>,
    client_message_id: Option<&str>,
    require_running: bool,
    expected_run_id: Option<&str>,
    attachments: &[crate::repo::attachments::AttachmentRecord],
) -> Result<Value, ApiError> {
    let session = get_session(&state.pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    if session.archived {
        return Err(session_conflict("session is archived"));
    }
    if method == "session.interrupt" {
        if let Some(expected) = expected_run_id {
            reject_stale_run(state, &session.id, expected).await?;
        }
    }
    if !state.connectors.is_online(&session.connector_id).await {
        return Err(session_conflict("connector is offline"));
    }
    if require_running && !matches!(session.status.as_str(), "running" | "waiting_approval") {
        return Err(session_conflict("session is not running"));
    }
    let mut params = runtime_params(&session, content, client_message_id);
    params["interactive"] = json!(true);
    if let Some(expected) = expected_run_id {
        if let Some(object) = params.as_object_mut() {
            object.insert("expectedRunId".to_string(), json!(expected));
        }
    }
    if let Some(object) = params.as_object_mut() {
        if !attachments.is_empty() {
            object.insert(
                "attachments".to_string(),
                json!(crate::repo::attachments::connector_payloads(
                    &session.id,
                    attachments
                )),
            );
            object.insert(
                "timelineAttachments".to_string(),
                json!(crate::repo::attachments::timeline_payloads(attachments)),
            );
        } else if content.is_some() {
            object.insert("attachments".to_string(), json!([]));
            object.insert("timelineAttachments".to_string(), json!([]));
        }
    }
    let send_outcome = state
        .connectors
        .send_request(
            &session.connector_id,
            method,
            params.clone(),
            SESSION_WRITE_RPC_TIMEOUT,
        )
        .await;
    if let Err(crate::repo::connector_rpc::ConnectorRpcError::Remote { code, .. }) = &send_outcome {
        if code == "project_untrusted" {
            let retry_content = content.unwrap_or("").to_string();
            if let Err(error) = crate::repo::trust_retry::surface_project_untrusted(
                state,
                session_id,
                json!({"kind": "send", "content": retry_content, "clientMessageId": client_message_id, "cwd": session.cwd.as_deref()}),
            )
            .await
            {
                tracing::warn!(%error, %session_id, "failed to persist project_untrusted card");
            }
        }
    }
    let result = send_outcome
        .map_err(|error| match error {
            crate::repo::connector_rpc::ConnectorRpcError::Offline => {
                session_conflict("connector is offline")
            }
            crate::repo::connector_rpc::ConnectorRpcError::Timeout => ApiError::new(
                axum::http::StatusCode::GATEWAY_TIMEOUT,
                json!({
                    "code": "connector_timeout",
                    "message": "connector RPC timed out",
                    "queryBeforeRetry": true,
                }),
            ),
            crate::repo::connector_rpc::ConnectorRpcError::Remote { code, message }
                if code == "idempotency_key_conflict" =>
            {
                ApiError::coded(
                    axum::http::StatusCode::CONFLICT,
                    "idempotency_key_conflict",
                    &message,
                )
            }
            crate::repo::connector_rpc::ConnectorRpcError::Remote { code, message }
                if code == "outcome_unknown" =>
            {
                ApiError::new(
                    axum::http::StatusCode::GATEWAY_TIMEOUT,
                    json!({
                        "code": "outcome_unknown",
                        "message": message,
                        "queryBeforeRetry": true,
                    }),
                )
            }
            crate::repo::connector_rpc::ConnectorRpcError::Remote { code, message }
                if code == "project_untrusted" =>
            {
                ApiError::new(
                    axum::http::StatusCode::CONFLICT,
                    json!({
                        "code": "project_untrusted",
                        "message": message,
                        "sessionId": session_id,
                        "cwd": session.cwd,
                        "retry": {"kind": "send", "content": content, "clientMessageId": client_message_id, "cwd": session.cwd},
                    }),
                )
            }
            other => ApiError::coded(
                axum::http::StatusCode::BAD_GATEWAY,
                "runtime_operation_failed",
                &other.to_string(),
            ),
        })?;
    state.publish(crate::hub::HubEvent::SessionCommitted {
        user_id: user_id.to_string(),
        session_id: session_id.to_string(),
        seq: session.updated_seq,
        item_ids: Vec::new(),
    });
    runtime_rpc_response(&session, method, params, Ok(result))
}

pub async fn send_runtime_message(
    state: &crate::state::AppState,
    user_id: &str,
    session_id: &str,
    content: &str,
    client_message_id: Option<&str>,
    attachments: &[crate::repo::attachments::AttachmentRecord],
) -> Result<Value, ApiError> {
    if content.is_empty() && attachments.is_empty() {
        return Err(ApiError::unprocessable(
            "content or attachments is required",
        ));
    }
    session_rpc(
        state,
        user_id,
        session_id,
        "session.send_message",
        Some(content),
        client_message_id,
        false,
        None,
        attachments,
    )
    .await
}

pub async fn steer_runtime_session(
    state: &crate::state::AppState,
    user_id: &str,
    session_id: &str,
    content: &str,
    client_message_id: Option<&str>,
    attachments: &[crate::repo::attachments::AttachmentRecord],
) -> Result<Value, ApiError> {
    if content.is_empty() && attachments.is_empty() {
        return Err(ApiError::unprocessable(
            "content or attachments is required",
        ));
    }
    session_rpc(
        state,
        user_id,
        session_id,
        "session.steer",
        Some(content),
        client_message_id,
        true,
        None,
        attachments,
    )
    .await
}

pub async fn interrupt_runtime_session(
    state: &crate::state::AppState,
    user_id: &str,
    session_id: &str,
    expected_run_id: Option<&str>,
) -> Result<Value, ApiError> {
    session_rpc(
        state,
        user_id,
        session_id,
        "session.interrupt",
        None,
        None,
        false,
        expected_run_id,
        &[],
    )
    .await
}

/// Rejects a stop aimed at a run that is no longer current. Called only after
/// the caller has proven session ownership.
async fn reject_stale_run(
    state: &crate::state::AppState,
    session_id: &str,
    expected_run_id: &str,
) -> Result<(), ApiError> {
    let stored: Option<String> =
        sqlx::query_scalar("SELECT run_id FROM session_active_runs WHERE session_id = $1")
            .bind(session_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(|error| ApiError::internal(error.to_string()))?
            .flatten();
    // A missing stored id (older Connector notification) is delegated to the
    // Connector's own target check rather than guessed here.
    if let Some(stored) = stored {
        if stored != expected_run_id {
            return Err(ApiError::coded(
                axum::http::StatusCode::CONFLICT,
                "run_mismatch",
                "the targeted run is no longer active",
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Subagent list, runtime state, runtime capabilities (read-only slices)
// ---------------------------------------------------------------------------

/// List subagent sessions belonging to a parent, newest first.
pub async fn list_subagents(
    pool: &PgPool,
    user_id: &str,
    parent_id: &str,
) -> Result<Vec<SessionView>, ApiError> {
    let parent = get_session(pool, user_id, parent_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    let mut builder: QueryBuilder<Postgres> = QueryBuilder::new(session_select_prefix());
    builder.push(" WHERE c.revoked = 0 AND c.user_id = ");
    builder.push_bind(user_id.to_string());
    builder.push(" AND s.kind = 'subagent'");
    if let Some(external) = parent.external_session_id.clone() {
        builder.push(" AND s.parent_external_session_id = ");
        builder.push_bind(external);
    } else {
        builder.push(" AND FALSE");
    }
    builder.push(" AND s.connector_id = ");
    builder.push_bind(parent.connector_id.clone());
    builder.push(" AND s.runtime_id = ");
    builder.push_bind(parent.runtime_id.clone());
    builder.push(format!(
        " ORDER BY {SORT_AT_EXPR} DESC, s.updated_seq DESC, s.id DESC"
    ));
    let rows: Vec<SessionRow> = builder
        .build_query_as::<SessionRow>()
        .fetch_all(pool)
        .await?;
    Ok(rows.iter().map(session_from_row).collect())
}

/// Session runtime state view. Without an online runtime, reports the stored
/// session status; the runtime cache fields are null.
pub async fn runtime_state(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    let session = get_session(pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    Ok(json!({
        "sessionId": session.id,
        "status": session.status,
        "runtime": session.runtime,
        "runtimeId": session.runtime_id,
        "updatedAt": session.last_activity_at.or(session.last_item_at),
        "state": null,
    }))
}

/// Session runtime capabilities. Without a runtime capability snapshot, an
/// empty capability set with revision 0 is returned.
pub async fn runtime_capabilities(
    pool: &PgPool,
    user_id: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    let session = get_session(pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    Ok(json!({
        "sessionId": session.id,
        "capabilitySet": {"revision": 0, "capabilities": []},
        "serverTime": crate::time::utc_now(),
    }))
}

pub fn runtime_conflict(message: impl Into<String>) -> ApiError {
    session_conflict(message)
}

/// Forward a session-scoped runtime RPC (`session.notices`, `session.commands`,
/// `session.command.execute`, `session.sync`, `interaction.respond`) using the
/// session identity params shared by all of them.
pub async fn forward_session_rpc(
    state: &crate::state::AppState,
    user_id: &str,
    session_id: &str,
    method: &str,
    extra: serde_json::Map<String, Value>,
    timeout: std::time::Duration,
) -> Result<(Value, SessionView), ApiError> {
    let session = get_session(&state.pool, user_id, session_id)
        .await?
        .ok_or_else(|| ApiError::not_found("session not found"))?;
    if !state.connectors.is_online(&session.connector_id).await {
        return Err(session_conflict("connector is offline"));
    }
    // A restarted Connector has no in-memory record for imported sessions
    // until the bound runtime instance runs again (`runtime.start` kicks the
    // Claude transcript sync loop). Without this, `session.notices` /
    // `session.sync` / `interaction.respond` fail with `session_not_found`.
    if matches!(
        method,
        "session.notices" | "session.sync" | "session.state" | "interaction.respond"
    ) {
        crate::repo::session_runtime::ensure_session_runtime_running(state, user_id, &session)
            .await?;
    }
    let mut params = serde_json::Map::new();
    params.insert("sessionId".to_string(), json!(session.id));
    params.insert("runtime".to_string(), json!(session.runtime));
    params.insert("runtimeId".to_string(), json!(session.runtime_id));
    if let Some(external) = session.external_session_id.as_deref() {
        params.insert("externalSessionId".to_string(), json!(external));
    }
    for (key, value) in extra {
        params.insert(key, value);
    }
    let result = state
        .connectors
        .send_request(
            &session.connector_id,
            method,
            Value::Object(params),
            timeout,
        )
        .await
        .map_err(connector_rpc_error)?;
    Ok((result, session))
}

fn connector_rpc_error(error: crate::repo::connector_rpc::ConnectorRpcError) -> ApiError {
    use crate::repo::connector_rpc::ConnectorRpcError;
    match error {
        ConnectorRpcError::Offline => session_conflict("connector is offline"),
        ConnectorRpcError::Timeout => ApiError::coded(
            axum::http::StatusCode::GATEWAY_TIMEOUT,
            "connector_timeout",
            "connector RPC timed out",
        ),
        other => ApiError::coded(
            axum::http::StatusCode::BAD_GATEWAY,
            "connector_error",
            &other.to_string(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_cursor_round_trips() {
        let cursor = SessionCursor {
            pinned: 1,
            sort_at: "2026-01-01T00:00:00Z".to_string(),
            order_seq: 4,
            updated_seq: 9,
            session_id: "sess_1".to_string(),
        };
        let payload = format!(
            "{{\"v\":1,\"p\":{},\"s\":{},\"o\":{},\"u\":{},\"i\":{}}}",
            cursor.pinned,
            Value::String(cursor.sort_at.clone()),
            cursor.order_seq,
            cursor.updated_seq,
            Value::String(cursor.session_id.clone()),
        );
        let encoded = URL_SAFE_NO_PAD.encode(payload.as_bytes());
        let decoded = decode_session_cursor(&encoded).expect("cursor");
        assert_eq!(decoded.pinned, 1);
        assert_eq!(decoded.session_id, "sess_1");
        assert_eq!(decoded.order_seq, 4);
    }

    #[test]
    fn invalid_cursors_are_rejected() {
        assert!(decode_session_cursor("not-base64").is_err());
        assert!(decode_session_cursor(&URL_SAFE_NO_PAD.encode(b"{\"v\":2}")).is_err());
    }
}
