//! Runtime config schema validation and client-safe views.
//!
//! Mirrors Python `core/device_runtime.py::validate_config` /
//! `public_runtime_view` and `services/device_runtimes.py::_request_validate`:
//! the Server validates a submitted config against the runtime type's own
//! JSON Schema before forwarding it to the Connector, drops secret values from
//! every response while describing them in `secretFields`, and scrubs secret
//! values out of Connector error messages.

use crate::repo::secret_fields;
use serde_json::{json, Map, Value};

const MAX_SCHEMA_BYTES: usize = 256 * 1024;

/// Validator accepted by the Server and used for error reporting.
pub const MAX_JAVASCRIPT_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

fn pointer_text(path: &jsonschema::paths::JSONPointer) -> String {
    path.to_string()
}

/// Reject remote `$ref` / `$dynamicRef` values (only local `#` refs allowed).
fn reject_remote_refs(value: &Value) -> Result<(), String> {
    match value {
        Value::Object(map) => {
            for key in ["$ref", "$dynamicRef"] {
                if let Some(reference) = map.get(key).and_then(Value::as_str) {
                    if !reference.starts_with('#') {
                        return Err("remote schema references are not supported".to_string());
                    }
                }
            }
            for nested in map.values() {
                reject_remote_refs(nested)?;
            }
        }
        Value::Array(items) => {
            for nested in items {
                reject_remote_refs(nested)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Validate a runtime type's config schema (mirrors `validate_config_schema`).
pub fn validate_config_schema(raw: &Value) -> Result<(), String> {
    let encoded = serde_json::to_vec(raw).unwrap_or_default();
    if encoded.len() > MAX_SCHEMA_BYTES {
        return Err("runtime config schema is too large".to_string());
    }
    if raw.get("type").and_then(Value::as_str) != Some("object") {
        return Err("runtime config schema root type must be object".to_string());
    }
    reject_remote_refs(raw)?;
    jsonschema::JSONSchema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .compile(raw)
        .map(|_| ())
        .map_err(|error| format!("invalid runtime config schema: {error}"))
}

/// Add the ui schema's `requiredForNamedInstance` fields to a schema.
pub fn config_schema_for_instance(schema: &Value, ui_schema: &Value, named: bool) -> Value {
    if !named {
        return schema.clone();
    }
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return schema.clone();
    };
    let Some(configured) = ui_schema
        .get("requiredForNamedInstance")
        .and_then(Value::as_array)
    else {
        return schema.clone();
    };
    let mut required_for_instance: Vec<String> = Vec::new();
    for field in configured.iter().filter_map(Value::as_str) {
        if properties.contains_key(field) && !required_for_instance.iter().any(|f| f == field) {
            required_for_instance.push(field.to_string());
        }
    }
    if required_for_instance.is_empty() {
        return schema.clone();
    }
    let mut required: Vec<Value> = schema
        .get("required")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for field in required_for_instance {
        let value = Value::String(field);
        if !required.contains(&value) {
            required.push(value);
        }
    }
    let mut updated = schema.clone();
    if let Some(object) = updated.as_object_mut() {
        object.insert("required".into(), Value::Array(required));
    }
    updated
}

/// One validation issue, shaped like Python `RuntimeConfigIssue`.
pub fn validate_config(
    config: &Value,
    schema: &Value,
    secrets: &[String],
) -> Result<(), Vec<Value>> {
    let compiled = match jsonschema::JSONSchema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .compile(schema)
    {
        Ok(compiled) => compiled,
        Err(error) => {
            return Err(vec![json!({
                "path": "",
                "message": secret_fields::scrub(&format!("invalid runtime config schema: {error}"), secrets),
                "validator": "schema",
            })])
        }
    };
    let mut errors: Vec<jsonschema::ValidationError> = match compiled.validate(config) {
        Ok(()) => Vec::new(),
        Err(errors) => errors.collect(),
    };
    if errors.is_empty() {
        return Ok(());
    }
    errors.sort_by_key(|error| pointer_text(&error.instance_path));
    let issues: Vec<Value> = errors
        .iter()
        .map(|error| {
            json!({
                "path": pointer_text(&error.instance_path),
                "message": secret_fields::scrub(&error.to_string(), secrets),
                "validator": validator_name(&error.kind),
            })
        })
        .collect();
    Err(issues)
}

/// The JSON Schema keyword that produced an error, as Python's `error.validator`.
fn validator_name(kind: &jsonschema::error::ValidationErrorKind) -> &'static str {
    use jsonschema::error::ValidationErrorKind as Kind;
    match kind {
        Kind::AdditionalItems { .. } => "additionalItems",
        Kind::AdditionalProperties { .. } => "additionalProperties",
        Kind::AnyOf => "anyOf",
        Kind::Constant { .. } => "const",
        Kind::Contains => "contains",
        Kind::ContentEncoding { .. } => "contentEncoding",
        Kind::ContentMediaType { .. } => "contentMediaType",
        Kind::Custom { .. } => "custom",
        Kind::Enum { .. } => "enum",
        Kind::ExclusiveMaximum { .. } => "exclusiveMaximum",
        Kind::ExclusiveMinimum { .. } => "exclusiveMinimum",
        Kind::FalseSchema => "false",
        Kind::Format { .. } => "format",
        Kind::MaxItems { .. } => "maxItems",
        Kind::Maximum { .. } => "maximum",
        Kind::MaxLength { .. } => "maxLength",
        Kind::MaxProperties { .. } => "maxProperties",
        Kind::MinItems { .. } => "minItems",
        Kind::Minimum { .. } => "minimum",
        Kind::MinLength { .. } => "minLength",
        Kind::MinProperties { .. } => "minProperties",
        Kind::MultipleOf { .. } => "multipleOf",
        Kind::Not { .. } => "not",
        Kind::OneOfMultipleValid => "oneOf",
        Kind::OneOfNotValid => "oneOf",
        Kind::Pattern { .. } => "pattern",
        Kind::PropertyNames { .. } => "propertyNames",
        Kind::Required { .. } => "required",
        Kind::Schema => "schema",
        Kind::Type { .. } => "type",
        Kind::UnevaluatedProperties { .. } => "unevaluatedProperties",
        Kind::UniqueItems => "uniqueItems",
        _ => "validation",
    }
}

/// Config without secret values, plus the client-safe description of them.
pub fn redact_runtime_config(
    config: Option<&Value>,
    schema: Option<&Value>,
    ui_schema: Option<&Value>,
) -> (Option<Value>, Map<String, Value>) {
    let paths = secret_fields::secret_paths(schema, ui_schema);
    secret_fields::redact_config(config, &paths)
}

/// Scrub secret values from an arbitrary JSON value (runtime error payloads).
pub fn scrub_value(value: &Value, secrets: &[String]) -> Value {
    match value {
        Value::String(text) => Value::String(secret_fields::scrub(text, secrets)),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), scrub_value(item, secrets)))
                .collect(),
        ),
        Value::Array(items) => {
            Value::Array(items.iter().map(|i| scrub_value(i, secrets)).collect())
        }
        other => other.clone(),
    }
}

/// Client-facing runtime view: drop secret config values, describe them in
/// `secretFields`, and scrub secret values out of `error`.
pub fn public_view(view: Value) -> Value {
    let Some(schema) = view.get("schema").filter(|value| value.is_object()) else {
        return view;
    };
    let ui_schema = view.get("uiSchema").cloned().unwrap_or_else(|| json!({}));
    let paths = secret_fields::secret_paths(Some(schema), Some(&ui_schema));
    if paths.is_empty() {
        return view;
    }
    let config = view.get("config").cloned().unwrap_or(Value::Null);
    let secrets = secret_fields::secret_values(config.is_object().then_some(&config), &paths);
    let (redacted, described) =
        secret_fields::redact_config(config.is_object().then_some(&config), &paths);
    let mut updated = view;
    if let Some(object) = updated.as_object_mut() {
        object.insert("config".into(), redacted.unwrap_or(Value::Null));
        object.insert("secretFields".into(), Value::Object(described));
        if let Some(error) = object
            .get("error")
            .filter(|value| !value.is_null())
            .cloned()
        {
            object.insert("error".into(), scrub_value(&error, &secrets));
        }
    }
    updated
}

/// Return the runtime type's config schema from a view, or the Python
/// conflict error when the type declares none.
pub fn require_schema(view: &Value) -> Result<Value, crate::error::ApiError> {
    view.get("schema")
        .filter(|value| value.is_object())
        .cloned()
        .ok_or_else(|| crate::error::ApiError::conflict("runtime config schema is unavailable"))
}

/// Validate a config against a runtime view; returns API error shaped like
/// Python's `invalid_runtime_config` 422 with `issues`.
pub fn validate_for_runtime(
    config: &Value,
    view: &Value,
    schema: &Value,
    named: bool,
) -> Result<(), crate::error::ApiError> {
    let ui_schema = view.get("uiSchema").cloned().unwrap_or_else(|| json!({}));
    let paths = secret_fields::secret_paths(Some(schema), Some(&ui_schema));
    let stored_secrets = secret_fields::secret_values(Some(config), &paths);
    let effective = config_schema_for_instance(schema, &ui_schema, named);
    validate_config(config, &effective, &stored_secrets).map_err(|issues| {
        crate::error::ApiError::coded(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_runtime_config",
            "runtime config validation failed",
        )
        .with_issues(issues)
    })
}
