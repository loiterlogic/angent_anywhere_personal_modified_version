//! Write-only runtime config fields.
//!
//! Mirrors Python `core/secret_fields.py`: a runtime config may carry secrets
//! (for example an API key). The Server keeps them so it can start the
//! runtime, but never returns them to a client: responses drop the value and
//! describe it in `secretFields`; a save that leaves a secret out keeps the
//! stored one.
//!
//! Secrets are found from the runtime's own schema: a property marked
//! `writeOnly` is a secret as a whole or, inside an object, per sub-property.

use serde_json::{json, Map, Value};
use std::collections::HashMap;

pub const REDACTED: &str = "***";
const MIN_SCRUB_LENGTH: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretPath {
    pub field: String,
    pub key: Option<String>,
}

impl SecretPath {
    pub fn name(&self) -> String {
        match &self.key {
            Some(key) => format!("{}.{key}", self.field),
            None => self.field.clone(),
        }
    }
}

fn is_set(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_str)
        .is_some_and(|text| !text.is_empty())
}

fn get<'a>(config: Option<&'a Value>, path: &SecretPath) -> Option<&'a Value> {
    let config = config?.as_object()?;
    let value = config.get(&path.field)?;
    match &path.key {
        None => Some(value),
        Some(key) => value.as_object()?.get(key),
    }
}

fn hint(value: &str) -> String {
    let count = value.chars().count();
    let chars: Vec<char> = value.chars().collect();
    if count >= 16 {
        let head: String = chars[..7].iter().collect();
        let tail: String = chars[count - 4..].iter().collect();
        format!("{head}…{tail}")
    } else if count >= 8 {
        let tail: String = chars[count - 2..].iter().collect();
        format!("…{tail}")
    } else {
        "…".to_string()
    }
}

/// Secret paths declared by a runtime's own config schema (and ui schema).
pub fn secret_paths(schema: Option<&Value>, ui_schema: Option<&Value>) -> Vec<SecretPath> {
    let _ = ui_schema;
    let Some(properties) = schema
        .and_then(|value| value.get("properties"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut found: Vec<SecretPath> = Vec::new();
    let mut seen: HashMap<String, ()> = HashMap::new();
    for (field, spec) in properties {
        let Some(object) = spec.as_object() else {
            continue;
        };
        if object.get("writeOnly").and_then(Value::as_bool) == Some(true) {
            let path = SecretPath {
                field: field.clone(),
                key: None,
            };
            if seen.insert(path.name(), ()).is_none() {
                found.push(path);
            }
            continue;
        }
        let Some(nested) = object.get("properties").and_then(Value::as_object) else {
            continue;
        };
        for (key, nested_spec) in nested {
            if nested_spec
                .as_object()
                .and_then(|value| value.get("writeOnly"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                let path = SecretPath {
                    field: field.clone(),
                    key: Some(key.clone()),
                };
                if seen.insert(path.name(), ()).is_none() {
                    found.push(path);
                }
            }
        }
    }
    found
}

/// Config without secret values plus the client-safe description of them.
pub fn redact_config(
    config: Option<&Value>,
    paths: &[SecretPath],
) -> (Option<Value>, Map<String, Value>) {
    let Some(config) = config.filter(|value| value.is_object()) else {
        return (config.cloned(), Map::new());
    };
    if paths.is_empty() {
        return (Some(config.clone()), Map::new());
    }
    let mut redacted = config.clone();
    let mut described = Map::new();
    for path in paths {
        let value = get(Some(config), path);
        if let Some(object) = redacted.as_object_mut() {
            match &path.key {
                None => {
                    object.remove(&path.field);
                }
                Some(key) => {
                    if let Some(container) =
                        object.get_mut(&path.field).and_then(Value::as_object_mut)
                    {
                        container.remove(key);
                    }
                }
            }
        }
        if is_set(value) {
            described.insert(
                path.name(),
                json!({"set": true, "hint": hint(value.unwrap_or(&Value::Null).as_str().unwrap_or(""))}),
            );
        } else if config
            .as_object()
            .is_some_and(|object| object.contains_key(&path.field))
        {
            described.insert(path.name(), json!({"set": false, "hint": null}));
        }
    }
    (Some(redacted), described)
}

/// Fill secrets a save left out from the stored config.
pub fn merge_secrets(incoming: &Value, stored: Option<&Value>, paths: &[SecretPath]) -> Value {
    let mut merged = incoming.clone();
    for path in paths {
        if is_set(get(Some(&merged), path)) {
            continue;
        }
        let saved = get(stored, path).cloned();
        let Some(saved) = saved.filter(|value| is_set(Some(value))) else {
            continue;
        };
        let Some(object) = merged.as_object_mut() else {
            continue;
        };
        match &path.key {
            None => {
                if object.contains_key(&path.field) {
                    object.insert(path.field.clone(), saved);
                }
            }
            Some(key) => {
                if let Some(container) = object.get_mut(&path.field).and_then(Value::as_object_mut)
                {
                    container.insert(key.clone(), saved);
                }
            }
        }
    }
    merged
}

/// Secret values long enough to be recognisable when scrubbing messages.
pub fn secret_values(config: Option<&Value>, paths: &[SecretPath]) -> Vec<String> {
    paths
        .iter()
        .filter_map(|path| get(config, path)?.as_str().map(str::to_string))
        .filter(|value| value.chars().count() >= MIN_SCRUB_LENGTH)
        .collect()
}

/// Remove secret values from text before anyone sees it.
pub fn scrub(text: &str, secrets: &[String]) -> String {
    let mut output = text.to_string();
    let mut sorted: Vec<&String> = secrets.iter().collect();
    sorted.sort_by_key(|value| std::cmp::Reverse(value.chars().count()));
    for value in sorted {
        if !value.is_empty() {
            output = output.replace(value.as_str(), REDACTED);
        }
    }
    output
}
