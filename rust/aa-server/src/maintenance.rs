//! Periodic data-plane maintenance.
//!
//! Runs a slow sweep (hourly) for data that can accumulate without anyone
//! reading it: uploaded attachments that no message references anymore and
//! stale live Runtime projections. The first sweep starts shortly after boot
//! so a restart picks up cleanup quickly.

use crate::state::AppState;
use std::time::Duration;

const FIRST_SWEEP: Duration = Duration::from_secs(60);
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);

pub fn spawn(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep(FIRST_SWEEP).await;
        loop {
            if let Err(error) = crate::repo::attachments::prune_unreferenced_files(&state).await {
                tracing::warn!(%error, "unreferenced attachment sweep failed");
            }
            match crate::repo::runtime_projections::prune_expired(&state.pool).await {
                Ok(removed) if removed > 0 => {
                    tracing::info!(removed, "pruned stale runtime projections");
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, "runtime projection prune failed");
                }
            }
            tokio::time::sleep(SWEEP_INTERVAL).await;
        }
    })
}
