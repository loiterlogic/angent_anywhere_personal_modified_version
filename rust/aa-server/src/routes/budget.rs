//! Usage budget read/write endpoints.
//!
//! Budgets are rolling windows (`day` = today, `week` = 7d, `month` = 30d) and
//! reuse the authoritative usage report totals so currency conversion and peak
//! pricing stay in one place. Thresholds are returned once per period.

use crate::error::ApiError;
use crate::repo::usage_report::{self, ReportQuery};
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use rust_decimal::Decimal;
use serde_json::{json, Value};
use sqlx::Row;
use std::str::FromStr;

#[derive(Debug, Clone)]
struct BudgetRow {
    period: String,
    limit_cny: String,
    thresholds: Vec<i64>,
    enabled: bool,
    last_notified_period: Option<String>,
    last_notified_threshold: Option<i64>,
    updated_at: String,
}

fn report_period(period: &str) -> &'static str {
    match period {
        "day" => "today",
        "week" => "7d",
        _ => "30d",
    }
}

fn parse_thresholds(raw: Option<&str>) -> Vec<i64> {
    raw.and_then(|text| serde_json::from_str::<Vec<i64>>(text).ok())
        .unwrap_or_else(|| vec![80, 100])
}

async fn load_budget(state: &AppState, user_id: &str) -> Result<Option<BudgetRow>, ApiError> {
    let row = sqlx::query(
        "SELECT period, limit_cny::text AS limit_cny, thresholds_json, enabled, \
         last_notified_period, last_notified_threshold, updated_at \
         FROM usage_budgets WHERE user_id = $1",
    )
    .bind(user_id)
    .fetch_optional(&state.pool)
    .await?;
    Ok(row.map(|row| BudgetRow {
        period: row.get("period"),
        limit_cny: row.get("limit_cny"),
        thresholds: parse_thresholds(row.get::<Option<String>, _>("thresholds_json").as_deref()),
        enabled: row.get::<i32, _>("enabled") != 0,
        last_notified_period: row.get("last_notified_period"),
        last_notified_threshold: row.get("last_notified_threshold"),
        updated_at: row.get("updated_at"),
    }))
}

fn money(value: &Decimal) -> String {
    let text = format!("{value:.6}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

async fn budget_view(
    state: &AppState,
    user_id: &str,
    budget: Option<BudgetRow>,
) -> Result<Value, ApiError> {
    let Some(budget) = budget else {
        return Ok(json!({
            "budget": null,
            "spentCny": "0",
            "percent": 0.0,
            "thresholdReached": 0,
            "notify": false,
            "serverTime": crate::time::utc_now(),
        }));
    };
    let query = ReportQuery {
        period: report_period(&budget.period).to_string(),
        from_date: None,
        to_date: None,
        time_zone: None,
        tools: Vec::new(),
        models: Vec::new(),
        projects: Vec::new(),
        channels: Vec::new(),
        groups: Vec::new(),
    };
    let report = usage_report::report(&state.pool, user_id, &query).await?;
    let spent = report
        .get("totals")
        .and_then(|value| value.get("costCny"))
        .and_then(Value::as_str)
        .unwrap_or("0")
        .to_string();
    let spent_decimal = Decimal::from_str(&spent).unwrap_or(Decimal::ZERO);
    let limit = Decimal::from_str(&budget.limit_cny).unwrap_or(Decimal::ZERO);
    let percent = if limit > Decimal::ZERO {
        (spent_decimal / limit * Decimal::from(100))
            .round_dp_with_strategy(2, rust_decimal::RoundingStrategy::MidpointNearestEven)
    } else {
        Decimal::ZERO
    };
    let mut threshold_reached = 0i64;
    for threshold in &budget.thresholds {
        let threshold_value = Decimal::from(*threshold);
        if percent >= threshold_value {
            threshold_reached = threshold_reached.max(*threshold);
        }
    }
    let period_key = report
        .get("fromDate")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| report_period(&budget.period).to_string());
    let already_notified = budget.last_notified_period.as_deref() == Some(period_key.as_str())
        && budget
            .last_notified_threshold
            .is_some_and(|value| value >= threshold_reached);
    let notify = budget.enabled && threshold_reached > 0 && !already_notified;
    if notify {
        sqlx::query(
            "UPDATE usage_budgets SET last_notified_period = $2, \
             last_notified_threshold = $3, updated_at = $4 WHERE user_id = $1",
        )
        .bind(user_id)
        .bind(&period_key)
        .bind(threshold_reached)
        .bind(crate::time::utc_now())
        .execute(&state.pool)
        .await?;
    }
    Ok(json!({
        "budget": {
            "period": budget.period,
            "limitCny": money(&limit),
            "thresholds": budget.thresholds,
            "enabled": budget.enabled,
            "updatedAt": budget.updated_at,
        },
        "spentCny": spent,
        "percent": percent.to_string().parse::<f64>().unwrap_or(0.0),
        "periodKey": period_key,
        "thresholdReached": threshold_reached,
        "notify": notify,
        "serverTime": crate::time::utc_now(),
    }))
}

pub async fn read(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let budget = load_budget(&state, &user_id).await?;
    Ok(Json(budget_view(&state, &user_id, budget).await?))
}

pub async fn save(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let Some(object) = payload.as_object() else {
        return Err(ApiError::unprocessable("payload must be an object"));
    };
    if object.keys().any(|key| {
        !matches!(
            key.as_str(),
            "period" | "limitCny" | "thresholds" | "enabled"
        )
    }) {
        return Err(ApiError::unprocessable("payload contains unknown fields"));
    }
    let period = object
        .get("period")
        .and_then(Value::as_str)
        .unwrap_or("month");
    if !matches!(period, "day" | "week" | "month") {
        return Err(ApiError::unprocessable("period must be day, week or month"));
    }
    let limit = object
        .get("limitCny")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value > 0.0 && *value <= 1_000_000_000.0)
        .ok_or_else(|| ApiError::unprocessable("limitCny must be a positive number"))?;
    let thresholds: Vec<i64> = match object.get("thresholds") {
        None => vec![80, 100],
        Some(Value::Array(items)) => {
            if items.is_empty() || items.len() > 10 {
                return Err(ApiError::unprocessable(
                    "thresholds must contain 1 to 10 percentages",
                ));
            }
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                let value = item
                    .as_i64()
                    .filter(|value| (1..=1000).contains(value))
                    .ok_or_else(|| {
                        ApiError::unprocessable("threshold must be an integer between 1 and 1000")
                    })?;
                values.push(value);
            }
            values.sort_unstable();
            values.dedup();
            values
        }
        Some(_) => return Err(ApiError::unprocessable("thresholds must be an array")),
    };
    let enabled = match object.get("enabled") {
        None => true,
        Some(Value::Bool(value)) => *value,
        Some(_) => return Err(ApiError::unprocessable("enabled must be a boolean")),
    };
    let now = crate::time::utc_now();
    sqlx::query(
        "INSERT INTO usage_budgets (user_id, period, limit_cny, thresholds_json, enabled, \
         last_notified_period, last_notified_threshold, updated_at) \
         VALUES ($1, $2, $3::numeric, $4, $5, NULL, NULL, $6) \
         ON CONFLICT (user_id) DO UPDATE SET period = EXCLUDED.period, \
         limit_cny = EXCLUDED.limit_cny, thresholds_json = EXCLUDED.thresholds_json, \
         enabled = EXCLUDED.enabled, last_notified_period = NULL, \
         last_notified_threshold = NULL, updated_at = EXCLUDED.updated_at",
    )
    .bind(&user_id)
    .bind(period)
    .bind(format!("{limit:.6}"))
    .bind(serde_json::to_string(&thresholds).unwrap_or_else(|_| "[80,100]".to_string()))
    .bind(if enabled { 1 } else { 0 })
    .bind(&now)
    .execute(&state.pool)
    .await?;
    let budget = load_budget(&state, &user_id).await?;
    Ok(Json(budget_view(&state, &user_id, budget).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_budget_periods_to_report_windows() {
        assert_eq!(report_period("day"), "today");
        assert_eq!(report_period("week"), "7d");
        assert_eq!(report_period("month"), "30d");
    }
}
