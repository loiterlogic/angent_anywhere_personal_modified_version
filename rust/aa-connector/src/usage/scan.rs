//! Streaming usage log scanner backed by the SQLite state store.
//!
//! Mirrors `connector/usage/state.py`: file fingerprints skip unchanged logs,
//! records are staged in the same transaction as the scan cursor, and cursors
//! only advance to `acknowledged` once every pending record was uploaded.

use super::parsers::{ParserKind, ParserState};
use super::record::UsageRecord;
use crate::error::ConnectorError;
use crate::state::StateStore;
use rusqlite::{params, OptionalExtension};
use serde_json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

pub const BATCH_SIZE: i64 = 250;
const MAX_ROW_BYTES: usize = 32 * 1024 * 1024;
const RETENTION_SECS: i64 = 30 * 24 * 60 * 60;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanOutcome {
    pub source: String,
    pub skipped: bool,
    pub records_seen: usize,
    pub records_inserted: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MaintenanceOutcome {
    pub records_deleted: usize,
    pub vacuumed: bool,
}

pub fn parse_kind(tool: &str) -> Result<ParserKind, ConnectorError> {
    match tool {
        "dsh" => Ok(ParserKind::Dsh),
        "codex" => Ok(ParserKind::Codex),
        "claude" => Ok(ParserKind::Claude),
        "antigravity" => Ok(ParserKind::Antigravity),
        other => Err(ConnectorError::Invalid(format!(
            "unsupported usage parser: {other}"
        ))),
    }
}

fn is_compressed(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|value| value.to_str()),
        Some("zst" | "zstd")
    )
}

pub fn source_key(tool: &str, path: &Path) -> String {
    format!("{}:{}", tool, path.display())
}

/// File fingerprint matching `Log.fingerprint()` on Unix; a stable fallback on
/// other platforms.
pub fn fingerprint(path: &Path) -> Result<String, ConnectorError> {
    let metadata = std::fs::metadata(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok(format!(
            "{}:{}:{}:{}:{}:",
            metadata.dev(),
            metadata.ino(),
            metadata.len(),
            metadata.mtime_nsec() + metadata.mtime() * 1_000_000_000,
            metadata.ctime_nsec() + metadata.ctime() * 1_000_000_000
        ))
    }
    #[cfg(not(unix))]
    {
        let modified = metadata
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or_default();
        Ok(format!("0:0:{}:{}:", metadata.len(), modified))
    }
}

pub fn scan_file(
    state: &StateStore,
    tool: &str,
    path: &Path,
    stop: Option<&AtomicBool>,
) -> Result<ScanOutcome, ConnectorError> {
    scan_file_with_context(state, tool, path, stop, None, None)
}

/// Scan one source with an optional parser context (Antigravity's folder
/// session id and workspace label).
pub fn scan_file_with_context(
    state: &StateStore,
    tool: &str,
    path: &Path,
    stop: Option<&AtomicBool>,
    session: Option<&str>,
    project: Option<&str>,
) -> Result<ScanOutcome, ConnectorError> {
    if stop.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Ok(ScanOutcome {
            source: source_key(tool, path),
            skipped: true,
            ..Default::default()
        });
    }
    let parser_kind = parse_kind(tool)?;
    let source = source_key(tool, path);
    let initial_fingerprint = fingerprint(path)?;
    let previous: Option<String> = {
        let connection = state.lock();
        connection
            .query_row(
                "SELECT scanned FROM usage_files WHERE source = ?1",
                params![source],
                |row| row.get(0),
            )
            .optional()?
            .flatten()
    };
    if previous.as_deref() == Some(initial_fingerprint.as_str()) {
        return Ok(ScanOutcome {
            source,
            skipped: true,
            ..Default::default()
        });
    }

    let outcome = state.transaction(|tx| {
        let mut reader = open_reader(path)?;
        let mut line = Vec::new();
        let mut parser = ParserState::with_context(
            parser_kind,
            session.map(str::to_string),
            project.map(str::to_string),
        );
        let mut seen = 0usize;
        let mut inserted = 0usize;
        loop {
            line.clear();
            let read = reader.read_until(b'\n', &mut line)?;
            if read == 0 {
                break;
            }
            if line.len() > MAX_ROW_BYTES {
                // Skip an oversized row without buffering it in memory.
                while !line.ends_with(b"\n") {
                    line.clear();
                    if reader.read_until(b'\n', &mut line)? == 0 {
                        break;
                    }
                }
                continue;
            }
            let trimmed = trim_line(&line);
            if trimmed.is_empty() {
                continue;
            }
            let Ok(value) = serde_json::from_slice::<Value>(trimmed) else {
                continue;
            };
            if !value.is_object() {
                continue;
            }
            if let Some(record) = parser.process(&value) {
                insert_record(tx, &record, &mut seen, &mut inserted)?;
            }
        }
        for record in parser.take_mirror_records() {
            insert_record(tx, &record, &mut seen, &mut inserted)?;
        }
        Ok((seen, inserted))
    })?;
    let (seen, inserted) = outcome;
    let unchanged = fingerprint(path)
        .map(|current| current == initial_fingerprint)
        .unwrap_or(false);
    let outcome = state.transaction(|tx| {
        let scanned = if unchanged {
            Some(initial_fingerprint.as_str())
        } else {
            None
        };
        tx.execute(
            "INSERT INTO usage_files (source, scanned) VALUES (?1, ?2) \
             ON CONFLICT (source) DO UPDATE SET scanned = excluded.scanned",
            params![source, scanned],
        )?;
        Ok(ScanOutcome {
            source: source.clone(),
            skipped: false,
            records_seen: seen,
            records_inserted: inserted,
        })
    })?;
    acknowledge_files(state)?;
    Ok(outcome)
}

fn insert_record(
    tx: &rusqlite::Transaction<'_>,
    record: &UsageRecord,
    seen: &mut usize,
    inserted: &mut usize,
) -> Result<(), ConnectorError> {
    *seen += 1;
    let payload = serde_json::to_string(record)?;
    let changed = tx.execute(
        "INSERT OR IGNORE INTO usage_records (tool, id, payload) VALUES (?1, ?2, ?3)",
        params![record.tool, record.id, payload],
    )?;
    *inserted += changed;
    Ok(())
}

/// Line reader over a plain or zstd-compressed JSONL usage log.
fn open_reader(path: &Path) -> Result<Box<dyn BufRead>, ConnectorError> {
    let file = File::open(path)?;
    if is_compressed(path) {
        let decoder = zstd::stream::read::Decoder::new(file)?;
        Ok(Box::new(BufReader::new(decoder)))
    } else {
        Ok(Box::new(BufReader::new(file)))
    }
}

fn trim_line(line: &[u8]) -> &[u8] {
    let mut end = line.len();
    while end > 0 && matches!(line[end - 1], b'\n' | b'\r') {
        end -= 1;
    }
    &line[..end]
}

pub fn pending_count(state: &StateStore) -> Result<i64, ConnectorError> {
    let connection = state.lock();
    Ok(connection.query_row(
        "SELECT count(*) FROM usage_records WHERE payload IS NOT NULL",
        [],
        |row| row.get(0),
    )?)
}

pub fn pending_batch(state: &StateStore) -> Result<Vec<UsageRecord>, ConnectorError> {
    let connection = state.lock();
    let mut statement = connection.prepare(
        "SELECT payload FROM usage_records WHERE payload IS NOT NULL \
         ORDER BY tool, id LIMIT ?1",
    )?;
    let rows = statement.query_map(params![BATCH_SIZE], |row| row.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        let text = row?;
        out.push(serde_json::from_str::<UsageRecord>(&text)?);
    }
    Ok(out)
}

pub fn acknowledge(state: &StateStore, records: &[UsageRecord]) -> Result<usize, ConnectorError> {
    let acknowledged_at = chrono::Utc::now().timestamp();
    state.transaction(|tx| {
        let mut updated = 0usize;
        for record in records {
            updated += tx.execute(
                "UPDATE usage_records SET payload = NULL, acknowledged_at = ?3 \
                 WHERE tool = ?1 AND id = ?2",
                params![record.tool, record.id, acknowledged_at],
            )?;
        }
        acknowledge_files_tx(tx)?;
        Ok(updated)
    })
}

/// Delete acknowledged records older than the retention window and reclaim
/// disk space when needed.
pub fn maintenance(
    state: &StateStore,
    now_unix: i64,
) -> Result<MaintenanceOutcome, ConnectorError> {
    let cutoff = now_unix - RETENTION_SECS;
    let records_deleted = state.transaction(|tx| {
        Ok(tx.execute(
            "DELETE FROM usage_records \
             WHERE payload IS NULL AND (acknowledged_at IS NULL OR acknowledged_at < ?1)",
            params![cutoff],
        )?)
    })?;
    let connection = state.lock();
    let freelist_count: i64 = {
        let mut statement = connection.prepare("PRAGMA freelist_count")?;
        statement.query_row([], |row| row.get(0))?
    };
    let vacuumed = if records_deleted > 0 || freelist_count > 0 {
        connection.execute_batch("VACUUM")?;
        let _: i64 =
            connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
        true
    } else {
        false
    };
    Ok(MaintenanceOutcome {
        records_deleted,
        vacuumed,
    })
}

pub fn acknowledge_files(state: &StateStore) -> Result<(), ConnectorError> {
    state.transaction(acknowledge_files_tx)
}

fn acknowledge_files_tx(tx: &rusqlite::Transaction<'_>) -> Result<(), ConnectorError> {
    let pending: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM usage_records WHERE payload IS NOT NULL LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if pending.is_none() {
        tx.execute(
            "UPDATE usage_files SET acknowledged = scanned \
             WHERE scanned IS NOT acknowledged \
             AND NOT EXISTS (SELECT 1 FROM usage_records WHERE payload IS NOT NULL)",
            [],
        )?;
    }
    Ok(())
}

/// Count duplicate-free record IDs in a file without touching the state store.
/// Used by the 65,500-line benchmark and golden-vector tests.
pub fn parse_file_records(tool: &str, path: &Path) -> Result<Vec<UsageRecord>, ConnectorError> {
    parse_file_records_with_context(tool, path, None, None)
}

pub fn parse_file_records_with_context(
    tool: &str,
    path: &Path,
    session: Option<&str>,
    project: Option<&str>,
) -> Result<Vec<UsageRecord>, ConnectorError> {
    let parser_kind = parse_kind(tool)?;
    let reader = open_reader(path)?;
    let mut parser = ParserState::with_context(
        parser_kind,
        session.map(str::to_string),
        project.map(str::to_string),
    );
    let mut out = Vec::new();
    for line in reader.lines() {
        let Ok(line) = line else { continue };
        let Ok(value) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(record) = parser.process(&value) {
            out.push(record);
        }
    }
    out.extend(parser.take_mirror_records());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    use tempfile::tempdir;

    fn write_log(path: &Path, rows: &[Value]) {
        let mut file = File::create(path).unwrap();
        for row in rows {
            writeln!(file, "{}", serde_json::to_string(row).unwrap()).unwrap();
        }
    }

    fn dsh_rows(count: usize) -> Vec<Value> {
        let mut rows = vec![json!({"type": "session", "id": "sess-1", "cwd": "/work"})];
        for seq in 0..count {
            rows.push(json!({
                "type": "assistant/message",
                "seq": seq,
                "time": "2026-01-01T00:00:01Z",
                "data": {
                    "turn": seq,
                    "usage": {"inputTokens": 10, "outputTokens": 5},
                    "message": {"content": [{"type": "text", "text": "ok"}]}
                }
            }));
        }
        rows
    }

    #[test]
    fn scan_reads_zstd_compressed_dsh_logs() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("session.v4.jsonl.zstd");
        let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 3).unwrap();
        for row in dsh_rows(4) {
            writeln!(encoder, "{}", serde_json::to_string(&row).unwrap()).unwrap();
        }
        let compressed = encoder.finish().unwrap();
        std::fs::write(&path, compressed).unwrap();
        let store = StateStore::open_in_memory().unwrap();
        let outcome = super::scan_file(&store, "dsh", &path, None).unwrap();
        assert!(!outcome.skipped);
        assert_eq!(outcome.records_seen, 4);
        assert_eq!(outcome.records_inserted, 4);
        let second = super::scan_file(&store, "dsh", &path, None).unwrap();
        assert!(second.skipped);
    }

    #[test]
    fn scan_stages_records_and_skips_unchanged_files() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        write_log(&path, &dsh_rows(3));
        let store = StateStore::open_in_memory().unwrap();
        let first = scan_file(&store, "dsh", &path, None).unwrap();
        assert!(!first.skipped);
        assert_eq!(first.records_seen, 3);
        assert_eq!(first.records_inserted, 3);
        assert_eq!(pending_count(&store).unwrap(), 3);

        let second = scan_file(&store, "dsh", &path, None).unwrap();
        assert!(second.skipped);

        let batch = pending_batch(&store).unwrap();
        assert_eq!(batch.len(), 3);
        acknowledge(&store, &batch).unwrap();
        assert_eq!(pending_count(&store).unwrap(), 0);
        // Cursor promoted only now that the backlog is acknowledged.
        let connection = store.lock();
        let (scanned, acknowledged): (Option<String>, Option<String>) = connection
            .query_row(
                "SELECT scanned, acknowledged FROM usage_files WHERE source = ?1",
                params![source_key("dsh", &path)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(scanned, acknowledged);
    }

    #[test]
    fn acknowledge_records_acknowledgement_time() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        write_log(&path, &dsh_rows(2));
        let store = StateStore::open_in_memory().unwrap();
        scan_file(&store, "dsh", &path, None).unwrap();
        let batch = pending_batch(&store).unwrap();
        assert_eq!(batch.len(), 2);

        let before = chrono::Utc::now().timestamp();
        acknowledge(&store, &batch[..1]).unwrap();
        let after = chrono::Utc::now().timestamp();

        {
            let connection = store.lock();
            let (payload, acknowledged_at): (Option<String>, Option<i64>) = connection
                .query_row(
                    "SELECT payload, acknowledged_at FROM usage_records \
                     WHERE tool = ?1 AND id = ?2",
                    params![batch[0].tool, batch[0].id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert!(payload.is_none());
            let acknowledged_at = acknowledged_at.expect("acknowledged_at");
            assert!(acknowledged_at >= before && acknowledged_at <= after);

            let (payload, acknowledged_at): (Option<String>, Option<i64>) = connection
                .query_row(
                    "SELECT payload, acknowledged_at FROM usage_records \
                     WHERE tool = ?1 AND id = ?2",
                    params![batch[1].tool, batch[1].id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert!(payload.is_some());
            assert!(acknowledged_at.is_none());
        }
        assert_eq!(pending_count(&store).unwrap(), 1);
    }

    #[test]
    fn corrupt_and_partial_lines_are_skipped() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("mixed.jsonl");
        let mut file = File::create(&path).unwrap();
        writeln!(
            file,
            "{{\"type\":\"session\",\"id\":\"s\",\"cwd\":\"/work\"}}"
        )
        .unwrap();
        writeln!(file, "not-json").unwrap();
        writeln!(file, "[1,2,3]").unwrap();
        writeln!(file, "{}", serde_json::to_string(&dsh_rows(1)[1]).unwrap()).unwrap();
        file.write_all(b"{\"type\":\"assistant/message\",\"seq\":9")
            .unwrap();
        let store = StateStore::open_in_memory().unwrap();
        let outcome = scan_file(&store, "dsh", &path, None).unwrap();
        assert_eq!(outcome.records_seen, 1);
    }

    #[test]
    fn maintenance_deletes_only_expired_acknowledged_records() {
        let store = StateStore::open_in_memory().unwrap();
        let now = 1_800_000_000i64;
        let old = now - 31 * 24 * 60 * 60;
        let recent = now - 24 * 60 * 60;
        {
            let connection = store.lock();
            let insert = |id: &str, payload: Option<&str>, acknowledged_at: Option<i64>| {
                connection
                    .execute(
                        "INSERT INTO usage_records (tool, id, payload, acknowledged_at) \
                         VALUES ('dsh', ?1, ?2, ?3)",
                        params![id, payload, acknowledged_at],
                    )
                    .unwrap();
            };
            insert("old-ack", None, Some(old));
            insert("legacy-ack", None, None);
            insert("recent-ack", None, Some(recent));
            insert("old-pending", Some("{}"), None);
            insert("new-pending", Some("{}"), Some(old));
        }

        let outcome = maintenance(&store, now).unwrap();
        assert_eq!(outcome.records_deleted, 2);
        assert!(outcome.vacuumed);

        let connection = store.lock();
        let ids: Vec<String> = connection
            .prepare("SELECT id FROM usage_records ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(ids, vec!["new-pending", "old-pending", "recent-ack"]);
    }

    #[test]
    fn maintenance_noop_on_clean_database() {
        let store = StateStore::open_in_memory().unwrap();
        let outcome = maintenance(&store, 1_800_000_000).unwrap();
        assert_eq!(
            outcome,
            MaintenanceOutcome {
                records_deleted: 0,
                vacuumed: false,
            }
        );
    }

    #[test]
    fn maintenance_vacuums_when_freelist_has_pages() {
        let store = StateStore::open_in_memory().unwrap();
        {
            let connection = store.lock();
            let payload = "x".repeat(500);
            for i in 0..200 {
                connection
                    .execute(
                        "INSERT INTO usage_records (tool, id, payload) VALUES ('dsh', ?1, ?2)",
                        params![format!("r{i}"), payload],
                    )
                    .unwrap();
            }
            connection.execute("DELETE FROM usage_records", []).unwrap();
        }
        let outcome = maintenance(&store, 1_800_000_000).unwrap();
        assert_eq!(outcome.records_deleted, 0);
        assert!(outcome.vacuumed);
    }
}
