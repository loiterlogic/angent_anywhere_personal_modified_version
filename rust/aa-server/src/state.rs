//! Shared application state and helper constructors.

use crate::auth::AuthConfig;
use crate::config::ServerConfig;
use crate::hub::{Hub, HubEvent};
use crate::metrics::ServerMetrics;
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
    pub version: &'static str,
}

impl AppState {
    pub fn new(pool: PgPool, config: ServerConfig) -> Self {
        let auth = Arc::new(AuthConfig::new(
            config.secret.clone(),
            config.password_iterations,
        ));
        Self {
            pool,
            config: Arc::new(config),
            auth,
            hub: Hub::new(4096),
            tickets: Arc::new(TicketManager::new(std::time::Duration::from_secs(60))),
            metrics: Arc::new(ServerMetrics::default()),
            version: env!("CARGO_PKG_VERSION"),
        }
    }

    pub fn publish(&self, event: HubEvent) {
        self.hub.publish(event);
    }
}

pub fn now() -> String {
    crate::time::utc_now()
}
