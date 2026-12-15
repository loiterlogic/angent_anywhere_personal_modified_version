//! One-time, transactional import of the legacy JSON credential/state files.
//!
//! Sources (read-only; never deleted):
//! - plugin state root: `settings.json`, `account.json`, `bindings/*.json`,
//!   `connector/connector.json`
//! - connector data dir: `connector-state.json`, `connector-kv.json`
//!
//! Every source is copied to a timestamped backup directory before the single
//! SQLite transaction commits. Validation happens before any write, so a
//! malformed file leaves both the database and the old files untouched.

use crate::config::ConnectorConfig;
use crate::error::ConnectorError;
use crate::state::{Checkpoint, StateStore};
use rusqlite::params;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const MIGRATION_VERSION: &str = "1";

#[derive(Debug, Clone)]
pub struct LegacySources {
    pub plugin_root: PathBuf,
    pub connector_dir: PathBuf,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MigrationReport {
    pub applied: bool,
    pub backup_dir: Option<PathBuf>,
    pub settings: usize,
    pub accounts: usize,
    pub bindings: usize,
    pub checkpoints: usize,
    pub kv: usize,
    pub connector_config: bool,
    pub note: String,
}

#[derive(Debug, Default)]
struct ParsedLegacy {
    settings: BTreeMap<String, Value>,
    accounts: Vec<Value>,
    bindings: Vec<(String, Value)>,
    connector_config: Option<ConnectorConfig>,
    checkpoints: Vec<Checkpoint>,
    kv: Vec<(String, Value)>,
    source_files: Vec<(PathBuf, PathBuf, String)>,
}

pub fn migrate_legacy(
    state: &StateStore,
    sources: &LegacySources,
    backup_root: &Path,
) -> Result<MigrationReport, ConnectorError> {
    if state.meta_get("legacy_migration_version")?.as_deref() == Some(MIGRATION_VERSION) {
        return Ok(MigrationReport {
            applied: false,
            note: "legacy state was already migrated".to_string(),
            ..Default::default()
        });
    }

    let parsed = parse_sources(sources)?;
    if parsed.source_files.is_empty() {
        return Ok(MigrationReport {
            applied: false,
            note: "no legacy files found".to_string(),
            ..Default::default()
        });
    }

    let backup_dir = create_backup(&parsed.source_files, backup_root)?;
    let report = MigrationReport {
        applied: true,
        backup_dir: Some(backup_dir.clone()),
        settings: parsed.settings.len(),
        accounts: parsed.accounts.len(),
        bindings: parsed.bindings.len(),
        checkpoints: parsed.checkpoints.len(),
        kv: parsed.kv.len(),
        connector_config: parsed.connector_config.is_some(),
        note: String::new(),
    };

    let migrated_at = crate::time::utc_now();
    state.transaction(|tx| {
        for (key, value) in &parsed.settings {
            tx.execute(
                "INSERT INTO settings (key, value_json, updated_at) VALUES (?1, ?2, ?3) \
                 ON CONFLICT (key) DO NOTHING",
                params![key, serde_json::to_string(value)?, migrated_at],
            )?;
        }
        for account in &parsed.accounts {
            let user_id = account
                .get("userId")
                .and_then(Value::as_str)
                .ok_or_else(|| ConnectorError::Invalid("account.json is missing userId".into()))?;
            let api_base_url = account
                .get("apiBaseUrl")
                .and_then(Value::as_str)
                .ok_or_else(|| ConnectorError::Invalid("account.json is missing apiBaseUrl".into()))?;
            let access_token = account
                .get("accessToken")
                .and_then(Value::as_str)
                .ok_or_else(|| ConnectorError::Invalid("account.json is missing accessToken".into()))?;
            let expires_at = account.get("expiresAt").and_then(Value::as_f64);
            tx.execute(
                "INSERT INTO accounts (user_id, api_base_url, access_token, expires_at, profile_json) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT (user_id) DO NOTHING",
                params![
                    user_id,
                    api_base_url,
                    access_token,
                    expires_at,
                    serde_json::to_string(account)?
                ],
            )?;
        }
        for (account_key, binding) in &parsed.bindings {
            tx.execute(
                "INSERT INTO bindings \
                 (account_key, installation_id, connector_id, connector_token, name, api_base_url, user_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
                 ON CONFLICT (account_key) DO NOTHING",
                params![
                    account_key,
                    binding.get("installationId").and_then(Value::as_str),
                    binding.get("connectorId").and_then(Value::as_str),
                    binding.get("connectorToken").and_then(Value::as_str),
                    binding.get("name").and_then(Value::as_str),
                    binding.get("apiBaseUrl").and_then(Value::as_str),
                    binding.get("userId").and_then(Value::as_str),
                ],
            )?;
        }
        if let Some(config) = &parsed.connector_config {
            tx.execute(
                "INSERT INTO connector_config \
                 (id, server_url, connector_id, connector_token, config_json, updated_at) \
                 VALUES (1, ?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT (id) DO NOTHING",
                params![
                    config.server_url,
                    config.connector_id,
                    config.connector_token,
                    serde_json::to_string(config)?,
                    migrated_at
                ],
            )?;
        }
        for checkpoint in &parsed.checkpoints {
            tx.execute(
                "INSERT INTO sync_checkpoints \
                 (runtime, connector_id, external_session_id, fingerprint_json, cursor_json, metadata_json, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
                 ON CONFLICT (runtime, connector_id, external_session_id) DO NOTHING",
                params![
                    checkpoint.runtime,
                    checkpoint.connector_id,
                    checkpoint.external_session_id,
                    checkpoint.fingerprint.as_ref().map(serde_json::to_string).transpose()?,
                    checkpoint.cursor.as_ref().map(serde_json::to_string).transpose()?,
                    checkpoint.metadata.as_ref().map(serde_json::to_string).transpose()?,
                    checkpoint.updated_at,
                ],
            )?;
        }
        for (key, value) in &parsed.kv {
            tx.execute(
                "INSERT INTO kv (key, value_json, updated_at) VALUES (?1, ?2, ?3) \
                 ON CONFLICT (key) DO NOTHING",
                params![key, serde_json::to_string(value)?, migrated_at],
            )?;
        }
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('legacy_migration_version', ?1) \
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![MIGRATION_VERSION],
        )?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('legacy_migration_at', ?1) \
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![migrated_at],
        )?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('legacy_migration_backup', ?1) \
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![backup_dir.to_string_lossy()],
        )?;
        Ok(())
    })?;
    Ok(report)
}

fn parse_sources(sources: &LegacySources) -> Result<ParsedLegacy, ConnectorError> {
    let mut parsed = ParsedLegacy::default();

    let settings_path = sources.plugin_root.join("settings.json");
    if let Some(value) = read_optional_json(&settings_path)? {
        let object = value
            .as_object()
            .ok_or_else(|| ConnectorError::Invalid("settings.json must be an object".into()))?;
        for (key, value) in object {
            parsed.settings.insert(key.clone(), value.clone());
        }
        parsed.source_files.push((
            settings_path,
            PathBuf::from("plugin/settings.json"),
            "plugin".into(),
        ));
    }

    let account_path = sources.plugin_root.join("account.json");
    if let Some(value) = read_optional_json(&account_path)? {
        if !value.is_object() {
            return Err(ConnectorError::Invalid(
                "account.json must be an object".into(),
            ));
        }
        validate_account(&value)?;
        parsed.accounts.push(value);
        parsed.source_files.push((
            account_path,
            PathBuf::from("plugin/account.json"),
            "plugin".into(),
        ));
    }

    let bindings_dir = sources.plugin_root.join("bindings");
    if bindings_dir.is_dir() {
        let mut entries: Vec<PathBuf> = fs::read_dir(&bindings_dir)?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("json"))
            .collect();
        entries.sort();
        for path in entries {
            let value = read_optional_json(&path)?.ok_or_else(|| {
                ConnectorError::Invalid("binding disappeared while reading".into())
            })?;
            if !value.is_object() {
                return Err(ConnectorError::Invalid(format!(
                    "binding {} must be an object",
                    path.display()
                )));
            }
            let key = path
                .file_stem()
                .and_then(|value| value.to_str())
                .ok_or_else(|| ConnectorError::Invalid("binding filename is invalid".into()))?
                .to_string();
            parsed.bindings.push((key, value));
            parsed.source_files.push((
                path.clone(),
                Path::new("plugin/bindings").join(path.file_name().unwrap_or_default()),
                "plugin".into(),
            ));
        }
    }

    let connector_config_path = sources.plugin_root.join("connector").join("connector.json");
    if let Some(value) = read_optional_json(&connector_config_path)? {
        let config = ConnectorConfig::from_value(&value)?;
        parsed.connector_config = Some(config);
        parsed.source_files.push((
            connector_config_path,
            PathBuf::from("plugin/connector/connector.json"),
            "plugin".into(),
        ));
    }

    let state_path = sources.connector_dir.join("connector-state.json");
    if let Some(value) = read_optional_json(&state_path)? {
        parse_sync_state(&value, &mut parsed)?;
        parsed.source_files.push((
            state_path,
            PathBuf::from("connector/connector-state.json"),
            "connector".into(),
        ));
    }

    let kv_path = sources.connector_dir.join("connector-kv.json");
    if let Some(value) = read_optional_json(&kv_path)? {
        let object = value
            .as_object()
            .ok_or_else(|| ConnectorError::Invalid("connector-kv.json must be an object".into()))?;
        if object.get("version").and_then(Value::as_i64) != Some(1) {
            return Err(ConnectorError::Invalid(
                "unsupported connector-kv.json version".into(),
            ));
        }
        let values = object
            .get("values")
            .and_then(Value::as_object)
            .ok_or_else(|| {
                ConnectorError::Invalid("connector-kv.json values must be an object".into())
            })?;
        for (key, value) in values {
            parsed.kv.push((key.clone(), value.clone()));
        }
        parsed.source_files.push((
            kv_path,
            PathBuf::from("connector/connector-kv.json"),
            "connector".into(),
        ));
    }

    Ok(parsed)
}

fn validate_account(value: &Value) -> Result<(), ConnectorError> {
    for key in ["userId", "apiBaseUrl", "accessToken"] {
        if value.get(key).and_then(Value::as_str).is_none() {
            return Err(ConnectorError::Invalid(format!(
                "account.json is missing {key}"
            )));
        }
    }
    Ok(())
}

fn parse_sync_state(value: &Value, parsed: &mut ParsedLegacy) -> Result<(), ConnectorError> {
    let states = value
        .get("states")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            ConnectorError::Invalid("connector-state.json states must be an object".into())
        })?;
    for (runtime, connectors) in states {
        let Some(connectors) = connectors.as_object() else {
            return Err(ConnectorError::Invalid(
                "connector-state.json runtime entries must be objects".into(),
            ));
        };
        for (connector_id, sessions) in connectors {
            let Some(sessions) = sessions.as_object() else {
                return Err(ConnectorError::Invalid(
                    "connector-state.json connector entries must be objects".into(),
                ));
            };
            for (external_session_id, entry) in sessions {
                let Some(entry) = entry.as_object() else {
                    return Err(ConnectorError::Invalid(
                        "connector-state.json session entries must be objects".into(),
                    ));
                };
                parsed.checkpoints.push(Checkpoint {
                    runtime: runtime.clone(),
                    connector_id: connector_id.clone(),
                    external_session_id: external_session_id.clone(),
                    fingerprint: entry.get("fingerprint").filter(|v| !v.is_null()).cloned(),
                    cursor: entry.get("cursor").filter(|v| !v.is_null()).cloned(),
                    metadata: entry.get("metadata").filter(|v| !v.is_null()).cloned(),
                    updated_at: entry
                        .get("updatedAt")
                        .and_then(Value::as_str)
                        .unwrap_or("1970-01-01T00:00:00Z")
                        .to_string(),
                });
            }
        }
    }
    Ok(())
}

fn read_optional_json(path: &Path) -> Result<Option<Value>, ConnectorError> {
    if !path.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(path)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let value: Value = serde_json::from_str(text).map_err(|error| {
        ConnectorError::Invalid(format!("{} is not valid JSON: {error}", path.display()))
    })?;
    Ok(Some(value))
}

fn create_backup(
    files: &[(PathBuf, PathBuf, String)],
    backup_root: &Path,
) -> Result<PathBuf, ConnectorError> {
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%S%.3fZ").to_string();
    let mut target = backup_root.join(format!("v3-migration-{stamp}"));
    let mut suffix = 1;
    while target.exists() {
        target = backup_root.join(format!("v3-migration-{stamp}-{suffix}"));
        suffix += 1;
    }
    for (source, relative, _label) in files {
        let destination = target.join(relative);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(source, &destination)?;
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    fn write(path: &Path, value: &Value) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, serde_json::to_string_pretty(value).unwrap()).unwrap();
    }

    fn fixture(root: &Path) -> LegacySources {
        let plugin = root.join("plugin");
        let connector = root.join("connector-data");
        write(
            &plugin.join("settings.json"),
            &json!({"apiBaseUrl": "https://example.test"}),
        );
        write(
            &plugin.join("account.json"),
            &json!({
                "userId": "user-1",
                "apiBaseUrl": "https://example.test",
                "accessToken": "jwt",
                "expiresAt": 1_900_000_000_000i64,
                "displayName": "Test"
            }),
        );
        write(
            &plugin.join("bindings").join("abc123.json"),
            &json!({
                "installationId": "install-1",
                "connectorId": "conn_1",
                "connectorToken": "secret-token",
                "name": "laptop"
            }),
        );
        write(
            &plugin.join("connector").join("connector.json"),
            &json!({
                "serverUrl": "https://example.test",
                "connectorId": "conn_1",
                "connectorToken": "secret-token"
            }),
        );
        write(
            &connector.join("connector-state.json"),
            &json!({
                "version": 1,
                "states": {
                    "codex": {
                        "conn_1": {
                            "ext_1": {
                                "fingerprint": {"size": 5},
                                "cursor": {"seq": 2},
                                "metadata": null,
                                "updatedAt": "2026-01-01T00:00:00Z"
                            }
                        }
                    }
                }
            }),
        );
        write(
            &connector.join("connector-kv.json"),
            &json!({"version": 1, "values": {"theme": {"dark": true}}}),
        );
        LegacySources {
            plugin_root: plugin,
            connector_dir: connector,
        }
    }

    #[test]
    fn imports_all_legacy_files_and_keeps_backups() {
        let dir = tempdir().unwrap();
        let sources = fixture(dir.path());
        let store = StateStore::open_in_memory().unwrap();
        let report = migrate_legacy(&store, &sources, &dir.path().join("backup")).unwrap();
        assert!(report.applied);
        assert_eq!(report.settings, 1);
        assert_eq!(report.accounts, 1);
        assert_eq!(report.bindings, 1);
        assert_eq!(report.checkpoints, 1);
        assert_eq!(report.kv, 1);
        assert!(report.connector_config);
        let backup = report.backup_dir.unwrap();
        assert!(backup.join("plugin/settings.json").is_file());
        assert!(backup.join("connector/connector-state.json").is_file());
        assert_eq!(store.kv_get("theme").unwrap(), Some(json!({"dark": true})));
        let checkpoint = store
            .get_checkpoint("codex", "conn_1", "ext_1")
            .unwrap()
            .unwrap();
        assert_eq!(checkpoint.cursor, Some(json!({"seq": 2})));
        assert_eq!(
            store
                .meta_get("legacy_migration_version")
                .unwrap()
                .as_deref(),
            Some("1")
        );
        // Source files are preserved for rollback.
        assert!(sources.plugin_root.join("settings.json").is_file());

        let second = migrate_legacy(&store, &sources, &dir.path().join("backup")).unwrap();
        assert!(!second.applied);
    }

    #[test]
    fn malformed_files_leave_database_untouched() {
        let dir = tempdir().unwrap();
        let sources = fixture(dir.path());
        fs::write(sources.connector_dir.join("connector-kv.json"), "{not json").unwrap();
        let store = StateStore::open_in_memory().unwrap();
        let error = migrate_legacy(&store, &sources, &dir.path().join("backup")).unwrap_err();
        assert!(matches!(error, ConnectorError::Invalid(_)));
        assert!(store
            .meta_get("legacy_migration_version")
            .unwrap()
            .is_none());
        assert_eq!(store.checkpoint_count().unwrap(), 0);
        assert!(store.kv_get("theme").unwrap().is_none());
        // No backup should be created for a rejected import.
        assert!(!dir.path().join("backup").exists());
    }

    #[test]
    fn fresh_install_is_a_noop() {
        let dir = tempdir().unwrap();
        let store = StateStore::open_in_memory().unwrap();
        let report = migrate_legacy(
            &store,
            &LegacySources {
                plugin_root: dir.path().join("missing-plugin"),
                connector_dir: dir.path().join("missing-connector"),
            },
            &dir.path().join("backup"),
        )
        .unwrap();
        assert!(!report.applied);
        assert_eq!(report.note, "no legacy files found");
    }
}
