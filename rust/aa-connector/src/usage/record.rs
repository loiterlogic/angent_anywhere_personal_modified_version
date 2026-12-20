//! Usage record shape, matching `connector/usage/record.py` field for field.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const MAX_COUNT: i64 = 10_i64.pow(15);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UsageRecord {
    pub id: String,
    pub tool: String,
    pub origin: String,
    pub at: String,
    pub precision: String,
    pub model: Option<String>,
    pub project: Option<String>,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    pub channel: Option<String>,
    pub group: Option<String>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub reasoning_tokens: Option<i64>,
    pub replies: Option<i64>,
    pub calls: Option<i64>,
    pub tool_calls: Option<i64>,
    pub file_reads: Option<i64>,
    pub file_edits: Option<i64>,
    pub shell_commands: Option<i64>,
    /// Trae's per-message credit consumption; absent for every other tool.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credits: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ToolCounts {
    pub tool_calls: i64,
    pub file_reads: i64,
    pub file_edits: i64,
    pub shell_commands: i64,
}

/// Python `count()`: only exact non-negative ints up to 10^15 (bools excluded).
pub fn count(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    let number = value.as_i64()?;
    if (0..=MAX_COUNT).contains(&number) {
        Some(number)
    } else {
        None
    }
}

/// Python `label()`: non-empty, at most `limit` characters, no control chars.
pub fn label(value: Option<&Value>, limit: usize) -> Option<String> {
    let text = value?.as_str()?;
    if text.is_empty() || text.chars().count() > limit {
        return None;
    }
    if text.chars().any(|character| {
        let code = character as u32;
        code < 32 || code == 127
    }) {
        return None;
    }
    Some(text.to_string())
}

/// Python `workspace()`: a label that is an absolute POSIX or Windows path.
pub fn workspace(value: Option<&Value>) -> Option<String> {
    let text = label(value, 4096)?;
    let chars: Vec<char> = text.chars().collect();
    let absolute = chars.first() == Some(&'/')
        || (chars.len() >= 3
            && chars[0].is_ascii_alphabetic()
            && chars[1] == ':'
            && (chars[2] == '/' || chars[2] == '\\'));
    if absolute {
        Some(text)
    } else {
        None
    }
}

/// Python `timestamp()`: tz-aware ISO string or integer epoch milliseconds.
pub fn timestamp(value: Option<&Value>) -> Option<String> {
    let value = value?;
    let utc = if let Some(text) = value.as_str() {
        if text.chars().count() > 64 {
            return None;
        }
        parse_iso_datetime(text)?.with_timezone(&chrono::Utc)
    } else {
        let millis = count(Some(value))?;
        chrono::DateTime::from_timestamp_millis(millis)?
    };
    let year = chrono::Datelike::year(&utc);
    if !(2000..=2200).contains(&year) {
        return None;
    }
    if utc.timestamp_subsec_micros() == 0 {
        Some(utc.format("%Y-%m-%dT%H:%M:%SZ").to_string())
    } else {
        Some(utc.format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string())
    }
}

fn parse_iso_datetime(text: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(text) {
        return Some(parsed);
    }
    // Python's `fromisoformat` accepts a space between date and time.
    let normalised = text.replacen(' ', "T", 1);
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(&normalised) {
        return Some(parsed);
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f%z", "%Y-%m-%d %H:%M:%S%.f%z"] {
        if let Ok(parsed) = chrono::DateTime::parse_from_str(text, format) {
            return Some(parsed);
        }
    }
    None
}

pub fn stable_id(session: &str, event: i64) -> String {
    // Matches `hashlib.sha256(json.dumps([session, event], separators=(",", ":")))`.
    let payload = format!("[{},{}]", json_string_ascii(session), event);
    sha256_hex(payload.as_bytes())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// JSON string escaping matching Python `json.dumps(..., ensure_ascii=True)`.
pub fn json_string_ascii(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c as u32) < 0x80 => out.push(c),
            c => {
                let mut buffer = [0u16; 2];
                for unit in c.encode_utf16(&mut buffer) {
                    out.push_str(&format!("\\u{:04x}", unit));
                }
            }
        }
    }
    out.push('"');
    out
}

/// Count tool names exactly like `record.tool_counts`.
pub fn tool_counts(names: impl Iterator<Item = Option<String>>) -> ToolCounts {
    let mut counts = ToolCounts::default();
    for name in names {
        counts.tool_calls += 1;
        let Some(name) = name else { continue };
        match name.as_str() {
            "read" | "read_file" | "view_file" => counts.file_reads += 1,
            "apply_patch"
            | "edit"
            | "edit_file"
            | "multi_edit"
            | "multi_replace_file_content"
            | "replace_file_content"
            | "write"
            | "write_file"
            | "write_to_file" => counts.file_edits += 1,
            "bash" | "exec_command" | "execute_command" | "run_command" | "shell" => {
                counts.shell_commands += 1
            }
            _ => {}
        }
    }
    counts
}

pub struct CallInput<'a> {
    pub tool: &'a str,
    pub session: &'a str,
    pub event: i64,
    pub at: String,
    pub project: Option<String>,
    pub model: Option<String>,
    pub turn: Option<String>,
    pub channel: Option<String>,
    pub tokens: [Option<i64>; 5],
    pub replies: Option<i64>,
    pub tools: Option<ToolCounts>,
}

pub fn call(input: CallInput<'_>) -> UsageRecord {
    let tools = input.tools.unwrap_or_default();
    let has_tools = input.tools.is_some();
    UsageRecord {
        id: stable_id(input.session, input.event),
        tool: input.tool.to_string(),
        origin: "native".to_string(),
        at: input.at,
        precision: "call".to_string(),
        model: input.model,
        project: input.project,
        session_id: Some(input.session.to_string()),
        turn_id: input.turn,
        channel: input.channel,
        group: None,
        input_tokens: input.tokens[0],
        output_tokens: input.tokens[1],
        cache_read_tokens: input.tokens[2],
        cache_write_tokens: input.tokens[3],
        reasoning_tokens: input.tokens[4],
        replies: input.replies,
        calls: Some(1),
        tool_calls: has_tools.then_some(tools.tool_calls),
        file_reads: has_tools.then_some(tools.file_reads),
        file_edits: has_tools.then_some(tools.file_edits),
        shell_commands: has_tools.then_some(tools.shell_commands),
        credits: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn count_rejects_floats_bools_and_negative_values() {
        assert_eq!(count(Some(&json!(12))), Some(12));
        assert_eq!(count(Some(&json!(1.5))), None);
        assert_eq!(count(Some(&json!(true))), None);
        assert_eq!(count(Some(&json!(-1))), None);
        assert_eq!(count(Some(&json!("12"))), None);
    }

    #[test]
    fn label_rejects_control_characters() {
        assert_eq!(label(Some(&json!("ok")), 10).as_deref(), Some("ok"));
        assert_eq!(label(Some(&json!("a\u{1}b")), 10), None);
        assert_eq!(label(Some(&json!("")), 10), None);
        assert_eq!(label(Some(&json!("abcdef")), 5), None);
    }

    #[test]
    fn workspace_accepts_posix_and_windows_absolute_paths() {
        assert_eq!(
            workspace(Some(&json!("/tmp/project"))).as_deref(),
            Some("/tmp/project")
        );
        assert_eq!(
            workspace(Some(&json!("C:\\work"))).as_deref(),
            Some("C:\\work")
        );
        assert_eq!(workspace(Some(&json!("relative/path"))), None);
    }

    #[test]
    fn timestamp_matches_python_normalisation() {
        assert_eq!(
            timestamp(Some(&json!("2026-01-02T03:04:05+02:00"))).as_deref(),
            Some("2026-01-02T01:04:05Z")
        );
        assert_eq!(
            timestamp(Some(&json!(1_767_225_600_000i64))).as_deref(),
            Some("2026-01-01T00:00:00Z")
        );
        assert_eq!(timestamp(Some(&json!("2026-01-02T03:04:05"))), None);
    }

    #[test]
    fn stable_id_matches_python_dumps_format() {
        assert_eq!(
            stable_id("sess-1", 7),
            "a67c7e6ae1b86d91122fece03b3785626943c709c60d9e135bb7ad77a093d7e1"
        );
        assert_eq!(
            stable_id("sé", 1),
            "4905b245b96d1a1cc66d7ed4f85a0c7e6477cca7f3ef5f22050a0982dd9cabb1"
        );
    }
}
