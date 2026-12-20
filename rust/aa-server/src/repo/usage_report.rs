//! Model usage report, per-session and export reads.
//!
//! Ports Python `infra/repositories/model_usage_report.py`,
//! `core/model_usage_report.py` and `services/usage_report.py` (admin side).
//! Reporting reads use the effective-facts rule and aggregate in SQL.

use crate::error::ApiError;
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, Offset, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use rust_decimal::Decimal;
use rust_decimal::RoundingStrategy;
use serde_json::{json, Map, Value};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::str::FromStr;

const DEFAULT_TIME_ZONE: &str = "Asia/Shanghai";
const MAX_EXPORT_FACTS: usize = 100_000;
const MAX_CUSTOM_DAYS: i64 = 366;

pub const TOOLS: [&str; 5] = ["codex", "antigravity", "dsh", "raccoon", "trae"];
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
           (model), (tool), (project), (report_day, tool), (tool, model))"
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
    let mut day_tool_rows: Vec<PgRow> = Vec::new();
    let mut tool_model_rows: Vec<PgRow> = Vec::new();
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
            29 => day_tool_rows.push(row),
            57 => tool_model_rows.push(row),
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

    day_tool_rows.sort_by(|a, b| {
        let ad: Option<String> = a.try_get("report_day").unwrap_or(None);
        let bd: Option<String> = b.try_get("report_day").unwrap_or(None);
        let at: Option<String> = a.try_get("tool").unwrap_or(None);
        let bt: Option<String> = b.try_get("tool").unwrap_or(None);
        (ad, at).cmp(&(bd, bt))
    });
    let mut day_tools = Vec::new();
    for row in &day_tool_rows {
        let date: Option<String> = row.try_get("report_day")?;
        let tool: Option<String> = row.try_get("tool")?;
        let (mut map, _, _) = metrics_from_row(row)?;
        map.insert("date".to_string(), json!(date.unwrap_or_default()));
        map.insert("tool".to_string(), json!(tool.unwrap_or_default()));
        day_tools.push(Value::Object(map));
    }

    let rankings = json!({
        "models": rank_usage(model_rows, "model")?,
        "modelTools": rank_model_tools(tool_model_rows)?,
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
        "dayTools": day_tools,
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

/// Same model used by different agents stays on separate rows, so clients can
/// color each row by its agent and label it without merging usage.
fn rank_model_tools(rows: Vec<PgRow>) -> Result<Vec<Value>, ApiError> {
    struct Item {
        tool: String,
        model: String,
        map: Map<String, Value>,
        cost: Decimal,
        tokens: i64,
    }
    let mut items = Vec::new();
    for row in rows {
        let tool: Option<String> = row.try_get("tool")?;
        let model: Option<String> = row.try_get("model")?;
        let (Some(tool), Some(model)) = (tool, model) else {
            continue;
        };
        let (map, cost, tokens) = metrics_from_row(&row)?;
        items.push(Item {
            tool,
            model,
            map,
            cost,
            tokens,
        });
    }
    items.sort_by(|a, b| {
        b.tokens
            .cmp(&a.tokens)
            .then_with(|| b.cost.cmp(&a.cost))
            .then_with(|| a.tool.cmp(&b.tool))
            .then_with(|| a.model.cmp(&b.model))
    });
    items.truncate(12);
    let mut result = Vec::new();
    for item in items {
        let mut map = item.map;
        map.insert("tool".to_string(), json!(item.tool));
        map.insert("model".to_string(), json!(item.model));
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
    let model_token_rows = sqlx::query(
        "SELECT model, \
           COALESCE(SUM(COALESCE(input_tokens, 0) + COALESCE(output_tokens, 0) \
             + COALESCE(cache_read_tokens, 0) + COALESCE(cache_write_tokens, 0)), 0)::bigint AS tokens \
         FROM model_usage_records \
         WHERE user_id = $1 AND model IS NOT NULL \
         GROUP BY model",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    let mut model_tokens: HashMap<String, i64> = HashMap::new();
    for row in model_token_rows {
        let model: String = row.try_get("model")?;
        let tokens: i64 = row.try_get("tokens")?;
        model_tokens.insert(model, tokens);
    }
    let mut model_entries: Vec<(String, bool)> = options
        .get("models")
        .map(|values| {
            values
                .iter()
                .map(|(key, deleted)| (key.clone(), *deleted))
                .collect()
        })
        .unwrap_or_default();
    model_entries.sort_by(|a, b| {
        let ta = model_tokens.get(&a.0).copied().unwrap_or(0);
        let tb = model_tokens.get(&b.0).copied().unwrap_or(0);
        tb.cmp(&ta).then_with(|| a.0.cmp(&b.0))
    });
    let models: Vec<Value> = model_entries
        .iter()
        .map(|(key, deleted)| json!({"key": key, "deleted": deleted}))
        .collect();
    let tool_model_rows = sqlx::query(
        "SELECT tool, model, \
           COALESCE(SUM(COALESCE(input_tokens, 0) + COALESCE(output_tokens, 0) \
             + COALESCE(cache_read_tokens, 0) + COALESCE(cache_write_tokens, 0)), 0)::bigint AS tokens \
         FROM model_usage_records \
         WHERE user_id = $1 AND tool IS NOT NULL AND model IS NOT NULL \
         GROUP BY tool, model ORDER BY tool, tokens DESC, model",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    let mut tool_models: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in tool_model_rows {
        let tool: String = row.try_get("tool")?;
        let model: String = row.try_get("model")?;
        tool_models.entry(tool).or_default().push(model);
    }
    Ok(json!({
        "tools": build("tools"),
        "models": models,
        "projects": build("projects"),
        "channels": build("channels"),
        "groups": build("groups"),
        "toolModels": tool_models,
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
