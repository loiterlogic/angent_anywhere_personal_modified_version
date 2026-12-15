//! Lightweight Prometheus text metrics for the Rust data plane.

use crate::hub::Hub;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Default)]
pub struct ServerMetrics {
    pub requests_total: AtomicU64,
    pub ingest_requests_total: AtomicU64,
    pub ingest_notifications_total: AtomicU64,
    pub idempotent_hits_total: AtomicU64,
    pub ws_lag_total: AtomicU64,
}

impl ServerMetrics {
    pub fn incr(counter: &AtomicU64) {
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn render(hub: &Hub, metrics: &ServerMetrics, version: &str) -> String {
    let mut out = String::new();
    out.push_str("# HELP aa_server_build_info Build information.\n");
    out.push_str("# TYPE aa_server_build_info gauge\n");
    out.push_str(&format!(
        "aa_server_build_info{{version=\"{version}\"}} 1\n"
    ));
    out.push_str("# HELP aa_ws_connections Active WebSocket connections.\n");
    out.push_str("# TYPE aa_ws_connections gauge\n");
    out.push_str(&format!(
        "aa_ws_connections {}\n",
        hub.ws_connections.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP aa_ws_bytes_sent_total Bytes sent on WebSocket connections.\n");
    out.push_str("# TYPE aa_ws_bytes_sent_total counter\n");
    out.push_str(&format!(
        "aa_ws_bytes_sent_total {}\n",
        hub.ws_bytes_sent.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP aa_ws_lagged_total Broadcast receivers that fell behind.\n");
    out.push_str("# TYPE aa_ws_lagged_total counter\n");
    out.push_str(&format!(
        "aa_ws_lagged_total {}\n",
        hub.lagged_total.load(Ordering::Relaxed)
    ));
    out.push_str(
        "# HELP aa_hub_emitted_total In-process wake-up notifications emitted after commit.\n",
    );
    out.push_str("# TYPE aa_hub_emitted_total counter\n");
    out.push_str(&format!(
        "aa_hub_emitted_total {}\n",
        hub.emitted_total.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP aa_hub_subscribers Current broadcast subscribers.\n");
    out.push_str("# TYPE aa_hub_subscribers gauge\n");
    out.push_str(&format!("aa_hub_subscribers {}\n", hub.subscriber_count()));
    out.push_str("# HELP aa_ingest_requests_total Connector ingest requests.\n");
    out.push_str("# TYPE aa_ingest_requests_total counter\n");
    out.push_str(&format!(
        "aa_ingest_requests_total {}\n",
        metrics.ingest_requests_total.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP aa_ingest_notifications_total Accepted connector notifications.\n");
    out.push_str("# TYPE aa_ingest_notifications_total counter\n");
    out.push_str(&format!(
        "aa_ingest_notifications_total {}\n",
        metrics.ingest_notifications_total.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP aa_idempotent_hits_total Reused idempotent responses.\n");
    out.push_str("# TYPE aa_idempotent_hits_total counter\n");
    out.push_str(&format!(
        "aa_idempotent_hits_total {}\n",
        metrics.idempotent_hits_total.load(Ordering::Relaxed)
    ));
    out.push_str("# HELP aa_requests_total HTTP requests handled.\n");
    out.push_str("# TYPE aa_requests_total counter\n");
    out.push_str(&format!(
        "aa_requests_total {}\n",
        metrics.requests_total.load(Ordering::Relaxed)
    ));
    out
}
