//! Connector usage ingestion (`POST /api/v2/connector/usage`).
//!
//! Mirrors Python `ModelUsageRepositoryMixin.ingest_model_usage` and the
//! `UsageIngest` wire contract: native facts only, at most 250 records, strict
//! count validation, price history lookup by event time, per-model cost in
//! CNY, and `(user_id, tool, origin, event_id)` idempotency.

use crate::error::ApiError;
use crate::repo::auth::sha256_hex;
use chrono::{DateTime, Datelike, Timelike, Utc};
use chrono_tz::Tz;
use rust_decimal::prelude::FromPrimitive;
use rust_decimal::Decimal;
use serde_json::{json, Map, Value};
use sqlx::{PgPool, Row};
use std::collections::HashMap;
use std::str::FromStr;

const MAX_RECORDS: usize = 250;
const MAX_COUNT: i64 = 1_000_000_000_000_000;
const SOURCE_TIME_ZONE: &str = "Asia/Shanghai";
const TOOLS: [&str; 5] = ["codex", "antigravity", "dsh", "raccoon", "trae"];
/// Trae CN charges credits at a fixed public rate: 1 credit = ¥0.025.
const TRAE_CNY_PER_CREDIT: Decimal = Decimal::from_parts(25, 0, 0, false, 3);
const ORIGINS: [&str; 4] = ["native", "ledger", "splitrail", "synthetic"];
const PRECISIONS: [&str; 3] = ["call", "bucket", "day"];
const COUNTS: [(&str, &str); 11] = [
    ("inputTokens", "input_tokens"),
    ("outputTokens", "output_tokens"),
    ("cacheReadTokens", "cache_read_tokens"),
    ("cacheWriteTokens", "cache_write_tokens"),
    ("reasoningTokens", "reasoning_tokens"),
    ("replies", "replies"),
    ("calls", "calls"),
    ("toolCalls", "tool_calls"),
    ("fileReads", "file_reads"),
    ("fileEdits", "file_edits"),
    ("shellCommands", "shell_commands"),
];

fn validation_error(loc: &str, message: &str) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        json!([{
            "loc": ["body", "records", loc],
            "type": "value_error",
            "msg": message,
        }]),
    )
}

fn validate_text(value: &str, label: &str, max: usize) -> Result<(), ApiError> {
    let length = value.chars().count();
    if length == 0 || length > max {
        return Err(validation_error(label, &format!("{label} is invalid")));
    }
    if value.chars().any(|character| {
        let code = character as u32;
        code <= 0x1f || code == 0x7f
    }) {
        return Err(validation_error(
            label,
            &format!("{label} has control characters"),
        ));
    }
    Ok(())
}

/// One validated native usage record.
#[derive(Debug, Clone)]
pub struct UsageRecord {
    pub id: String,
    pub tool: String,
    pub origin: String,
    pub at: DateTime<Utc>,
    pub precision: String,
    pub model: Option<String>,
    pub project: Option<String>,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub channel: Option<String>,
    pub group_key: Option<String>,
    pub counts: [Option<i64>; 11],
    /// Trae's per-message credit consumption.
    pub credits: Option<Decimal>,
}

fn optional_key(
    map: &Map<String, Value>,
    field: &str,
    max: usize,
) -> Result<Option<String>, ApiError> {
    let Some(value) = map.get(field) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let text = value
        .as_str()
        .ok_or_else(|| validation_error(field, &format!("{field} must be a string")))?;
    validate_text(text, field, max)?;
    Ok(Some(text.to_string()))
}

fn parse_record(raw: &Value) -> Result<UsageRecord, ApiError> {
    let map = raw
        .as_object()
        .ok_or_else(|| validation_error("record", "each record must be an object"))?;
    const ALLOWED: [&str; 24] = [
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
        "credits",
        "effort",
    ];
    if map.keys().any(|key| !ALLOWED.contains(&key.as_str())) {
        return Err(validation_error("record", "record contains unknown fields"));
    }
    let id = map
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| validation_error("id", "id must be a string"))?;
    validate_text(id, "id", 256)?;
    let tool = map
        .get("tool")
        .and_then(Value::as_str)
        .filter(|value| TOOLS.contains(value))
        .ok_or_else(|| validation_error("tool", "unknown usage tool"))?;
    let origin = map
        .get("origin")
        .and_then(Value::as_str)
        .unwrap_or("native");
    if !ORIGINS.contains(&origin) {
        return Err(validation_error("origin", "unknown usage origin"));
    }
    let at_text = map
        .get("at")
        .and_then(Value::as_str)
        .ok_or_else(|| validation_error("at", "at must be a timestamp"))?;
    let parsed = DateTime::parse_from_rfc3339(at_text)
        .map_err(|_| validation_error("at", "at must be an aware timestamp"))?
        .with_timezone(&Utc);
    if !(2000..=2200).contains(&parsed.year()) {
        return Err(validation_error(
            "at",
            "timestamp is outside the supported desktop usage years",
        ));
    }
    let precision = map
        .get("precision")
        .and_then(Value::as_str)
        .filter(|value| PRECISIONS.contains(value))
        .ok_or_else(|| validation_error("precision", "unknown usage precision"))?;
    let model = optional_key(map, "model", 256)?;
    let project = optional_key(map, "project", 4096)?;
    let session_id = optional_key(map, "sessionId", 256)?;
    let turn_id = optional_key(map, "turnId", 256)?;
    let channel = optional_key(map, "channel", 256)?;
    let group_key = optional_key(map, "group", 256)?;
    let mut counts: [Option<i64>; 11] = [None; 11];
    let mut any = false;
    for (index, (field, _)) in COUNTS.iter().enumerate() {
        if let Some(value) = map.get(*field).filter(|value| !value.is_null()) {
            let count = value
                .as_i64()
                .filter(|count| (0..=MAX_COUNT).contains(count))
                .ok_or_else(|| {
                    validation_error(field, &format!("{field} must be a non-negative integer"))
                })?;
            counts[index] = Some(count);
            any = true;
        }
    }
    let credits = match map.get("credits").filter(|value| !value.is_null()) {
        Some(Value::String(text)) => Some(
            Decimal::from_str(text)
                .map_err(|_| validation_error("credits", "credits must be a decimal"))?,
        ),
        Some(Value::Number(number)) => Some(
            Decimal::from_f64(number.as_f64().unwrap_or(f64::NAN))
                .ok_or_else(|| validation_error("credits", "credits must be a decimal"))?,
        ),
        Some(_) => return Err(validation_error("credits", "credits must be a decimal")),
        None => None,
    };
    if let Some(value) = credits {
        if value.is_sign_negative() || value > Decimal::from(1_000_000_000_i64) {
            return Err(validation_error("credits", "credits is out of range"));
        }
        if tool != "trae" {
            return Err(validation_error(
                "credits",
                "only trae records may carry credits",
            ));
        }
    }
    if !any && credits.is_none() {
        return Err(validation_error("record", "at least one count is required"));
    }
    Ok(UsageRecord {
        id: id.to_string(),
        tool: tool.to_string(),
        origin: origin.to_string(),
        at: parsed,
        precision: precision.to_string(),
        model,
        project,
        session_id,
        turn_id,
        channel,
        group_key,
        counts,
        credits,
    })
}

/// Parse and validate the whole ingest payload (1–250 native records).
pub fn parse_ingest(payload: &Value) -> Result<Vec<UsageRecord>, ApiError> {
    let Some(map) = payload.as_object() else {
        return Err(validation_error("", "payload must be an object"));
    };
    if map.keys().any(|key| key != "records") {
        return Err(validation_error("", "payload contains unknown fields"));
    }
    let records = map
        .get("records")
        .and_then(Value::as_array)
        .ok_or_else(|| validation_error("records", "records must be a list"))?;
    if records.is_empty() || records.len() > MAX_RECORDS {
        return Err(validation_error(
            "records",
            "records must contain 1 to 250 items",
        ));
    }
    let parsed = records
        .iter()
        .map(parse_record)
        .collect::<Result<Vec<_>, _>>()?;
    if parsed.iter().any(|record| record.origin != "native") {
        return Err(validation_error(
            "origin",
            "Connector must send native records",
        ));
    }
    Ok(parsed)
}

/// `usage_session_key` — native sessions hash the raw id; splitrail prefixes
/// are stripped only for the splitrail origin.
pub fn usage_session_key(tool: &str, session_id: &str, origin: &str) -> String {
    if matches!(origin, "splitrail") {
        let prefix = match tool {
            "codex" => "Codex CLI:",
            "antigravity" => "Antigravity CLI:",
            "dsh" => "DeepSeek Harness:",
            "raccoon" => "商汤小浣熊:",
            _ => "",
        };
        if let Some(digest) = session_id.strip_prefix(prefix) {
            if digest.len() == 64
                && digest
                    .chars()
                    .all(|character| character.is_ascii_hexdigit())
            {
                return digest.to_ascii_lowercase();
            }
        }
    }
    sha256_hex(session_id.as_bytes())
}

/// The price period for an instant under a peak schedule.
pub fn price_period(peak: Option<&Value>, at: DateTime<Utc>) -> String {
    let Some(peak) = peak.filter(|value| value.is_object()) else {
        return "base".to_string();
    };
    let Some(zone) = peak.get("timeZone").and_then(Value::as_str) else {
        return "base".to_string();
    };
    let Ok(zone) = Tz::from_str(zone) else {
        return "base".to_string();
    };
    let local = at.with_timezone(&zone);
    let minute = i64::from(local.hour() * 60 + local.minute());
    let weekday = local.weekday().num_days_from_monday() as i64;
    let Some(windows) = peak.get("windows").and_then(Value::as_array) else {
        return "base".to_string();
    };
    for window in windows {
        let weekdays: Vec<i64> = window
            .get("weekdays")
            .and_then(Value::as_array)
            .map(|days| days.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default();
        let Some(start) = window.get("startMinute").and_then(Value::as_i64) else {
            continue;
        };
        let Some(end) = window.get("endMinute").and_then(Value::as_i64) else {
            continue;
        };
        let active = if end > start {
            weekdays.contains(&weekday) && start <= minute && minute < end
        } else {
            (weekdays.contains(&weekday) && minute >= start)
                || (weekdays.contains(&((weekday - 1).rem_euclid(7))) && minute < end)
        };
        if active {
            return "peak".to_string();
        }
    }
    "base".to_string()
}

fn decimal_field(value: Option<&Value>) -> Decimal {
    let Some(value) = value else {
        return Decimal::ZERO;
    };
    match value {
        Value::String(text) => Decimal::from_str(text).unwrap_or(Decimal::ZERO),
        Value::Number(number) => {
            Decimal::from_f64(number.as_f64().unwrap_or(0.0)).unwrap_or(Decimal::ZERO)
        }
        _ => Decimal::ZERO,
    }
}

fn rates_for(version: &Value, peak_schedule: Option<&Value>, period: &str) -> [Decimal; 4] {
    let rates = if period == "peak" {
        peak_schedule
            .and_then(|peak| peak.get("rates"))
            .unwrap_or(version.get("rates").unwrap_or(&Value::Null))
    } else {
        version.get("rates").unwrap_or(&Value::Null)
    };
    [
        decimal_field(rates.get("input")),
        decimal_field(rates.get("output")),
        decimal_field(rates.get("cacheRead")),
        decimal_field(rates.get("cacheWrite")),
    ]
}

/// Cost in CNY for one fact shape against a price version.
pub fn charge_for(
    precision: &str,
    at: DateTime<Utc>,
    counts: &[Option<i64>; 11],
    version: &Value,
) -> (Decimal, String) {
    let peak_schedule = version.get("peak").filter(|value| value.is_object());
    let period = if precision != "day" {
        price_period(peak_schedule, at)
    } else {
        "base".to_string()
    };
    let [input, output, cache_read, cache_write] = rates_for(version, peak_schedule, &period);
    let total = Decimal::from(counts[0].unwrap_or(0)) * input
        + Decimal::from(counts[1].unwrap_or(0)) * output
        + Decimal::from(counts[2].unwrap_or(0)) * cache_read
        + Decimal::from(counts[3].unwrap_or(0)) * cache_write;
    let million = Decimal::from(1_000_000);
    (total / million, period)
}

/// Cost in CNY for a record against one price version.
pub fn record_charge(record: &UsageRecord, version: &Value) -> (Decimal, String) {
    charge_for(&record.precision, record.at, &record.counts, version)
}

fn source_day(at: DateTime<Utc>) -> String {
    let zone: Tz = SOURCE_TIME_ZONE
        .parse()
        .unwrap_or(chrono_tz::Asia::Shanghai);
    at.with_timezone(&zone).format("%Y-%m-%d").to_string()
}

fn price_versions(rows: &[sqlx::postgres::PgRow]) -> HashMap<String, Vec<Value>> {
    let mut history: HashMap<String, Vec<Value>> = HashMap::new();
    for row in rows {
        let model: String = row.get("model");
        let effective_at: String = row.get("effective_at");
        let version = json!({
            "id": row.get::<String, _>("id"),
            "effectiveAt": effective_at,
            "at": effective_at,
            "rates": row.get::<Value, _>("rates"),
            "peak": row.get::<Option<Value>, _>("peak"),
        });
        history.entry(model).or_default().push(version);
    }
    history
}

fn price_for(versions: &[Value], at: DateTime<Utc>) -> Option<&Value> {
    if versions.is_empty() {
        return None;
    }
    let mut index = 0usize;
    for (position, version) in versions.iter().enumerate() {
        let effective = version
            .get("at")
            .and_then(|value| value.as_str())
            .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
            .map(|value| value.with_timezone(&Utc));
        if effective.is_some_and(|instant| instant <= at) {
            index = position;
        }
    }
    // Earlier than the first configured rate: the first version owns all
    // earlier unpriced usage.
    versions.get(index)
}

enum IngestOwner<'a> {
    Connector(&'a str),
    User(&'a str),
}

/// Ingest one batch of native usage records for a connector's owner.
pub async fn ingest(
    pool: &PgPool,
    connector_id: &str,
    records: &[UsageRecord],
) -> Result<i64, ApiError> {
    ingest_internal(pool, IngestOwner::Connector(connector_id), records, false).await
}

/// Ingest user-attributed facts from the historical import route.
pub async fn ingest_for_user(
    pool: &PgPool,
    user_id: &str,
    records: &[UsageRecord],
    historical: bool,
) -> Result<i64, ApiError> {
    ingest_internal(pool, IngestOwner::User(user_id), records, historical).await
}

async fn ingest_internal(
    pool: &PgPool,
    owner: IngestOwner<'_>,
    records: &[UsageRecord],
    historical: bool,
) -> Result<i64, ApiError> {
    if records.is_empty() {
        return Ok(0);
    }
    let mut tx = pool.begin().await?;
    let user_id: String = match owner {
        IngestOwner::Connector(connector_id) => {
            let owner: Option<String> = sqlx::query_scalar(
                "SELECT user_id FROM connectors WHERE id = $1 AND revoked = 0 LIMIT 1",
            )
            .bind(connector_id)
            .fetch_optional(&mut *tx)
            .await?;
            let Some(user_id) = owner else {
                return Err(ApiError::coded(
                    axum::http::StatusCode::UNAUTHORIZED,
                    "connector_unauthorized",
                    "device no longer paired",
                ));
            };
            user_id
        }
        IngestOwner::User(user_id) => user_id.to_string(),
    };
    let disabled: Option<i32> =
        sqlx::query_scalar("SELECT disabled FROM users WHERE id = $1 FOR UPDATE")
            .bind(&user_id)
            .fetch_optional(&mut *tx)
            .await?;
    if disabled != Some(0) {
        return Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            json!("account unavailable"),
        ));
    }

    let models: Vec<String> = {
        let mut unique: Vec<String> = records
            .iter()
            .filter_map(|record| record.model.clone())
            .collect();
        unique.sort();
        unique.dedup();
        unique
    };
    let price_rows = if models.is_empty() {
        Vec::new()
    } else {
        sqlx::query(
            "SELECT id, model, \
             to_char(effective_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS effective_at, \
             rates, peak \
             FROM model_usage_prices WHERE user_id = $1 AND model = ANY($2) \
             ORDER BY effective_at ASC",
        )
        .bind(&user_id)
        .bind(&models)
        .fetch_all(&mut *tx)
        .await?
    };
    let history = price_versions(&price_rows);

    let channel_rows = sqlx::query(
        "SELECT key, group_key, \
         to_char(deleted_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS deleted_at \
         FROM model_usage_channels WHERE user_id = $1",
    )
    .bind(&user_id)
    .fetch_all(&mut *tx)
    .await?;
    let mut known_channels: HashMap<String, (Option<String>, Option<DateTime<Utc>>)> =
        HashMap::new();
    for row in &channel_rows {
        known_channels.insert(
            row.get::<String, _>("key"),
            (
                row.get::<Option<String>, _>("group_key"),
                row.get::<Option<String>, _>("deleted_at")
                    .and_then(|text| DateTime::parse_from_rfc3339(&text).ok())
                    .map(|value| value.with_timezone(&Utc)),
            ),
        );
    }
    let group_rows =
        sqlx::query("SELECT key, deleted_at FROM model_usage_groups WHERE user_id = $1")
            .bind(&user_id)
            .fetch_all(&mut *tx)
            .await?;
    let mut known_groups: HashMap<String, Option<DateTime<Utc>>> = HashMap::new();
    for row in &group_rows {
        known_groups.insert(
            row.get::<String, _>("key"),
            row.get::<Option<String>, _>("deleted_at")
                .and_then(|text| DateTime::parse_from_rfc3339(&text).ok())
                .map(|value| value.with_timezone(&Utc)),
        );
    }

    let mut new_channels: HashMap<String, Option<String>> = HashMap::new();
    let mut new_groups: Vec<String> = Vec::new();
    let mut inserted = 0i64;

    for record in records {
        let channel = record
            .channel
            .as_ref()
            .and_then(|key| known_channels.get(key));
        let group_key = record
            .group_key
            .clone()
            .or_else(|| channel.and_then(|entry| entry.0.clone()));
        let group = group_key.as_ref().and_then(|key| known_groups.get(key));
        let deleted = channel
            .is_some_and(|entry| entry.1.is_some_and(|deleted_at| record.at >= deleted_at))
            || group.is_some_and(|deleted_at| {
                deleted_at.is_some_and(|deleted_at| record.at >= deleted_at)
            });
        if deleted {
            continue;
        }
        if let Some(key) = &record.channel {
            if !known_channels.contains_key(key) {
                new_channels
                    .entry(key.clone())
                    .or_insert_with(|| group_key.clone());
            }
        }
        if let Some(key) = &group_key {
            if !known_groups.contains_key(key) && !new_groups.contains(key) {
                new_groups.push(key.clone());
            }
        }
        let (cost, price_id, period) = if record.tool == "trae" {
            match record.credits {
                Some(credits) => (credits * TRAE_CNY_PER_CREDIT, None, None),
                None => (Decimal::ZERO, None, None),
            }
        } else {
            match record.model.as_ref().and_then(|model| history.get(model)) {
                Some(versions) => {
                    let matched = if historical {
                        versions.last()
                    } else {
                        price_for(versions, record.at)
                    };
                    match matched {
                        Some(version) => {
                            let (cost, period) = record_charge(record, version);
                            (
                                cost,
                                version
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                                Some(period),
                            )
                        }
                        None => (Decimal::ZERO, None, None),
                    }
                }
                None => (Decimal::ZERO, None, None),
            }
        };
        let session_key = record
            .session_id
            .as_ref()
            .map(|id| usage_session_key(&record.tool, id, &record.origin));
        let accepted = sqlx::query_scalar::<_, String>(
            "INSERT INTO model_usage_records (user_id, tool, origin, event_id, occurred_at, \
             source_day, precision, model, project, session_id, session_key, turn_id, channel, \
             group_key, price_id, price_period, cost_cny, input_tokens, output_tokens, \
             cache_read_tokens, cache_write_tokens, reasoning_tokens, replies, calls, tool_calls, \
             file_reads, file_edits, shell_commands) \
             VALUES ($1, $2, $3, $4, $5::timestamptz, $6::date, $7, $8, $9, $10, $11, $12, $13, \
             $14, $15, $16, $17::numeric, $18, $19, $20, $21, $22, $23, $24, $25, $26, $27, $28) \
             ON CONFLICT (user_id, tool, origin, event_id) DO NOTHING RETURNING event_id",
        )
        .bind(&user_id)
        .bind(&record.tool)
        .bind(&record.origin)
        .bind(&record.id)
        .bind(record.at.to_rfc3339())
        .bind(source_day(record.at))
        .bind(&record.precision)
        .bind(&record.model)
        .bind(&record.project)
        .bind(&record.session_id)
        .bind(&session_key)
        .bind(&record.turn_id)
        .bind(&record.channel)
        .bind(&group_key)
        .bind(&price_id)
        .bind(&period)
        .bind(cost.to_string())
        .bind(record.counts[0])
        .bind(record.counts[1])
        .bind(record.counts[2])
        .bind(record.counts[3])
        .bind(record.counts[4])
        .bind(record.counts[5])
        .bind(record.counts[6])
        .bind(record.counts[7])
        .bind(record.counts[8])
        .bind(record.counts[9])
        .bind(record.counts[10])
        .fetch_optional(&mut *tx)
        .await?;
        if accepted.is_some() {
            inserted += 1;
        }
    }
    for key in new_groups {
        sqlx::query(
            "INSERT INTO model_usage_groups (user_id, key) VALUES ($1, $2) \
             ON CONFLICT (user_id, key) DO NOTHING",
        )
        .bind(&user_id)
        .bind(&key)
        .execute(&mut *tx)
        .await?;
    }
    let mut channels_to_insert: Vec<(String, Option<String>)> = new_channels.into_iter().collect();
    channels_to_insert.sort_by(|left, right| left.0.cmp(&right.0));
    for (key, group_key) in channels_to_insert {
        sqlx::query(
            "INSERT INTO model_usage_channels (user_id, key, group_key) VALUES ($1, $2, $3) \
             ON CONFLICT (user_id, key) DO NOTHING",
        )
        .bind(&user_id)
        .bind(&key)
        .bind(&group_key)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(inserted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn trae_payload() -> Value {
        json!({"records": [{
            "id": "trae-1",
            "tool": "trae",
            "origin": "native",
            "at": "2026-12-19T15:00:00Z",
            "precision": "call",
            "calls": 1,
            "replies": 1,
            "credits": "20.02"
        }]})
    }

    #[test]
    fn trae_credits_are_accepted_only_for_trae() {
        let records = parse_ingest(&trae_payload()).unwrap();
        assert_eq!(
            records[0].credits,
            Some(Decimal::from_str("20.02").unwrap())
        );

        let mut other_tool = trae_payload();
        other_tool["records"][0]["tool"] = json!("codex");
        assert!(parse_ingest(&other_tool).is_err());

        let mut negative = trae_payload();
        negative["records"][0]["credits"] = json!("-1");
        assert!(parse_ingest(&negative).is_err());
    }

    #[test]
    fn trae_credits_convert_at_the_public_rate() {
        let credits = Decimal::from_str("20").unwrap();
        assert_eq!(
            credits * TRAE_CNY_PER_CREDIT,
            Decimal::from_str("0.5").unwrap()
        );
    }
}
