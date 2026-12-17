//! Background usage collection and upload.
//!
//! Mirrors the Python connector's `_usage_loop`: scan every local desktop usage
//! source on an interval, stage normalized records in SQLite, then upload
//! batches to `POST /api/v2/connector/usage` and acknowledge them. Failures
//! keep the queue intact and retry with backoff; usage work never takes the
//! connector transport down.

use super::scan;
use super::sources::{DesktopSources, UsageLog};
use crate::ingest::{IngestError, IngestReporter};
use crate::state::StateStore;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

/// Matches Python `USAGE_SCAN_INTERVAL_SECONDS` (60 s).
pub const SCAN_INTERVAL: Duration = Duration::from_secs(60);
const RETRY_INITIAL: Duration = Duration::from_secs(5);
const RETRY_MAX: Duration = Duration::from_secs(300);
/// The Server caps a batch at 250 records and its ingest body near 2 MiB.
const MAX_BATCH_BYTES: usize = 2 * 1024 * 1024;

pub struct UsageSync {
    state: Arc<StateStore>,
    reporter: Arc<tokio::sync::RwLock<Option<IngestReporter>>>,
    sources: DesktopSources,
    stopping: Arc<AtomicBool>,
    wake: Arc<Notify>,
    task: tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl UsageSync {
    pub fn new(state: Arc<StateStore>) -> Self {
        Self {
            state,
            reporter: Arc::new(tokio::sync::RwLock::new(None)),
            sources: DesktopSources::local(),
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
        let stopping = self.stopping.clone();
        let wake = self.wake.clone();
        let handle = tokio::spawn(async move {
            usage_loop(state, reporter, sources, stopping, wake).await;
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
    stopping: Arc<AtomicBool>,
    wake: Arc<Notify>,
) {
    let mut next_scan = tokio::time::Instant::now();
    let mut next_upload = tokio::time::Instant::now();
    let mut attempt = 0u32;
    loop {
        if stopping.load(Ordering::SeqCst) {
            break;
        }
        let now = tokio::time::Instant::now();
        if now >= next_scan {
            next_scan = now + SCAN_INTERVAL;
            let logs = sources.logs();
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
                Some(current) => upload_once(&state, &current).await,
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
        let next = next_scan.min(next_upload);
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
        match scan::scan_file_with_context(
            state,
            log.tool.wire(),
            &log.path,
            Some(stopping),
            log.session.as_deref(),
            log.project.as_deref(),
        ) {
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
            minimum_delay: Some(SCAN_INTERVAL),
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
                | IngestError::Failed(_) => Some(SCAN_INTERVAL),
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
            minimum_delay: if retryable { None } else { Some(SCAN_INTERVAL) },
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
