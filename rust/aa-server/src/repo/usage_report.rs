//! Model usage report, per-session and export reads, plus the admin usage
//! report and live counters.
//!
//! Ports Python `infra/repositories/model_usage_report.py`,
//! `core/model_usage_report.py` and `services/usage_report.py` (admin side).
//! Reporting reads use the effective-facts rule and aggregate in SQL.

use crate::error::ApiError;
use chrono::{
    DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, Offset, TimeZone, Timelike, Utc,
};
use chrono_tz::Tz;
use rust_decimal::Decimal;
use rust_decimal::RoundingStrategy;
use serde_json::{json, Map, Value};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::str::FromStr;

const DEFAULT_TIME_ZONE: &str = "Asia/Shanghai";
const MAX_EXPORT_FACTS: usize = 100_000;
const MAX_CUSTOM_DAYS: i64 = 366;

pub const TOOLS: [&str; 4] = ["codex", "antigravity", "dsh", "raccoon"];
pub const COUNT_COLUMNS: [(&str, &str); 11] = [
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
const TOKEN_COLUMNS: [&str; 4] = [
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
];

/// Wire-level filter compiled from the query string.
#[derive(Debug, Clone)]
pub struct ReportQuery {
    pub period: String,
    pub from_date: Option<NaiveDate>,
    pub to_date: Option<NaiveDate>,
    pub time_zone: Option<String>,
    pub tools: Vec<String>,
    pub models: Vec<String>,
    pub projects: Vec<String>,
    pub channels: Vec<String>,
    pub groups: Vec<String>,
}

struct Selection {
    tz_name: String,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

fn money_text(text: &str) -> String {
    if !text.contains('.') {
        return text.to_string();
    }
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn parse_iso_utc(text: &str) -> Option<DateTime<Utc>> {
    if let Ok(parsed) = DateTime::parse_from_rfc3339(text) {
        return Some(parsed.with_timezone(&Utc));
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(text, format) {
            return Some(Utc.from_utc_datetime(&naive));
        }
    }
    None
}

/// Offset of `naive` treated as a wall clock time in `tz`, using the offset
/// that was in effect a day earlier: Python `ZoneInfo` fold=0 semantics for
/// both repeated and skipped wall times.
fn fold0_utc(tz: &Tz, naive: NaiveDateTime) -> DateTime<Utc> {
    let before = (naive - Duration::days(1))
        .and_utc()
        .with_timezone(tz)
        .offset()
        .fix()
        .local_minus_utc();
    Utc.from_utc_datetime(&(naive - Duration::seconds(i64::from(before))))
}

fn local_midnight_utc(tz: &Tz, date: NaiveDate) -> DateTime<Utc> {
    fold0_utc(tz, date.and_hms_opt(0, 0, 0).unwrap())
}

fn hour_key(tz: &Tz, date: NaiveDate) -> String {
    local_midnight_utc(tz, date)
        .format("%Y-%m-%dT%H")
        .to_string()
}

fn utc_iso_of_day(tz: &Tz, date: NaiveDate) -> String {
    crate::time::format_utc(local_midnight_utc(tz, date))
}

pub fn default_display() -> Value {
    json!({
        "timeZone": DEFAULT_TIME_ZONE,
        "sidebarLayout": "standard",
        "widgets": [
            {"key": "today", "enabled": true},
            {"key": "models", "enabled": true},
            {"key": "peak", "enabled": true},
        ],
        "composer": true,
        "turnCost": true,
        "reminders": {
            "enabled": true,
            "minutesBefore": 10,
            "popup": true,
            "notification": true,
            "position": "top-right",
        },
    })
}

/// Stored display settings with Pydantic-style defaults filled in.
fn normalize_display(stored: Option<Value>) -> Value {
    let mut display = default_display();
    let Some(Value::Object(stored_map)) = stored else {
        return display;
    };
    let Value::Object(target) = &mut display else {
        return display;
    };
    for (key, value) in stored_map {
        if key == "reminders" {
            if let (Some(Value::Object(defaults)), Value::Object(overrides)) =
                (target.get("reminders").cloned(), &value)
            {
                let mut merged = defaults;
                for (name, item) in overrides {
                    merged.insert(name.clone(), item.clone());
                }
                target.insert(key, Value::Object(merged));
                continue;
            }
        }
        target.insert(key, value);
    }
    display
}

async fn stored_display(pool: &PgPool, user_id: &str) -> Result<Value, ApiError> {
    let stored: Option<Value> =
        sqlx::query_scalar("SELECT settings FROM model_usage_display WHERE user_id = $1")
            .bind(user_id)
            .fetch_optional(pool)
            .await?;
    Ok(normalize_display(stored))
}

fn check_zone(name: &str) -> Result<Tz, ApiError> {
    if name.is_empty() || name.chars().count() > 100 {
        return Err(ApiError::unprocessable("invalid IANA time zone"));
    }
    if name == "localtime"
        || name == "posixrules"
        || name.starts_with("posix/")
        || name.starts_with("right/")
    {
        return Err(ApiError::unprocessable("invalid IANA time zone"));
    }
    Tz::from_str(name).map_err(|_| ApiError::unprocessable("invalid IANA time zone"))
}

async fn resolve_time_zone(
    pool: &PgPool,
    user_id: &str,
    requested: Option<&str>,
) -> Result<(String, Tz), ApiError> {
    let name = match requested {
        Some(value) => value.to_string(),
        None => stored_display(pool, user_id)
            .await?
            .get("timeZone")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_TIME_ZONE)
            .to_string(),
    };
    let tz = check_zone(&name)?;
    Ok((name, tz))
}

async fn prepare(
    pool: &PgPool,
    user_id: &str,
    query: &ReportQuery,
    now: DateTime<Utc>,
) -> Result<Selection, ApiError> {
    let (tz_name, tz) = resolve_time_zone(pool, user_id, query.time_zone.as_deref()).await?;
    let today = now.with_timezone(&tz).date_naive();
    let (from, to) = match query.period.as_str() {
        "all" => (None, None),
        "custom" => {
            let (Some(from), Some(to)) = (query.from_date, query.to_date) else {
                return Err(ApiError::unprocessable(
                    "custom requires fromDate and toDate",
                ));
            };
            if from > to {
                return Err(ApiError::unprocessable(
                    "fromDate must be on or before toDate",
                ));
            }
            (Some(from), Some(to))
        }
        period => {
            let days = match period {
                "today" => 1,
                "7d" => 7,
                "30d" => 30,
                "90d" => 90,
                _ => return Err(ApiError::unprocessable("invalid usage report period")),
            };
            (Some(today - Duration::days(days - 1)), Some(today))
        }
    };
    if let (Some(from), Some(to)) = (from, to) {
        if (to - from).num_days() >= MAX_CUSTOM_DAYS {
            return Err(ApiError::unprocessable(format!(
                "custom range cannot exceed {MAX_CUSTOM_DAYS} days"
            )));
        }
    }
    let _ = tz;
    Ok(Selection { tz_name, from, to })
}

type Filters<'a> = (
    &'a [String],
    &'a [String],
    &'a [String],
    &'a [String],
    &'a [String],
);

fn selected_filters(query: &ReportQuery) -> Filters<'_> {
    (
        &query.tools,
        &query.models,
        &query.projects,
        &query.channels,
        &query.groups,
    )
}

const COVERED_CTE: &str = "\
WITH covered AS ( \
  SELECT tool, session_key, source_day FROM model_usage_records \
  WHERE user_id = $1 AND session_key IS NOT NULL AND origin IN ('native', 'ledger') \
  GROUP BY tool, session_key, source_day \
), selected AS ( \
  SELECT r.*, \
    CASE WHEN r.precision = 'day' THEN r.source_day \
         ELSE (r.occurred_at AT TIME ZONE $9::text)::date END AS report_day, \
    CASE WHEN r.precision <> 'day' \
         THEN (EXTRACT(ISODOW FROM (r.occurred_at AT TIME ZONE $9::text))::int - 1) END AS weekday, \
    CASE WHEN r.precision <> 'day' \
         THEN EXTRACT(HOUR FROM (r.occurred_at AT TIME ZONE $9::text))::int END AS hour \
  FROM model_usage_records r \
  WHERE r.user_id = $1 \
    AND (r.session_key IS NULL OR r.origin NOT IN ('ledger', 'splitrail') \
      OR NOT EXISTS (SELECT 1 FROM covered c \
        WHERE c.tool = r.tool AND c.session_key = r.session_key AND c.source_day = r.source_day)) \
    AND ($7::date IS NULL OR (CASE WHEN r.precision = 'day' THEN r.source_day \
         ELSE (r.occurred_at AT TIME ZONE $9::text)::date END) \
         BETWEEN $7::date AND $8::date) \
    AND (cardinality($2::text[]) = 0 OR r.tool = ANY($2::text[])) \
    AND (cardinality($3::text[]) = 0 OR r.model = ANY($3::text[])) \
    AND (cardinality($4::text[]) = 0 OR r.project = ANY($4::text[])) \
    AND (cardinality($5::text[]) = 0 OR r.channel = ANY($5::text[])) \
    AND (cardinality($6::text[]) = 0 OR r.group_key = ANY($6::text[])) \
)";

const METRIC_SELECT: &str = "\
  SUM(input_tokens)::bigint AS input_tokens, \
  SUM(output_tokens)::bigint AS output_tokens, \
  SUM(cache_read_tokens)::bigint AS cache_read_tokens, \
  SUM(cache_write_tokens)::bigint AS cache_write_tokens, \
  SUM(reasoning_tokens)::bigint AS reasoning_tokens, \
  SUM(replies)::bigint AS replies, \
  SUM(calls)::bigint AS calls, \
  SUM(tool_calls)::bigint AS tool_calls, \
  SUM(file_reads)::bigint AS file_reads, \
  SUM(file_edits)::bigint AS file_edits, \
  SUM(shell_commands)::bigint AS shell_commands, \
  SUM(cost_cny)::text AS cost_cny, \
  SUM(CASE WHEN input_tokens IS NOT NULL AND cache_read_tokens IS NOT NULL \
        AND origin <> 'splitrail' THEN cache_read_tokens END)::bigint AS cache_hits, \
  SUM(CASE WHEN input_tokens IS NOT NULL AND cache_read_tokens IS NOT NULL \
        AND origin <> 'splitrail' THEN input_tokens + cache_read_tokens END)::bigint AS cache_input";

fn bind_report<'q>(
    query: sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments>,
    user_id: &'q str,
    selection: &'q Selection,
    filters: Filters<'q>,
) -> sqlx::query::Query<'q, sqlx::Postgres, sqlx::postgres::PgArguments> {
    let from_text = selection.from.map(|date| date.to_string());
    let to_text = selection.to.map(|date| date.to_string());
    let (tools, models, projects, channels, groups) = filters;
    query
        .bind(user_id)
        .bind(tools)
        .bind(models)
        .bind(projects)
        .bind(channels)
        .bind(groups)
        .bind(from_text)
        .bind(to_text)
        .bind(selection.tz_name.clone())
}

fn metrics_from_row(row: &PgRow) -> Result<(Map<String, Value>, Decimal, i64), ApiError> {
    let mut map = Map::new();
    let mut tokens = 0i64;
    for (field, column) in COUNT_COLUMNS.iter() {
        let value: Option<i64> = row.try_get::<Option<i64>, _>(*column)?;
        if let Some(count) = value {
            if TOKEN_COLUMNS.contains(column) {
                tokens += count;
            }
        }
        map.insert((*field).to_string(), json!(value));
    }
    map.insert("tokens".to_string(), json!(tokens));
    let cost_text: Option<String> = row.try_get::<Option<String>, _>("cost_cny")?;
    let cost = money_text(cost_text.as_deref().unwrap_or("0"));
    map.insert("costCny".to_string(), json!(cost));
    let cost_decimal = Decimal::from_str(&cost).unwrap_or(Decimal::ZERO);
    Ok((map, cost_decimal, tokens))
}

fn empty_metrics() -> (Map<String, Value>, Decimal, i64) {
    let mut map = Map::new();
    for (field, _) in COUNT_COLUMNS.iter() {
        map.insert((*field).to_string(), Value::Null);
    }
    map.insert("tokens".to_string(), json!(0));
    map.insert("costCny".to_string(), json!("0"));
    (map, Decimal::ZERO, 0)
}

fn average_cost(cost: &Decimal, calls: Option<i64>) -> Option<String> {
    let calls = calls.filter(|value| *value != 0)?;
    let value = cost.checked_div(Decimal::from(calls))?;
    let rounded = value.round_dp_with_strategy(12, RoundingStrategy::MidpointNearestEven);
    let text = format!("{:.12}", rounded);
    Some(money_text(&text))
}

fn cache_hit_rate(hits: Option<i64>, denominator: Option<i64>) -> Option<f64> {
    let denominator = denominator.filter(|value| *value != 0)?;
    Some(hits.unwrap_or(0) as f64 / denominator as f64)
}

// ---------------------------------------------------------------------------
// Report
// ---------------------------------------------------------------------------

pub async fn report(pool: &PgPool, user_id: &str, query: &ReportQuery) -> Result<Value, ApiError> {
    let now = Utc::now();
    let selection = prepare(pool, user_id, query, now).await?;
    build_report(pool, user_id, query, &selection, now).await
}

async fn build_report(
    pool: &PgPool,
    user_id: &str,
    query: &ReportQuery,
    selection: &Selection,
    now: DateTime<Utc>,
) -> Result<Value, ApiError> {
    let sql = format!(
        "{COVERED_CTE} \
         SELECT report_day::text AS report_day, weekday, hour, model, tool, project, \
           GROUPING(report_day, weekday, hour, model, tool, project)::bigint AS mask, \
           {METRIC_SELECT} \
         FROM selected \
         GROUP BY GROUPING SETS ((), (report_day), (weekday, hour), (report_day, hour), \
           (model), (tool), (project))"
    );
    let rows = bind_report(
        sqlx::query(&sql),
        user_id,
        selection,
        selected_filters(query),
    )
    .fetch_all(pool)
    .await?;

    let mut totals_row: Option<PgRow> = None;
    let mut day_rows: Vec<PgRow> = Vec::new();
    let mut hour_rows: Vec<PgRow> = Vec::new();
    let mut day_hour_rows: Vec<PgRow> = Vec::new();
    let mut model_rows: Vec<PgRow> = Vec::new();
    let mut tool_rows: Vec<PgRow> = Vec::new();
    let mut project_rows: Vec<PgRow> = Vec::new();
    for row in rows {
        let mask: i64 = row.try_get("mask")?;
        match mask {
            63 => totals_row = Some(row),
            31 => day_rows.push(row),
            39 => hour_rows.push(row),
            23 => day_hour_rows.push(row),
            59 => model_rows.push(row),
            61 => tool_rows.push(row),
            62 => project_rows.push(row),
            _ => {}
        }
    }

    let (totals_map, total_cost, _) = match &totals_row {
        Some(row) => metrics_from_row(row)?,
        None => empty_metrics(),
    };
    let calls: Option<i64> = totals_map.get("calls").and_then(Value::as_i64);
    let cache_hits: Option<i64> = match &totals_row {
        Some(row) => row.try_get("cache_hits")?,
        None => None,
    };
    let cache_input: Option<i64> = match &totals_row {
        Some(row) => row.try_get("cache_input")?,
        None => None,
    };

    day_rows.sort_by(|a, b| {
        let left: Option<String> = a.try_get("report_day").unwrap_or(None);
        let right: Option<String> = b.try_get("report_day").unwrap_or(None);
        left.cmp(&right)
    });
    let mut days = Vec::new();
    for row in &day_rows {
        let (mut map, _, _) = metrics_from_row(row)?;
        let date: Option<String> = row.try_get("report_day")?;
        map.insert("date".to_string(), json!(date.unwrap_or_default()));
        days.push(Value::Object(map));
    }

    hour_rows.sort_by(|a, b| {
        let aw: Option<i32> = a.try_get("weekday").unwrap_or(None);
        let bw: Option<i32> = b.try_get("weekday").unwrap_or(None);
        let ah: Option<i32> = a.try_get("hour").unwrap_or(None);
        let bh: Option<i32> = b.try_get("hour").unwrap_or(None);
        (aw, ah).cmp(&(bw, bh))
    });
    let mut hours = Vec::new();
    for row in &hour_rows {
        let weekday: Option<i32> = row.try_get("weekday")?;
        let Some(weekday) = weekday else { continue };
        let hour: Option<i32> = row.try_get("hour")?;
        let Some(hour) = hour else { continue };
        let (mut map, _, _) = metrics_from_row(row)?;
        map.insert("weekday".to_string(), json!(weekday));
        map.insert("hour".to_string(), json!(hour));
        hours.push(Value::Object(map));
    }

    day_hour_rows.sort_by(|a, b| {
        let ad: Option<String> = a.try_get("report_day").unwrap_or(None);
        let bd: Option<String> = b.try_get("report_day").unwrap_or(None);
        let ah: Option<i32> = a.try_get("hour").unwrap_or(None);
        let bh: Option<i32> = b.try_get("hour").unwrap_or(None);
        (ad, ah).cmp(&(bd, bh))
    });
    let mut day_hours = Vec::new();
    let mut day_only = Vec::new();
    for row in &day_hour_rows {
        let date: Option<String> = row.try_get("report_day")?;
        let Some(date) = date else { continue };
        let hour: Option<i32> = row.try_get("hour")?;
        let (mut map, _, _) = metrics_from_row(row)?;
        map.insert("date".to_string(), json!(date));
        match hour {
            Some(hour) => {
                map.insert("hour".to_string(), json!(hour));
                day_hours.push(Value::Object(map));
            }
            None => day_only.push(Value::Object(map)),
        }
    }

    let rankings = json!({
        "models": rank_usage(model_rows, "model")?,
        "tools": rank_usage(tool_rows, "tool")?,
        "projects": rank_usage(project_rows, "project")?,
    });
    let largest = largest_sessions(pool, user_id, selection, query).await?;
    let options = report_options(pool, user_id).await?;
    let peak = peak_statuses(pool, user_id, now).await?;

    let from_date = match selection.from {
        Some(date) => Some(date.format("%Y-%m-%d").to_string()),
        None => days
            .first()
            .and_then(|day| day.get("date"))
            .and_then(Value::as_str)
            .map(str::to_string),
    };
    let to_date = match selection.to {
        Some(date) => Some(date.format("%Y-%m-%d").to_string()),
        None => days
            .last()
            .and_then(|day| day.get("date"))
            .and_then(Value::as_str)
            .map(str::to_string),
    };

    Ok(json!({
        "timeZone": selection.tz_name,
        "fromDate": from_date,
        "toDate": to_date,
        "totals": Value::Object(totals_map),
        "averageCostCny": average_cost(&total_cost, calls),
        "cacheHitRate": cache_hit_rate(cache_hits, cache_input),
        "days": days,
        "hours": hours,
        "dayHours": day_hours,
        "dayOnly": day_only,
        "rankings": rankings,
        "largestSessions": largest,
        "options": options,
        "peak": peak,
    }))
}

fn rank_usage(rows: Vec<PgRow>, dimension: &str) -> Result<Vec<Value>, ApiError> {
    struct Item {
        key: String,
        map: Map<String, Value>,
        cost: Decimal,
        tokens: i64,
    }
    let mut items = Vec::new();
    for row in rows {
        let key: Option<String> = row.try_get(dimension)?;
        let Some(key) = key else { continue };
        let (map, cost, tokens) = metrics_from_row(&row)?;
        items.push(Item {
            key,
            map,
            cost,
            tokens,
        });
    }
    items.sort_by(|a, b| {
        b.cost
            .cmp(&a.cost)
            .then_with(|| b.tokens.cmp(&a.tokens))
            .then_with(|| a.key.cmp(&b.key))
    });
    items.truncate(8);
    let mut result = Vec::new();
    for (index, item) in items.into_iter().enumerate() {
        let mut map = item.map;
        map.insert("key".to_string(), json!(item.key));
        map.insert(
            "color".to_string(),
            if index < 5 { json!(index) } else { Value::Null },
        );
        result.push(Value::Object(map));
    }
    Ok(result)
}

const PREFERRED_SESSION: &str = "COALESCE( \
  MIN(m.session_id) FILTER (WHERE m.origin = 'native'), \
  MIN(m.session_id) FILTER (WHERE m.origin = 'ledger'), \
  MIN(m.session_id) FILTER (WHERE m.origin = 'splitrail'))";
const PREFERRED_PROJECT: &str = "COALESCE( \
  MIN(m.project) FILTER (WHERE m.origin = 'native'), \
  MIN(m.project) FILTER (WHERE m.origin = 'ledger'), \
  MIN(m.project) FILTER (WHERE m.origin = 'splitrail'))";

async fn largest_sessions(
    pool: &PgPool,
    user_id: &str,
    selection: &Selection,
    query: &ReportQuery,
) -> Result<Vec<Value>, ApiError> {
    let sql = format!(
        "{COVERED_CTE} \
         SELECT tool, session_id, project, input_tokens, output_tokens, cache_read_tokens, \
           cache_write_tokens, reasoning_tokens, replies, calls, tool_calls, file_reads, \
           file_edits, shell_commands, cost_sum::text AS cost_cny, cache_hits, cache_input \
         FROM ( \
           SELECT m.tool AS tool, {PREFERRED_SESSION} AS session_id, \
             {PREFERRED_PROJECT} AS project, \
             SUM(m.input_tokens)::bigint AS input_tokens, \
             SUM(m.output_tokens)::bigint AS output_tokens, \
             SUM(m.cache_read_tokens)::bigint AS cache_read_tokens, \
             SUM(m.cache_write_tokens)::bigint AS cache_write_tokens, \
             SUM(m.reasoning_tokens)::bigint AS reasoning_tokens, \
             SUM(m.replies)::bigint AS replies, \
             SUM(m.calls)::bigint AS calls, \
             SUM(m.tool_calls)::bigint AS tool_calls, \
             SUM(m.file_reads)::bigint AS file_reads, \
             SUM(m.file_edits)::bigint AS file_edits, \
             SUM(m.shell_commands)::bigint AS shell_commands, \
             SUM(m.cost_cny) AS cost_sum, \
             SUM(CASE WHEN m.input_tokens IS NOT NULL AND m.cache_read_tokens IS NOT NULL \
               AND m.origin <> 'splitrail' THEN m.cache_read_tokens END)::bigint AS cache_hits, \
             SUM(CASE WHEN m.input_tokens IS NOT NULL AND m.cache_read_tokens IS NOT NULL \
               AND m.origin <> 'splitrail' THEN m.input_tokens + m.cache_read_tokens END)::bigint AS cache_input, \
             m.session_key AS session_key \
           FROM selected m \
           WHERE m.origin <> 'synthetic' AND m.session_key IS NOT NULL \
           GROUP BY m.tool, m.session_key \
         ) s \
         ORDER BY cost_sum DESC, \
           (COALESCE(input_tokens, 0) + COALESCE(output_tokens, 0) \
            + COALESCE(cache_read_tokens, 0) + COALESCE(cache_write_tokens, 0)) DESC, \
           tool, session_id, session_key \
         LIMIT 10"
    );
    let rows = bind_report(
        sqlx::query(&sql),
        user_id,
        selection,
        selected_filters(query),
    )
    .fetch_all(pool)
    .await?;
    let mut result = Vec::new();
    for row in &rows {
        let (mut map, _, _) = metrics_from_row(row)?;
        let tool: Option<String> = row.try_get("tool")?;
        let session_id: Option<String> = row.try_get("session_id")?;
        let project: Option<String> = row.try_get("project")?;
        map.insert("tool".to_string(), json!(tool.unwrap_or_default()));
        map.insert(
            "sessionId".to_string(),
            json!(session_id.unwrap_or_default()),
        );
        map.insert("project".to_string(), json!(project));
        result.push(Value::Object(map));
    }
    Ok(result)
}

async fn report_options(pool: &PgPool, user_id: &str) -> Result<Value, ApiError> {
    let rows = sqlx::query(
        "SELECT 'tools' AS kind, tool AS key, false AS deleted FROM model_usage_records \
           WHERE user_id = $1 AND tool IS NOT NULL GROUP BY tool \
         UNION ALL \
         SELECT 'models', model, false FROM model_usage_records \
           WHERE user_id = $1 AND model IS NOT NULL GROUP BY model \
         UNION ALL \
         SELECT 'projects', project, false FROM model_usage_records \
           WHERE user_id = $1 AND project IS NOT NULL GROUP BY project \
         UNION ALL \
         SELECT 'channels', channel, false FROM model_usage_records \
           WHERE user_id = $1 AND channel IS NOT NULL GROUP BY channel \
         UNION ALL \
         SELECT 'groups', group_key, false FROM model_usage_records \
           WHERE user_id = $1 AND group_key IS NOT NULL GROUP BY group_key \
         UNION ALL \
         SELECT 'channels', key, deleted_at IS NOT NULL FROM model_usage_channels \
           WHERE user_id = $1 \
         UNION ALL \
         SELECT 'groups', key, deleted_at IS NOT NULL FROM model_usage_groups \
           WHERE user_id = $1",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    let mut options: HashMap<String, BTreeMap<String, bool>> = HashMap::new();
    for kind in ["tools", "models", "projects", "channels", "groups"] {
        options.insert(kind.to_string(), BTreeMap::new());
    }
    for row in rows {
        let kind: String = row.try_get("kind")?;
        let key: String = row.try_get("key")?;
        let deleted: bool = row.try_get("deleted")?;
        let entry = options.entry(kind).or_default().entry(key).or_insert(false);
        *entry = *entry || deleted;
    }
    let build = |kind: &str| -> Vec<Value> {
        options
            .get(kind)
            .map(|values| {
                values
                    .iter()
                    .map(|(key, deleted)| json!({"key": key, "deleted": deleted}))
                    .collect()
            })
            .unwrap_or_default()
    };
    Ok(json!({
        "tools": build("tools"),
        "models": build("models"),
        "projects": build("projects"),
        "channels": build("channels"),
        "groups": build("groups"),
    }))
}

// ---------------------------------------------------------------------------
// Peak price status
// ---------------------------------------------------------------------------

fn peak_period(peak: &Value, at: DateTime<Utc>) -> String {
    crate::repo::usage_ingest::price_period(Some(peak), at)
}

fn peak_status(peak: &Value, at: DateTime<Utc>) -> (String, Option<DateTime<Utc>>, Option<String>) {
    let period = peak_period(peak, at);
    let zone = peak
        .get("timeZone")
        .and_then(Value::as_str)
        .and_then(|name| Tz::from_str(name).ok())
        .unwrap_or(chrono_tz::UTC);
    let local = at.with_timezone(&zone);
    let midnight = local.date_naive().and_hms_opt(0, 0, 0).unwrap();
    let mut minutes: BTreeSet<i64> = BTreeSet::new();
    minutes.insert(0);
    if let Some(windows) = peak.get("windows").and_then(Value::as_array) {
        for window in windows {
            if let Some(start) = window.get("startMinute").and_then(Value::as_i64) {
                minutes.insert(start);
            }
            if let Some(end) = window.get("endMinute").and_then(Value::as_i64) {
                minutes.insert(end);
            }
        }
    }
    let mut candidates: BTreeSet<DateTime<Utc>> = BTreeSet::new();
    for day in 0..9 {
        for &minute in &minutes {
            let wall = midnight + Duration::days(day) + Duration::minutes(minute);
            let before = (wall - Duration::days(1))
                .and_utc()
                .with_timezone(&zone)
                .offset()
                .fix()
                .local_minus_utc();
            let after = (wall + Duration::days(1))
                .and_utc()
                .with_timezone(&zone)
                .offset()
                .fix()
                .local_minus_utc();
            for offset in [before, after] {
                candidates
                    .insert(Utc.from_utc_datetime(&(wall - Duration::seconds(i64::from(offset)))));
            }
        }
    }
    let start = at
        .with_second(0)
        .and_then(|value| value.with_nanosecond(0))
        .unwrap_or(at);
    for step in 0..32i64 {
        let mut lo = start + Duration::hours(6 * step);
        let mut hi = lo + Duration::hours(6);
        let old_offset = lo.with_timezone(&zone).offset().fix().local_minus_utc();
        if hi.with_timezone(&zone).offset().fix().local_minus_utc() == old_offset {
            continue;
        }
        while hi - lo > Duration::minutes(1) {
            let mid = lo + (hi - lo) / 2;
            if mid.with_timezone(&zone).offset().fix().local_minus_utc() == old_offset {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        candidates.insert(hi);
    }
    let next_period = if period == "peak" { "base" } else { "peak" };
    for candidate in candidates {
        if candidate > at && peak_period(peak, candidate) == next_period {
            return (period, Some(candidate), Some(next_period.to_string()));
        }
    }
    (period, None, None)
}

async fn peak_statuses(
    pool: &PgPool,
    user_id: &str,
    now: DateTime<Utc>,
) -> Result<Vec<Value>, ApiError> {
    let rows = sqlx::query(
        "SELECT model, \
           to_char(effective_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS effective_at, \
           peak \
         FROM model_usage_prices WHERE user_id = $1 ORDER BY model ASC, effective_at DESC",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    type Version = (DateTime<Utc>, Option<Value>);
    let mut models: BTreeMap<String, Vec<Version>> = BTreeMap::new();
    for row in rows {
        let model: String = row.try_get("model")?;
        let effective_text: String = row.try_get("effective_at")?;
        let effective = parse_iso_utc(&effective_text).unwrap_or(now);
        let peak: Option<Value> = row.try_get("peak")?;
        models.entry(model).or_default().push((effective, peak));
    }
    let mut result = Vec::new();
    for (model, versions) in models {
        let Some((_, peak)) = versions
            .iter()
            .find(|(effective, _)| *effective <= now)
            .cloned()
        else {
            continue;
        };
        let (period, next_at, next_period) = match peak {
            Some(peak) if peak.is_object() => peak_status(&peak, now),
            _ => ("base".to_string(), None, None),
        };
        result.push(json!({
            "model": model,
            "period": period,
            "nextAt": next_at.map(crate::time::format_utc),
            "nextPeriod": next_period,
        }));
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// Session
// ---------------------------------------------------------------------------

fn alias_session_key(tool: &str, session_id: &str) -> String {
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
    crate::repo::auth::sha256_hex(session_id.as_bytes())
}

pub async fn session(
    pool: &PgPool,
    user_id: &str,
    tool: &str,
    session_id: &str,
) -> Result<Value, ApiError> {
    let native_key = crate::repo::auth::sha256_hex(session_id.as_bytes());
    let alias_key = alias_session_key(tool, session_id);
    let key = if native_key != alias_key {
        let exists: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM model_usage_records WHERE user_id = $1 AND tool = $2 \
             AND origin <> 'synthetic' AND session_key = $3 LIMIT 1",
        )
        .bind(user_id)
        .bind(tool)
        .bind(&native_key)
        .fetch_optional(pool)
        .await?;
        if exists.is_some() {
            native_key
        } else {
            alias_key
        }
    } else {
        native_key
    };
    let display = stored_display(pool, user_id).await?;
    let sql = format!(
        "{COVERED_CTE_SESSION} \
         SELECT turn_id, GROUPING(turn_id)::bigint AS is_total, {METRIC_SELECT} \
         FROM selected \
         GROUP BY GROUPING SETS ((), (turn_id)) \
         ORDER BY MIN(occurred_at), turn_id"
    );
    let rows = sqlx::query(&sql)
        .bind(user_id)
        .bind(tool)
        .bind(&key)
        .fetch_all(pool)
        .await?;
    let mut totals_map = Map::new();
    let mut cache_hit: Option<f64> = None;
    let mut turns = Vec::new();
    for row in &rows {
        let is_total: i64 = row.try_get("is_total")?;
        let (mut map, _, _) = metrics_from_row(row)?;
        if is_total == 1 {
            let hits: Option<i64> = row.try_get("cache_hits")?;
            let input: Option<i64> = row.try_get("cache_input")?;
            cache_hit = cache_hit_rate(hits, input);
            totals_map = map;
        } else {
            let turn_id: Option<String> = row.try_get("turn_id")?;
            if let Some(turn_id) = turn_id {
                map.insert("turnId".to_string(), json!(turn_id));
                turns.push(Value::Object(map));
            }
        }
    }
    Ok(json!({
        "display": display,
        "totals": Value::Object(totals_map),
        "cacheHitRate": cache_hit,
        "turns": turns,
    }))
}

const COVERED_CTE_SESSION: &str = "\
WITH covered AS ( \
  SELECT tool, session_key, source_day FROM model_usage_records \
  WHERE user_id = $1 AND session_key IS NOT NULL AND origin IN ('native', 'ledger') \
  GROUP BY tool, session_key, source_day \
), selected AS ( \
  SELECT r.* FROM model_usage_records r \
  WHERE r.user_id = $1 AND r.tool = $2 AND r.origin <> 'synthetic' AND r.session_key = $3 \
    AND (r.session_key IS NULL OR r.origin NOT IN ('ledger', 'splitrail') \
      OR NOT EXISTS (SELECT 1 FROM covered c \
        WHERE c.tool = r.tool AND c.session_key = r.session_key AND c.source_day = r.source_day)) \
)";

// ---------------------------------------------------------------------------
// Export facts
// ---------------------------------------------------------------------------

fn normalize_db_timestamp(text: &str) -> String {
    if let Ok(naive) = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f") {
        return crate::time::format_utc(Utc.from_utc_datetime(&naive));
    }
    text.to_string()
}

pub async fn export_facts(
    pool: &PgPool,
    user_id: &str,
    query: &ReportQuery,
    include_report: bool,
) -> Result<(Option<Value>, Vec<Value>), ApiError> {
    let now = Utc::now();
    let selection = prepare(pool, user_id, query, now).await?;
    let report = if include_report {
        Some(build_report(pool, user_id, query, &selection, now).await?)
    } else {
        None
    };
    let sql = format!(
        "{COVERED_CTE} \
         SELECT event_id, tool, origin, \
           to_char(occurred_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US') AS occurred_at, \
           precision, model, project, session_id, turn_id, channel, group_key, price_id, \
           price_period, cost_cny::text AS cost_cny, input_tokens, output_tokens, \
           cache_read_tokens, cache_write_tokens, reasoning_tokens, replies, calls, tool_calls, \
           file_reads, file_edits, shell_commands \
         FROM selected \
         ORDER BY occurred_at, tool, origin, event_id \
         LIMIT {}",
        MAX_EXPORT_FACTS + 1
    );
    let rows = bind_report(
        sqlx::query(&sql),
        user_id,
        &selection,
        selected_filters(query),
    )
    .fetch_all(pool)
    .await?;
    if rows.len() > MAX_EXPORT_FACTS {
        return Err(ApiError::unprocessable(format!(
            "export exceeds {MAX_EXPORT_FACTS} facts; narrow the filters"
        )));
    }
    let mut records = Vec::new();
    for row in &rows {
        let event_id: String = row.try_get("event_id")?;
        let tool: String = row.try_get("tool")?;
        let origin: String = row.try_get("origin")?;
        let at_text: String = row.try_get("occurred_at")?;
        let precision: String = row.try_get("precision")?;
        let model: Option<String> = row.try_get("model")?;
        let project: Option<String> = row.try_get("project")?;
        let session_id: Option<String> = row.try_get("session_id")?;
        let turn_id: Option<String> = row.try_get("turn_id")?;
        let channel: Option<String> = row.try_get("channel")?;
        let group_key: Option<String> = row.try_get("group_key")?;
        let price_id: Option<String> = row.try_get("price_id")?;
        let price_period: Option<String> = row.try_get("price_period")?;
        let cost_text: Option<String> = row.try_get("cost_cny")?;
        let mut map = Map::new();
        map.insert("id".to_string(), json!(event_id));
        map.insert("tool".to_string(), json!(tool));
        map.insert("origin".to_string(), json!(origin));
        map.insert("at".to_string(), json!(normalize_db_timestamp(&at_text)));
        map.insert("precision".to_string(), json!(precision));
        map.insert("model".to_string(), json!(model));
        map.insert("project".to_string(), json!(project));
        map.insert("sessionId".to_string(), json!(session_id));
        map.insert("turnId".to_string(), json!(turn_id));
        map.insert("channel".to_string(), json!(channel));
        map.insert("group".to_string(), json!(group_key));
        for (field, column) in COUNT_COLUMNS.iter() {
            let value: Option<i64> = row.try_get::<Option<i64>, _>(*column)?;
            map.insert((*field).to_string(), json!(value));
        }
        map.insert("priceId".to_string(), json!(price_id));
        map.insert("pricePeriod".to_string(), json!(price_period));
        map.insert(
            "costCny".to_string(),
            json!(money_text(cost_text.as_deref().unwrap_or("0"))),
        );
        records.push(Value::Object(map));
    }
    Ok((report, records))
}

// ---------------------------------------------------------------------------
// Admin usage report
// ---------------------------------------------------------------------------

fn parse_date_or_error(text: Option<&str>, label: &str) -> Result<Option<NaiveDate>, ApiError> {
    match text {
        None => Ok(None),
        Some(value) => NaiveDate::parse_from_str(value, "%Y-%m-%d")
            .map(Some)
            .map_err(|_| ApiError::unprocessable(format!("invalid {label} date"))),
    }
}

pub fn parse_admin_date(text: Option<&str>) -> Result<Option<NaiveDate>, ApiError> {
    parse_date_or_error(text, "query")
}

fn py_round(value: f64, digits: usize) -> f64 {
    format!("{:.*}", digits, value)
        .parse::<f64>()
        .unwrap_or(value)
}

#[derive(Default, Clone)]
struct Percentiles {
    p50: Option<i64>,
    p90: Option<i64>,
    p99: Option<i64>,
    samples: i64,
}

impl Percentiles {
    fn to_json(&self) -> Value {
        json!({
            "p50": self.p50,
            "p90": self.p90,
            "p99": self.p99,
            "samples": self.samples,
        })
    }
}

#[derive(Default, Clone)]
struct DayAgg {
    messages: i64,
    turns: i64,
    turns_failed: i64,
    approvals_requested: i64,
    approvals_resolved: i64,
    runtime_errors: i64,
    new_users: i64,
    users: BTreeSet<String>,
    sessions: i64,
    session_views: i64,
    sessions_viewed: i64,
    sessions_read_only: i64,
    connectors: i64,
    turn_durations: Percentiles,
}

#[derive(Default, Clone)]
struct RuntimeAgg {
    messages: i64,
    turns: i64,
    turns_failed: i64,
    runtime_errors: i64,
    sessions: i64,
    users: i64,
    turn_duration_p50: Option<i64>,
}

#[derive(Default, Clone)]
struct UsageSessionTotals {
    sessions: i64,
    sessions_viewed: i64,
    sessions_read_only: i64,
    session_views: i64,
}

#[derive(Default)]
struct InventoryView {
    users_total: i64,
    connectors_total: i64,
    seen_7d: i64,
    seen_30d: i64,
    by_os: BTreeMap<String, i64>,
    configured: BTreeMap<String, i64>,
    discovered: BTreeMap<String, i64>,
}

struct SnapshotRow {
    snapshot_date: String,
    metric_key: String,
    dimension: String,
    value: f64,
}

impl InventoryView {
    fn from_snapshots(rows: &[SnapshotRow]) -> Self {
        let mut scalars: HashMap<String, i64> = HashMap::new();
        let mut view = InventoryView::default();
        for row in rows {
            let value = row.value.round_ties_even() as i64;
            match row.metric_key.as_str() {
                "connectors.by_os" => {
                    let dimension = if row.dimension.is_empty() {
                        "unknown".to_string()
                    } else {
                        row.dimension.clone()
                    };
                    view.by_os.insert(dimension, value);
                }
                "runtimes.configured_connectors" => {
                    view.configured.insert(row.dimension.clone(), value);
                }
                "runtimes.discovered_connectors" => {
                    view.discovered.insert(row.dimension.clone(), value);
                }
                other => {
                    scalars.insert(other.to_string(), value);
                }
            }
        }
        view.users_total = scalars.get("users.total").copied().unwrap_or(0);
        view.connectors_total = scalars.get("connectors.total").copied().unwrap_or(0);
        view.seen_7d = scalars.get("connectors.seen_7d").copied().unwrap_or(0);
        view.seen_30d = scalars.get("connectors.seen_30d").copied().unwrap_or(0);
        view
    }
}

struct CountRow {
    local_date: String,
    local_hour: i64,
    event_type: String,
    runtime_type: Option<String>,
    outcome: Option<String>,
    count: i64,
}

struct UserDayRow {
    local_date: String,
    user_id: String,
    messages: i64,
}

struct UserActivity {
    days: Vec<UserDayRow>,
    hour_of_day: BTreeMap<i64, i64>,
}

struct SessionTotalsRow {
    local_date: Option<String>,
    sessions: i64,
    sessions_viewed: i64,
    sessions_read_only: i64,
    session_views: i64,
}

struct ConnectorTotalsRow {
    local_date: Option<String>,
    device_os: Option<String>,
    connectors: i64,
}

struct DurationRow {
    local_date: Option<String>,
    runtime_type: Option<String>,
    p50: Option<i64>,
    p90: Option<i64>,
    p99: Option<i64>,
    samples: i64,
}

impl DurationRow {
    fn percentiles(&self) -> Percentiles {
        Percentiles {
            p50: self.p50,
            p90: self.p90,
            p99: self.p99,
            samples: self.samples,
        }
    }
}

struct RuntimeReachRow {
    runtime_type: String,
    sessions: i64,
    users: i64,
}

struct Builder {
    tz: Tz,
    days: Vec<NaiveDate>,
    today: NaiveDate,
    daily: HashMap<String, DayAgg>,
    runtimes: HashMap<String, RuntimeAgg>,
    turn_outcomes: HashMap<String, i64>,
    approval_outcomes: HashMap<String, i64>,
    hour_messages: HashMap<i64, i64>,
    hour_users: BTreeMap<i64, i64>,
    user_days: HashMap<String, BTreeSet<i64>>,
    user_messages: HashMap<String, i64>,
    sessions: UsageSessionTotals,
    connectors: i64,
    os_online: HashMap<String, i64>,
    turn_durations: Percentiles,
    approval_durations: Percentiles,
    signups: Vec<(String, NaiveDate)>,
}

fn ordinal(date: NaiveDate) -> i64 {
    date.num_days_from_ce() as i64
}

impl Builder {
    fn new(tz: Tz, from: NaiveDate, to: NaiveDate, today: NaiveDate) -> Self {
        let mut days = Vec::new();
        let mut daily = HashMap::new();
        let mut date = from;
        while date <= to {
            days.push(date);
            daily.insert(date.format("%Y-%m-%d").to_string(), DayAgg::default());
            date += Duration::days(1);
        }
        Self {
            tz,
            days,
            today,
            daily,
            runtimes: HashMap::new(),
            turn_outcomes: HashMap::new(),
            approval_outcomes: HashMap::new(),
            hour_messages: HashMap::new(),
            hour_users: BTreeMap::new(),
            user_days: HashMap::new(),
            user_messages: HashMap::new(),
            sessions: UsageSessionTotals::default(),
            connectors: 0,
            os_online: HashMap::new(),
            turn_durations: Percentiles::default(),
            approval_durations: Percentiles::default(),
            signups: Vec::new(),
        }
    }

    fn runtime_mut(&mut self, key: &str) -> &mut RuntimeAgg {
        self.runtimes.entry(key.to_string()).or_default()
    }

    fn add_counts(&mut self, rows: &[CountRow]) {
        for row in rows {
            let runtime_key = row.runtime_type.clone();
            let outcome = row.outcome.clone().unwrap_or_else(|| "unknown".to_string());
            let Some(agg) = self.daily.get_mut(&row.local_date) else {
                continue;
            };
            match row.event_type.as_str() {
                "message.sent" => {
                    agg.messages += row.count;
                    *self.hour_messages.entry(row.local_hour).or_insert(0) += row.count;
                    if let Some(key) = runtime_key {
                        self.runtime_mut(&key).messages += row.count;
                    }
                }
                "turn.ended" => {
                    agg.turns += row.count;
                    *self.turn_outcomes.entry(outcome.clone()).or_insert(0) += row.count;
                    let failed = if outcome == "failed" { row.count } else { 0 };
                    agg.turns_failed += failed;
                    if let Some(key) = runtime_key {
                        let runtime = self.runtime_mut(&key);
                        runtime.turns += row.count;
                        runtime.turns_failed += failed;
                    }
                }
                "approval.requested" => {
                    agg.approvals_requested += row.count;
                }
                "approval.resolved" => {
                    agg.approvals_resolved += row.count;
                    *self.approval_outcomes.entry(outcome).or_insert(0) += row.count;
                }
                "runtime.error" => {
                    agg.runtime_errors += row.count;
                    if let Some(key) = runtime_key {
                        self.runtime_mut(&key).runtime_errors += row.count;
                    }
                }
                _ => {}
            }
        }
    }

    fn add_users(&mut self, activity: &UserActivity) {
        for row in &activity.days {
            if let Ok(date) = NaiveDate::parse_from_str(&row.local_date, "%Y-%m-%d") {
                self.user_days
                    .entry(row.user_id.clone())
                    .or_default()
                    .insert(ordinal(date));
            }
            if let Some(agg) = self.daily.get_mut(&row.local_date) {
                agg.users.insert(row.user_id.clone());
                *self.user_messages.entry(row.user_id.clone()).or_insert(0) += row.messages;
            }
        }
        self.hour_users = activity.hour_of_day.clone();
    }

    fn add_sessions(&mut self, rows: &[SessionTotalsRow]) {
        for row in rows {
            match &row.local_date {
                None => {
                    self.sessions = UsageSessionTotals {
                        sessions: row.sessions,
                        sessions_viewed: row.sessions_viewed,
                        sessions_read_only: row.sessions_read_only,
                        session_views: row.session_views,
                    };
                }
                Some(date) => {
                    if let Some(agg) = self.daily.get_mut(date) {
                        agg.sessions = row.sessions;
                        agg.session_views = row.session_views;
                        agg.sessions_viewed = row.sessions_viewed;
                        agg.sessions_read_only = row.sessions_read_only;
                    }
                }
            }
        }
    }

    fn add_runtime_reach(&mut self, rows: &[RuntimeReachRow]) {
        for row in rows {
            let runtime = self.runtime_mut(&row.runtime_type);
            runtime.sessions = row.sessions;
            runtime.users = row.users;
        }
    }

    fn add_connectors(&mut self, rows: &[ConnectorTotalsRow]) {
        for row in rows {
            match (&row.local_date, &row.device_os) {
                (Some(date), _) => {
                    if let Some(agg) = self.daily.get_mut(date) {
                        agg.connectors = row.connectors;
                    }
                }
                (None, Some(os)) => {
                    self.os_online.insert(os.clone(), row.connectors);
                }
                (None, None) => {
                    self.connectors = row.connectors;
                }
            }
        }
    }

    fn add_turn_durations(&mut self, rows: &[DurationRow]) {
        for row in rows {
            match (&row.local_date, &row.runtime_type) {
                (Some(date), _) => {
                    if let Some(agg) = self.daily.get_mut(date) {
                        agg.turn_durations = row.percentiles();
                    }
                }
                (None, Some(runtime)) => {
                    self.runtime_mut(runtime).turn_duration_p50 = row.p50;
                }
                (None, None) => {
                    self.turn_durations = row.percentiles();
                }
            }
        }
    }

    fn add_approval_durations(&mut self, rows: &[DurationRow]) {
        for row in rows {
            if row.local_date.is_none() && row.runtime_type.is_none() {
                self.approval_durations = row.percentiles();
            }
        }
    }

    fn add_new_users(&mut self, rows: &[(String, String)]) {
        for (user_id, created_at) in rows {
            let Some(parsed) = parse_iso_utc(created_at) else {
                continue;
            };
            let signup = parsed.with_timezone(&self.tz).date_naive();
            let key = signup.format("%Y-%m-%d").to_string();
            if let Some(agg) = self.daily.get_mut(&key) {
                agg.new_users += 1;
                self.signups.push((user_id.clone(), signup));
            }
        }
    }
}

fn percentile_rank(ordered: &[i64], fraction: f64) -> i64 {
    if ordered.is_empty() {
        return 0;
    }
    let raw = (ordered.len() as f64 * fraction).ceil() as i64 - 1;
    ordered[raw.max(0).min(ordered.len() as i64 - 1) as usize]
}

fn percentile_lower(ordered: &[i64], fraction: f64) -> i64 {
    if ordered.is_empty() {
        return 0;
    }
    let raw = ((ordered.len() - 1) as f64 * fraction) as i64;
    ordered[raw.max(0).min(ordered.len() as i64 - 1) as usize]
}

fn segments(user_messages: &HashMap<String, i64>) -> Vec<Value> {
    let mut positive: Vec<i64> = user_messages
        .values()
        .copied()
        .filter(|value| *value > 0)
        .collect();
    positive.sort();
    let light_max = if positive.is_empty() {
        1
    } else {
        percentile_rank(&positive, 0.5).max(1)
    };
    let medium_max = if positive.is_empty() {
        light_max
    } else {
        percentile_rank(&positive, 0.8).max(light_max)
    };
    let mut light = 0i64;
    let mut medium = 0i64;
    let mut heavy = 0i64;
    for value in positive {
        if value <= light_max {
            light += 1;
        } else if value <= medium_max {
            medium += 1;
        } else {
            heavy += 1;
        }
    }
    vec![
        json!({"segment": "light", "min": 1, "max": light_max, "count": light}),
        json!({
            "segment": "medium",
            "min": light_max + 1,
            "max": medium_max.max(light_max + 1),
            "count": medium,
        }),
        json!({"segment": "heavy", "min": medium_max + 1, "max": Value::Null, "count": heavy}),
    ]
}

fn histogram(user_messages: &HashMap<String, i64>) -> Vec<Value> {
    let mut values: Vec<i64> = user_messages.values().copied().collect();
    values.sort();
    let positive: Vec<i64> = values.iter().copied().filter(|value| *value > 0).collect();
    let mut edges: BTreeSet<i64> = BTreeSet::new();
    edges.insert(1);
    if !positive.is_empty() {
        for fraction in [0.5, 0.8, 0.95] {
            let edge = percentile_lower(&positive, fraction);
            if edge >= 1 {
                edges.insert(edge);
            }
        }
    }
    let edges: Vec<i64> = edges.into_iter().filter(|edge| *edge >= 1).collect();
    let mut buckets: Vec<(i64, Option<i64>)> = vec![(0, Some(0))];
    for (index, edge) in edges.iter().enumerate() {
        let upper = if index + 1 < edges.len() {
            Some(edges[index + 1] - 1)
        } else {
            None
        };
        if let Some(upper) = upper {
            if upper < *edge {
                continue;
            }
        }
        buckets.push((*edge, upper));
    }
    let mut result = Vec::new();
    for (low, high) in buckets {
        let count = values
            .iter()
            .filter(|value| **value >= low && high.map(|upper| **value <= upper).unwrap_or(true))
            .count() as i64;
        let label = match high {
            Some(upper) if upper == low => low.to_string(),
            None => format!("{low}+"),
            Some(upper) => format!("{low}-{upper}"),
        };
        result.push(json!({"label": label, "min": low, "max": high, "count": count}));
    }
    result
}

fn retained_share(
    members: &[(String, NaiveDate)],
    user_days: &HashMap<String, BTreeSet<i64>>,
    horizon: i64,
    today: NaiveDate,
) -> Option<f64> {
    let mut eligible = 0i64;
    let mut retained = 0i64;
    for (user_id, signup) in members {
        if *signup + Duration::days(horizon) > today {
            continue;
        }
        eligible += 1;
        let Some(days) = user_days.get(user_id) else {
            continue;
        };
        let start = ordinal(*signup) + 1;
        let end = ordinal(*signup) + horizon;
        if days.range(start..=end).next().is_some() {
            retained += 1;
        }
    }
    if eligible == 0 {
        return None;
    }
    Some(py_round(retained as f64 / eligible as f64, 4))
}

fn retention(
    signups: &[(String, NaiveDate)],
    user_days: &HashMap<String, BTreeSet<i64>>,
    today: NaiveDate,
) -> Vec<Value> {
    let mut cohorts: BTreeMap<NaiveDate, Vec<(String, NaiveDate)>> = BTreeMap::new();
    for (user_id, signup) in signups {
        let week_start = *signup - Duration::days(signup.weekday().num_days_from_monday() as i64);
        cohorts
            .entry(week_start)
            .or_default()
            .push((user_id.clone(), *signup));
    }
    let mut result = Vec::new();
    for (week_start, members) in cohorts {
        let week_end = week_start + Duration::days(6);
        result.push(json!({
            "cohortStart": week_start.format("%Y-%m-%d").to_string(),
            "cohortEnd": week_end.format("%Y-%m-%d").to_string(),
            "cohortSize": members.len(),
            "d1": retained_share(&members, user_days, 1, today),
            "d7": retained_share(&members, user_days, 7, today),
            "d30": retained_share(&members, user_days, 30, today),
        }));
    }
    result
}

fn outcome_rows(counts: &HashMap<String, i64>, order: &[&str]) -> Vec<Value> {
    let mut result: Vec<Value> = order
        .iter()
        .map(|key| {
            json!({
                "outcome": *key,
                "count": counts.get(*key).copied().unwrap_or(0),
            })
        })
        .collect();
    let mut extra: Vec<&String> = counts
        .keys()
        .filter(|key| !order.contains(&key.as_str()))
        .collect();
    extra.sort();
    for key in extra {
        result.push(json!({
            "outcome": key,
            "count": counts.get(key).copied().unwrap_or(0),
        }));
    }
    result
}

fn mark(diff: &mut BTreeMap<i64, i64>, lo: i64, hi: i64, start: i64, end: i64) {
    let lo = lo.max(start);
    let hi = hi.min(end);
    if lo > hi {
        return;
    }
    *diff.entry(lo).or_insert(0) += 1;
    *diff.entry(hi + 1).or_insert(0) -= 1;
}

fn rolling_active_counts(
    user_days: &HashMap<String, BTreeSet<i64>>,
    window: i64,
    start: i64,
    end: i64,
) -> BTreeMap<i64, i64> {
    let mut diff: BTreeMap<i64, i64> = BTreeMap::new();
    for days in user_days.values() {
        let mut current_lo: Option<i64> = None;
        let mut current_hi = 0i64;
        for &day in days {
            let lo = day;
            let hi = day + window - 1;
            match current_lo {
                None => {
                    current_lo = Some(lo);
                    current_hi = hi;
                }
                Some(_) if lo <= current_hi + 1 => {
                    current_hi = current_hi.max(hi);
                }
                Some(current) => {
                    mark(&mut diff, current, current_hi, start, end);
                    current_lo = Some(lo);
                    current_hi = hi;
                }
            }
        }
        if let Some(lo) = current_lo {
            mark(&mut diff, lo, current_hi, start, end);
        }
    }
    let mut result = BTreeMap::new();
    let mut running = 0i64;
    for ord in start..=end {
        running += diff.get(&ord).copied().unwrap_or(0);
        result.insert(ord, running);
    }
    result
}

async fn admin_inventory_live(
    pool: &PgPool,
    now: DateTime<Utc>,
) -> Result<InventoryView, ApiError> {
    let seen_7d = crate::time::format_utc(now - Duration::days(7));
    let seen_30d = crate::time::format_utc(now - Duration::days(30));
    let row = sqlx::query(
        "SELECT \
           (SELECT COUNT(*) FROM users)::bigint AS users_total, \
           (SELECT COUNT(*) FROM connectors WHERE revoked = 0)::bigint AS connectors_total, \
           (SELECT COUNT(*) FROM connectors WHERE revoked = 0 AND last_seen_at >= $1)::bigint AS seen_7d, \
           (SELECT COUNT(*) FROM connectors WHERE revoked = 0 AND last_seen_at >= $2)::bigint AS seen_30d",
    )
    .bind(&seen_7d)
    .bind(&seen_30d)
    .fetch_one(pool)
    .await?;
    let mut view = InventoryView {
        users_total: row.try_get("users_total")?,
        connectors_total: row.try_get("connectors_total")?,
        seen_7d: row.try_get("seen_7d")?,
        seen_30d: row.try_get("seen_30d")?,
        ..InventoryView::default()
    };
    let rows = sqlx::query(
        "SELECT COALESCE(device_os, 'unknown') AS os, COUNT(*)::bigint AS count \
         FROM connectors WHERE revoked = 0 GROUP BY device_os",
    )
    .fetch_all(pool)
    .await?;
    for row in rows {
        let os: String = row.try_get("os")?;
        let count: i64 = row.try_get("count")?;
        view.by_os.insert(os, count);
    }
    let rows = sqlx::query(
        "SELECT d.runtime_type, COUNT(DISTINCT d.connector_id)::bigint AS count \
         FROM device_runtimes d JOIN connectors c ON c.id = d.connector_id \
         WHERE c.revoked = 0 AND d.config_json IS NOT NULL GROUP BY d.runtime_type",
    )
    .fetch_all(pool)
    .await?;
    for row in rows {
        let runtime: String = row.try_get("runtime_type")?;
        let count: i64 = row.try_get("count")?;
        view.configured.insert(runtime, count);
    }
    let rows = sqlx::query(
        "SELECT r.runtime_type, COUNT(DISTINCT r.connector_id)::bigint AS count \
         FROM connector_runtime_types r JOIN connectors c ON c.id = r.connector_id \
         WHERE c.revoked = 0 AND r.present = 1 GROUP BY r.runtime_type",
    )
    .fetch_all(pool)
    .await?;
    for row in rows {
        let runtime: String = row.try_get("runtime_type")?;
        let count: i64 = row.try_get("count")?;
        view.discovered.insert(runtime, count);
    }
    Ok(view)
}

async fn admin_duration_rows(
    pool: &PgPool,
    range_start: &str,
    range_end: &str,
    timezone: &str,
    event_type: &str,
    outcomes: Option<Vec<String>>,
) -> Result<Vec<DurationRow>, ApiError> {
    let rows = sqlx::query(
        "WITH events AS ( \
           SELECT (((e.hour_bucket || ':00:00+00:00')::timestamptz AT TIME ZONE $5)::date) AS local_date, \
             COALESCE(e.runtime_type, '') AS runtime_type, e.duration_ms \
           FROM usage_events e \
           WHERE e.hour_bucket >= $1 AND e.hour_bucket < $2 AND e.event_type = $3 \
             AND e.duration_ms IS NOT NULL \
             AND ($4::text[] IS NULL OR e.outcome = ANY($4::text[])) \
         ) \
         SELECT local_date::text AS local_date, runtime_type, \
           percentile_disc(0.5) WITHIN GROUP (ORDER BY duration_ms)::bigint AS p50, \
           percentile_disc(0.9) WITHIN GROUP (ORDER BY duration_ms)::bigint AS p90, \
           percentile_disc(0.99) WITHIN GROUP (ORDER BY duration_ms)::bigint AS p99, \
           COUNT(*)::bigint AS samples \
         FROM events \
         GROUP BY GROUPING SETS ((local_date), (runtime_type), ()) \
         HAVING COUNT(*) > 0",
    )
    .bind(range_start)
    .bind(range_end)
    .bind(event_type)
    .bind(outcomes)
    .bind(timezone)
    .fetch_all(pool)
    .await?;
    let mut result = Vec::new();
    for row in rows {
        let runtime_type: Option<String> = row.try_get("runtime_type")?;
        if runtime_type.as_deref() == Some("") {
            continue;
        }
        result.push(DurationRow {
            local_date: row.try_get("local_date")?,
            runtime_type,
            p50: row.try_get("p50")?,
            p90: row.try_get("p90")?,
            p99: row.try_get("p99")?,
            samples: row.try_get("samples")?,
        });
    }
    Ok(result)
}

pub async fn admin_report(
    pool: &PgPool,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    timezone: &str,
) -> Result<Value, ApiError> {
    let tz = Tz::from_str(timezone)
        .map_err(|_| ApiError::unprocessable(format!("unsupported timezone: {timezone}")))?;
    let now = Utc::now();
    let today_local = now.with_timezone(&tz).date_naive();
    let target_to = to.unwrap_or(today_local);
    let target_from = from.unwrap_or(target_to - Duration::days(29));
    if target_from > target_to {
        return Err(ApiError::unprocessable(
            "from date must be before or equal to to date",
        ));
    }
    if (target_to - target_from).num_days() + 1 > 366 {
        return Err(ApiError::unprocessable("range must not exceed 366 days"));
    }
    let from_date = target_from;
    let to_date = target_to;

    let range_start = hour_key(&tz, from_date);
    let range_end = hour_key(&tz, to_date + Duration::days(1));
    let wide_start_date = from_date - Duration::days(29);
    let wide_end_date = (to_date + Duration::days(30)).min(today_local.max(to_date));
    let wide_start = hour_key(&tz, wide_start_date);
    let wide_end = hour_key(&tz, wide_end_date + Duration::days(1));

    // Counts.
    let rows = sqlx::query(
        "SELECT (((h.hour_bucket || ':00:00+00:00')::timestamptz AT TIME ZONE $3)::date)::text AS local_date, \
           EXTRACT(HOUR FROM ((h.hour_bucket || ':00:00+00:00')::timestamptz AT TIME ZONE $3))::bigint AS local_hour, \
           h.event_type, h.runtime_type, h.outcome, h.count \
         FROM usage_hourly_counts h \
         WHERE h.hour_bucket >= $1 AND h.hour_bucket < $2",
    )
    .bind(&range_start)
    .bind(&range_end)
    .bind(timezone)
    .fetch_all(pool)
    .await?;
    let counts: Vec<CountRow> = rows
        .iter()
        .map(|row| -> Result<CountRow, sqlx::Error> {
            let runtime: String = row.try_get("runtime_type")?;
            let outcome: String = row.try_get("outcome")?;
            Ok(CountRow {
                local_date: row.try_get("local_date")?,
                local_hour: row.try_get("local_hour")?,
                event_type: row.try_get("event_type")?,
                runtime_type: if runtime.is_empty() {
                    None
                } else {
                    Some(runtime)
                },
                outcome: if outcome.is_empty() {
                    None
                } else {
                    Some(outcome)
                },
                count: row.try_get("count")?,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    // User activity over the wide window.
    let rows = sqlx::query(
        "WITH hourly AS ( \
           SELECT h.hour_bucket, h.user_id, h.messages, \
             (((h.hour_bucket || ':00:00+00:00')::timestamptz AT TIME ZONE $5)::date) AS local_date, \
             EXTRACT(HOUR FROM ((h.hour_bucket || ':00:00+00:00')::timestamptz AT TIME ZONE $5))::bigint AS local_hour \
           FROM usage_hourly_users h WHERE h.hour_bucket >= $3 AND h.hour_bucket < $4 \
         ) \
         SELECT local_date::text AS local_date, local_hour, user_id, \
           SUM(messages)::bigint AS messages, \
           COUNT(DISTINCT user_id) FILTER (WHERE hour_bucket >= $1 AND hour_bucket < $2)::bigint AS users \
         FROM hourly GROUP BY GROUPING SETS ((local_date, user_id), (local_hour))",
    )
    .bind(&range_start)
    .bind(&range_end)
    .bind(&wide_start)
    .bind(&wide_end)
    .bind(timezone)
    .fetch_all(pool)
    .await?;
    let mut activity = UserActivity {
        days: Vec::new(),
        hour_of_day: BTreeMap::new(),
    };
    for row in &rows {
        let local_hour: Option<i64> = row.try_get("local_hour")?;
        let local_date: Option<String> = row.try_get("local_date")?;
        let user_id: Option<String> = row.try_get("user_id")?;
        let messages: i64 = row.try_get("messages")?;
        let users: i64 = row.try_get("users")?;
        if let Some(hour) = local_hour {
            activity.hour_of_day.insert(hour, users);
        } else if let (Some(date), Some(user)) = (local_date, user_id) {
            activity.days.push(UserDayRow {
                local_date: date,
                user_id: user,
                messages,
            });
        }
    }

    // Session totals.
    let rows = sqlx::query(
        "WITH hourly AS ( \
           SELECT h.session_id, h.messages, h.views, \
             (((h.hour_bucket || ':00:00+00:00')::timestamptz AT TIME ZONE $3)::date) AS local_date \
           FROM usage_hourly_sessions h WHERE h.hour_bucket >= $1 AND h.hour_bucket < $2 \
         ), per_session AS ( \
           SELECT local_date, session_id, SUM(messages)::bigint AS messages, SUM(views)::bigint AS views \
           FROM hourly GROUP BY GROUPING SETS ((local_date, session_id), (session_id)) \
         ) \
         SELECT local_date::text AS local_date, \
           COUNT(*) FILTER (WHERE messages > 0)::bigint AS sessions, \
           COUNT(*) FILTER (WHERE views > 0)::bigint AS sessions_viewed, \
           COUNT(*) FILTER (WHERE views > 0 AND messages <= 0)::bigint AS sessions_read_only, \
           COALESCE(SUM(views), 0)::bigint AS session_views \
         FROM per_session GROUP BY local_date",
    )
    .bind(&range_start)
    .bind(&range_end)
    .bind(timezone)
    .fetch_all(pool)
    .await?;
    let session_rows: Vec<SessionTotalsRow> = rows
        .iter()
        .map(|row| -> Result<SessionTotalsRow, sqlx::Error> {
            Ok(SessionTotalsRow {
                local_date: row.try_get("local_date")?,
                sessions: row.try_get("sessions")?,
                sessions_viewed: row.try_get("sessions_viewed")?,
                sessions_read_only: row.try_get("sessions_read_only")?,
                session_views: row.try_get("session_views")?,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    // Runtime reach.
    let rows = sqlx::query(
        "WITH sessions AS ( \
           SELECT runtime_type, COUNT(DISTINCT session_id)::bigint AS count \
           FROM usage_hourly_runtime_sessions WHERE hour_bucket >= $1 AND hour_bucket < $2 \
           GROUP BY runtime_type \
         ), users AS ( \
           SELECT runtime_type, COUNT(DISTINCT user_id)::bigint AS count \
           FROM usage_hourly_runtime_users WHERE hour_bucket >= $1 AND hour_bucket < $2 \
           GROUP BY runtime_type \
         ) \
         SELECT s.runtime_type, s.count::bigint AS sessions, COALESCE(u.count, 0)::bigint AS users \
         FROM sessions s LEFT JOIN users u ON u.runtime_type = s.runtime_type",
    )
    .bind(&range_start)
    .bind(&range_end)
    .fetch_all(pool)
    .await?;
    let reach: Vec<RuntimeReachRow> = rows
        .iter()
        .map(|row| -> Result<RuntimeReachRow, sqlx::Error> {
            Ok(RuntimeReachRow {
                runtime_type: row.try_get("runtime_type")?,
                sessions: row.try_get("sessions")?,
                users: row.try_get("users")?,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    // Connector totals.
    let rows = sqlx::query(
        "WITH local AS ( \
           SELECT (((h.hour_bucket || ':00:00+00:00')::timestamptz AT TIME ZONE $3)::date) AS local_date, \
             h.connector_id, COALESCE(h.device_os, 'unknown') AS device_os \
           FROM usage_hourly_connectors h WHERE h.hour_bucket >= $1 AND h.hour_bucket < $2 \
         ) \
         SELECT local_date::text AS local_date, device_os, COUNT(DISTINCT connector_id)::bigint AS connectors \
         FROM local GROUP BY GROUPING SETS ((local_date), (device_os), ())",
    )
    .bind(&range_start)
    .bind(&range_end)
    .bind(timezone)
    .fetch_all(pool)
    .await?;
    let connector_rows: Vec<ConnectorTotalsRow> = rows
        .iter()
        .map(|row| -> Result<ConnectorTotalsRow, sqlx::Error> {
            Ok(ConnectorTotalsRow {
                local_date: row.try_get("local_date")?,
                device_os: row.try_get("device_os")?,
                connectors: row.try_get("connectors")?,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let turn_durations = admin_duration_rows(
        pool,
        &range_start,
        &range_end,
        timezone,
        "turn.ended",
        Some(vec!["completed".to_string()]),
    )
    .await?;
    let approval_durations = admin_duration_rows(
        pool,
        &range_start,
        &range_end,
        timezone,
        "approval.resolved",
        None,
    )
    .await?;

    // New users within the local range.
    let created_start = utc_iso_of_day(&tz, from_date);
    let created_end = utc_iso_of_day(&tz, to_date + Duration::days(1));
    let rows = sqlx::query(
        "SELECT id, created_at::text AS created_at FROM users \
         WHERE created_at >= $1 AND created_at < $2",
    )
    .bind(&created_start)
    .bind(&created_end)
    .fetch_all(pool)
    .await?;
    let created_users: Vec<(String, String)> = rows
        .iter()
        .map(|row| -> Result<(String, String), sqlx::Error> {
            Ok((row.try_get("id")?, row.try_get("created_at")?))
        })
        .collect::<Result<Vec<_>, _>>()?;

    // Runtime display names (newest non-empty name per runtime type).
    let rows = sqlx::query(
        "SELECT DISTINCT ON (runtime_type) runtime_type, btrim(display_name) AS name \
         FROM connector_runtime_types WHERE btrim(display_name) <> '' \
         ORDER BY runtime_type, updated_at DESC",
    )
    .fetch_all(pool)
    .await?;
    let mut runtime_names: HashMap<String, String> = HashMap::new();
    for row in rows {
        runtime_names.insert(row.try_get("runtime_type")?, row.try_get("name")?);
    }

    let first_event: Option<String> =
        sqlx::query_scalar("SELECT MIN(hour_bucket) FROM usage_events")
            .fetch_one(pool)
            .await?;
    let first_event_date = first_event.map(|value| value.chars().take(10).collect::<String>());

    // Inventory snapshots.
    let rows = sqlx::query(
        "SELECT snapshot_date, metric_key, dimension, value FROM usage_inventory_snapshots \
         WHERE snapshot_date >= $1 AND snapshot_date <= $2",
    )
    .bind(from_date.format("%Y-%m-%d").to_string())
    .bind(to_date.format("%Y-%m-%d").to_string())
    .fetch_all(pool)
    .await?;
    let snapshots: Vec<SnapshotRow> = rows
        .iter()
        .map(|row| -> Result<SnapshotRow, sqlx::Error> {
            Ok(SnapshotRow {
                snapshot_date: row.try_get("snapshot_date")?,
                metric_key: row.try_get("metric_key")?,
                dimension: row.try_get("dimension")?,
                value: row.try_get("value")?,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;

    let generated_at = crate::time::utc_now();
    let (inventory, inventory_as_of) = if to_date < today_local {
        let key = to_date.format("%Y-%m-%d").to_string();
        let selected: Vec<SnapshotRow> = snapshots
            .iter()
            .filter(|row| row.snapshot_date == key)
            .map(|row| SnapshotRow {
                snapshot_date: row.snapshot_date.clone(),
                metric_key: row.metric_key.clone(),
                dimension: row.dimension.clone(),
                value: row.value,
            })
            .collect();
        if selected.is_empty() {
            (admin_inventory_live(pool, now).await?, "live".to_string())
        } else {
            (InventoryView::from_snapshots(&selected), key)
        }
    } else {
        (admin_inventory_live(pool, now).await?, "live".to_string())
    };

    let mut builder = Builder::new(tz, from_date, to_date, today_local);
    builder.add_counts(&counts);
    builder.add_users(&activity);
    builder.add_sessions(&session_rows);
    builder.add_runtime_reach(&reach);
    builder.add_connectors(&connector_rows);
    builder.add_turn_durations(&turn_durations);
    builder.add_approval_durations(&approval_durations);
    builder.add_new_users(&created_users);

    let response = builder.build(
        from_date,
        to_date,
        timezone,
        first_event_date,
        &inventory,
        &inventory_as_of,
        &snapshots,
        &runtime_names,
        &generated_at,
    );
    Ok(response)
}

impl Builder {
    #[allow(clippy::too_many_arguments)]
    fn build(
        &self,
        from_date: NaiveDate,
        to_date: NaiveDate,
        timezone: &str,
        first_event_date: Option<String>,
        inventory: &InventoryView,
        inventory_as_of: &str,
        snapshots: &[SnapshotRow],
        runtime_names: &HashMap<String, String>,
        server_time: &str,
    ) -> Value {
        let start_ord = ordinal(self.days[0]);
        let end_ord = ordinal(*self.days.last().unwrap());
        let wau = rolling_active_counts(&self.user_days, 7, start_ord, end_ord);
        let mau = rolling_active_counts(&self.user_days, 30, start_ord, end_ord);

        let mut daily = Vec::new();
        for day in &self.days {
            let key = day.format("%Y-%m-%d").to_string();
            let agg = self.daily.get(&key).cloned().unwrap_or_default();
            let ord = ordinal(*day);
            daily.push(json!({
                "date": key,
                "activeUsers": agg.users.len(),
                "newUsers": agg.new_users,
                "wau": wau.get(&ord).copied().unwrap_or(0),
                "mau": mau.get(&ord).copied().unwrap_or(0),
                "messages": agg.messages,
                "sessions": agg.sessions,
                "sessionViews": agg.session_views,
                "sessionsViewed": agg.sessions_viewed,
                "sessionsReadOnly": agg.sessions_read_only,
                "turns": agg.turns,
                "turnsFailed": agg.turns_failed,
                "turnDurationP50Ms": agg.turn_durations.p50,
                "turnDurationP90Ms": agg.turn_durations.p90,
                "approvalsRequested": agg.approvals_requested,
                "approvalsResolved": agg.approvals_resolved,
                "runtimeErrors": agg.runtime_errors,
                "connectorsOnline": agg.connectors,
            }));
        }

        let mut active_users: HashSet<&str> = HashSet::new();
        let mut total_messages = 0i64;
        let mut total_turns = 0i64;
        let mut total_failed = 0i64;
        let mut approvals_requested = 0i64;
        let mut approvals_resolved = 0i64;
        let mut runtime_errors = 0i64;
        let mut total_active = 0i64;
        let mut new_users = 0i64;
        for day in &self.days {
            let key = day.format("%Y-%m-%d").to_string();
            let Some(agg) = self.daily.get(&key) else {
                continue;
            };
            for user in &agg.users {
                active_users.insert(user.as_str());
            }
            total_active += agg.users.len() as i64;
            new_users += agg.new_users;
            total_messages += agg.messages;
            total_turns += agg.turns;
            total_failed += agg.turns_failed;
            approvals_requested += agg.approvals_requested;
            approvals_resolved += agg.approvals_resolved;
            runtime_errors += agg.runtime_errors;
        }
        let last_ord = ordinal(*self.days.last().unwrap());
        let avg_dau = if self.days.is_empty() {
            0.0
        } else {
            py_round(total_active as f64 / self.days.len() as f64, 2)
        };
        let turn_failure_rate = if total_turns != 0 {
            Some(py_round(total_failed as f64 / total_turns as f64, 4))
        } else {
            None
        };
        let summary = json!({
            "activeUsers": active_users.len(),
            "newUsers": new_users,
            "avgDau": avg_dau,
            "wau": wau.get(&last_ord).copied().unwrap_or(0),
            "mau": mau.get(&last_ord).copied().unwrap_or(0),
            "totalUsers": inventory.users_total,
            "messages": total_messages,
            "sessions": self.sessions.sessions,
            "sessionViews": self.sessions.session_views,
            "sessionsViewed": self.sessions.sessions_viewed,
            "sessionsReadOnly": self.sessions.sessions_read_only,
            "turns": total_turns,
            "turnFailureRate": turn_failure_rate,
            "turnDurationMs": self.turn_durations.to_json(),
            "approvalsRequested": approvals_requested,
            "approvalsResolved": approvals_resolved,
            "approvalWaitMs": self.approval_durations.to_json(),
            "runtimeErrors": runtime_errors,
            "connectorsOnline": self.connectors,
            "totalConnectors": inventory.connectors_total,
        });

        let hour_of_day: Vec<Value> = (0..24i64)
            .map(|hour| {
                json!({
                    "hour": hour,
                    "messages": self.hour_messages.get(&hour).copied().unwrap_or(0),
                    "activeUsers": self.hour_users.get(&hour).copied().unwrap_or(0),
                })
            })
            .collect();

        let users = json!({
            "segments": segments(&self.user_messages),
            "messageHistogram": histogram(&self.user_messages),
            "retention": retention(&self.signups, &self.user_days, self.today),
        });

        let mut runtime_keys: BTreeSet<String> = self.runtimes.keys().cloned().collect();
        runtime_keys.extend(inventory.configured.keys().cloned());
        runtime_keys.extend(inventory.discovered.keys().cloned());
        let mut runtime_list: Vec<(String, RuntimeAgg)> = runtime_keys
            .into_iter()
            .map(|key| {
                let agg = self.runtimes.get(&key).cloned().unwrap_or_default();
                (key, agg)
            })
            .collect();
        runtime_list.sort_by(|a, b| b.1.messages.cmp(&a.1.messages).then_with(|| a.0.cmp(&b.0)));
        let runtimes: Vec<Value> = runtime_list
            .into_iter()
            .map(|(key, agg)| {
                json!({
                    "runtimeType": key,
                    "displayName": runtime_names.get(&key).cloned().unwrap_or_else(|| key.clone()),
                    "messages": agg.messages,
                    "sessions": agg.sessions,
                    "activeUsers": agg.users,
                    "turns": agg.turns,
                    "turnsFailed": agg.turns_failed,
                    "turnDurationP50Ms": agg.turn_duration_p50,
                    "runtimeErrors": agg.runtime_errors,
                    "configuredConnectors": inventory.configured.get(&key).copied().unwrap_or(0),
                    "discoveredConnectors": inventory.discovered.get(&key).copied().unwrap_or(0),
                })
            })
            .collect();

        let mut os_keys: BTreeSet<String> = inventory.by_os.keys().cloned().collect();
        os_keys.extend(self.os_online.keys().cloned());
        let mut os_list: Vec<String> = os_keys.into_iter().collect();
        os_list.sort_by(|a, b| {
            let ac = inventory.by_os.get(a).copied().unwrap_or(0);
            let bc = inventory.by_os.get(b).copied().unwrap_or(0);
            bc.cmp(&ac).then_with(|| a.cmp(b))
        });
        let by_os: Vec<Value> = os_list
            .into_iter()
            .map(|os| {
                json!({
                    "os": os,
                    "connectors": inventory.by_os.get(&os).copied().unwrap_or(0),
                    "connectorsOnline": self.os_online.get(&os).copied().unwrap_or(0),
                })
            })
            .collect();

        let mut inventory_by_date: BTreeMap<String, (i64, i64)> = BTreeMap::new();
        for row in snapshots {
            if row.metric_key == "users.total" || row.metric_key == "connectors.total" {
                let entry = inventory_by_date
                    .entry(row.snapshot_date.clone())
                    .or_insert((0, 0));
                if row.metric_key == "users.total" {
                    entry.0 = row.value.round_ties_even() as i64;
                } else {
                    entry.1 = row.value.round_ties_even() as i64;
                }
            }
        }
        let inventory_daily: Vec<Value> = inventory_by_date
            .into_iter()
            .map(|(date, (users, connectors))| {
                json!({"date": date, "users": users, "connectors": connectors})
            })
            .collect();
        let devices = json!({
            "totalConnectors": inventory.connectors_total,
            "connectorsSeen7d": inventory.seen_7d,
            "connectorsSeen30d": inventory.seen_30d,
            "byOs": by_os,
            "inventoryDaily": inventory_daily,
            "inventoryAsOf": inventory_as_of,
        });

        let quality = json!({
            "turnOutcomes": outcome_rows(
                &self.turn_outcomes,
                &["completed", "interrupted", "cancelled", "failed"]
            ),
            "turnDurationMs": self.turn_durations.to_json(),
            "approvalOutcomes": outcome_rows(
                &self.approval_outcomes,
                &["resolved", "closed", "expired", "cancelled", "failed"]
            ),
            "approvalWaitMs": self.approval_durations.to_json(),
            "runtimeErrors": runtime_errors,
        });

        json!({
            "range": {
                "fromDate": from_date.format("%Y-%m-%d").to_string(),
                "toDate": to_date.format("%Y-%m-%d").to_string(),
                "timezone": timezone,
                "dataSince": first_event_date,
                "generatedAt": server_time,
            },
            "summary": summary,
            "daily": daily,
            "hourOfDay": hour_of_day,
            "users": users,
            "runtimes": runtimes,
            "devices": devices,
            "quality": quality,
            "serverTime": server_time,
        })
    }
}

// ---------------------------------------------------------------------------
// Admin live
// ---------------------------------------------------------------------------

pub async fn admin_live(
    pool: &PgPool,
    connectors: &crate::repo::connector_rpc::ConnectorRegistry,
) -> Result<Value, ApiError> {
    let connector_ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM connectors WHERE revoked = 0")
            .fetch_all(pool)
            .await?;
    let mut online = 0i64;
    for id in &connector_ids {
        if connectors.is_online(id).await {
            online += 1;
        }
    }
    let running: i64 = sqlx::query_scalar("SELECT COUNT(*)::bigint FROM session_active_runs")
        .fetch_one(pool)
        .await?;
    let now = Utc::now();
    let since = crate::time::format_utc(now - Duration::minutes(15));
    let hour = since.chars().take(13).collect::<String>();
    let active: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT user_id)::bigint FROM usage_events \
         WHERE hour_bucket >= $1 AND occurred_at >= $2 AND user_id IS NOT NULL",
    )
    .bind(hour)
    .bind(&since)
    .fetch_one(pool)
    .await?;
    Ok(json!({
        "onlineConnectors": online,
        "totalConnectors": connector_ids.len() as i64,
        "runningTurns": running,
        "activeUsers15m": active,
        "serverTime": crate::time::utc_now(),
    }))
}
