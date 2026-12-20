//! Background usage collection and upload.
//!
//! Mirrors the Python connector's `_usage_loop`: scan every local desktop usage
//! source on an interval, stage normalized records in SQLite, then upload
//! batches to `POST /api/v2/connector/usage` and acknowledge them. Failures
//! keep the queue intact and retry with backoff; usage work never takes the
//! connector transport down.

use super::scan;
use super::sources::{DesktopSources, SourceTool, UsageLog};
use crate::ingest::{IngestError, IngestReporter};
use crate::state::StateStore;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

const DEFAULT_SCAN_INTERVAL_SECS: u64 = 300;
const SCAN_INTERVAL_ENV: &str = "AA_CONNECTOR_USAGE_SCAN_INTERVAL_SECS";
const SOURCES_ENV: &str = "AA_CONNECTOR_USAGE_SOURCES";
const RETRY_INITIAL: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(300);
const MAINTENANCE_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Trae turns keep their replay events only until persisted, so poll often.
const TRAE_TOKEN_POLL: Duration = Duration::from_secs(2);
/// The Server caps a batch at 250 records and its ingest body near 2 MiB.
const MAX_BATCH_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone)]
struct UsageSettings {
    scan_interval: Duration,
    sources: Vec<SourceTool>,
}

impl UsageSettings {
    fn from_env() -> Self {
        let interval = std::env::var(SCAN_INTERVAL_ENV).ok();
        let sources = std::env::var(SOURCES_ENV).ok();
        Self::from_raw(interval.as_deref(), sources.as_deref())
    }

    fn from_raw(interval: Option<&str>, sources: Option<&str>) -> Self {
        Self {
            scan_interval: parse_scan_interval(interval),
            sources: resolve_sources(sources),
        }
    }
}

fn parse_scan_interval(raw: Option<&str>) -> Duration {
    let default = Duration::from_secs(DEFAULT_SCAN_INTERVAL_SECS);
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return default;
    };
    match raw.parse::<u64>() {
        Ok(secs) if secs > 0 => Duration::from_secs(secs),
        _ => {
            tracing::warn!(
                value = raw,
                default_secs = DEFAULT_SCAN_INTERVAL_SECS,
                "invalid usage scan interval; using default"
            );
            default
        }
    }
}

fn resolve_sources(raw: Option<&str>) -> Vec<SourceTool> {
    let Some(raw) = raw.map(str::trim).filter(|value| !value.is_empty()) else {
        return SourceTool::all().to_vec();
    };
    if raw.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let mut enabled = Vec::new();
    for part in raw.split(',') {
        let name = part.trim();
        if name.is_empty() {
            continue;
        }
        match SourceTool::parse(name) {
            Some(tool) => {
                if !enabled.contains(&tool) {
                    enabled.push(tool);
                }
            }
            None => tracing::warn!(name, "unknown usage source ignored"),
        }
    }
    if enabled.is_empty() {
        tracing::warn!(value = raw, "no valid usage sources; enabling all");
        return SourceTool::all().to_vec();
    }
    enabled
}

fn sources_label(sources: &[SourceTool]) -> String {
    if sources.is_empty() {
        return "none".to_string();
    }
    sources
        .iter()
        .map(|tool| tool.wire())
        .collect::<Vec<_>>()
        .join(",")
}

pub struct UsageSync {
    state: Arc<StateStore>,
    reporter: Arc<tokio::sync::RwLock<Option<IngestReporter>>>,
    sources: DesktopSources,
    settings: UsageSettings,
    stopping: Arc<AtomicBool>,
    wake: Arc<Notify>,
    task: tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl UsageSync {
    pub fn new(state: Arc<StateStore>) -> Self {
        let settings = UsageSettings::from_env();
        tracing::info!(
            scan_interval_secs = settings.scan_interval.as_secs(),
            sources = %sources_label(&settings.sources),
            "usage sync configured"
        );
        Self {
            state,
            reporter: Arc::new(tokio::sync::RwLock::new(None)),
            sources: DesktopSources::local(),
            settings,
            stopping: Arc::new(AtomicBool::new(false)),
            wake: Arc::new(Notify::new()),
            task: tokio::sync::Mutex::new(None),
        }
    }

    /// Publish the reporter for the current backend connection and wake the loop.
    pub async fn set_reporter(&self, reporter: IngestReporter) {
        *self.reporter.write().await = Some(reporter);
        self.wake.notify_waiters();
    }

    pub async fn start(&self) {
        let mut guard = self.task.lock().await;
        if guard.as_ref().is_some_and(|handle| !handle.is_finished()) {
            return;
        }
        let state = self.state.clone();
        let reporter = self.reporter.clone();
        let sources = self.sources.clone();
        let settings = self.settings.clone();
        let stopping = self.stopping.clone();
        let wake = self.wake.clone();
        let handle = tokio::spawn(async move {
            usage_loop(state, reporter, sources, settings, stopping, wake).await;
        });
        *guard = Some(handle);
    }

    pub async fn stop(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.wake.notify_waiters();
        if let Some(handle) = self.task.lock().await.take() {
            handle.abort();
        }
    }
}

async fn usage_loop(
    state: Arc<StateStore>,
    reporter: Arc<tokio::sync::RwLock<Option<IngestReporter>>>,
    sources: DesktopSources,
    settings: UsageSettings,
    stopping: Arc<AtomicBool>,
    wake: Arc<Notify>,
) {
    let scan_interval = settings.scan_interval;
    let enabled_sources = settings.sources;
    let trae_enabled = enabled_sources.contains(&SourceTool::Trae);
    let mut next_scan = tokio::time::Instant::now();
    let mut next_trae_tokens = tokio::time::Instant::now();
    let mut next_upload = tokio::time::Instant::now();
    let mut next_maintenance = tokio::time::Instant::now();
    let mut attempt = 0u32;
    loop {
        if stopping.load(Ordering::SeqCst) {
            break;
        }
        let now = tokio::time::Instant::now();
        if now >= next_maintenance {
            next_maintenance = now + MAINTENANCE_INTERVAL;
            let store = state.clone();
            let result = tokio::task::spawn_blocking(move || {
                scan::maintenance(&store, chrono::Utc::now().timestamp())
            })
            .await;
            match result {
                Ok(Ok(outcome)) => {
                    if outcome.records_deleted > 0 || outcome.vacuumed {
                        tracing::info!(
                            records_deleted = outcome.records_deleted,
                            vacuumed = outcome.vacuumed,
                            "usage maintenance completed"
                        );
                    } else {
                        tracing::debug!("usage maintenance: nothing to do");
                    }
                }
                Ok(Err(error)) => tracing::warn!(%error, "usage maintenance failed"),
                Err(error) => tracing::warn!(%error, "usage maintenance task failed"),
            }
        }
        let now = tokio::time::Instant::now();
        if trae_enabled && now >= next_trae_tokens {
            next_trae_tokens = now + TRAE_TOKEN_POLL;
            let dirs = sources.trae_checkpoint_dirs();
            if !dirs.is_empty() {
                let store = state.clone();
                let stop = stopping.clone();
                let result = tokio::task::spawn_blocking(move || {
                    scan::scan_trae_token_dirs(&store, &dirs, Some(&stop))
                })
                .await;
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => tracing::debug!(%error, "trae token scan failed"),
                    Err(error) => tracing::warn!(%error, "trae token scan task failed"),
                }
            }
        }
        let now = tokio::time::Instant::now();
        if now >= next_scan {
            next_scan = now + scan_interval;
            let logs = sources.logs(&enabled_sources);
            let store = state.clone();
            let stop = stopping.clone();
            let scan_result =
                tokio::task::spawn_blocking(move || scan_logs(&store, &logs, &stop)).await;
            match scan_result {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::warn!(%error, "usage scan failed"),
                Err(error) => tracing::warn!(%error, "usage scan task failed"),
            }
        }
        let now = tokio::time::Instant::now();
        if now >= next_upload {
            let current = reporter.read().await.clone();
            let outcome = match current {
                Some(current) => upload_once(&state, &current, scan_interval).await,
                None => Ok(UploadOutcome::Empty),
            };
            match outcome {
                Ok(UploadOutcome::Uploaded) => {
                    attempt = 0;
                }
                Ok(UploadOutcome::Empty) => {
                    next_upload = next_scan;
                }
                Ok(UploadOutcome::Unsupported) => {
                    tracing::info!("backend does not support connector usage; usage upload paused");
                    break;
                }
                Err(error) => {
                    attempt = attempt.saturating_add(1);
                    let exponent = attempt.saturating_sub(1).min(8);
                    let mut delay = RETRY_INITIAL
                        .saturating_mul(1u32 << exponent)
                        .min(RETRY_MAX);
                    if let Some(minimum) = error.minimum_delay {
                        delay = delay.max(minimum);
                    }
                    if attempt == 1 || attempt.is_multiple_of(10) {
                        tracing::warn!(attempt, retry_secs = delay.as_secs(), error = %error.message, "usage upload deferred");
                    }
                    next_upload = tokio::time::Instant::now() + delay;
                }
            }
        }
        let mut next = next_scan.min(next_upload).min(next_maintenance);
        if trae_enabled {
            next = next.min(next_trae_tokens);
        }
        let delay = next.saturating_duration_since(tokio::time::Instant::now());
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            _ = wake.notified() => {
                next_scan = tokio::time::Instant::now();
                next_upload = next_scan;
            }
        }
    }
}

/// One scan pass: fingerprint skip, staged inserts and cursor promotion.
fn scan_logs(
    state: &StateStore,
    logs: &[UsageLog],
    stopping: &AtomicBool,
) -> Result<(), crate::error::ConnectorError> {
    let mut staged = false;
    for log in logs {
        if stopping.load(Ordering::Relaxed) {
            break;
        }
        let result = if log.tool == SourceTool::Trae {
            scan::scan_trae_file(state, &log.path, Some(stopping))
        } else {
            scan::scan_file_with_context(
                state,
                log.tool.wire(),
                &log.path,
                Some(stopping),
                log.session.as_deref(),
                log.project.as_deref(),
            )
        };
        match result {
            Ok(outcome) => {
                if !outcome.skipped {
                    staged = true;
                    tracing::debug!(
                        source = %outcome.source,
                        seen = outcome.records_seen,
                        inserted = outcome.records_inserted,
                        "usage source scanned"
                    );
                }
            }
            Err(error) => {
                tracing::debug!(path = %log.path.display(), tool = log.tool.wire(), %error, "usage source skipped");
            }
        }
    }
    if staged {
        let _ = scan::acknowledge_files(state);
    }
    Ok(())
}

enum UploadOutcome {
    Uploaded,
    Empty,
    Unsupported,
}

struct UploadError {
    message: String,
    minimum_delay: Option<Duration>,
}

async fn upload_once(
    state: &Arc<StateStore>,
    reporter: &IngestReporter,
    scan_interval: Duration,
) -> Result<UploadOutcome, UploadError> {
    let batch = {
        let store = state.clone();
        tokio::task::spawn_blocking(move || scan::pending_batch(&store))
            .await
            .map_err(|error| UploadError {
                message: format!("usage batch task failed: {error}"),
                minimum_delay: None,
            })?
            .map_err(|error| UploadError {
                message: error.to_string(),
                minimum_delay: None,
            })?
    };
    if batch.is_empty() {
        return Ok(UploadOutcome::Empty);
    }
    let mut records: Vec<Value> = Vec::new();
    let mut bytes = b"{\"records\":[]}".len();
    for record in &batch {
        let value = serde_json::to_value(record).map_err(|error| UploadError {
            message: error.to_string(),
            minimum_delay: None,
        })?;
        let size = value.to_string().len() + 1;
        if !records.is_empty() && bytes + size > MAX_BATCH_BYTES {
            break;
        }
        bytes += size;
        records.push(value);
    }
    if records.is_empty() {
        return Err(UploadError {
            message: "usage batch has no room for a record".to_string(),
            minimum_delay: Some(scan_interval),
        });
    }
    let sent = records.len();
    let payload = serde_json::json!({"records": records});
    let (status, text) = reporter
        .post_json("/api/v2/connector/usage", &payload, Duration::from_secs(60))
        .await
        .map_err(|error| UploadError {
            message: error.to_string(),
            minimum_delay: match error {
                IngestError::Unavailable(_) => None,
                IngestError::Rejected(_)
                | IngestError::NotificationRejected { .. }
                | IngestError::Failed(_) => Some(scan_interval),
            },
        })?;
    let _ = text;
    if status == 404 || status == 405 {
        return Ok(UploadOutcome::Unsupported);
    }
    if !(200..300).contains(&status) {
        let retryable = matches!(status, 408 | 429 | 500..=599);
        return Err(UploadError {
            message: format!("usage upload returned HTTP {status}"),
            minimum_delay: if retryable { None } else { Some(scan_interval) },
        });
    }
    let acknowledged = batch.into_iter().take(sent).collect::<Vec<_>>();
    let store = state.clone();
    tokio::task::spawn_blocking(move || scan::acknowledge(&store, &acknowledged))
        .await
        .map_err(|error| UploadError {
            message: format!("usage acknowledge task failed: {error}"),
            minimum_delay: None,
        })?
        .map_err(|error| UploadError {
            message: error.to_string(),
            minimum_delay: None,
        })?;
    Ok(UploadOutcome::Uploaded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_interval_defaults_and_parses() {
        assert_eq!(parse_scan_interval(None), Duration::from_secs(300));
        assert_eq!(parse_scan_interval(Some("")), Duration::from_secs(300));
        assert_eq!(parse_scan_interval(Some("   ")), Duration::from_secs(300));
        assert_eq!(parse_scan_interval(Some("120")), Duration::from_secs(120));
        assert_eq!(parse_scan_interval(Some(" 600 ")), Duration::from_secs(600));
        assert_eq!(parse_scan_interval(Some("0")), Duration::from_secs(300));
        assert_eq!(parse_scan_interval(Some("-5")), Duration::from_secs(300));
        assert_eq!(parse_scan_interval(Some("abc")), Duration::from_secs(300));
    }

    #[test]
    fn sources_default_parse_and_fallback() {
        assert_eq!(resolve_sources(None), SourceTool::all().to_vec());
        assert_eq!(resolve_sources(Some("  ")), SourceTool::all().to_vec());
        assert_eq!(
            resolve_sources(Some("dsh, Codex")),
            vec![SourceTool::Dsh, SourceTool::Codex]
        );
        assert!(resolve_sources(Some(" NoNe ")).is_empty());
        assert_eq!(resolve_sources(Some("dsh,unknown")), vec![SourceTool::Dsh]);
        assert_eq!(
            resolve_sources(Some("unknown,bogus")),
            SourceTool::all().to_vec()
        );
        assert_eq!(
            resolve_sources(Some("dsh, DSH , codex, dsh")),
            vec![SourceTool::Dsh, SourceTool::Codex]
        );
    }

    #[test]
    fn settings_from_raw_combines_values() {
        let settings = UsageSettings::from_raw(Some("120"), Some("Codex"));
        assert_eq!(settings.scan_interval, Duration::from_secs(120));
        assert_eq!(settings.sources, vec![SourceTool::Codex]);
    }
}
