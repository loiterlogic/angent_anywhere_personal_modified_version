//! Cross-connection cache for committed session timeline deltas.
//!
//! Every v3 control connection that subscribes to the same session runs
//! `list_timeline_since` + `timeline_events` for the same `(session, cursor)`
//! when a commit lands. The data is immutable per committed sequence, so one
//! connection's build is reused by others that are waking up for the same
//! hub epoch. Entries are dropped as soon as a later hub hint arrives, and a
//! timeline reset is checked by the caller before consulting the cache.

use aa_contract::TimelineItem;
use serde_json::Value;
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const CACHE_TTL: Duration = Duration::from_secs(2);
const CACHE_ENTRIES: usize = 256;

#[derive(Clone)]
struct CachedDelta {
    items: Vec<TimelineItem>,
    events: Vec<Value>,
    has_more: bool,
    epoch: u64,
    cached_at: Instant,
}

#[derive(Default)]
pub struct SessionDeltaCache {
    entries: Mutex<HashMap<(String, i64), CachedDelta>>,
}

impl SessionDeltaCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Timeline items and pre-converted events after `since` for one session.
    /// Both are reused only while the hub epoch is unchanged, so a newer
    /// commit or metadata change is never served from an older answer.
    pub async fn timeline_since(
        &self,
        pool: &PgPool,
        epoch: u64,
        session_id: &str,
        since: i64,
        limit: i64,
    ) -> Result<(Vec<TimelineItem>, Vec<Value>, bool), crate::error::ApiError> {
        let key = (session_id.to_string(), since);
        if let Some(cached) = self.fresh(&key, epoch) {
            return Ok((cached.items, cached.events, cached.has_more));
        }
        let (items, has_more) =
            crate::repo::sessions::list_timeline_since(pool, session_id, since, limit).await?;
        let events = crate::repo::events::timeline_events(session_id, &items)?;
        let entry = CachedDelta {
            items: items.clone(),
            events: events.clone(),
            has_more,
            epoch,
            cached_at: Instant::now(),
        };
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries.retain(|_, cached| cached.epoch == epoch && cached.cached_at.elapsed() < CACHE_TTL);
        if entries.len() >= CACHE_ENTRIES && !entries.contains_key(&key) {
            if let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, cached)| cached.cached_at)
                .map(|(key, _)| key.clone())
            {
                entries.remove(&oldest);
            }
        }
        entries.insert(key, entry);
        Ok((items, events, has_more))
    }

    fn fresh(&self, key: &(String, i64), epoch: u64) -> Option<CachedDelta> {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match entries.get(key) {
            Some(cached) if cached.epoch == epoch && cached.cached_at.elapsed() < CACHE_TTL => {
                Some(cached.clone())
            }
            Some(_) => {
                entries.remove(key);
                None
            }
            None => None,
        }
    }

    pub fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_same_epoch_entries_are_fresh() {
        let cache = SessionDeltaCache::new();
        let key = ("s1".to_string(), 5);
        {
            let mut entries = cache.entries.lock().unwrap();
            entries.insert(
                key.clone(),
                CachedDelta {
                    items: Vec::new(),
                    events: vec![Value::Null],
                    has_more: false,
                    epoch: 7,
                    cached_at: Instant::now(),
                },
            );
        }
        assert!(cache.fresh(&key, 7).is_some());
        assert!(cache.fresh(&key, 8).is_none());
        // A stale entry is dropped on miss.
        assert!(cache.fresh(&key, 8).is_none());
        assert!(cache.entries.lock().unwrap().is_empty());
    }
}
