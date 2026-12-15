//! Public and admin announcement settings, stored in `instance_settings`.

use crate::error::ApiError;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

const ANNOUNCEMENT_SETTING: &str = "public_announcement";

async fn require_admin(state: &AppState, headers: &HeaderMap) -> Result<String, ApiError> {
    let user_id = require_user(state, headers).await?;
    let user = crate::repo::auth::user_by_id(&state.pool, &user_id)
        .await?
        .ok_or_else(|| ApiError::unauthorized("invalid or expired access token"))?;
    if user.role != "admin" {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            json!("admin role required"),
        ));
    }
    Ok(user_id)
}

async fn stored(state: &AppState) -> Result<(bool, String, Option<String>), ApiError> {
    let raw = crate::repo::auth::instance_setting(&state.pool, ANNOUNCEMENT_SETTING).await?;
    let value: Value = raw
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null);
    Ok((
        value
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        value
            .get("markdown")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        value
            .get("publishedAt")
            .and_then(Value::as_str)
            .map(str::to_string),
    ))
}

fn no_store<T: IntoResponse>(body: T) -> Response {
    let mut response = body.into_response();
    response
        .headers_mut()
        .insert("cache-control", "no-store".parse().expect("valid header"));
    response
}

pub async fn public_announcement(State(state): State<AppState>) -> Response {
    match stored(&state).await {
        Ok((enabled, markdown, published_at)) => {
            if !enabled {
                return no_store(Json(json!({"announcement": null})));
            }
            match published_at {
                Some(published_at) => no_store(Json(json!({
                    "announcement": {"markdown": markdown, "publishedAt": published_at},
                }))),
                None => no_store(Json(json!({"announcement": null}))),
            }
        }
        Err(error) => no_store(error),
    }
}

pub async fn get_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    require_admin(&state, &headers).await?;
    let (enabled, markdown, published_at) = stored(&state).await?;
    Ok(no_store(Json(json!({
        "enabled": enabled,
        "markdown": markdown,
        "publishedAt": published_at,
    }))))
}

#[derive(Debug, Deserialize)]
pub struct AnnouncementUpdate {
    pub enabled: bool,
    #[serde(default)]
    pub markdown: String,
}

pub async fn update_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<AnnouncementUpdate>,
) -> Result<Response, ApiError> {
    require_admin(&state, &headers).await?;
    if payload.enabled && payload.markdown.trim().is_empty() {
        return Err(ApiError::unprocessable(
            "An enabled announcement must contain Markdown text",
        ));
    }
    if payload.markdown.chars().count() > 20_000 {
        return Err(ApiError::unprocessable(
            "markdown must be at most 20000 characters",
        ));
    }
    let (enabled, markdown, mut published_at) = stored(&state).await?;
    if enabled != payload.enabled || markdown != payload.markdown {
        if payload.enabled {
            let now = chrono::Utc::now();
            let base = published_at
                .as_deref()
                .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
                .map(|value| value.with_timezone(&chrono::Utc))
                .unwrap_or(now);
            let next = if published_at.is_some() {
                base.max(now) + chrono::Duration::milliseconds(1)
            } else {
                now
            };
            published_at = Some(next.to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        }
        let value = json!({
            "enabled": payload.enabled,
            "markdown": payload.markdown,
            "publishedAt": published_at,
        });
        let now = crate::time::utc_now();
        sqlx::query(
            "INSERT INTO instance_settings (key, value, updated_at) VALUES ($1, $2, $3) \
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, \
             updated_at = EXCLUDED.updated_at",
        )
        .bind(ANNOUNCEMENT_SETTING)
        .bind(serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_string()))
        .bind(&now)
        .execute(&state.pool)
        .await?;
    }
    Ok(no_store(Json(json!({
        "enabled": payload.enabled,
        "markdown": payload.markdown,
        "publishedAt": published_at,
    }))))
}
