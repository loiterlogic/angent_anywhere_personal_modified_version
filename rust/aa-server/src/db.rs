//! PostgreSQL pool factory.

use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use std::time::Duration;

pub async fn connect(database_url: &str, max_connections: u32) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(max_connections.max(1))
        .acquire_timeout(Duration::from_secs(10))
        .connect(database_url)
        .await
}

#[cfg(test)]
mod tests {
    #[test]
    fn pool_config_accepts_asyncpg_style_urls_after_normalization() {
        let normalized =
            crate::config::normalize_database_url("postgresql+asyncpg://user:pw@localhost:5432/db");
        assert!(normalized.starts_with("postgresql://"));
    }
}
