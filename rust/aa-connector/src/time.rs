use chrono::{SecondsFormat, Utc};

pub fn utc_now() -> String {
    let now = Utc::now();
    if now.timestamp_subsec_micros() == 0 {
        now.to_rfc3339_opts(SecondsFormat::Secs, true)
    } else {
        now.to_rfc3339_opts(SecondsFormat::Micros, true)
    }
}
