//! Embedded SQLite state store (WAL + schema version + transactions).
//!
//! This is the single writable store for sync checkpoints, key/value state,
//! credentials and the bounded outbox.

use crate::error::ConnectorError;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

pub const SCHEMA_VERSION: i64 = 2;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS accounts (
    user_id TEXT PRIMARY KEY,
    api_base_url TEXT NOT NULL,
    access_token TEXT NOT NULL,
    expires_at REAL,
    profile_json TEXT
);

CREATE TABLE IF NOT EXISTS bindings (
    account_key TEXT PRIMARY KEY,
    installation_id TEXT,
    connector_id TEXT,
    connector_token TEXT,
    name TEXT,
    api_base_url TEXT,
    user_id TEXT
);

CREATE TABLE IF NOT EXISTS connector_config (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    server_url TEXT NOT NULL,
    connector_id TEXT NOT NULL,
    connector_token TEXT NOT NULL,
    config_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS kv (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sync_checkpoints (
    runtime TEXT NOT NULL,
    connector_id TEXT NOT NULL,
    external_session_id TEXT NOT NULL,
    fingerprint_json TEXT,
    cursor_json TEXT,
    metadata_json TEXT,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (runtime, connector_id, external_session_id)
);

CREATE TABLE IF NOT EXISTS sync_queue (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    idempotency_key TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    payload_bytes INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending',
    attempts INTEGER NOT NULL DEFAULT 0,
    available_at INTEGER NOT NULL DEFAULT 0,
    leased_until INTEGER,
    last_error TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS sync_queue_pending_idx
    ON sync_queue (state, available_at, seq);

CREATE TABLE IF NOT EXISTS usage_files (
    source TEXT PRIMARY KEY,
    scanned TEXT,
    acknowledged TEXT
);

CREATE TABLE IF NOT EXISTS usage_records (
    tool TEXT NOT NULL,
    id TEXT NOT NULL,
    payload TEXT,
    acknowledged_at INTEGER,
    PRIMARY KEY (tool, id)
);
CREATE INDEX IF NOT EXISTS pending_usage_records
    ON usage_records (tool, id) WHERE payload IS NOT NULL;
"#;

pub struct StateStore {
    connection: Mutex<Connection>,
    path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct Checkpoint {
    pub runtime: String,
    pub connector_id: String,
    pub external_session_id: String,
    pub fingerprint: Option<Value>,
    pub cursor: Option<Value>,
    pub metadata: Option<Value>,
    pub updated_at: String,
}

impl StateStore {
    pub fn open(path: &Path) -> Result<Self, ConnectorError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .mode(0o600)
                .open(path);
        }
        let connection = Connection::open(path)?;
        let store = Self {
            connection: Mutex::new(connection),
            path: path.to_path_buf(),
        };
        store.initialize()?;
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self, ConnectorError> {
        let connection = Connection::open_in_memory()?;
        let store = Self {
            connection: Mutex::new(connection),
            path: PathBuf::from(":memory:"),
        };
        store.initialize()?;
        Ok(store)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn initialize(&self) -> Result<(), ConnectorError> {
        let connection = self.lock();
        connection.busy_timeout(Duration::from_secs(10))?;
        if !self.path.as_os_str().is_empty() && self.path != Path::new(":memory:") {
            let _: String =
                connection.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        }
        connection.pragma_update(None, "foreign_keys", "ON")?;
        let existing: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if existing > SCHEMA_VERSION {
            return Err(ConnectorError::Invalid(format!(
                "state database schema {existing} is newer than supported {SCHEMA_VERSION}"
            )));
        }
        connection.execute_batch(SCHEMA)?;
        let has_acknowledged_at = {
            let mut statement = connection.prepare("PRAGMA table_info(usage_records)")?;
            let columns = statement.query_map([], |row| row.get::<_, String>(1))?;
            let mut found = false;
            for column in columns {
                if column? == "acknowledged_at" {
                    found = true;
                    break;
                }
            }
            found
        };
        if !has_acknowledged_at {
            connection.execute(
                "ALTER TABLE usage_records ADD COLUMN acknowledged_at INTEGER",
                [],
            )?;
        }
        connection.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        Ok(())
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn transaction<T>(
        &self,
        operation: impl FnOnce(&Transaction<'_>) -> Result<T, ConnectorError>,
    ) -> Result<T, ConnectorError> {
        let mut connection = self.lock();
        let transaction = connection.transaction()?;
        let value = operation(&transaction)?;
        transaction.commit()?;
        Ok(value)
    }

    pub fn meta_get(&self, key: &str) -> Result<Option<String>, ConnectorError> {
        let connection = self.lock();
        Ok(connection
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn meta_set(&self, key: &str, value: &str) -> Result<(), ConnectorError> {
        let connection = self.lock();
        connection.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2) \
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn kv_get(&self, key: &str) -> Result<Option<Value>, ConnectorError> {
        let connection = self.lock();
        let raw: Option<String> = connection
            .query_row(
                "SELECT value_json FROM kv WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(text) => Ok(Some(serde_json::from_str(&text)?)),
            None => Ok(None),
        }
    }

    pub fn kv_set(&self, key: &str, value: &Value) -> Result<(), ConnectorError> {
        let encoded = serde_json::to_string(value)?;
        let connection = self.lock();
        connection.execute(
            "INSERT INTO kv (key, value_json, updated_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json, \
             updated_at = excluded.updated_at",
            params![key, encoded, crate::time::utc_now()],
        )?;
        Ok(())
    }

    pub fn kv_list(&self) -> Result<Vec<(String, Value)>, ConnectorError> {
        let connection = self.lock();
        let mut statement = connection.prepare("SELECT key, value_json FROM kv ORDER BY key")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (key, text) = row?;
            out.push((key, serde_json::from_str(&text)?));
        }
        Ok(out)
    }

    pub fn get_checkpoint(
        &self,
        runtime: &str,
        connector_id: &str,
        external_session_id: &str,
    ) -> Result<Option<Checkpoint>, ConnectorError> {
        let connection = self.lock();
        let row = connection
            .query_row(
                "SELECT fingerprint_json, cursor_json, metadata_json, updated_at \
                 FROM sync_checkpoints WHERE runtime = ?1 AND connector_id = ?2 \
                 AND external_session_id = ?3",
                params![runtime, connector_id, external_session_id],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        match row {
            None => Ok(None),
            Some((fingerprint, cursor, metadata, updated_at)) => Ok(Some(Checkpoint {
                runtime: runtime.to_string(),
                connector_id: connector_id.to_string(),
                external_session_id: external_session_id.to_string(),
                fingerprint: parse_optional(fingerprint)?,
                cursor: parse_optional(cursor)?,
                metadata: parse_optional(metadata)?,
                updated_at,
            })),
        }
    }

    pub fn set_checkpoint(&self, checkpoint: &Checkpoint) -> Result<(), ConnectorError> {
        let encoded_fingerprint = encode_optional(checkpoint.fingerprint.as_ref())?;
        let encoded_cursor = encode_optional(checkpoint.cursor.as_ref())?;
        let encoded_metadata = encode_optional(checkpoint.metadata.as_ref())?;
        let connection = self.lock();
        connection.execute(
            "INSERT INTO sync_checkpoints \
             (runtime, connector_id, external_session_id, fingerprint_json, cursor_json, metadata_json, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
             ON CONFLICT (runtime, connector_id, external_session_id) DO UPDATE SET \
             fingerprint_json = excluded.fingerprint_json, cursor_json = excluded.cursor_json, \
             metadata_json = excluded.metadata_json, updated_at = excluded.updated_at",
            params![
                checkpoint.runtime,
                checkpoint.connector_id,
                checkpoint.external_session_id,
                encoded_fingerprint,
                encoded_cursor,
                encoded_metadata,
                checkpoint.updated_at
            ],
        )?;
        Ok(())
    }

    pub fn delete_checkpoint(
        &self,
        runtime: &str,
        connector_id: &str,
        external_session_id: &str,
    ) -> Result<(), ConnectorError> {
        let connection = self.lock();
        connection.execute(
            "DELETE FROM sync_checkpoints WHERE runtime = ?1 AND connector_id = ?2 \
             AND external_session_id = ?3",
            params![runtime, connector_id, external_session_id],
        )?;
        Ok(())
    }

    pub fn delete_runtime_checkpoints(
        &self,
        runtime: &str,
        connector_id: &str,
    ) -> Result<(), ConnectorError> {
        let connection = self.lock();
        connection.execute(
            "DELETE FROM sync_checkpoints WHERE runtime = ?1 AND connector_id = ?2",
            params![runtime, connector_id],
        )?;
        Ok(())
    }

    pub fn checkpoint_count(&self) -> Result<i64, ConnectorError> {
        let connection = self.lock();
        Ok(
            connection.query_row("SELECT count(*) FROM sync_checkpoints", [], |row| {
                row.get(0)
            })?,
        )
    }

    pub fn connector_config_row(
        &self,
    ) -> Result<Option<crate::config::ConnectorConfig>, ConnectorError> {
        let connection = self.lock();
        let raw: Option<String> = connection
            .query_row(
                "SELECT config_json FROM connector_config WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        match raw {
            Some(text) => Ok(Some(serde_json::from_str(&text)?)),
            None => Ok(None),
        }
    }
}

fn encode_optional(value: Option<&Value>) -> Result<Option<String>, ConnectorError> {
    value
        .map(serde_json::to_string)
        .transpose()
        .map_err(Into::into)
}

fn parse_optional(value: Option<String>) -> Result<Option<Value>, ConnectorError> {
    value
        .map(|text| serde_json::from_str(&text).map_err(ConnectorError::from))
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn checkpoints_round_trip_atomically() {
        let store = StateStore::open_in_memory().unwrap();
        let checkpoint = Checkpoint {
            runtime: "codex".into(),
            connector_id: "conn_1".into(),
            external_session_id: "ext_1".into(),
            fingerprint: Some(json!({"size": 12})),
            cursor: Some(json!({"seq": 4})),
            metadata: None,
            updated_at: "2026-01-01T00:00:00Z".into(),
        };
        store.set_checkpoint(&checkpoint).unwrap();
        let loaded = store
            .get_checkpoint("codex", "conn_1", "ext_1")
            .unwrap()
            .expect("checkpoint");
        assert_eq!(loaded.cursor, Some(json!({"seq": 4})));
        assert_eq!(loaded.fingerprint, Some(json!({"size": 12})));
        assert!(loaded.metadata.is_none());
    }

    #[test]
    fn failed_transaction_rolls_back() {
        let store = StateStore::open_in_memory().unwrap();
        let result: Result<(), ConnectorError> = store.transaction(|tx| {
            tx.execute(
                "INSERT INTO kv (key, value_json, updated_at) VALUES ('a', '1', 'now')",
                [],
            )?;
            Err(ConnectorError::Invalid("abort".into()))
        });
        assert!(result.is_err());
        assert!(store.kv_get("a").unwrap().is_none());
    }

    fn table_columns(connection: &Connection, table: &str) -> Vec<String> {
        let mut statement = connection
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn migrates_v1_usage_records_and_adds_acknowledged_at() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.sqlite");
        {
            let connection = Connection::open(&path).unwrap();
            connection
                .execute_batch(
                    "CREATE TABLE usage_records (\
                         tool TEXT NOT NULL,\
                         id TEXT NOT NULL,\
                         payload TEXT,\
                         PRIMARY KEY (tool, id)\
                     );\
                     INSERT INTO usage_records (tool, id, payload) \
                         VALUES ('dsh', 'done', NULL);\
                     INSERT INTO usage_records (tool, id, payload) \
                         VALUES ('dsh', 'pending', '{\"id\":\"pending\"}');\
                     PRAGMA user_version = 1;",
                )
                .unwrap();
        }

        let store = StateStore::open(&path).unwrap();
        let connection = store.lock();
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert!(table_columns(&connection, "usage_records")
            .iter()
            .any(|name| name == "acknowledged_at"));
        let rows: Vec<(String, String, Option<String>, Option<i64>)> = connection
            .prepare("SELECT tool, id, payload, acknowledged_at FROM usage_records ORDER BY id")
            .unwrap()
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, "dsh");
        assert_eq!(rows[0].1, "done");
        assert!(rows[0].2.is_none());
        assert!(rows[0].3.is_none());
        assert_eq!(rows[1].0, "dsh");
        assert_eq!(rows[1].1, "pending");
        assert_eq!(rows[1].2.as_deref(), Some("{\"id\":\"pending\"}"));
        assert!(rows[1].3.is_none());
    }

    #[test]
    fn open_in_memory_creates_acknowledged_at_column() {
        let store = StateStore::open_in_memory().unwrap();
        let connection = store.lock();
        assert!(table_columns(&connection, "usage_records")
            .iter()
            .any(|name| name == "acknowledged_at"));
    }
}
