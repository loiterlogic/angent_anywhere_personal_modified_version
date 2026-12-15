//! Runtime instance routes under `/api/v2/connectors/{connector_id}/runtimes`.
//!
//! CRUD, discovery state, active flags, config schema validation, secret
//! redaction and the `runtime.validateConfig` round trip mirror Python
//! `DeviceRuntimeService`.

use crate::error::ApiError;
use crate::repo::runtime_config;
use crate::repo::runtime_types;
use crate::routes::require_user;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const VALIDATE_TIMEOUT: Duration = Duration::from_secs(90);

/// Redact secret config values from any client-facing runtime view.
fn public(view: Value) -> Value {
    runtime_config::public_view(view)
}

/// Forward `runtime.validateConfig` for a config about to be saved.
async fn validate_with_connector(
    state: &AppState,
    runtime: &Value,
    config: &Value,
    secrets: &[String],
) -> Result<(), ApiError> {
    if !state
        .connectors
        .is_online(
            runtime
                .get("connectorId")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        )
        .await
    {
        return Ok(());
    }
    let runtime_type = runtime
        .get("runtimeType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let runtime_id = runtime
        .get("runtimeId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let name = runtime
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let updated_at = runtime
        .get("updatedAt")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = json!({
        "runtime": runtime_type,
        "runtimeId": runtime_id,
        "name": name,
        "config": config,
        "configRevision": crate::routes::runtime_control::config_revision(updated_at),
    });
    let connector_id = runtime
        .get("connectorId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match state
        .connectors
        .send_request(
            connector_id,
            "runtime.validateConfig",
            params,
            VALIDATE_TIMEOUT,
        )
        .await
    {
        Ok(_) => Ok(()),
        Err(crate::repo::connector_rpc::ConnectorRpcError::Remote { code, message }) => {
            let message = crate::repo::secret_fields::scrub(&message, secrets);
            if matches!(code.as_str(), "invalid_config" | "runtime_config_invalid") {
                Err(ApiError::coded(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    &code,
                    &message,
                ))
            } else {
                Err(ApiError::coded(
                    StatusCode::BAD_GATEWAY,
                    "runtime_upstream_error",
                    &message,
                ))
            }
        }
        Err(_) => Err(ApiError::coded(
            StatusCode::SERVICE_UNAVAILABLE,
            "connector_offline",
            "connector is offline",
        )),
    }
}

pub async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let runtimes = runtime_types::list_runtimes(&state.pool, &user_id, &connector_id).await?;
    Ok(Json(json!({
        "connectorId": connector_id,
        "runtimes": runtimes.into_iter().map(public).collect::<Vec<_>>(),
        "serverTime": crate::time::utc_now(),
    })))
}

pub async fn discover(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    crate::routes::runtime_types::refresh_discovery(&state, &user_id, &connector_id).await?;
    let runtimes = runtime_types::list_runtimes(&state.pool, &user_id, &connector_id).await?;
    Ok(Json(json!({
        "connectorId": connector_id,
        "runtimes": runtimes.into_iter().map(public).collect::<Vec<_>>(),
        "serverTime": crate::time::utc_now(),
    })))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeCreateRequest {
    pub runtime_type: String,
    pub name: String,
    #[serde(default)]
    pub config: Value,
    #[serde(default)]
    pub active: bool,
}

pub async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(connector_id): Path<String>,
    Json(payload): Json<RuntimeCreateRequest>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let submitted = if payload.config.is_null() {
        json!({})
    } else {
        payload.config
    };
    // Validate against the discovered type schema before creating the row.
    let runtime_type_view = runtime_types::list_connector_runtime_types(&state.pool, &connector_id)
        .await?
        .into_iter()
        .find(|view| {
            view.get("runtimeType").and_then(Value::as_str) == Some(payload.runtime_type.as_str())
        });
    let Some(runtime_type_view) = runtime_type_view else {
        return Err(ApiError::not_found("runtime type not found"));
    };
    let schema = runtime_config::require_schema(&runtime_type_view)?;
    runtime_config::validate_for_runtime(&submitted, &runtime_type_view, &schema, true)?;
    if !state.connectors.is_online(&connector_id).await {
        return Err(ApiError::coded(
            StatusCode::SERVICE_UNAVAILABLE,
            "connector_offline",
            "connector is offline",
        ));
    }
    let (runtime, created) = runtime_types::create_runtime(
        &state.pool,
        &user_id,
        &connector_id,
        &payload.runtime_type,
        &payload.name,
        &submitted,
        payload.active,
    )
    .await?;
    if created {
        let secrets = crate::repo::secret_fields::secret_values(
            Some(&submitted),
            &crate::repo::secret_fields::secret_paths(
                Some(&schema),
                runtime_type_view.get("uiSchema"),
            ),
        );
        if let Err(error) = validate_with_connector(&state, &runtime, &submitted, &secrets).await {
            let runtime_id = runtime
                .get("runtimeId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let error_payload = error.detail.clone();
            crate::routes::runtime_control::update_status(
                &state,
                &connector_id,
                runtime_id,
                "error",
                Some(&error_payload),
                None,
            )
            .await?;
            return Err(error);
        }
        if payload.active {
            let runtime_id = runtime
                .get("runtimeId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let started = crate::routes::runtime_control::start_runtime(
                &state,
                &user_id,
                &connector_id,
                &runtime_id,
                &runtime,
            )
            .await?;
            return Ok((StatusCode::CREATED, Json(public(started))));
        }
    }
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(public(runtime))))
}

pub async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(public(
        runtime_types::get_runtime(&state.pool, &user_id, &connector_id, &runtime_id).await?,
    )))
}

#[derive(Debug, Deserialize)]
pub struct RuntimePatchRequest {
    pub name: String,
}

pub async fn patch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
    Json(payload): Json<RuntimePatchRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    Ok(Json(public(
        runtime_types::rename_runtime(
            &state.pool,
            &user_id,
            &connector_id,
            &runtime_id,
            &payload.name,
        )
        .await?,
    )))
}

#[derive(Debug, Deserialize)]
pub struct RuntimeConfigPutRequest {
    #[serde(default)]
    pub config: Value,
}

pub async fn put_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
    Json(payload): Json<RuntimeConfigPutRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let submitted = if payload.config.is_null() {
        json!({})
    } else {
        payload.config
    };
    let runtime =
        runtime_types::get_runtime(&state.pool, &user_id, &connector_id, &runtime_id).await?;
    let schema = runtime_config::require_schema(&runtime)?;
    let ui_schema = runtime
        .get("uiSchema")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let paths = crate::repo::secret_fields::secret_paths(Some(&schema), Some(&ui_schema));
    let stored = runtime.get("config").filter(|value| value.is_object());
    let merged = crate::repo::secret_fields::merge_secrets(&submitted, stored, &paths);
    let named = runtime
        .get("runtimeId")
        .and_then(Value::as_str)
        .is_some_and(|id| runtime.get("runtimeType").and_then(Value::as_str) != Some(id));
    runtime_config::validate_for_runtime(&merged, &runtime, &schema, named)?;
    if !state.connectors.is_online(&connector_id).await {
        return Err(ApiError::coded(
            StatusCode::SERVICE_UNAVAILABLE,
            "connector_offline",
            "connector is offline",
        ));
    }
    let secrets = crate::repo::secret_fields::secret_values(Some(&merged), &paths);
    if let Err(error) = validate_with_connector(&state, &runtime, &merged, &secrets).await {
        let error_payload = error.detail.clone();
        crate::routes::runtime_control::update_status(
            &state,
            &connector_id,
            &runtime_id,
            "error",
            Some(&error_payload),
            None,
        )
        .await?;
        return Err(error);
    }
    let saved = runtime_types::set_runtime_config(
        &state.pool,
        &user_id,
        &connector_id,
        &runtime_id,
        &merged,
    )
    .await?;
    let active = saved.get("active").and_then(Value::as_bool) == Some(true);
    let status = saved
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("stopped");
    let result = if active {
        // Restart the running instance so it picks up the new config.
        crate::routes::runtime_control::stop_runtime(
            &state,
            &connector_id,
            &runtime_id,
            &saved,
            false,
        )
        .await?;
        let fresh =
            runtime_types::get_runtime(&state.pool, &user_id, &connector_id, &runtime_id).await?;
        crate::routes::runtime_control::start_runtime(
            &state,
            &user_id,
            &connector_id,
            &runtime_id,
            &fresh,
        )
        .await?
    } else if status != "stopped" {
        crate::routes::runtime_control::update_status(
            &state,
            &connector_id,
            &runtime_id,
            "stopped",
            None,
            None,
        )
        .await?;
        runtime_types::get_runtime(&state.pool, &user_id, &connector_id, &runtime_id).await?
    } else {
        saved
    };
    Ok(Json(public(result)))
}

#[derive(Debug, Deserialize)]
pub struct RuntimeActivePutRequest {
    pub active: bool,
}

pub async fn put_active(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
    Json(payload): Json<RuntimeActivePutRequest>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let runtime =
        runtime_types::get_runtime(&state.pool, &user_id, &connector_id, &runtime_id).await?;
    if payload.active {
        if runtime.get("config").is_none_or(Value::is_null) {
            return Err(ApiError::conflict(
                "runtime must be configured before activation",
            ));
        }
        if !state.connectors.is_online(&connector_id).await {
            return Err(ApiError::conflict("connector is offline"));
        }
        // Activation is the explicit start signal, mirroring Python
        // `set_active`: persist the flag, then start through runtime.start.
        runtime_types::set_runtime_active(&state.pool, &user_id, &connector_id, &runtime_id, true)
            .await?;
        let started = crate::routes::runtime_control::start_runtime(
            &state,
            &user_id,
            &connector_id,
            &runtime_id,
            &runtime,
        )
        .await?;
        return Ok(Json(public(started)));
    }
    runtime_types::set_runtime_active(&state.pool, &user_id, &connector_id, &runtime_id, false)
        .await?;
    crate::routes::runtime_control::stop_runtime(
        &state,
        &connector_id,
        &runtime_id,
        &runtime,
        true,
    )
    .await?;
    Ok(Json(public(
        runtime_types::get_runtime(&state.pool, &user_id, &connector_id, &runtime_id).await?,
    )))
}

pub async fn delete_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((connector_id, runtime_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let user_id = require_user(&state, &headers).await?;
    let runtime =
        runtime_types::get_runtime(&state.pool, &user_id, &connector_id, &runtime_id).await?;
    let active = runtime.get("active").and_then(Value::as_bool) == Some(true);
    let status = runtime
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let live = active || ["starting", "running", "stopping", "error", "unknown"].contains(&status);
    if live {
        if !state.connectors.is_online(&connector_id).await {
            return Err(ApiError::coded(
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "connector_offline",
                "connector must be online before deleting a running runtime",
            ));
        }
        runtime_types::set_runtime_active(&state.pool, &user_id, &connector_id, &runtime_id, false)
            .await?;
        crate::routes::runtime_control::stop_runtime(
            &state,
            &connector_id,
            &runtime_id,
            &runtime,
            false,
        )
        .await?;
        // Re-read after the stop so the settled status gates the deletion.
        let runtime =
            runtime_types::get_runtime(&state.pool, &user_id, &connector_id, &runtime_id).await?;
        let status = runtime
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        if runtime.get("active").and_then(Value::as_bool) == Some(true)
            || ["starting", "running", "stopping", "unknown"].contains(&status)
        {
            return Err(ApiError::coded(
                axum::http::StatusCode::CONFLICT,
                "runtime_conflict",
                "runtime changed while deleting configuration; retry deletion",
            ));
        }
    }
    Ok(Json(
        runtime_types::clear_runtime_config(&state.pool, &user_id, &connector_id, &runtime_id)
            .await?,
    ))
}
