//! Canonical wire primitives shared by every Agents Anywhere surface.
//!
//! The canonical JSON writer matches the existing Python/TypeScript encoding
//! for objects, arrays, strings, booleans and integers:
//! sorted object keys, compact separators, UTF-8 text without ASCII escaping.
//! Floats are deliberately canonicalized by the v3 rules; see [`canonical_json`].

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CanonicalError {
    #[error("JSON object key ordering failed: {0}")]
    Unsupported(String),
    #[error("non-finite number in wire JSON: {0}")]
    NonFiniteNumber(String),
}

/// Serialize a JSON value into the canonical wire form.
///
/// Object keys are sorted by Unicode scalar value (identical to UTF-8 byte
/// order for valid UTF-8), arrays preserve order, and no whitespace is added.
/// Strings use RFC 8785 style escaping; non-ASCII characters stay literal.
/// Numbers retain integer spelling exactly and use a normalized shortest
/// representation for floats (`-0` becomes `0`).
pub fn canonical_json(value: &Value) -> Result<String, CanonicalError> {
    let mut out = String::new();
    write_value(value, &mut out)?;
    Ok(out)
}

fn write_value(value: &Value, out: &mut String) -> Result<(), CanonicalError> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                out.push_str(&integer.to_string());
            } else if let Some(unsigned) = number.as_u64() {
                out.push_str(&unsigned.to_string());
            } else if let Some(float) = number.as_f64() {
                if !float.is_finite() {
                    return Err(CanonicalError::NonFiniteNumber(number.to_string()));
                }
                out.push_str(&canonical_float(float));
            } else {
                return Err(CanonicalError::Unsupported(number.to_string()));
            }
        }
        Value::String(text) => write_json_string(text, out),
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_value(item, out)?;
            }
            out.push(']');
        }
        Value::Object(object) => {
            let mut sorted: BTreeMap<&str, &Value> = BTreeMap::new();
            for (key, item) in object {
                sorted.insert(key.as_str(), item);
            }
            out.push('{');
            for (index, (key, item)) in sorted.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_json_string(key, out);
                out.push(':');
                write_value(item, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn write_json_string(text: &str, out: &mut String) {
    // serde_json escapes quotes, backslashes and control characters without
    // escaping well-formed UTF-8, matching the existing wire encoders.
    out.push_str(&serde_json::to_string(text).expect("serializing a string cannot fail"));
}

/// Canonical float formatting for v3.
///
/// This is intentionally deterministic and independent of locale. It matches
/// the usual shortest round-trip form, normalizes `-0` to `0`, and uses a
/// lowercase exponent with an explicit sign and at least two digits.
fn canonical_float(value: f64) -> String {
    if value == 0.0 {
        return "0".to_string();
    }
    let mut text = format!("{value}");
    if !text.contains('.') && !text.contains('e') && !text.contains('E') {
        // Rust displays integral f64 without a decimal point. JSON has no
        // int/float distinction, so this is the canonical shortest form.
        return text;
    }
    text = text.replace('E', "e");
    if let Some((mantissa, exponent)) = text.split_once('e') {
        let exponent_value: i32 = exponent.parse().unwrap_or(0);
        let sign = if exponent_value < 0 { '-' } else { '+' };
        let magnitude = exponent_value.unsigned_abs();
        let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
        format!("{mantissa}e{sign}{magnitude:02}")
    } else {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// SHA-256 of a canonical JSON value, returned as lowercase hex.
pub fn canonical_digest(value: &Value) -> Result<String, CanonicalError> {
    let canonical = canonical_json(value)?;
    Ok(sha256_hex(canonical.as_bytes()))
}

/// Domain-separated digest used by v3 content hashes.
///
/// Legacy records keep their stored `contentHash`; new writes include the
/// domain separator so an accidental cross-protocol comparison cannot collide.
pub fn domain_digest(domain: &str, canonical: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(domain.as_bytes());
    hasher.update([0]);
    hasher.update(canonical.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}
