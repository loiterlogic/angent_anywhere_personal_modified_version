//! Environment-driven configuration, matching the Python server's variable names.

use std::env;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub database_url: String,
    pub host: String,
    pub port: u16,
    pub secret: String,
    pub password_iterations: u32,
    pub max_db_connections: u32,
    pub max_dashboard_delta_bytes: usize,
    pub max_ws_message_bytes: usize,
    pub heartbeat_timeout: Duration,
    pub files_local_root: PathBuf,
}

impl ServerConfig {
    pub fn from_env() -> Result<Self, String> {
        let database_url = env::var("AGENT_SERVER_DB_URL")
            .map_err(|_| "AGENT_SERVER_DB_URL is required".to_string())?;
        Self::from_parts(database_url, &EnvSource::process())
    }

    pub fn from_parts(
        database_url: String,
        env_source: &impl ConfigSource,
    ) -> Result<Self, String> {
        let normalized = normalize_database_url(&database_url);
        if !normalized.starts_with("postgres://") && !normalized.starts_with("postgresql://") {
            return Err(format!("unsupported database URL scheme: {}", database_url));
        }
        let host = env_source
            .get("AGENT_SERVER_HOST")
            .unwrap_or_else(|| "127.0.0.1".to_string());
        let port = parse_u16("AGENT_SERVER_PORT", 8000, env_source)?;
        let secret = env_source
            .get("AGENT_SERVER_SECRET")
            .unwrap_or_else(|| "agent-server-dev-secret".to_string());
        let password_iterations =
            parse_u32("AGENT_SERVER_PASSWORD_ITERATIONS", 120_000, env_source)?;
        let max_db_connections = parse_u32("AGENT_SERVER_DB_POOL_SIZE", 10, env_source)?;
        let max_dashboard_delta_bytes =
            parse_usize("AA_DASHBOARD_MAX_DELTA_BYTES", 256 * 1024, env_source)?;
        let max_ws_message_bytes = parse_usize("AA_WS_MAX_MESSAGE_BYTES", 512 * 1024, env_source)?;
        let heartbeat_timeout = Duration::from_secs(parse_u64(
            "AA_CONNECTOR_HEARTBEAT_TIMEOUT_SECONDS",
            90,
            env_source,
        )?);
        let backend = env_source
            .get("AGENT_SERVER_FILES_BACKEND")
            .unwrap_or_else(|| "local".to_string())
            .to_lowercase();
        if backend != "local" {
            return Err(format!(
                "AGENT_SERVER_FILES_BACKEND={backend} is not supported by aa-server (only local)"
            ));
        }
        let files_local_root = env_source
            .get("AGENT_SERVER_FILES_LOCAL_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| default_files_root(&normalized));
        Ok(Self {
            database_url: normalized,
            host,
            port,
            secret,
            password_iterations,
            max_db_connections,
            max_dashboard_delta_bytes,
            max_ws_message_bytes,
            heartbeat_timeout,
            files_local_root,
        })
    }
}

pub trait ConfigSource {
    fn get(&self, name: &str) -> Option<String>;
}

pub struct EnvSource;

impl EnvSource {
    pub fn process() -> Self {
        EnvSource
    }
}

impl ConfigSource for EnvSource {
    fn get(&self, name: &str) -> Option<String> {
        env::var(name).ok().filter(|value| !value.is_empty())
    }
}

impl ConfigSource for std::collections::HashMap<String, String> {
    fn get(&self, name: &str) -> Option<String> {
        std::collections::HashMap::get(self, name)
            .cloned()
            .filter(|value| !value.is_empty())
    }
}

/// Mirrors Python `_default_files_root`: `agent-server-<db name>.files` in cwd.
pub fn default_files_root(database_url: &str) -> PathBuf {
    let path_part = database_url
        .rsplit('/')
        .next()
        .unwrap_or("db")
        .split('?')
        .next()
        .unwrap_or("db");
    let name = if path_part.is_empty() {
        "db"
    } else {
        path_part
    };
    PathBuf::from(format!("agent-server-{name}.files"))
}

pub fn normalize_database_url(url: &str) -> String {
    url.replace("postgresql+asyncpg://", "postgresql://")
        .replace("postgresql+psycopg://", "postgresql://")
}

fn parse_u16(name: &str, default: u16, source: &impl ConfigSource) -> Result<u16, String> {
    match source.get(name) {
        None => Ok(default),
        Some(raw) => raw
            .parse::<u16>()
            .map_err(|_| format!("{name} must be a valid port number")),
    }
}

fn parse_u32(name: &str, default: u32, source: &impl ConfigSource) -> Result<u32, String> {
    match source.get(name) {
        None => Ok(default),
        Some(raw) => raw
            .parse::<u32>()
            .map_err(|_| format!("{name} must be a non-negative integer")),
    }
}

fn parse_u64(name: &str, default: u64, source: &impl ConfigSource) -> Result<u64, String> {
    match source.get(name) {
        None => Ok(default),
        Some(raw) => raw
            .parse::<u64>()
            .map_err(|_| format!("{name} must be a non-negative integer")),
    }
}

fn parse_usize(name: &str, default: usize, source: &impl ConfigSource) -> Result<usize, String> {
    match source.get(name) {
        None => Ok(default),
        Some(raw) => raw
            .parse::<usize>()
            .map_err(|_| format!("{name} must be a non-negative integer")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn normalizes_asyncpg_urls() {
        assert_eq!(
            normalize_database_url("postgresql+asyncpg://u:p@h:5432/db"),
            "postgresql://u:p@h:5432/db"
        );
    }

    #[test]
    fn reads_defaults_and_overrides() {
        let mut env = HashMap::new();
        env.insert("AGENT_SERVER_SECRET".to_string(), "s".to_string());
        let config =
            ServerConfig::from_parts("postgresql://u:p@h/db".to_string(), &env).expect("config");
        assert_eq!(config.host, "127.0.0.1");
        assert_eq!(config.port, 8000);
        assert_eq!(config.secret, "s");
        assert_eq!(config.max_db_connections, 10);
    }

    #[test]
    fn rejects_non_postgres_urls() {
        let env = HashMap::new();
        assert!(ServerConfig::from_parts("sqlite://x".to_string(), &env).is_err());
    }
}
