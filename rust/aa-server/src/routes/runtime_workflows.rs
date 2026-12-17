//! `/api/v2/runtime-workflows/*` session routes.

use crate::error::ApiError;
use crate::repo::workflows;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Map, Value};

#[derive(Debug, Deserialize)]
pub struct TreeQuery {
    pub cursor: Option<String>,
}

pub async fn get_configuration(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(
        workflows::session_action(
            &state,
            &user_id,
            &session_id,
            "session.configuration.get",
            None,
            serde_json::Map::new(),
        )
        .await?,
    ))
}

pub async fn update_configuration(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let values = workflows::validate_configuration_update(&payload)?;
    Ok(Json(
        workflows::session_action(
            &state,
            &user_id,
            &session_id,
            "session.configuration.update",
            None,
            values,
        )
        .await?,
    ))
}

pub async fn session_tree(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Query(query): Query<TreeQuery>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let mut values = serde_json::Map::new();
    values.insert("limit".into(), json!(500));
    if let Some(cursor) = query.cursor.filter(|value| !value.is_empty()) {
        values.insert("cursor".into(), json!(cursor));
    }
    Ok(Json(
        workflows::session_action(&state, &user_id, &session_id, "session.tree", None, values)
            .await?,
    ))
}

pub async fn select_position(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let values = workflows::validate_position(&payload)?;
    Ok(Json(
        workflows::session_action(
            &state,
            &user_id,
            &session_id,
            "session.position.select",
            None,
            values,
        )
        .await?,
    ))
}

pub async fn close_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let values = workflows::validate_close(&payload)?;
    Ok(Json(
        workflows::session_action(&state, &user_id, &session_id, "session.close", None, values)
            .await?,
    ))
}

pub async fn agent_operation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let (values, capability) = workflows::validate_agent_operation(&payload)?;
    let result = workflows::session_action(
        &state,
        &user_id,
        &session_id,
        "session.agent.operate",
        Some(&capability),
        values,
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(result)))
}

pub async fn recover_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(session_id): Path<String>,
    Json(payload): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let values = workflows::validate_recover(&payload)?;
    let result = workflows::session_action(
        &state,
        &user_id,
        &session_id,
        "session.recover",
        None,
        values,
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(result)))
}

// ---------------------------------------------------------------------------
// Workspace preparation / creation workflows
// ---------------------------------------------------------------------------

fn invalid_field(message: &str) -> ApiError {
    ApiError::unprocessable(message)
}

fn check_unknown_fields(map: &Map<String, Value>, allowed: &[&str]) -> Result<(), ApiError> {
    if map.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(invalid_field("payload contains unknown fields"));
    }
    Ok(())
}

fn text_field(
    map: &Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
) -> Result<String, ApiError> {
    let value = map
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid_field(&format!("{key} must be a string")))?;
    let length = value.chars().count();
    if length < min || length > max {
        return Err(invalid_field(&format!(
            "{key} must be {min}-{max} characters"
        )));
    }
    Ok(value.to_string())
}

fn optional_text_field(
    map: &Map<String, Value>,
    key: &str,
    max: usize,
) -> Result<Option<String>, ApiError> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => {
            if value.chars().count() > max {
                return Err(invalid_field(&format!(
                    "{key} must be at most {max} characters"
                )));
            }
            Ok(Some(value.clone()))
        }
        Some(_) => Err(invalid_field(&format!("{key} must be a string"))),
    }
}

fn revision_field(map: &Map<String, Value>, key: &str) -> Result<i64, ApiError> {
    map.get(key)
        .and_then(Value::as_i64)
        .filter(|value| (0..=9_007_199_254_740_991).contains(value))
        .ok_or_else(|| invalid_field(&format!("{key} must be a non-negative integer")))
}

pub fn validate_prepare_request(payload: &Value) -> Result<Value, ApiError> {
    let map = payload
        .as_object()
        .ok_or_else(|| invalid_field("payload must be an object"))?;
    check_unknown_fields(
        map,
        &[
            "connectorId",
            "runtimeId",
            "projectId",
            "clientPreparationId",
        ],
    )?;
    Ok(json!({
        "connectorId": text_field(map, "connectorId", 1, 160)?,
        "runtimeId": text_field(map, "runtimeId", 1, 160)?,
        "projectId": text_field(map, "projectId", 1, 160)?,
        "clientPreparationId": text_field(map, "clientPreparationId", 1, 160)?,
    }))
}

fn validate_selections(value: &Value) -> Result<Value, ApiError> {
    let map = value
        .as_object()
        .ok_or_else(|| invalid_field("selections must be an object"))?;
    let mut out = Map::new();
    for (key, item) in map {
        if key != "model" && key != "permission" {
            return Err(invalid_field("selections keys must be model or permission"));
        }
        if !item.is_null() && !item.is_string() {
            return Err(invalid_field("selection values must be strings or null"));
        }
        out.insert(key.clone(), item.clone());
    }
    Ok(Value::Object(out))
}

fn validate_planning_intent(value: &Value) -> Result<Value, ApiError> {
    let map = value
        .as_object()
        .ok_or_else(|| invalid_field("planningIntent must be an object"))?;
    if map.keys().any(|key| key != "mode" && key != "operationId") {
        return Err(invalid_field("planningIntent contains unknown fields"));
    }
    if map.get("mode").and_then(Value::as_str) != Some("plan") {
        return Err(invalid_field("planningIntent.mode must be plan"));
    }
    Ok(json!({
        "mode": "plan",
        "operationId": text_field(map, "operationId", 1, 160)?,
    }))
}

fn validate_inline_attachment(raw: &Value) -> Result<Value, ApiError> {
    let map = raw
        .as_object()
        .ok_or_else(|| invalid_field("attachments must be objects"))?;
    let file_id = text_field(map, "fileId", 1, 64)?;
    let name = text_field(map, "name", 1, 512)?;
    let media_type = match map.get("mediaType") {
        None | Some(Value::Null) => "application/octet-stream".to_string(),
        Some(Value::String(value)) if value.chars().count() <= 255 => value.clone(),
        Some(_) => {
            return Err(invalid_field(
                "mediaType must be a string of at most 255 characters",
            ))
        }
    };
    let content_base64 = text_field(map, "contentBase64", 1, usize::MAX)?;
    let mut out = Map::new();
    out.insert("fileId".into(), json!(file_id));
    out.insert("name".into(), json!(name));
    out.insert("mediaType".into(), json!(media_type));
    if let Some(size) = map.get("size") {
        if !size.is_null() {
            let size = size
                .as_i64()
                .filter(|value| *value >= 0)
                .ok_or_else(|| invalid_field("attachment size must be a non-negative integer"))?;
            out.insert("size".into(), json!(size));
        }
    }
    if let Some(sha256) = map.get("sha256") {
        if !sha256.is_null() {
            let sha256 = sha256
                .as_str()
                .filter(|value| value.chars().count() <= 128)
                .ok_or_else(|| {
                    invalid_field("attachment sha256 must be a string of at most 128 characters")
                })?;
            out.insert("sha256".into(), json!(sha256));
        }
    }
    out.insert("contentBase64".into(), json!(content_base64));
    Ok(Value::Object(out))
}

pub fn validate_creation_request(payload: &Value) -> Result<Value, ApiError> {
    let map = payload
        .as_object()
        .ok_or_else(|| invalid_field("payload must be an object"))?;
    check_unknown_fields(
        map,
        &[
            "preparationId",
            "createOperationId",
            "expectedRevision",
            "catalogRevision",
            "selections",
            "configuration",
            "planningIntent",
            "clientMessageId",
            "content",
            "attachments",
            "title",
        ],
    )?;
    let preparation_id = text_field(map, "preparationId", 1, 160)?;
    let create_operation_id = text_field(map, "createOperationId", 1, 160)?;
    let expected_revision = revision_field(map, "expectedRevision")?;
    let catalog_revision = revision_field(map, "catalogRevision")?;
    let selections = validate_selections(
        map.get("selections")
            .ok_or_else(|| invalid_field("selections is required"))?,
    )?;
    let mut out = Map::new();
    out.insert("preparationId".into(), json!(preparation_id));
    out.insert("createOperationId".into(), json!(create_operation_id));
    out.insert("expectedRevision".into(), json!(expected_revision));
    out.insert("catalogRevision".into(), json!(catalog_revision));
    out.insert("selections".into(), selections);
    if let Some(configuration) = map.get("configuration") {
        if !configuration.is_null() {
            let configuration = configuration
                .as_object()
                .ok_or_else(|| invalid_field("configuration must be an object"))?;
            if configuration.len() > 128 {
                return Err(invalid_field(
                    "configuration must contain at most 128 entries",
                ));
            }
            for value in configuration.values() {
                if !(value.is_string() || value.is_boolean()) {
                    return Err(invalid_field(
                        "configuration values must be strings or booleans",
                    ));
                }
            }
            out.insert("configuration".into(), Value::Object(configuration.clone()));
        }
    }
    if let Some(intent) = map.get("planningIntent") {
        if !intent.is_null() {
            out.insert("planningIntent".into(), validate_planning_intent(intent)?);
        }
    }
    let client_message_id = text_field(map, "clientMessageId", 1, 160)?;
    let content = map
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid_field("content must be a string"))?;
    if content.chars().count() > 1_000_000 {
        return Err(invalid_field("content must be at most 1000000 characters"));
    }
    out.insert("clientMessageId".into(), json!(client_message_id));
    out.insert("content".into(), json!(content));
    let mut attachments = Vec::new();
    match map.get("attachments") {
        None | Some(Value::Null) => {}
        Some(Value::Array(items)) => {
            if items.len() > 10 {
                return Err(invalid_field("attachments must contain at most 10 items"));
            }
            for item in items {
                attachments.push(validate_inline_attachment(item)?);
            }
        }
        Some(_) => return Err(invalid_field("attachments must be an array")),
    }
    if !attachments.is_empty() {
        out.insert("attachments".into(), Value::Array(attachments.clone()));
    }
    if let Some(title) = optional_text_field(map, "title", 4096)? {
        out.insert("title".into(), json!(title));
    }
    if out.contains_key("planningIntent") && content.trim().is_empty() {
        return Err(invalid_field("请填写需要规划的任务。"));
    }
    if content.trim().is_empty() && attachments.is_empty() {
        return Err(invalid_field("消息和附件不能同时为空。"));
    }
    Ok(Value::Object(out))
}

pub fn validate_interaction_response(payload: &Value) -> Result<Value, ApiError> {
    let map = payload
        .as_object()
        .ok_or_else(|| invalid_field("payload must be an object"))?;
    check_unknown_fields(
        map,
        &[
            "interactionId",
            "requestRevision",
            "ownerGeneration",
            "responseOperationId",
            "actionId",
            "input",
        ],
    )?;
    let mut out = Map::new();
    out.insert(
        "interactionId".into(),
        json!(text_field(map, "interactionId", 1, 160)?),
    );
    let request_revision = map
        .get("requestRevision")
        .and_then(Value::as_i64)
        .filter(|value| *value >= 0)
        .ok_or_else(|| invalid_field("requestRevision must be a non-negative integer"))?;
    out.insert("requestRevision".into(), json!(request_revision));
    out.insert(
        "ownerGeneration".into(),
        json!(text_field(map, "ownerGeneration", 1, 160)?),
    );
    out.insert(
        "responseOperationId".into(),
        json!(text_field(map, "responseOperationId", 1, 160)?),
    );
    out.insert(
        "actionId".into(),
        json!(text_field(map, "actionId", 1, 160)?),
    );
    if let Some(input) = map.get("input") {
        if !input.is_null() {
            out.insert("input".into(), input.clone());
        }
    }
    Ok(Value::Object(out))
}

pub fn validate_cancel_request(payload: &Value) -> Result<String, ApiError> {
    let map = payload
        .as_object()
        .ok_or_else(|| invalid_field("payload must be an object"))?;
    check_unknown_fields(map, &["operationId"])?;
    text_field(map, "operationId", 1, 160)
}

fn validate_kind(kind: &str) -> Result<(), ApiError> {
    if kind != "preparation" && kind != "creation" {
        return Err(ApiError::unprocessable(
            "kind must be preparation or creation",
        ));
    }
    Ok(())
}

pub async fn prepare_workspace(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let request = validate_prepare_request(&payload)?;
    let view = crate::repo::runtime_workflows::prepare(&state, &user_id, &request).await?;
    Ok((StatusCode::ACCEPTED, Json(view)))
}

pub async fn begin_creation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<Value>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let request = validate_creation_request(&payload)?;
    let view = crate::repo::runtime_workflows::begin(&state, &user_id, &request).await?;
    Ok((StatusCode::ACCEPTED, Json(view)))
}

pub async fn get_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((kind, identifier)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    validate_kind(&kind)?;
    Ok(Json(
        crate::repo::runtime_workflows::get(&state, &user_id, &kind, &identifier).await?,
    ))
}

pub async fn respond_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((kind, identifier)): Path<(String, String)>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    validate_kind(&kind)?;
    let body = validate_interaction_response(&payload)?;
    Ok(Json(
        crate::repo::runtime_workflows::respond(&state, &user_id, &kind, &identifier, &body)
            .await?,
    ))
}

pub async fn cancel_workflow(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((kind, identifier)): Path<(String, String)>,
    Json(payload): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    validate_kind(&kind)?;
    let operation_id = validate_cancel_request(&payload)?;
    Ok(Json(
        crate::repo::runtime_workflows::cancel(&state, &user_id, &kind, &identifier, &operation_id)
            .await?,
    ))
}
