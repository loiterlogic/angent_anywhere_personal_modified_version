//! Read-only model gateway configuration for the Android management view.
//!
//! The desktop app and the gateway share `~/.agentary/desktop/gateway.json`.
//! Android reads the same content through these endpoints and never forwards
//! model requests through the server.

use std::collections::BTreeMap;
use std::path::PathBuf;

use axum::extract::State;
use axum::http::HeaderMap;
use axum::Json;
use serde_json::{json, Value};

use crate::error::ApiError;
use crate::routes::require_user;
use crate::state::AppState;

fn gateway_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("AGENTARY_GATEWAY_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join(".agentary").join("desktop")
}

fn read_gateway_config() -> Result<Value, String> {
    let path = gateway_dir().join("gateway.json");
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).map_err(|e| format!("gateway.json 解析失败：{e}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(error) => Err(format!("读取 gateway.json 失败：{error}")),
    }
}

/// Strip secrets and build the public view shared with the desktop UI.
fn public_config(config: &Value) -> Value {
    let port = config.get("port").and_then(Value::as_u64).unwrap_or(18832);
    let mut providers = BTreeMap::new();
    if let Some(source) = config.get("providers").and_then(Value::as_object) {
        for (channel, provider) in source {
            let enabled = provider
                .get("enabledModels")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let catalog = provider.get("catalog").cloned().unwrap_or(Value::Null);
            let accounts = provider
                .get("accounts")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .map(|account| {
                            let cool_until = account.get("coolUntil").and_then(Value::as_i64);
                            let now = crate::time::epoch_millis();
                            json!({
                                "id": account.get("id").cloned().unwrap_or(Value::Null),
                                "nickname": account.get("nickname").cloned().unwrap_or(Value::Null),
                                "region": account.get("region").cloned().unwrap_or(Value::Null),
                                "disabled": account.get("disabled").and_then(Value::as_bool).unwrap_or(false),
                                "coolUntil": cool_until,
                                "cooling": cool_until.map(|until| until > now).unwrap_or(false),
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            providers.insert(
                channel.clone(),
                json!({
                    "enabledModels": enabled,
                    "catalogFetchedAt": catalog.get("fetchedAt").cloned().unwrap_or(Value::Null),
                    "catalogModels": catalog.get("models").and_then(Value::as_array).map(|m| m.len()).unwrap_or(0),
                    "accounts": accounts,
                }),
            );
        }
    }
    json!({"port": port, "providers": providers})
}

pub async fn config(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let _user_id = require_user(&state, &headers).await?;
    let config = read_gateway_config().map_err(ApiError::internal)?;
    Ok(Json(public_config(&config)))
}

pub async fn status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let _user_id = require_user(&state, &headers).await?;
    let config = read_gateway_config().map_err(ApiError::internal)?;
    let public = public_config(&config);
    let mut providers = serde_json::Map::new();
    if let Some(map) = public.get("providers").and_then(Value::as_object) {
        for (channel, provider) in map {
            providers.insert(
                channel.clone(),
                json!({
                    "enabledModels": provider.get("enabledModels").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0),
                    "accounts": provider.get("accounts").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0),
                    "catalogFetchedAt": provider.get("catalogFetchedAt").cloned().unwrap_or(Value::Null),
                }),
            );
        }
    }
    Ok(Json(
        json!({"port": public["port"], "providers": providers}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_config_hides_secrets() {
        let config = json!({
            "port": 18832,
            "apiKey": "secret",
            "providers": {
                "trae": {
                    "enabledModels": ["m1"],
                    "accounts": [{"id": "a1", "nickname": "N", "disabled": false}],
                    "catalog": {"fetchedAt": 123, "models": [{"id": "m1"}]}
                }
            }
        });
        let public = public_config(&config);
        let text = public.to_string();
        assert!(!text.contains("secret"));
        assert_eq!(public["port"], 18832);
        assert_eq!(public["providers"]["trae"]["enabledModels"][0], "m1");
        assert_eq!(public["providers"]["trae"]["accounts"][0]["id"], "a1");
    }
}
