//! Connector configuration, matching the JSON schema used by `connector.json`.

use crate::error::ConnectorError;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorConfig {
    pub server_url: String,
    pub connector_id: String,
    pub connector_token: String,
    #[serde(default = "default_heartbeat")]
    pub heartbeat_seconds: f64,
    #[serde(default = "default_reconnect")]
    pub reconnect_seconds: f64,
    #[serde(default = "default_true")]
    pub sync_existing_on_connect: bool,
    #[serde(default = "default_sync_interval")]
    pub sync_interval_seconds: f64,
    #[serde(default)]
    pub state_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    /// Managed Python worker that owns runtime adapters and local operations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<crate::worker::WorkerConfig>,
}

fn default_heartbeat() -> f64 {
    20.0
}
fn default_reconnect() -> f64 {
    3.0
}
fn default_true() -> bool {
    true
}
fn default_sync_interval() -> f64 {
    30.0
}

impl ConnectorConfig {
    pub fn from_file(path: &Path) -> Result<Self, ConnectorError> {
        let text = std::fs::read_to_string(path)?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let config: ConnectorConfig = serde_json::from_str(text)?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), ConnectorError> {
        if self.server_url.trim().is_empty() {
            return Err(ConnectorError::Invalid("serverUrl is required".to_string()));
        }
        if self.connector_id.trim().is_empty() {
            return Err(ConnectorError::Invalid(
                "connectorId is required".to_string(),
            ));
        }
        if self.connector_token.trim().is_empty() {
            return Err(ConnectorError::Invalid(
                "connectorToken is required".to_string(),
            ));
        }
        Ok(())
    }

    /// Configuration with defaults for fields omitted by older credential files.
    pub fn from_value(value: &serde_json::Value) -> Result<Self, ConnectorError> {
        let config: ConnectorConfig = serde_json::from_value(value.clone())?;
        config.validate()?;
        Ok(config)
    }

    pub fn save_to(&self, path: &Path) -> Result<(), ConnectorError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = format!("{}\n", serde_json::to_string_pretty(self)?);
        let temporary = path.with_extension(format!("tmp-{}", std::process::id()));
        std::fs::write(&temporary, text)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&temporary, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_legacy_defaults() {
        let value = serde_json::json!({
            "serverUrl": "https://example.test",
            "connectorId": "conn_1",
            "connectorToken": "tok"
        });
        let config = ConnectorConfig::from_value(&value).unwrap();
        assert_eq!(config.heartbeat_seconds, 20.0);
        assert_eq!(config.reconnect_seconds, 3.0);
        assert!(config.sync_existing_on_connect);
        assert_eq!(config.sync_interval_seconds, 30.0);
    }

    #[test]
    fn rejects_missing_credentials() {
        let value = serde_json::json!({"serverUrl": "https://example.test"});
        assert!(ConnectorConfig::from_value(&value).is_err());
    }
}
