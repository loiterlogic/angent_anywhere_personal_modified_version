//! Shared application state and helper constructors.

use crate::auth::AuthConfig;
use crate::config::ServerConfig;
use crate::hub::{Hub, HubEvent};
use crate::metrics::ServerMetrics;
use crate::repo::connector_rpc::ConnectorRegistry;
use crate::setup_token::SetupToken;
use crate::tickets::TicketManager;
use sqlx::PgPool;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: Arc<ServerConfig>,
    pub auth: Arc<AuthConfig>,
    pub hub: Arc<Hub>,
    pub tickets: Arc<TicketManager>,
    pub metrics: Arc<ServerMetrics>,
    pub connectors: Arc<ConnectorRegistry>,
    pub setup_token: Arc<SetupToken>,
    pub version: &'static str,
    /// Process start instant, reported by `/admin/service`.
    pub started_at: chrono::DateTime<chrono::Utc>,
    /// Per-process instance identity (`AGENT_SERVER_INSTANCE_ID` or random).
    pub instance_id: Arc<String>,
}

impl AppState {
    pub fn new(pool: PgPool, config: ServerConfig) -> Self {
        let auth = Arc::new(AuthConfig::new(
            config.secret.clone(),
            config.password_iterations,
        ));
        let connectors = Arc::new(ConnectorRegistry::new(config.heartbeat_timeout));
        Self {
            pool,
            config: Arc::new(config),
            auth,
            hub: Hub::new(4096),
            tickets: Arc::new(TicketManager::new(std::time::Duration::from_secs(60))),
            metrics: Arc::new(ServerMetrics::default()),
            connectors,
            setup_token: Arc::new(SetupToken::from_env()),
            version: env!("CARGO_PKG_VERSION"),
            started_at: chrono::Utc::now(),
            instance_id: Arc::new(instance_id_from_env()),
        }
    }

    pub fn publish(&self, event: HubEvent) {
        self.hub.publish(event);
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
