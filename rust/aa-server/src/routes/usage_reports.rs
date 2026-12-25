//! `/api/v2/usage/report`.
//!
//! Mirrors the Python query validation in `api/model_usage_reports.py`
//! (bounded raw query, repeated scalar rejection, strict field whitelist).

use crate::error::ApiError;
use crate::repo::usage_report::{self, ReportQuery};
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{RawQuery, State};
use axum::http::HeaderMap;
use axum::Json;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

const REPEATABLE: [&str; 5] = ["tool", "model", "project", "channel", "group"];
const MAX_QUERY_BYTES: usize = 32 * 1024;
const MAX_QUERY_FIELDS: usize = 128;
const MAX_FILTER_VALUES: usize = 32;
const PERIODS: [&str; 6] = ["today", "7d", "30d", "90d", "all", "custom"];

const REPORT_FIELDS: [&str; 9] = [
    "period", "fromDate", "toDate", "timeZone", "tool", "model", "project", "channel", "group",
];

fn unprocessable(message: &str) -> ApiError {
    ApiError::unprocessable(message)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                match (hex_digit(bytes[index + 1]), hex_digit(bytes[index + 2])) {
                    (Some(high), Some(low)) => {
                        out.push(high * 16 + low);
                        index += 3;
                    }
                    _ => {
                        out.push(bytes[index]);
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_pairs(raw: Option<&str>) -> Vec<(String, String)> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    if raw.is_empty() {
        return Vec::new();
    }
    raw.split('&')
        .map(|part| match part.split_once('=') {
            Some((key, value)) => (percent_decode(key), percent_decode(value)),
            None => (percent_decode(part), String::new()),
        })
        .collect()
}

/// `_bounded_query`: shared by every usage query endpoint.
fn bounded_pairs(raw: Option<&str>) -> Result<Vec<(String, String)>, ApiError> {
    let raw_text = raw.unwrap_or("");
    if raw_text.len() > MAX_QUERY_BYTES || raw_text.matches('&').count() >= MAX_QUERY_FIELDS {
        return Err(unprocessable("usage query is too large"));
    }
    let pairs = parse_pairs(raw);
    let mut seen: HashSet<&str> = HashSet::new();
    for (key, _) in &pairs {
        if seen.contains(key.as_str()) && !REPEATABLE.contains(&key.as_str()) {
            return Err(unprocessable("repeated scalar query parameter"));
        }
        seen.insert(key.as_str());
    }
    Ok(pairs)
}

fn valid_text(value: &str, max_chars: usize) -> bool {
    let length = value.chars().count();
    if length == 0 || length > max_chars {
        return false;
    }
    !value.chars().any(|character| {
        let code = character as u32;
        code <= 0x1f || code == 0x7f
    })
}

fn validate_value(key: &str, value: &str) -> Result<(), ApiError> {
    match key {
        "tool" => {
            if !usage_report::TOOLS.contains(&value) {
                return Err(unprocessable("invalid tool"));
            }
        }
        "model" | "channel" | "group" => {
            if !valid_text(value, 256) {
                return Err(unprocessable("invalid filter value"));
            }
        }
        "project" => {
            if !valid_text(value, 4096) {
                return Err(unprocessable("invalid filter value"));
            }
        }
        "fromDate" | "toDate" => {
            let bytes = value.as_bytes();
            if bytes.len() != 10
                || !bytes[0..4].iter().all(u8::is_ascii_digit)
                || bytes[4] != b'-'
                || !bytes[5..7].iter().all(u8::is_ascii_digit)
                || bytes[7] != b'-'
                || !bytes[8..10].iter().all(u8::is_ascii_digit)
            {
                return Err(unprocessable("invalid calendar date"));
            }
        }
        "timeZone" => {
            let length = value.chars().count();
            if length == 0 || length > 100 {
                return Err(unprocessable("invalid IANA time zone"));
            }
        }
        "period" => {
            if !PERIODS.contains(&value) {
                return Err(unprocessable("invalid usage report period"));
            }
        }
        "compact" if !matches!(value, "true" | "false" | "1" | "0") => {
            return Err(unprocessable("invalid compact flag"));
        }
        _ => {}
    }
    Ok(())
}

fn parse_calendar_date(value: &str) -> Result<chrono::NaiveDate, ApiError> {
    chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| unprocessable("invalid calendar date"))
}

/// Build and validate the report query, mirroring `_ReportQuery` and
/// `repository_args`.
fn report_query_from(pairs: &[(String, String)]) -> Result<ReportQuery, ApiError> {
    let mut period = "7d".to_string();
    let mut from_text: Option<String> = None;
    let mut to_text: Option<String> = None;
    let mut time_zone: Option<String> = None;
    let mut tools: Vec<String> = Vec::new();
    let mut models: Vec<String> = Vec::new();
    let mut projects: Vec<String> = Vec::new();
    let mut channels: Vec<String> = Vec::new();
    let mut groups: Vec<String> = Vec::new();
    let mut compact = false;
    for (key, value) in pairs {
        let allowed = REPORT_FIELDS.contains(&key.as_str()) || key == "compact";
        if !allowed {
            return Err(unprocessable("unknown usage query parameter"));
        }
        validate_value(key, value)?;
        match key.as_str() {
            "period" => period = value.clone(),
            "compact" => compact = matches!(value.as_str(), "true" | "1"),
            "fromDate" => from_text = Some(value.clone()),
            "toDate" => to_text = Some(value.clone()),
            "timeZone" => time_zone = Some(value.clone()),
            "tool" => {
                if !tools.contains(value) {
                    tools.push(value.clone());
                }
            }
            "model" => {
                if !models.contains(value) {
                    models.push(value.clone());
                }
            }
            "project" => {
                if !projects.contains(value) {
                    projects.push(value.clone());
                }
            }
            "channel" => {
                if !channels.contains(value) {
                    channels.push(value.clone());
                }
            }
            "group" if !groups.contains(value) => {
                groups.push(value.clone());
            }
            _ => {}
        }
    }
    for key in REPEATABLE {
        if pairs.iter().filter(|(name, _)| name == key).count() > MAX_FILTER_VALUES {
            return Err(unprocessable("too many filter values"));
        }
    }
    if period != "custom" && (from_text.is_some() || to_text.is_some()) {
        return Err(unprocessable("fromDate and toDate require period=custom"));
    }
    let from_date = match from_text.as_deref() {
        Some(text) => Some(parse_calendar_date(text)?),
        None => None,
    };
    let to_date = match to_text.as_deref() {
        Some(text) => Some(parse_calendar_date(text)?),
        None => None,
    };
    Ok(ReportQuery {
        period,
        from_date,
        to_date,
        time_zone,
        tools,
        models,
        projects,
        channels,
        groups,
        compact,
    })
}

pub async fn usage_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Json<Arc<Value>>, ApiError> {
    let pairs = bounded_pairs(raw.as_deref())?;
    let user_id = require_user(&state, &headers).await?;
    let query = report_query_from(&pairs)?;
    let key = report_cache_key(&user_id, &query);
    let now = Instant::now();
    if let Some(cached) = state.usage_report_cache.get(&key, now) {
        return Ok(Json(cached));
    }
    let report = Arc::new(usage_report::report(&state.pool, &user_id, &query).await?);
    state.usage_report_cache.insert(key, report.clone(), now);
    Ok(Json(report))
}

fn report_cache_key(user_id: &str, query: &ReportQuery) -> String {
    fn filters(values: &[String]) -> String {
        let mut sorted: Vec<&str> = values.iter().map(String::as_str).collect();
        sorted.sort_unstable();
        sorted.dedup();
        sorted.join("\u{1e}")
    }
    format!(
        "{user_id}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
        query.period,
        query
            .from_date
            .map(|date| date.to_string())
            .unwrap_or_default(),
        query
            .to_date
            .map(|date| date.to_string())
            .unwrap_or_default(),
        query.time_zone.as_deref().unwrap_or(""),
        filters(&query.tools),
        filters(&query.models),
        filters(&query.projects),
        filters(&query.channels),
        filters(&query.groups),
        query.compact,
    )
}
