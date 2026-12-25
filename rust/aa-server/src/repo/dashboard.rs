//! Dashboard snapshot and delta projections.

use crate::error::ApiError;
use crate::hub::Hub;
use crate::models::SessionView;
use crate::repo::auth::list_connectors;
use crate::repo::projects::list_projects;
use crate::repo::runtime_config;
use crate::repo::runtime_types;
use crate::repo::sessions::{list_sessions_by_ids, list_sessions_page};
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// First-page sizes carried by a dashboard snapshot. The rest of the inventory
/// stays reachable through the existing cursor pages on `/api/v2/sessions`.
pub const DASHBOARD_ACTIVE_PAGE_LIMIT: i64 = 50;
pub const DASHBOARD_ARCHIVED_PAGE_LIMIT: i64 = 25;
/// One delta frame may upsert at most 64 sessions (the Android parser rejects
/// larger frames and the Server falls back to a full snapshot instead).
pub const MAX_DASHBOARD_DELTA_SESSIONS: usize = 64;
const DASHBOARD_SNAPSHOT_CACHE_TTL: Duration = Duration::from_millis(750);
const DASHBOARD_VIEW_CACHE_TTL: Duration = Duration::from_secs(2);
const DASHBOARD_VIEW_CACHE_ENTRIES: usize = 256;

#[derive(Clone)]
struct CachedSnapshot {
    value: Value,
    epoch: u64,
    built_at: Instant,
}

#[derive(Clone)]
struct CachedSessionView {
    view: SessionView,
    cached_at: Instant,
}

/// Short-lived, epoch-guarded cache for the first dashboard snapshot plus a
/// tiny session-view cache shared by same-account realtime connections. Two
/// sockets for the same account share one build when they connect together;
/// any published hub hint invalidates the snapshot entry so no commit can be
/// missed. Session views are keyed by sequence and reused only for commits at
/// or behind the cached `updatedSeq`.
#[derive(Default)]
pub struct DashboardSnapshotCache {
    entries: Mutex<HashMap<String, CachedSnapshot>>,
    build_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    views: Mutex<HashMap<(String, String), CachedSessionView>>,
}

impl DashboardSnapshotCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn session_view(&self, user_id: &str, session_id: &str, min_seq: i64) -> Option<SessionView> {
        let mut views = self
            .views
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let key = (user_id.to_string(), session_id.to_string());
        match views.get(&key) {
            Some(entry)
                if entry.cached_at.elapsed() < DASHBOARD_VIEW_CACHE_TTL
                    && entry.view.updated_seq >= min_seq =>
            {
                Some(entry.view.clone())
            }
            Some(_) => {
                views.remove(&key);
                None
            }
            None => None,
        }
    }

    pub fn put_session_view(&self, user_id: &str, view: &SessionView) {
        let mut views = self
            .views
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        views.retain(|_, entry| entry.cached_at.elapsed() < DASHBOARD_VIEW_CACHE_TTL);
        let key = (user_id.to_string(), view.id.clone());
        if views.len() >= DASHBOARD_VIEW_CACHE_ENTRIES && !views.contains_key(&key) {
            if let Some(oldest) = views
                .iter()
                .min_by_key(|(_, entry)| entry.cached_at)
                .map(|(key, _)| key.clone())
            {
                views.remove(&oldest);
            }
        }
        views.insert(
            key,
            CachedSessionView {
                view: view.clone(),
                cached_at: Instant::now(),
            },
        );
    }

    fn get(&self, user_id: &str, epoch: u64, now: Instant) -> Option<Value> {
        let entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries.get(user_id).and_then(|entry| {
            if entry.epoch == epoch
                && now.saturating_duration_since(entry.built_at) < DASHBOARD_SNAPSHOT_CACHE_TTL
            {
                Some(entry.value.clone())
            } else {
                None
            }
        })
    }

    fn insert(&self, user_id: &str, epoch: u64, value: &Value, now: Instant) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries.retain(|_, entry| {
            now.saturating_duration_since(entry.built_at) < DASHBOARD_SNAPSHOT_CACHE_TTL
        });
        entries.insert(
            user_id.to_string(),
            CachedSnapshot {
                value: value.clone(),
                epoch,
                built_at: now,
            },
        );
    }

    fn build_lock(&self, user_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut locks = self
            .build_locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        locks
            .entry(user_id.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }
}

/// Build the initial dashboard inventory with bounded first pages. Pages are
/// halved until the encoded frame fits the socket byte budget; `sessionPages`
/// reports the real continuation cursors.
pub async fn snapshot(pool: &PgPool, user_id: &str, max_bytes: usize) -> Result<Value, ApiError> {
    let connectors = list_connectors(pool, user_id).await?;
    let projects = list_projects(pool, user_id).await?;
    // One query for every visible connector (#17) instead of one per connector.
    let runtimes: Vec<Value> = runtime_types::list_runtimes_for_user(pool, user_id)
        .await?
        .into_iter()
        .map(runtime_config::public_view)
        .collect();

    let mut active_limit = DASHBOARD_ACTIVE_PAGE_LIMIT;
    let mut archived_limit = DASHBOARD_ARCHIVED_PAGE_LIMIT;
    loop {
        let (active, active_has_more, active_next) =
            list_sessions_page(pool, user_id, false, active_limit, None, None).await?;
        let (archived, archived_has_more, archived_next) =
            list_sessions_page(pool, user_id, true, archived_limit, None, None).await?;
        let mut sessions = active;
        sessions.extend(archived);
        let value = json!({
            "type": "dashboard.snapshot",
            "connectors": connectors,
            "projects": projects,
            "sessions": sessions,
            "runtimes": runtimes,
            "sessionPages": {
                "active": {"hasMore": active_has_more, "nextCursor": active_next},
                "archived": {"hasMore": archived_has_more, "nextCursor": archived_next},
            },
            "serverTime": crate::time::utc_now(),
        });
        let encoded_len = serde_json::to_string(&value)
            .map(|text| text.len())
            .unwrap_or(usize::MAX);
        if encoded_len <= max_bytes || (active_limit <= 1 && archived_limit <= 1) {
            return Ok(value);
        }
        if active_limit >= archived_limit && active_limit > 1 {
            active_limit = (active_limit / 2).max(1);
        } else if archived_limit > 1 {
            archived_limit = (archived_limit / 2).max(1);
        } else {
            return Ok(value);
        }
    }
}

/// Serve the first snapshot from the shared cache when another same-account
/// socket built it for the current hub epoch; concurrent builders are
/// single-flighted per user.
pub async fn snapshot_shared(
    pool: &PgPool,
    hub: &Hub,
    cache: &DashboardSnapshotCache,
    user_id: &str,
    max_bytes: usize,
) -> Result<Value, ApiError> {
    let epoch = hub.epoch();
    if let Some(mut value) = cache.get(user_id, epoch, Instant::now()) {
        value["serverTime"] = json!(crate::time::utc_now());
        return Ok(value);
    }
    let lock = cache.build_lock(user_id);
    let _guard = lock.lock().await;
    let epoch = hub.epoch();
    if let Some(mut value) = cache.get(user_id, epoch, Instant::now()) {
        value["serverTime"] = json!(crate::time::utc_now());
        return Ok(value);
    }
    let value = snapshot(pool, user_id, max_bytes).await?;
    if hub.epoch() == epoch {
        cache.insert(user_id, epoch, &value, Instant::now());
    }
    Ok(value)
}

/// Returns `None` when a full snapshot is required (a removed/changed edge the
/// delta cannot express), matching the Python server's fallback contract.
pub async fn delta(
    pool: &PgPool,
    user_id: &str,
    session_ids: &[String],
    max_bytes: usize,
) -> Result<Option<Value>, ApiError> {
    if session_ids.is_empty() {
        return Ok(Some(json!({
            "type": "dashboard.delta",
            "sessionsUpsert": [],
            "sessionIdsRemoved": [],
            "serverTime": crate::time::utc_now(),
        })));
    }
    if session_ids.len() > MAX_DASHBOARD_DELTA_SESSIONS {
        return Ok(None);
    }
    let sessions = list_sessions_by_ids(pool, user_id, session_ids).await?;
    let found: HashSet<&str> = sessions.iter().map(|session| session.id.as_str()).collect();
    let missing: Vec<String> = session_ids
        .iter()
        .filter(|id| !found.contains(id.as_str()))
        .cloned()
        .collect();
    if !missing.is_empty() {
        let hidden = subagent_session_ids(pool, user_id, &missing).await?;
        if hidden.len() != missing.len() {
            return Ok(None);
        }
    }
    Ok(delta_from_sessions(&sessions, max_bytes))
}

/// Build a delta frame from already-loaded session views. Used by the
/// realtime loop to reuse the session row read for an active timeline push and
/// avoid a second Dashboard query on every commit.
pub fn delta_from_sessions(sessions: &[SessionView], max_bytes: usize) -> Option<Value> {
    let visible: Vec<&SessionView> = sessions
        .iter()
        .filter(|session| session.kind != "subagent")
        .collect();
    if visible.len() > MAX_DASHBOARD_DELTA_SESSIONS {
        return None;
    }
    let payload = json!({
        "type": "dashboard.delta",
        "sessionsUpsert": visible,
        "sessionIdsRemoved": [],
        "serverTime": crate::time::utc_now(),
    });
    let encoded = serde_json::to_string(&payload).ok()?;
    if encoded.len() > max_bytes {
        return None;
    }
    Some(payload)
}

/// Delta projection for one committed session, reusing a recent authorized
/// view shared by other connections when it is already at or past `min_seq`.
pub async fn delta_for_session_cached(
    pool: &PgPool,
    cache: &DashboardSnapshotCache,
    user_id: &str,
    session_id: &str,
    min_seq: i64,
    max_bytes: usize,
) -> Result<Option<Value>, ApiError> {
    if let Some(view) = cache.session_view(user_id, session_id, min_seq) {
        return Ok(delta_from_session(&view, max_bytes));
    }
    let sessions = list_sessions_by_ids(pool, user_id, &[session_id.to_string()]).await?;
    if let Some(view) = sessions.first() {
        cache.put_session_view(user_id, view);
        return Ok(delta_from_session(view, max_bytes));
    }
    let hidden = subagent_session_ids(pool, user_id, &[session_id.to_string()]).await?;
    if hidden.len() == 1 {
        return Ok(delta_from_sessions(&[], max_bytes));
    }
    Ok(None)
}

/// Delta projection for one committed session. A hidden subagent commit still
/// advances the frame revision with an empty upsert list.
pub fn delta_from_session(session: &SessionView, max_bytes: usize) -> Option<Value> {
    if session.kind == "subagent" {
        let payload = json!({
            "type": "dashboard.delta",
            "sessionsUpsert": [],
            "sessionIdsRemoved": [],
            "serverTime": crate::time::utc_now(),
        });
        return (serde_json::to_string(&payload)
            .map(|text| text.len())
            .unwrap_or(usize::MAX)
            <= max_bytes)
            .then_some(payload);
    }
    delta_from_sessions(std::slice::from_ref(session), max_bytes)
}

async fn subagent_session_ids(
    pool: &PgPool,
    user_id: &str,
    ids: &[String],
) -> Result<Vec<String>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT s.id FROM sessions s JOIN connectors c ON c.id = s.connector_id \
         WHERE s.id = ANY($2) AND s.kind = 'subagent' AND c.revoked = 0 AND c.user_id = $1",
    )
    .bind(user_id)
    .bind(ids.to_vec())
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(|row| row.get::<String, _>("id")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_cache_hits_within_ttl_and_same_epoch_only() {
        let cache = DashboardSnapshotCache::new();
        let now = Instant::now();
        let value = json!({"type": "dashboard.snapshot"});
        cache.insert("user-1", 7, &value, now);
        assert_eq!(cache.get("user-1", 7, now), Some(value.clone()));
        assert_eq!(
            cache.get("user-1", 7, now + Duration::from_millis(100)),
            Some(value)
        );
        assert_eq!(cache.get("user-1", 8, now), None);
        assert_eq!(
            cache.get("user-1", 7, now + DASHBOARD_SNAPSHOT_CACHE_TTL),
            None
        );
    }

    fn session_view(id: &str, kind: &str) -> SessionView {
        SessionView {
            id: id.to_string(),
            connector_id: "conn-1".to_string(),
            project_id: None,
            connector_status: "online".to_string(),
            runtime: "codex".to_string(),
            runtime_id: "codex".to_string(),
            runtime_type: Some("codex".to_string()),
            runtime_name: Some("Codex".to_string()),
            runtime_type_display_name: Some("Codex".to_string()),
            external_session_id: None,
            kind: kind.to_string(),
            parent_session_id: None,
            title: Some("Title".to_string()),
            cwd: None,
            status: "idle".to_string(),
            pinned: false,
            pinned_at: None,
            archived: false,
            archived_at: None,
            user_archived: false,
            source_availability: "available".to_string(),
            source_availability_reason: None,
            source_availability_updated_at: None,
            source_observation_origin: None,
            archive_source: None,
            unread: false,
            last_read_seq: 0,
            latest_turn_end_seq: 0,
            last_synced_at: None,
            source_observed_at: None,
            last_activity_at: None,
            last_item_at: None,
            last_item_order_seq: None,
            sort_at: Some("2026-01-01T00:00:00Z".to_string()),
            updated_seq: 1,
        }
    }

    #[test]
    fn delta_filters_subagent_and_respects_byte_budget() {
        let visible = session_view("s-1", "chat");
        let subagent = session_view("s-2", "subagent");
        let payload =
            delta_from_sessions(&[visible.clone(), subagent], 64 * 1024).expect("payload fits");
        let upserts = payload["sessionsUpsert"].as_array().unwrap();
        assert_eq!(upserts.len(), 1);
        assert_eq!(upserts[0]["id"], json!("s-1"));

        let hidden = delta_from_session(&session_view("s-3", "subagent"), 64 * 1024)
            .expect("empty subagent delta fits");
        assert!(hidden["sessionsUpsert"].as_array().unwrap().is_empty());

        assert!(delta_from_sessions(&[visible], 1).is_none());
    }

    #[test]
    fn shared_session_view_requires_matching_user_and_sequence() {
        let cache = DashboardSnapshotCache::new();
        let mut view = session_view("s-1", "chat");
        view.updated_seq = 5;
        cache.put_session_view("u1", &view);
        assert_eq!(
            cache.session_view("u1", "s-1", 5).map(|v| v.updated_seq),
            Some(5)
        );
        assert!(cache.session_view("u1", "s-1", 6).is_none());
        assert!(cache.session_view("u2", "s-1", 1).is_none());
    }

    #[test]
    fn delta_rejects_more_than_sixty_four_sessions() {
        let sessions: Vec<SessionView> = (0..65)
            .map(|index| session_view(&format!("s-{index}"), "chat"))
            .collect();
        assert!(delta_from_sessions(&sessions, 1024 * 1024).is_none());
    }
}
