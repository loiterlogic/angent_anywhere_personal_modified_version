//! `/api/v2/usage/{report,session,export}` and `/api/v2/admin/usage/*`.
//!
//! Mirrors the Python query validation in `api/model_usage_reports.py`
//! (bounded raw query, repeated scalar rejection, strict field whitelist) and
//! `api/admin_usage.py`.

use crate::error::ApiError;
use crate::repo::usage_report::{self, ReportQuery};
use crate::routes::admin::require_admin;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{RawQuery, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashSet;

const REPEATABLE: [&str; 5] = ["tool", "model", "project", "channel", "group"];
const MAX_QUERY_BYTES: usize = 32 * 1024;
const MAX_QUERY_FIELDS: usize = 128;
const MAX_FILTER_VALUES: usize = 32;
const PERIODS: [&str; 6] = ["today", "7d", "30d", "90d", "all", "custom"];
const FORMATS: [&str; 3] = ["summary-csv", "calls-csv", "json"];

const REPORT_FIELDS: [&str; 9] = [
    "period", "fromDate", "toDate", "timeZone", "tool", "model", "project", "channel", "group",
];
const SESSION_FIELDS: [&str; 2] = ["tool", "sessionId"];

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
        "format" => {
            if !FORMATS.contains(&value) {
                return Err(unprocessable("invalid export format"));
            }
        }
        "sessionId" if !valid_text(value, 256) => {
            return Err(unprocessable("invalid sessionId"));
        }
        _ => {}
    }
    Ok(())
}

fn parse_calendar_date(value: &str) -> Result<chrono::NaiveDate, ApiError> {
    chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| unprocessable("invalid calendar date"))
}

/// Build and validate the report/export query, mirroring `_ReportQuery` and
/// `repository_args`.
fn report_query_from(
    pairs: &[(String, String)],
    export: bool,
) -> Result<(ReportQuery, Option<String>), ApiError> {
    let mut period = "7d".to_string();
    let mut from_text: Option<String> = None;
    let mut to_text: Option<String> = None;
    let mut time_zone: Option<String> = None;
    let mut tools: Vec<String> = Vec::new();
    let mut models: Vec<String> = Vec::new();
    let mut projects: Vec<String> = Vec::new();
    let mut channels: Vec<String> = Vec::new();
    let mut groups: Vec<String> = Vec::new();
    let mut format: Option<String> = None;
    for (key, value) in pairs {
        let allowed = REPORT_FIELDS.contains(&key.as_str()) || (export && key == "format");
        if !allowed {
            return Err(unprocessable("unknown usage query parameter"));
        }
        validate_value(key, value)?;
        match key.as_str() {
            "period" => period = value.clone(),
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
            "group" => {
                if !groups.contains(value) {
                    groups.push(value.clone());
                }
            }
            "format" => format = Some(value.clone()),
            _ => {}
        }
    }
    for key in REPEATABLE {
        if pairs.iter().filter(|(name, _)| name == key).count() > MAX_FILTER_VALUES {
            return Err(unprocessable("too many filter values"));
        }
    }
    if export && format.is_none() {
        return Err(unprocessable("format is required"));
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
    Ok((
        ReportQuery {
            period,
            from_date,
            to_date,
            time_zone,
            tools,
            models,
            projects,
            channels,
            groups,
        },
        format,
    ))
}

pub async fn usage_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Json<Value>, ApiError> {
    let pairs = bounded_pairs(raw.as_deref())?;
    let user_id = require_user(&state, &headers).await?;
    let (query, _) = report_query_from(&pairs, false)?;
    Ok(Json(
        usage_report::report(&state.pool, &user_id, &query).await?,
    ))
}

pub async fn usage_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Json<Value>, ApiError> {
    let pairs = bounded_pairs(raw.as_deref())?;
    let user_id = require_user(&state, &headers).await?;
    for (key, _) in &pairs {
        if !SESSION_FIELDS.contains(&key.as_str()) {
            return Err(unprocessable("unknown usage query parameter"));
        }
    }
    // FastAPI validates scalar query fields from their last occurrence.
    let tool = scalar_last(&pairs, "tool");
    let session_id = scalar_last(&pairs, "sessionId");
    let Some(tool) = tool else {
        return Err(unprocessable("tool is required"));
    };
    validate_value("tool", tool)?;
    let Some(session_id) = session_id else {
        return Err(unprocessable("sessionId is required"));
    };
    validate_value("sessionId", session_id)?;
    if pairs.iter().filter(|(key, _)| key == "tool").count() != 1 {
        return Err(unprocessable("session requires exactly one tool"));
    }
    Ok(Json(
        usage_report::session(&state.pool, &user_id, tool, session_id).await?,
    ))
}

fn csv_protect(value: &str) -> String {
    let stripped = value.trim_start();
    let stripped = stripped.trim_start_matches('\u{feff}');
    let stripped = stripped.trim_start();
    let first = value.chars().next();
    let dangerous = matches!(first, Some('\t') | Some('\r') | Some('\n'))
        || stripped.starts_with([
            '=', '+', '-', '@', '\u{ff1d}', '\u{ff0b}', '\u{ff0d}', '\u{ff20}',
        ]);
    if dangerous {
        format!("'{value}")
    } else {
        value.to_string()
    }
}

fn csv_cell(text: &str) -> String {
    if text.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

fn csv_value(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => csv_cell(&csv_protect(text)),
        Some(other) => csv_cell(&other.to_string()),
    }
}

fn csv_row(fields: &[&str], row: &Value) -> String {
    let mut line = fields
        .iter()
        .map(|field| csv_value(row.get(*field)))
        .collect::<Vec<_>>()
        .join(",");
    line.push_str("\r\n");
    line
}

const SUMMARY_FIELDS: [&str; 14] = [
    "date",
    "inputTokens",
    "outputTokens",
    "cacheReadTokens",
    "cacheWriteTokens",
    "reasoningTokens",
    "replies",
    "calls",
    "toolCalls",
    "fileReads",
    "fileEdits",
    "shellCommands",
    "tokens",
    "costCny",
];

const EXPORT_FIELDS: [&str; 25] = [
    "id",
    "tool",
    "origin",
    "at",
    "precision",
    "model",
    "project",
    "sessionId",
    "turnId",
    "channel",
    "group",
    "inputTokens",
    "outputTokens",
    "cacheReadTokens",
    "cacheWriteTokens",
    "reasoningTokens",
    "replies",
    "calls",
    "toolCalls",
    "fileReads",
    "fileEdits",
    "shellCommands",
    "priceId",
    "pricePeriod",
    "costCny",
];

fn download(content_type: &str, filename: &str, body: Vec<u8>) -> Response {
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(content_type).unwrap_or(HeaderValue::from_static("text/plain")),
    );
    if let Ok(value) = HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    response
}

pub async fn usage_export(
    State(state): State<AppState>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    let pairs = bounded_pairs(raw.as_deref())?;
    let user_id = require_user(&state, &headers).await?;
    let (query, format) = report_query_from(&pairs, true)?;
    let format = format.unwrap_or_default();
    match format.as_str() {
        "summary-csv" => {
            let report = usage_report::report(&state.pool, &user_id, &query).await?;
            let mut output = String::new();
            output.push_str(&SUMMARY_FIELDS.join(","));
            output.push_str("\r\n");
            if let Some(days) = report.get("days").and_then(Value::as_array) {
                for day in days {
                    output.push_str(&csv_row(&SUMMARY_FIELDS, day));
                }
            }
            Ok(download(
                "text/csv; charset=utf-8",
                "usage-summary.csv",
                output.into_bytes(),
            ))
        }
        "json" => {
            let (report, records) =
                usage_report::export_facts(&state.pool, &user_id, &query, true).await?;
            let report = report.unwrap_or(Value::Null);
            let body = serde_json::to_vec(&json!({"report": report, "records": records}))
                .unwrap_or_else(|_| b"{}".to_vec());
            Ok(download("application/json", "usage.json", body))
        }
        _ => {
            let (_, records) =
                usage_report::export_facts(&state.pool, &user_id, &query, false).await?;
            let mut output = String::new();
            let mut header_line = EXPORT_FIELDS.join(",");
            header_line.push_str("\r\n");
            output.push_str(&header_line);
            for record in &records {
                output.push_str(&csv_row(&EXPORT_FIELDS, record));
            }
            Ok(download(
                "text/csv; charset=utf-8",
                "usage-calls.csv",
                output.into_bytes(),
            ))
        }
    }
}

fn scalar_last<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .rev()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

pub async fn admin_usage_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    let pairs = parse_pairs(raw.as_deref());
    let from = match scalar_last(&pairs, "from") {
        Some(text) => Some(
            chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
                .map_err(|_| unprocessable("invalid from date"))?,
        ),
        None => None,
    };
    let to = match scalar_last(&pairs, "to") {
        Some(text) => Some(
            chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
                .map_err(|_| unprocessable("invalid to date"))?,
        ),
        None => None,
    };
    let timezone = scalar_last(&pairs, "tz").unwrap_or("UTC");
    Ok(Json(
        usage_report::admin_report(&state.pool, from, to, timezone).await?,
    ))
}

pub async fn admin_usage_live(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    require_admin(&state, &headers).await?;
    Ok(Json(
        usage_report::admin_live(&state.pool, &state.connectors).await?,
    ))
}
