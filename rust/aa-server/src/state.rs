//! Shared application state and helper constructors.

use crate::auth::AuthConfig;
use crate::config::ServerConfig;
use crate::files::FileStore;
use crate::fs_transfers::FsTransferManager;
use crate::hub::{Hub, HubEvent};
use crate::migrations::SchemaStatus;
use crate::repo::connector_rpc::ConnectorRegistry;
use crate::repo::dashboard::DashboardSnapshotCache;
use crate::setup_token::SetupToken;
use crate::tickets::TicketManager;
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// `/health/ready` schema 状态缓存有效期。
pub const READY_CACHE_TTL: Duration = Duration::from_secs(5);

/// Cached connector authentication result for a bearer token.
#[derive(Debug, Clone)]
pub struct ConnectorAuthEntry {
    pub connector_id: String,
    pub owner: String,
    pub expires_at: i64,
}

/// In-memory cache of verified connector tokens keyed by the full bearer token.
#[derive(Default)]
pub struct ConnectorAuthCache {
    entries: Mutex<HashMap<String, ConnectorAuthEntry>>,
}

impl ConnectorAuthCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Return `(connector_id, owner)` when present and not expired.
    pub fn get(&self, token: &str, now: i64) -> Option<(String, String)> {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match entries.get(token) {
            Some(entry) if entry.expires_at >= now => {
                Some((entry.connector_id.clone(), entry.owner.clone()))
            }
            Some(_) => {
                entries.remove(token);
                None
            }
            None => None,
        }
    }

    /// Insert an entry after pruning already-expired entries.
    pub fn insert(&self, token: &str, entry: ConnectorAuthEntry, now: i64) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries.retain(|_, cached| cached.expires_at >= now);
        if entry.expires_at >= now {
            entries.insert(token.to_string(), entry);
        }
    }

    /// Remove every cached token belonging to `connector_id`.
    pub fn invalidate_connector(&self, connector_id: &str) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries.retain(|_, cached| cached.connector_id != connector_id);
    }
}

/// `/health/ready` 使用的 schema 状态查询结果缓存。
#[derive(Debug, Clone)]
pub struct ReadyCacheEntry {
    pub result: Result<SchemaStatus, String>,
    pub fetched_at: Instant,
}

/// 缓存最近一次 `read_schema_status` 的结果，有效期由调用方传入的 TTL 决定。
#[derive(Default)]
pub struct ReadyCache {
    entry: Mutex<Option<ReadyCacheEntry>>,
}

impl ReadyCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// 返回未过期的缓存结果；`now - fetched_at` 达到 `ttl` 视为过期。
    pub fn get(&self, now: Instant, ttl: Duration) -> Option<Result<SchemaStatus, String>> {
        let entry = self
            .entry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entry.as_ref().and_then(|cached| {
            if now.saturating_duration_since(cached.fetched_at) < ttl {
                Some(cached.result.clone())
            } else {
                None
            }
        })
    }

    /// 写入最新结果，覆盖旧缓存。
    pub fn set(&self, result: Result<SchemaStatus, String>, fetched_at: Instant) {
        let mut entry = self
            .entry
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *entry = Some(ReadyCacheEntry { result, fetched_at });
    }
}

/// 用量报表进程内缓存，只在服务端内存里保留短期结果，避免每次切换周期都重算。
pub const USAGE_REPORT_CACHE_TTL: Duration = Duration::from_secs(60);
const USAGE_REPORT_CACHE_ENTRIES: usize = 32;

struct UsageReportCacheEntry {
    value: Arc<serde_json::Value>,
    expires_at: Instant,
}

#[derive(Default)]
pub struct UsageReportCache {
    entries: Mutex<HashMap<String, UsageReportCacheEntry>>,
}

impl UsageReportCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &str, now: Instant) -> Option<Arc<serde_json::Value>> {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match entries.get(key) {
            Some(entry) if entry.expires_at > now => Some(entry.value.clone()),
            Some(_) => {
                entries.remove(key);
                None
            }
            None => None,
        }
    }

    pub fn insert(&self, key: String, value: Arc<serde_json::Value>, now: Instant) {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries.retain(|_, entry| entry.expires_at > now);
        if entries.len() >= USAGE_REPORT_CACHE_ENTRIES && !entries.contains_key(&key) {
            if let Some(oldest) = entries
                .iter()
                .min_by_key(|(_, entry)| entry.expires_at)
                .map(|(key, _)| key.clone())
            {
                entries.remove(&oldest);
            }
        }
        entries.insert(
            key,
            UsageReportCacheEntry {
                value,
                expires_at: now + USAGE_REPORT_CACHE_TTL,
            },
        );
    }

    pub fn invalidate_user(&self, user_id: &str) {
        let prefix = format!("{user_id}\u{1f}");
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries.retain(|key, _| !key.starts_with(&prefix));
    }
}

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: Arc<ServerConfig>,
    pub auth: Arc<AuthConfig>,
    pub hub: Arc<Hub>,
    pub tickets: Arc<TicketManager>,
    pub connectors: Arc<ConnectorRegistry>,
    pub connector_auth_cache: Arc<ConnectorAuthCache>,
    /// `/health/ready` schema 状态缓存（5 秒）。
    pub ready_cache: Arc<ReadyCache>,
    /// 用量报表短期缓存（60 秒，所有用量写入路径立即失效）。
    pub usage_report_cache: Arc<UsageReportCache>,
    /// Dashboard first-snapshot single-flight cache shared by same-account sockets.
    pub dashboard_snapshot_cache: Arc<DashboardSnapshotCache>,
    /// Committed timeline deltas shared by connections for the same session.
    pub session_delta_cache: Arc<crate::repo::session_delta_cache::SessionDeltaCache>,
    pub setup_token: Arc<SetupToken>,
    pub version: &'static str,
    /// Process start instant, reported by `/admin/service`.
    pub started_at: chrono::DateTime<chrono::Utc>,
    /// Per-process instance identity (`AGENT_SERVER_INSTANCE_ID` or random).
    pub instance_id: Arc<String>,
    /// Local attachment blob storage (`AGENT_SERVER_FILES_LOCAL_ROOT`).
    pub files: Arc<FileStore>,
    /// Ephemeral connector-to-client file download relay.
    pub fs_transfers: Arc<FsTransferManager>,
    /// Wakes the queue dispatcher immediately after enqueue/idle events.
    pub queue_wake: Arc<Notify>,
    /// Dedicated connections for session send gates so a blocked sender never
    /// consumes a primary pool connection needed by unrelated queries.
    pub session_send_pool: sqlx::PgPool,
}

impl AppState {
    pub fn new(pool: PgPool, config: ServerConfig) -> Self {
        let auth = Arc::new(AuthConfig::new(
            config.secret.clone(),
            config.password_iterations,
        ));
        let connectors = Arc::new(ConnectorRegistry::new(config.heartbeat_timeout));
        let files = Arc::new(FileStore::new(config.files_local_root.clone()));
        let fs_transfers = Arc::new(FsTransferManager::new());
        let session_send_pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(Duration::from_secs(10))
            .connect_lazy_with((*pool.connect_options()).clone());
        Self {
            pool,
            config: Arc::new(config),
            auth,
            hub: Hub::new(4096),
            tickets: Arc::new(TicketManager::new(std::time::Duration::from_secs(60))),
            connectors,
            connector_auth_cache: Arc::new(ConnectorAuthCache::new()),
            ready_cache: Arc::new(ReadyCache::new()),
            usage_report_cache: Arc::new(UsageReportCache::new()),
            dashboard_snapshot_cache: Arc::new(DashboardSnapshotCache::new()),
            session_delta_cache: Arc::new(
                crate::repo::session_delta_cache::SessionDeltaCache::new(),
            ),
            setup_token: Arc::new(SetupToken::from_env()),
            version: env!("CARGO_PKG_VERSION"),
            started_at: chrono::Utc::now(),
            instance_id: Arc::new(instance_id_from_env()),
            files,
            fs_transfers,
            queue_wake: Arc::new(Notify::new()),
            session_send_pool,
        }
    }

    pub fn publish(&self, event: HubEvent) {
        self.hub.publish(event);
    }

    /// Ask the leader dispatcher to sweep immediately instead of waiting for
    /// the periodic tick. A stored permit makes this safe before the dispatcher
    /// task has started or while it is busy.
    pub fn wake_queue(&self) {
        self.queue_wake.notify_one();
    }
}

pub fn now() -> String {
    crate::time::utc_now()
}

fn instance_id_from_env() -> String {
    std::env::var("AGENT_SERVER_INSTANCE_ID")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| format!("srv_{}", crate::repo::accounts::random_salt()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(connector_id: &str, owner: &str, expires_at: i64) -> ConnectorAuthEntry {
        ConnectorAuthEntry {
            connector_id: connector_id.to_string(),
            owner: owner.to_string(),
            expires_at,
        }
    }

    #[test]
    fn cache_returns_hit_until_expiry() {
        let cache = ConnectorAuthCache::new();
        cache.insert("token-a", entry("conn-1", "user-1", 100), 50);
        assert_eq!(
            cache.get("token-a", 50),
            Some(("conn-1".to_string(), "user-1".to_string()))
        );
        assert_eq!(
            cache.get("token-a", 100),
            Some(("conn-1".to_string(), "user-1".to_string()))
        );
        assert_eq!(cache.get("token-a", 101), None);
        assert_eq!(cache.get("token-a", 100), None);
    }

    #[test]
    fn cache_prunes_expired_entries_on_insert() {
        let cache = ConnectorAuthCache::new();
        cache.insert("token-old", entry("conn-old", "user-1", 10), 1);
        cache.insert("token-new", entry("conn-new", "user-1", 100), 50);
        assert_eq!(cache.get("token-old", 50), None);
        assert_eq!(
            cache.get("token-new", 50),
            Some(("conn-new".to_string(), "user-1".to_string()))
        );
        let len = cache
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len();
        assert_eq!(len, 1);
    }

    #[test]
    fn cache_invalidates_all_tokens_for_connector() {
        let cache = ConnectorAuthCache::new();
        cache.insert("token-a", entry("conn-1", "user-1", 100), 1);
        cache.insert("token-b", entry("conn-1", "user-1", 100), 1);
        cache.insert("token-c", entry("conn-2", "user-2", 100), 1);
        cache.invalidate_connector("conn-1");
        assert_eq!(cache.get("token-a", 50), None);
        assert_eq!(cache.get("token-b", 50), None);
        assert_eq!(
            cache.get("token-c", 50),
            Some(("conn-2".to_string(), "user-2".to_string()))
        );
    }

    fn schema_status(version: &str, current: bool) -> SchemaStatus {
        SchemaStatus {
            alembic_revision: Some(crate::migrations::BASELINE_REVISION.to_string()),
            schema_version: version.to_string(),
            applied_v3_migrations: Vec::new(),
            current,
        }
    }

    #[test]
    fn ready_cache_hits_within_ttl() {
        let cache = ReadyCache::new();
        let fetched_at = Instant::now();
        let result = Ok(schema_status("2.64", true));
        cache.set(result.clone(), fetched_at);
        assert_eq!(cache.get(fetched_at, READY_CACHE_TTL), Some(result.clone()));
        assert_eq!(
            cache.get(fetched_at + Duration::from_secs(4), READY_CACHE_TTL),
            Some(result)
        );
    }

    #[test]
    fn ready_cache_expires_after_five_seconds() {
        let cache = ReadyCache::new();
        let fetched_at = Instant::now();
        cache.set(Ok(schema_status("2.64", true)), fetched_at);
        assert_eq!(
            cache.get(fetched_at + Duration::from_secs(5), READY_CACHE_TTL),
            None
        );
        assert_eq!(
            cache.get(fetched_at + Duration::from_secs(6), READY_CACHE_TTL),
            None
        );
    }

    #[test]
    fn ready_cache_set_overwrites_previous_entry() {
        let cache = ReadyCache::new();
        let first = Instant::now();
        cache.set(Ok(schema_status("2.64", true)), first);
        let second = first + Duration::from_secs(3);
        let refreshed = Err("database unavailable".to_string());
        cache.set(refreshed.clone(), second);
        assert_eq!(cache.get(second, READY_CACHE_TTL), Some(refreshed.clone()));
        assert_eq!(
            cache.get(second + Duration::from_secs(4), READY_CACHE_TTL),
            Some(refreshed)
        );
        assert_eq!(
            cache.get(second + Duration::from_secs(5), READY_CACHE_TTL),
            None
        );
    }
}
