//! Model usage account settings (`/api/v2/usage/settings`, `/usage/price`).
//!
//! Display, groups, channels and price versions are stored per user and read
//! back by the settings route. Reports remain their main consumer; the
//! one-off display/group/channel editors were removed.

use crate::error::ApiError;
use serde_json::{json, Value};
use sqlx::{PgPool, Row};

const DEFAULT_TIME_ZONE: &str = "Asia/Shanghai";

fn default_display() -> Value {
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

fn validate_key(value: &str, label: &str) -> Result<(), ApiError> {
    if value.is_empty() || value.chars().count() > 256 {
        return Err(ApiError::unprocessable(format!(
            "{label} must be 1-256 characters"
        )));
    }
    if value.chars().any(|character| {
        let code = character as u32;
        code <= 0x1f || code == 0x7f
    }) {
        return Err(ApiError::unprocessable(format!(
            "{label} must not contain control characters"
        )));
    }
    Ok(())
}

async fn lock_account(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: &str,
) -> Result<(), ApiError> {
    let disabled: Option<i32> =
        sqlx::query_scalar("SELECT disabled FROM users WHERE id = $1 FOR UPDATE")
            .bind(user_id)
            .fetch_optional(&mut **tx)
            .await?;
    match disabled {
        Some(0) => Ok(()),
        _ => Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            json!("account unavailable"),
        )),
    }
}

async fn display_value(pool: &PgPool, user_id: &str) -> Result<Value, ApiError> {
    let stored: Option<Value> =
        sqlx::query_scalar("SELECT settings FROM model_usage_display WHERE user_id = $1")
            .bind(user_id)
            .fetch_optional(pool)
            .await?;
    Ok(match stored {
        Some(value) if value.is_object() => value,
        _ => default_display(),
    })
}

fn price_version_from_row(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<String, _>("id"),
        "effectiveAt": row.get::<String, _>("effective_at"),
        "rates": row.get::<Value, _>("rates"),
        "peak": row.get::<Option<Value>, _>("peak"),
    })
}

async fn price_rows(pool: &PgPool, user_id: &str) -> Result<Vec<Value>, ApiError> {
    let rows = sqlx::query(
        "SELECT id, model, effective_at::text AS effective_at, rates, peak \
         FROM model_usage_prices WHERE user_id = $1 ORDER BY effective_at ASC",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    let mut versions: std::collections::BTreeMap<String, Vec<Value>> =
        std::collections::BTreeMap::new();
    for row in &rows {
        let model: String = row.get("model");
        versions
            .entry(model)
            .or_default()
            .push(price_version_from_row(row));
    }
    let used_models: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT model FROM model_usage_records \
         WHERE user_id = $1 AND model IS NOT NULL",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    for model in used_models {
        versions.entry(model).or_default();
    }
    Ok(versions
        .into_iter()
        .map(|(model, mut list)| {
            list.reverse();
            json!({"model": model, "versions": list})
        })
        .collect())
}

async fn channels(pool: &PgPool, user_id: &str) -> Result<Vec<Value>, ApiError> {
    let rows = sqlx::query(
        "SELECT key, group_key, deleted_at FROM model_usage_channels \
         WHERE user_id = $1 ORDER BY key ASC",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|row| {
            json!({
                "key": row.get::<String, _>("key"),
                "group": row.get::<Option<String>, _>("group_key"),
                "deleted": row.get::<Option<String>, _>("deleted_at").is_some(),
            })
        })
        .collect())
}

async fn groups(pool: &PgPool, user_id: &str) -> Result<Vec<Value>, ApiError> {
    let rows = sqlx::query(
        "SELECT key, deleted_at FROM model_usage_groups WHERE user_id = $1 ORDER BY key ASC",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|row| {
            json!({
                "key": row.get::<String, _>("key"),
                "deleted": row.get::<Option<String>, _>("deleted_at").is_some(),
            })
        })
        .collect())
}

pub async fn settings(pool: &PgPool, user_id: &str) -> Result<Value, ApiError> {
    Ok(json!({
        "display": display_value(pool, user_id).await?,
        "prices": price_rows(pool, user_id).await?,
        "channels": channels(pool, user_id).await?,
        "groups": groups(pool, user_id).await?,
    }))
}

pub async fn save_price(pool: &PgPool, user_id: &str, price: &Value) -> Result<Value, ApiError> {
    let model = price
        .get("model")
        .and_then(Value::as_str)
        .ok_or_else(|| ApiError::unprocessable("model is required"))?;
    validate_key(model, "model")?;
    let rates = price
        .get("rates")
        .cloned()
        .filter(Value::is_object)
        .ok_or_else(|| ApiError::unprocessable("rates must be an object"))?;
    let peak = price.get("peak").cloned().unwrap_or(Value::Null);
    let mut tx = pool.begin().await?;
    lock_account(&mut tx, user_id).await?;
    let previous = sqlx::query(
        "SELECT id, effective_at::text AS effective_at, rates, peak \
         FROM model_usage_prices WHERE user_id = $1 AND model = $2 \
         ORDER BY effective_at DESC LIMIT 1",
    )
    .bind(user_id)
    .bind(model)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(previous) = &previous {
        let previous_rates: Value = previous.get("rates");
        let previous_peak: Option<Value> = previous.get("peak");
        if previous_rates == rates && previous_peak.clone().unwrap_or(Value::Null) == peak {
            let version = price_version_from_row(previous);
            tx.commit().await?;
            return Ok(version);
        }
    }
    let is_first = previous.is_none();
    let now = chrono::Utc::now();
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO model_usage_prices (id, user_id, model, effective_at, rates, peak) \
         VALUES ($1, $2, $3, $4::timestamptz, $5::jsonb, $6::jsonb)",
    )
    .bind(&id)
    .bind(user_id)
    .bind(model)
    .bind(crate::time::format_utc(now))
    .bind(&rates)
    .bind((!peak.is_null()).then_some(&peak))
    .execute(&mut *tx)
    .await?;
    if is_first {
        fill_unpriced_usage(&mut tx, user_id, model, &id, &rates, &peak).await?;
    }
    tx.commit().await?;
    Ok(json!({"id": id, "effectiveAt": crate::time::format_utc(now), "rates": rates, "peak": peak}))
}

/// First configured price owns earlier unpriced facts, matching Python
/// `_fill_unpriced_usage`: repricing rewrites price id, period and charge in
/// place without touching the fact's identity or counts.
async fn fill_unpriced_usage(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: &str,
    model: &str,
    price_id: &str,
    rates: &Value,
    peak: &Value,
) -> Result<(), ApiError> {
    let rows = sqlx::query(
        "SELECT tool, origin, event_id, precision, input_tokens, output_tokens, \
         cache_read_tokens, cache_write_tokens, \
         to_char(occurred_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS occurred_at \
         FROM model_usage_records \
         WHERE user_id = $1 AND model = $2 AND price_id IS NULL",
    )
    .bind(user_id)
    .bind(model)
    .fetch_all(&mut **tx)
    .await?;
    let version = json!({"rates": rates, "peak": peak});
    for row in rows {
        let occurred_at: String = row.get("occurred_at");
        let at = chrono::DateTime::parse_from_rfc3339(&occurred_at)
            .map(|value| value.with_timezone(&chrono::Utc))
            .unwrap_or_else(|_| chrono::Utc::now());
        let precision: String = row.get("precision");
        let mut counts = [None; 11];
        counts[0] = row.get("input_tokens");
        counts[1] = row.get("output_tokens");
        counts[2] = row.get("cache_read_tokens");
        counts[3] = row.get("cache_write_tokens");
        let (cost, period) =
            crate::repo::usage_ingest::charge_for(&precision, at, &counts, &version);
        sqlx::query(
            "UPDATE model_usage_records SET price_id = $1, price_period = $2, cost_cny = $3::numeric \
             WHERE user_id = $4 AND tool = $5 AND origin = $6 AND event_id = $7",
        )
        .bind(price_id)
        .bind(&period)
        .bind(cost.to_string())
        .bind(user_id)
        .bind(row.get::<String, _>("tool"))
        .bind(row.get::<String, _>("origin"))
        .bind(row.get::<String, _>("event_id"))
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}
