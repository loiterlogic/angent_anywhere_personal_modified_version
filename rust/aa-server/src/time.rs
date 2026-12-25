//! Small time helpers shared by the response layer.

use chrono::{DateTime, SecondsFormat, Utc};

/// ISO-8601 UTC with a trailing `Z`, matching `agent_server.core.utc.utc_now`.
pub fn utc_now() -> String {
    let now = Utc::now();
    if now.timestamp_subsec_micros() == 0 {
        now.to_rfc3339_opts(SecondsFormat::Secs, true)
    } else {
        now.to_rfc3339_opts(SecondsFormat::Micros, true)
    }
}

pub fn epoch_seconds() -> i64 {
    Utc::now().timestamp()
}

pub fn epoch_millis() -> i64 {
    Utc::now().timestamp_millis()
}

/// Format a specific instant the same way as [`utc_now`].
pub fn format_utc(value: DateTime<Utc>) -> String {
    if value.timestamp_subsec_micros() == 0 {
        value.to_rfc3339_opts(SecondsFormat::Secs, true)
    } else {
        value.to_rfc3339_opts(SecondsFormat::Micros, true)
    }
}
