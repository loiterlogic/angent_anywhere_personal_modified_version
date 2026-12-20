use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::api::{self, ApiError, Device};
use crate::state::{read_json, write_json, Account};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Binding {
    pub installation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_token: Option<String>,
    /// Retains the registration key when a confirmed replacement response is lost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces_connector_id: Option<String>,
    pub name: String,
}

impl Binding {
    pub fn is_bound(&self) -> bool {
        self.connector_id.as_deref().is_some_and(|v| !v.is_empty())
            && self
                .connector_token
                .as_deref()
                .is_some_and(|v| !v.is_empty())
    }
}

#[derive(Debug)]
#[allow(dead_code)]
pub enum BindingError {
    Api(ApiError),
    Recovery {
        connector_id: String,
        reason: &'static str,
    },
    Message(String),
}

impl std::fmt::Display for BindingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Api(error) => f.write_str(&error.message),
            Self::Recovery { reason, .. } => f.write_str(if *reason == "deleted" {
                "本机设备已被删除，请重新配置以恢复连接。"
            } else {
                "本机设备已断开连接，是否重新连接？"
            }),
            Self::Message(message) => f.write_str(message),
        }
    }
}

impl From<ApiError> for BindingError {
    fn from(error: ApiError) -> Self {
        Self::Api(error)
    }
}

pub fn binding_path(root: &Path, account: &Account) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(format!("{}\n{}", account.api_base_url, account.user_id).as_bytes());
    let digest = hasher.finalize();
    let key: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    root.join("bindings").join(format!("{key}.json"))
}

/// Loading an identity for display never renews credentials or contacts the server.
pub fn read_bound_device(root: &Path, account: &Account) -> Option<Binding> {
    let binding: Binding = read_json(&binding_path(root, account))?;
    binding.is_bound().then_some(binding)
}

pub fn random_uuid() -> String {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

pub fn system_device_name() -> String {
    let raw = std::fs::read_to_string("/etc/hostname")
        .ok()
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_default();
    let trimmed = raw.trim().trim_end_matches(".local");
    if trimmed.is_empty() {
        "本机设备".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Process maintenance stays on the existing device, independent of shared discovery order.
#[allow(dead_code)]
pub async fn verify_bound_device(
    account: &Account,
    binding: Binding,
) -> Result<Binding, BindingError> {
    let connector_id = binding
        .connector_id
        .clone()
        .ok_or_else(|| BindingError::Message("本机设备记录无效。".into()))?;
    let connector_token = binding.connector_token.clone().unwrap_or_default();
    let device =
        match api::get_connector(&account.api_base_url, &account.access_token, &connector_id).await
        {
            Ok(device) => device,
            Err(error) if error.status == 404 => {
                return Err(BindingError::Recovery {
                    connector_id,
                    reason: "deleted",
                })
            }
            Err(error) => return Err(error.into()),
        };
    if device.user_id != account.user_id {
        return Err(BindingError::Message("设备归属与当前账号不一致。".into()));
    }
    if !api::verify_connector(&account.api_base_url, &connector_id, &connector_token).await? {
        return Err(BindingError::Recovery {
            connector_id,
            reason: "disconnected",
        });
    }
    let mut updated = binding;
    updated.name = device.name;
    Ok(updated)
}

pub async fn ensure_binding(
    root: &Path,
    account: &Account,
    renew: bool,
) -> Result<Binding, BindingError> {
    let path = binding_path(root, account);
    let mut binding: Option<Binding> = read_json(&path);
    let devices = api::list_connectors(&account.api_base_url, &account.access_token).await?;
    let owned: HashMap<String, Device> = devices
        .into_iter()
        .filter(|device| device.user_id == account.user_id)
        .map(|device| (device.id.clone(), device))
        .collect();

    if let Some(current) = binding.clone() {
        if let Some(replaces) = current.replaces_connector_id.clone() {
            if !renew {
                return Err(BindingError::Recovery {
                    connector_id: replaces,
                    reason: "deleted",
                });
            }
            binding = Some(Binding {
                installation_id: random_uuid(),
                name: current.name.clone(),
                connector_id: None,
                connector_token: None,
                replaces_connector_id: Some(replaces),
            });
        } else if let Some(connector_id) = current.connector_id.clone() {
            if !owned.contains_key(&connector_id) {
                if !renew {
                    return Err(BindingError::Recovery {
                        connector_id,
                        reason: "deleted",
                    });
                }
                binding = Some(Binding {
                    installation_id: random_uuid(),
                    name: current.name.clone(),
                    connector_id: None,
                    connector_token: None,
                    replaces_connector_id: Some(connector_id),
                });
            }
        }
    }

    let mut verified = false;
    if let Some(current) = &binding {
        if let Some(connector_id) = current.connector_id.clone() {
            verified = match current.connector_token.as_deref() {
                Some(token) if !token.is_empty() => {
                    api::verify_connector(&account.api_base_url, &connector_id, token).await?
                }
                _ => false,
            };
            if !verified {
                return Err(BindingError::Recovery {
                    connector_id,
                    reason: "disconnected",
                });
            }
        }
    }

    let matched_id = binding
        .as_ref()
        .and_then(|current| current.connector_id.clone())
        .filter(|id| owned.contains_key(id));
    if let Some(matched_id) = matched_id {
        let device = owned.get(&matched_id).expect("matched device exists");
        let cached = binding
            .as_ref()
            .filter(|current| current.connector_id.as_deref() == Some(matched_id.as_str()));
        let connector_token = match cached.and_then(|current| current.connector_token.clone()) {
            Some(token) if verified && !token.is_empty() => token,
            _ => {
                api::renew_connector(&account.api_base_url, &account.access_token, &matched_id)
                    .await?
            }
        };
        let complete = Binding {
            installation_id: cached
                .map(|current| current.installation_id.clone())
                .unwrap_or_else(random_uuid),
            name: device.name.clone(),
            connector_id: Some(matched_id),
            connector_token: Some(connector_token),
            replaces_connector_id: None,
        };
        write_json(&path, &complete).map_err(BindingError::Message)?;
        return Ok(complete);
    }

    let pending = binding.unwrap_or_else(|| Binding {
        installation_id: random_uuid(),
        name: system_device_name(),
        connector_id: None,
        connector_token: None,
        replaces_connector_id: None,
    });
    register_binding(&path, pending, account).await
}

/// Explicit recovery always targets this binding, never another shared Desktop ID.
pub async fn recover_binding(
    root: &Path,
    account: &Account,
    id: &str,
    action: &str,
) -> Result<Binding, BindingError> {
    let path = binding_path(root, account);
    let binding: Binding = read_json(&path)
        .ok_or_else(|| BindingError::Message("本机设备记录已变化，请重新打开桌面应用。".into()))?;
    if binding.connector_id.as_deref() != Some(id)
        && binding.replaces_connector_id.as_deref() != Some(id)
    {
        return Err(BindingError::Message(
            "本机设备记录已变化，请重新打开桌面应用。".into(),
        ));
    }
    let device = match api::get_connector(&account.api_base_url, &account.access_token, id).await {
        Ok(device) => Some(device),
        Err(error) if error.status == 404 => None,
        Err(error) => return Err(error.into()),
    };
    if let Some(device) = &device {
        if device.user_id != account.user_id {
            return Err(BindingError::Message("设备归属与当前账号不一致。".into()));
        }
    }
    if action == "reconnect" {
        let Some(device) = device else {
            return Err(BindingError::Recovery {
                connector_id: id.to_string(),
                reason: "deleted",
            });
        };
        let connector_token = match binding.connector_token.as_deref() {
            Some(token) if !token.is_empty() => {
                if api::verify_connector(&account.api_base_url, id, token).await? {
                    token.to_string()
                } else {
                    renew_or_deleted(account, id).await?
                }
            }
            _ => renew_or_deleted(account, id).await?,
        };
        let complete = Binding {
            installation_id: binding.installation_id.clone(),
            name: device.name.clone(),
            connector_id: Some(id.to_string()),
            connector_token: Some(connector_token),
            replaces_connector_id: None,
        };
        write_json(&path, &complete).map_err(BindingError::Message)?;
        return Ok(complete);
    }
    if action != "recreate" {
        return Err(BindingError::Message("不支持的设备恢复操作。".into()));
    }
    if device.is_some() {
        return Err(BindingError::Recovery {
            connector_id: id.to_string(),
            reason: "disconnected",
        });
    }
    let pending = if binding.replaces_connector_id.as_deref() == Some(id) {
        binding
    } else {
        Binding {
            installation_id: random_uuid(),
            name: system_device_name(),
            connector_id: None,
            connector_token: None,
            replaces_connector_id: Some(id.to_string()),
        }
    };
    register_binding(&path, pending, account).await
}

async fn renew_or_deleted(account: &Account, id: &str) -> Result<String, BindingError> {
    match api::renew_connector(&account.api_base_url, &account.access_token, id).await {
        Ok(token) => Ok(token),
        Err(error) if error.status == 404 => Err(BindingError::Recovery {
            connector_id: id.to_string(),
            reason: "deleted",
        }),
        Err(error) => Err(error.into()),
    }
}

async fn register_binding(
    path: &Path,
    mut binding: Binding,
    account: &Account,
) -> Result<Binding, BindingError> {
    // Persist the registration key before the request: even a lost response can
    // be recovered without creating a second device on the server.
    write_json(path, &binding).map_err(BindingError::Message)?;
    let created = match api::register_connector(
        &account.api_base_url,
        &account.access_token,
        &binding.name,
        &binding.installation_id,
    )
    .await
    {
        Ok(created) => created,
        Err(error) if error.status == 409 => {
            binding.installation_id = random_uuid();
            write_json(path, &binding).map_err(BindingError::Message)?;
            api::register_connector(
                &account.api_base_url,
                &account.access_token,
                &binding.name,
                &binding.installation_id,
            )
            .await?
        }
        Err(error) => return Err(error.into()),
    };
    let (device, connector_token) = created;
    if device.user_id != account.user_id {
        return Err(BindingError::Message("注册设备的账号不一致。".into()));
    }
    let complete = Binding {
        installation_id: binding.installation_id,
        name: binding.name,
        connector_id: Some(device.id),
        connector_token: Some(connector_token),
        replaces_connector_id: None,
    };
    write_json(path, &complete).map_err(BindingError::Message)?;
    Ok(complete)
}
