//! Native Codex runtime backed by the installed `codex app-server` process.
//!
//! The adapter speaks newline-delimited JSON-RPC over stdio. It never proxies
//! model traffic, never reads OAuth credentials and never launches Antigravity.
//! History is read with `thread/read` + `thread/turns/list`; writes use
//! `thread/start`, `thread/resume`, `turn/start`, `turn/steer`,
//! `turn/interrupt` and the server-request responses for approvals and
//! `request_user_input`.

use super::codex_frame;
use super::codex_ipc::{CodexIpc, IpcEvent};
use super::RuntimeFailure;
use super::{codex_approval, codex_config, codex_delta, codex_trust};
use crate::ingest::IngestReporter;
use aa_contract::codex::{
    TrustDecision, DEFAULT_MAX_FRAME_BYTES, OVERSIZED_FRAME_PREVIEW_CHARS, PROJECT_UNTRUSTED_CODE,
    TRUST_QUESTION_TIMEOUT_SECS,
};
use base64::Engine;
use codex_config::CodexConfiguredModel;
use codex_frame::{classify_frame_prefix, BoundedLineReader, FrameOriginKind, FrameRead};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, oneshot, Mutex, RwLock};

pub const RUNTIME_CODEX: &str = "codex";
const INVENTORY_INTERVAL: Duration = Duration::from_secs(60);
const INITIALIZE_TIMEOUT: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------------------
// small helpers
// ---------------------------------------------------------------------------

fn expand_home(raw: &str) -> PathBuf {
    if raw == "~" {
        return std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(raw));
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(raw)
}

fn which(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        let path = expand_home(program);
        return path.is_file().then_some(path);
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(program))
            .find(|candidate| candidate.is_file())
    })
}

fn canonical_path(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_string()
}

fn sha256_hex(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn canonical_json(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let body = keys
                .into_iter()
                .map(|key| format!("{}:{}", json_string(key), canonical_json(&map[key])))
                .collect::<Vec<_>>()
                .join(",");
            format!("{{{body}}}")
        }
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(canonical_json)
                .collect::<Vec<_>>()
                .join(",")
        ),
        other => other.to_string(),
    }
}

fn json_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

fn content_hash(item: &Value) -> String {
    let mut parts = Map::new();
    for key in ["type", "status", "role", "content"] {
        parts.insert(key.into(), item.get(key).cloned().unwrap_or(Value::Null));
    }
    format!(
        "sha256:{}",
        sha256_hex(&canonical_json(&Value::Object(parts)))
    )
}

fn first_string(value: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(text) = value.get(*key).and_then(Value::as_str) {
            if !text.is_empty() {
                return Some(text.to_string());
            }
        }
    }
    None
}

fn nested_string(value: &Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    current
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn unix_iso(seconds: Option<i64>) -> Option<String> {
    seconds.filter(|value| *value > 0).and_then(|value| {
        chrono::DateTime::from_timestamp(value, 0)
            .map(|moment| moment.format("%Y-%m-%dT%H:%M:%SZ").to_string())
    })
}

fn millis_iso(milliseconds: Option<i64>) -> Option<String> {
    milliseconds.filter(|value| *value > 0).and_then(|value| {
        chrono::DateTime::from_timestamp_millis(value)
            .map(|moment| moment.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
    })
}

fn thread_activity_time(thread: &Value) -> Option<String> {
    let raw = thread
        .get("recencyAt")
        .and_then(Value::as_i64)
        .or_else(|| thread.get("updatedAt").and_then(Value::as_i64))
        .or_else(|| thread.get("createdAt").and_then(Value::as_i64))?;
    if raw.abs() >= 100_000_000_000 {
        millis_iso(Some(raw))
    } else {
        unix_iso(Some(raw))
    }
}

fn text_from_value(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().filter_map(text_from_value).collect();
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
        Value::Object(map) => {
            for key in ["text", "message", "rawText", "content", "summary"] {
                if let Some(text) = map.get(key).and_then(text_from_value) {
                    return Some(text);
                }
            }
            for key in ["input", "text_elements", "textElements", "parts", "items"] {
                if let Some(text) = map.get(key).and_then(text_from_value) {
                    return Some(text);
                }
            }
            None
        }
        _ => None,
    }
}

fn strip_attachment_note_suffix(text: &str) -> Option<String> {
    let mut cut = text.len();
    for marker in [
        "\n\nAttached file: ",
        "\n\n[Attached file: ",
        "Attached file: ",
        "[Attached file: ",
    ] {
        if let Some(index) = text.find(marker) {
            if index < cut {
                cut = index;
            }
        }
    }
    let stripped = text[..cut].trim();
    (!stripped.is_empty()).then(|| stripped.to_string())
}

fn user_message_text(raw: &Value, raw_type: &str) -> Option<String> {
    if !matches!(raw_type, "userMessage" | "steeringUserMessage") {
        return None;
    }
    let inputs = raw.get("input").or_else(|| raw.get("content"));
    if let Some(Value::Array(parts)) = inputs {
        let mut texts = Vec::new();
        for part in parts {
            if part.get("type").and_then(Value::as_str) != Some("text") {
                continue;
            }
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                if let Some(clean) = strip_attachment_note_suffix(text) {
                    texts.push(clean);
                }
            }
        }
        if !texts.is_empty() {
            return Some(texts.join("\n"));
        }
        return None;
    }
    text_from_value(raw).and_then(|text| strip_attachment_note_suffix(&text))
}

fn raw_type(raw: &Value) -> String {
    let value = raw
        .get("type")
        .or_else(|| raw.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    if value.is_empty() {
        "unknown".to_string()
    } else {
        value.to_string()
    }
}

fn role_from_values(raw_type: &str, role: Option<&str>) -> Option<String> {
    if let Some(role) = role.filter(|value| !value.is_empty()) {
        return Some(role.to_string());
    }
    match raw_type {
        "reasoning"
        | "plan"
        | "systemMessage"
        | "runtimeMessage"
        | "turnStart"
        | "turnEnd"
        | "error"
        | "contextCompaction"
        | "automaticApprovalReview" => Some("system".to_string()),
        "userMessage" | "steeringUserMessage" => Some("user".to_string()),
        "agentMessage" => Some("assistant".to_string()),
        "commandExecution"
        | "webSearch"
        | "mcpToolCall"
        | "dynamicToolCall"
        | "collabAgentToolCall"
        | "SubAgentActivityThreadItem"
        | "subAgentActivity"
        | "function_call"
        | "function_call_output"
        | "functionCallOutput"
        | "custom_tool_call"
        | "custom_tool_call_output"
        | "toolCall"
        | "toolResult" => Some("tool".to_string()),
        _ => None,
    }
}

fn raw_role(raw: &Value, raw_type: &str) -> Option<String> {
    role_from_values(raw_type, raw.get("role").and_then(Value::as_str))
}

fn item_type_for(raw_type: &str) -> &'static str {
    match raw_type {
        "agentMessage" | "userMessage" | "steeringUserMessage" | "message" => "message",
        "reasoning" | "plan" | "systemMessage" | "runtimeMessage" | "error" | "unknown" => "system",
        "contextCompaction" | "automaticApprovalReview" => "marker",
        "commandExecution"
        | "mcpToolCall"
        | "dynamicToolCall"
        | "collabAgentToolCall"
        | "SubAgentActivityThreadItem"
        | "subAgentActivity"
        | "webSearch"
        | "function_call"
        | "function_call_output"
        | "functionCallOutput"
        | "custom_tool_call"
        | "custom_tool_call_output"
        | "toolCall"
        | "toolResult" => "tool",
        "fileChange" | "file_change" | "imageView" => "artifact",
        "turnStart" => "turn.start",
        "turnEnd" => "turn.end",
        _ => "system",
    }
}

fn status_for(raw_status: Option<&str>) -> &'static str {
    match raw_status {
        Some("inProgress" | "in_progress") => "running",
        Some("completed") => "done",
        Some("pending") => "pending",
        Some("failed") => "failed",
        Some("cancelled") => "cancelled",
        Some("interrupted") => "interrupted",
        Some("hidden") => "hidden",
        _ => "done",
    }
}

fn uses_turn_position(raw_type: &str) -> bool {
    !matches!(
        raw_type,
        "contextCompaction" | "runtimeMessage" | "turnEnd" | "turnStart" | "plan"
    )
}

fn turn_lane(raw_type: &str, role: Option<&str>) -> String {
    if role == Some("user") {
        return "user-message".to_string();
    }
    if role == Some("assistant") && matches!(raw_type, "agentMessage" | "message") {
        return "assistant-message".to_string();
    }
    if raw_type == "reasoning" {
        return "reasoning".to_string();
    }
    if role == Some("tool") {
        return format!("tool:{raw_type}");
    }
    if role == Some("system") {
        return format!("system:{raw_type}");
    }
    format!("{}:{raw_type}", role.unwrap_or("item"))
}

fn turn_position_item_id(external: &str, turn_id: &str, lane: &str, position: i64) -> String {
    let identity = format!("codex-turn-item-v2\0{external}\0{turn_id}\0{lane}\0{position}");
    format!("codex_item_{}", &sha256_hex(&identity)[..32])
}

fn safe_component(value: &str) -> String {
    let safe: String = value
        .chars()
        .map(|character| {
            if character.is_alphanumeric() || character == '_' || character == '-' {
                character
            } else {
                '_'
            }
        })
        .take(96)
        .collect();
    if safe.is_empty() {
        sha256_hex(value)[..24].to_string()
    } else {
        safe
    }
}

fn derived_fallback(
    raw_type: &str,
    role: Option<&str>,
    turn_id: Option<&str>,
    index: usize,
) -> String {
    if raw_type == "reasoning" {
        return format!("reasoning-{index}");
    }
    let parts: Vec<String> = [
        raw_type.to_string(),
        role.unwrap_or("").to_string(),
        turn_id.unwrap_or("").to_string(),
        index.to_string(),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .map(|part| safe_component(&part))
    .collect();
    if parts.is_empty() {
        format!("item-{index}")
    } else {
        parts.join("-")
    }
}

fn native_item_id(raw: &Value) -> Option<String> {
    first_string(raw, &["id", "itemId", "item_id"])
}

fn client_message_id(raw: &Value) -> Option<String> {
    for key in [
        "clientMessageId",
        "clientUserMessageId",
        "clientId",
        "client_id",
    ] {
        if let Some(value) = raw.get(key).and_then(Value::as_str) {
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn system_kind(raw_type: &str) -> &'static str {
    match raw_type {
        "turnStart" => "turn_start",
        "turnEnd" => "turn_end",
        "error" => "error",
        "runtimeMessage" => "runtime",
        "contextCompaction" => "compact",
        _ => "system",
    }
}

fn compact_state(status: &str) -> &'static str {
    match status {
        "running" => "started",
        "failed" | "cancelled" | "interrupted" => {
            if status == "failed" {
                "failed"
            } else if status == "cancelled" {
                "cancelled"
            } else {
                "interrupted"
            }
        }
        _ => "completed",
    }
}

fn normalized_file_changes(value: &Value) -> Value {
    let Some(map) = value.as_object() else {
        return value.clone();
    };
    if map.values().all(Value::is_object) && map.is_empty()
        || map.values().all(|change| change.get("path").is_none())
    {
        // already an array-like list of changes
    }
    let mut changes = Vec::new();
    for (path, change) in map {
        let Some(change) = change.as_object() else {
            continue;
        };
        let action = change
            .get("action")
            .or_else(|| change.get("type"))
            .or_else(|| change.get("operation"))
            .and_then(Value::as_str);
        let diff = change
            .get("diff")
            .or_else(|| change.get("patch"))
            .or_else(|| change.get("content"))
            .and_then(Value::as_str);
        let mut item = Map::new();
        item.insert("path".into(), json!(path));
        item.insert("kind".into(), json!(action.unwrap_or("unknown")));
        if let Some(action) = action {
            item.insert("action".into(), json!(action));
        }
        if let Some(diff) = diff {
            item.insert("diff".into(), json!(diff));
        }
        changes.push(Value::Object(item));
    }
    if changes.is_empty() {
        value.clone()
    } else {
        Value::Array(changes)
    }
}

/// Normalize Codex `thread/tokenUsage/updated` params into a usage snapshot.
/// Tolerates camelCase and snake_case keys; `last.totalTokens` is the context
/// occupancy after the last request (orca `readCodexContextUsage`).
pub fn codex_token_usage_snapshot(params: &Value) -> Option<aa_contract::display::UsageSnapshot> {
    let token_usage = params
        .get("tokenUsage")
        .or_else(|| params.get("token_usage"))
        .cloned()
        .unwrap_or(Value::Null);
    let last = token_usage
        .get("last")
        .or_else(|| token_usage.get("last_usage"))
        .cloned()
        .unwrap_or(Value::Null);
    let number = |value: &Value, keys: &[&str]| -> u64 {
        keys.iter()
            .find_map(|key| value.get(*key).and_then(Value::as_u64))
            .unwrap_or(0)
    };
    let context_tokens = number(&last, &["totalTokens", "total_tokens"]);
    if context_tokens == 0 {
        return None;
    }
    let window = token_usage
        .get("modelContextWindow")
        .or_else(|| token_usage.get("model_context_window"))
        .or_else(|| params.get("modelContextWindow"))
        .and_then(Value::as_u64)
        .filter(|value| *value > 0);
    Some(aa_contract::display::UsageSnapshot {
        input_tokens: number(&last, &["inputTokens", "input_tokens"]),
        cache_creation_input_tokens: number(
            &last,
            &["cacheCreationInputTokens", "cache_creation_input_tokens"],
        ),
        cache_read_input_tokens: number(
            &last,
            &[
                "cachedInputTokens",
                "cacheReadInputTokens",
                "cache_read_input_tokens",
            ],
        ),
        output_tokens: number(&last, &["outputTokens", "output_tokens"]),
        context_tokens,
        context_window: window,
        model: None,
    })
}

/// Parse a Codex plan document (`item/plan/delta` text) into steps: markdown
/// checkboxes (`- [x] …`, `- [ ] …`) or plain non-empty lines (`pending`).
fn plan_steps_from_text(text: &str) -> Vec<aa_contract::display::PlanStep> {
    let mut steps = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (status, title) = if let Some(rest) = trimmed.strip_prefix("- [") {
            match rest.split_once(']') {
                Some((mark, title)) => (
                    if mark.trim().eq_ignore_ascii_case("x") {
                        "completed"
                    } else {
                        "pending"
                    },
                    title.trim(),
                ),
                None => ("pending", trimmed),
            }
        } else if let Some(rest) = trimmed.strip_prefix("* [") {
            match rest.split_once(']') {
                Some((mark, title)) => (
                    if mark.trim().eq_ignore_ascii_case("x") {
                        "completed"
                    } else {
                        "pending"
                    },
                    title.trim(),
                ),
                None => ("pending", trimmed),
            }
        } else {
            let stripped = trimmed
                .strip_prefix("- ")
                .or_else(|| trimmed.strip_prefix("* "))
                .unwrap_or(trimmed);
            ("pending", stripped.trim())
        };
        if title.is_empty() {
            continue;
        }
        steps.push(aa_contract::display::PlanStep::new(
            format!("step-{}", steps.len() + 1),
            title,
            status,
        ));
    }
    steps
}

fn item_content(raw: &Value, raw_type: &str, item_type: &str, status: &str) -> Value {
    let text = if matches!(raw_type, "userMessage" | "steeringUserMessage") {
        user_message_text(raw, raw_type)
    } else {
        text_from_value(raw)
    };
    match raw_type {
        "reasoning" => {
            let mut reasoning_text = text_from_value(raw).filter(|value| !value.is_empty());
            if reasoning_text.is_none() {
                let mut parts = Vec::new();
                for key in ["content", "summary"] {
                    if let Some(values) = raw.get(key).and_then(Value::as_array) {
                        for item in values {
                            if let Some(text) = text_from_value(item) {
                                parts.push(text);
                            }
                        }
                    }
                }
                if !parts.is_empty() {
                    reasoning_text = Some(parts.join("\n"));
                }
            }
            if let Some(reasoning_text) = reasoning_text {
                json!({"kind": "reasoning", "text": reasoning_text, "format": "markdown"})
            } else {
                json!({"kind": "reasoning"})
            }
        }
        "plan" => {
            // Codex `plan` items carry either a structured step list
            // (`plan: [{step, status}]`) or free text (`item/plan/delta`).
            let steps = if raw.get("plan").is_some() {
                aa_contract::display::parse_plan_steps(&json!({"steps": raw.get("plan")}))
            } else {
                plan_steps_from_text(&text.clone().unwrap_or_default())
            };
            aa_contract::display::plan_content(aa_contract::display::DEFAULT_PLAN_ID, &steps)
        }
        "systemMessage" | "runtimeMessage" | "turnStart" | "turnEnd" | "error" => {
            let mut content = Map::new();
            content.insert("kind".into(), json!(system_kind(raw_type)));
            if let Some(text) = text.filter(|value| !value.is_empty()) {
                content.insert("text".into(), json!(text));
                content.insert("format".into(), json!("markdown"));
            }
            if raw_type == "error" {
                if let Some(error) = raw.get("error").filter(|value| value.is_object()) {
                    content.insert("error".into(), error.clone());
                }
            }
            Value::Object(content)
        }
        "contextCompaction" => {
            let state = compact_state(status);
            let label = match state {
                "started" => "正在压缩上下文",
                "completed" => "对话已压缩",
                _ => "上下文压缩未完成",
            };
            let mut content = Map::new();
            content.insert("kind".into(), json!("compact"));
            content.insert("label".into(), json!(label));
            content.insert("state".into(), json!(state));
            if let Some(text) = text.filter(|value| !value.is_empty()) {
                content.insert("text".into(), json!(text));
                content.insert("format".into(), json!("markdown"));
            }
            Value::Object(content)
        }
        "imageView" => {
            let path = first_string(raw, &["path", "filePath", "url"]).unwrap_or_default();
            let mut content = Map::new();
            content.insert("kind".into(), json!("image"));
            content.insert("path".into(), json!(path));
            if let Some(media) = first_string(raw, &["mediaType", "media_type", "mimeType"]) {
                content.insert("mediaType".into(), json!(media));
            }
            Value::Object(content)
        }
        "fileChange" | "file_change" => {
            let mut content = Map::new();
            content.insert("kind".into(), json!("file_change"));
            content.insert(
                "path".into(),
                json!(first_string(raw, &["path", "filePath"]).unwrap_or_default()),
            );
            content.insert(
                "action".into(),
                json!(first_string(raw, &["action"]).unwrap_or_else(|| "unknown".to_string())),
            );
            content.insert(
                "patch".into(),
                json!(first_string(raw, &["patch"]).unwrap_or_default()),
            );
            content.insert(
                "changes".into(),
                raw.get("changes")
                    .map(normalized_file_changes)
                    .unwrap_or_else(|| json!([])),
            );
            Value::Object(content)
        }
        "mcpToolCall" | "dynamicToolCall" => json!({
            "kind": "mcp",
            "server": first_string(raw, &["server", "serverName"]).unwrap_or_default(),
            "tool": first_string(raw, &["tool", "name"]).unwrap_or_else(|| "tool".to_string()),
            "arguments": raw.get("arguments").cloned().unwrap_or(Value::Null),
            "result": raw.get("result").or_else(|| raw.get("output")).cloned().unwrap_or(Value::Null),
            "error": raw.get("error").or_else(|| raw.get("message")).cloned().unwrap_or(Value::Null),
        }),
        "collabAgentToolCall" | "SubAgentActivityThreadItem" | "subAgentActivity" => {
            let source_name =
                first_string(raw, &["name", "kind", "activityKind"]).unwrap_or_default();
            let action = match source_name.as_str() {
                "spawnAgent" | "started" => "spawn",
                "sendInput" | "interacted" => "send_input",
                "resumeAgent" => "resume",
                "wait" => "wait",
                "closeAgent" | "interrupted" => "close",
                "completed" => "completed",
                _ => "unknown",
            };
            let arguments = raw
                .get("arguments")
                .filter(|value| value.is_object())
                .cloned()
                .unwrap_or_else(|| {
                    json!({
                        "senderThreadId": raw.get("senderThreadId").cloned().unwrap_or(Value::Null),
                        "receiverThreadIds": raw.get("receiverThreadIds").cloned().unwrap_or_else(|| json!([])),
                        "prompt": raw.get("prompt").cloned().unwrap_or(Value::Null),
                        "model": raw.get("model").cloned().unwrap_or(Value::Null),
                        "reasoningEffort": raw.get("reasoningEffort").cloned().unwrap_or(Value::Null),
                    })
                });
            let targets: Vec<Value> = arguments
                .get("receiverThreadIds")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(Value::is_string)
                .collect();
            let mut content = Map::new();
            content.insert("kind".into(), json!("agent_call"));
            content.insert("action".into(), json!(action));
            if let Some(title) = arguments.get("description").and_then(Value::as_str) {
                content.insert("title".into(), json!(title));
                content.insert("description".into(), json!(title));
            } else if !source_name.is_empty() {
                content.insert("title".into(), json!(source_name));
            }
            if let Some(prompt) = arguments.get("prompt").and_then(Value::as_str) {
                content.insert("prompt".into(), json!(prompt));
            }
            if targets.len() == 1 {
                content.insert("agentId".into(), targets[0].clone());
            }
            if let Some(caller) = arguments.get("senderThreadId").and_then(Value::as_str) {
                content.insert("callerId".into(), json!(caller));
            }
            content.insert("targetIds".into(), Value::Array(targets));
            for key in ["model", "reasoningEffort"] {
                if let Some(value) = arguments.get(key).and_then(Value::as_str) {
                    content.insert(key.into(), json!(value));
                }
            }
            let output = raw.get("output").or_else(|| raw.get("agents"));
            if let Some(agents) = output.filter(|value| value.is_object()) {
                content.insert("agents".into(), agents.clone());
                content.insert("output".into(), agents.clone());
            }
            content.insert("input".into(), arguments);
            Value::Object(content)
        }
        "webSearch" => json!({
            "kind": "web_search",
            "query": first_string(raw, &["query", "message"]).unwrap_or_default(),
            "action": raw.get("action").cloned().unwrap_or(Value::Null),
        }),
        "commandExecution" => {
            let mut content = Map::new();
            content.insert("kind".into(), json!("command"));
            content.insert(
                "command".into(),
                json!(first_string(raw, &["command", "cmd"]).unwrap_or_default()),
            );
            let output = raw
                .get("aggregatedOutput")
                .cloned()
                .or_else(|| raw.get("output").cloned())
                .or_else(|| raw.get("outputText").cloned())
                .unwrap_or_else(|| json!(""));
            content.insert(
                "output".into(),
                json!(text_from_value(&output).unwrap_or_default()),
            );
            content.insert("format".into(), json!("text"));
            if let Some(exit) = raw.get("exitCode").and_then(Value::as_i64) {
                content.insert("exitCode".into(), json!(exit));
            }
            Value::Object(content)
        }
        "function_call" => {
            let name = first_string(raw, &["name", "function", "tool"])
                .unwrap_or_else(|| "function".to_string());
            let arguments = raw
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| raw.get("input").cloned().unwrap_or(Value::Null));
            if matches!(name.as_str(), "web_search" | "web_search_preview") {
                json!({
                    "kind": "web_search",
                    "function": name,
                    "query": arguments.get("query").and_then(Value::as_str).unwrap_or_default(),
                    "arguments": arguments,
                })
            } else {
                json!({
                    "kind": "mcp",
                    "server": "function",
                    "tool": name,
                    "arguments": arguments,
                    "result": Value::Null,
                    "error": Value::Null,
                })
            }
        }
        "custom_tool_call" => {
            let name = first_string(raw, &["name"]).unwrap_or_else(|| "custom_tool".to_string());
            let input = raw
                .get("input")
                .cloned()
                .unwrap_or_else(|| raw.get("arguments").cloned().unwrap_or(Value::Null));
            if matches!(name.as_str(), "apply_patch" | "file_change") {
                json!({"kind": "file_change", "tool": name, "changes": input})
            } else {
                json!({
                    "kind": "mcp",
                    "server": "custom",
                    "tool": name,
                    "arguments": input,
                    "result": Value::Null,
                    "error": Value::Null,
                })
            }
        }
        "function_call_output"
        | "functionCallOutput"
        | "custom_tool_call_output"
        | "toolResult" => {
            let output = raw.get("output").cloned().unwrap_or(Value::Null);
            json!({
                "kind": "tool_result",
                "result": output,
                "output": if output.is_string() { output } else { Value::Null },
                "error": Value::Null,
            })
        }
        _ => {
            if let Some(text) = text.filter(|value| !value.is_empty()) {
                if item_type == "message" {
                    json!({"kind": "markdown", "text": text, "format": "markdown"})
                } else {
                    json!({"kind": "unknown", "rawType": raw_type, "text": text})
                }
            } else {
                json!({"kind": "unknown", "rawType": raw_type})
            }
        }
    }
}

// ---------------------------------------------------------------------------
// app-server client
// ---------------------------------------------------------------------------

type PendingRequests = HashMap<String, oneshot::Sender<Result<Value, RuntimeFailure>>>;

/// Events from the app-server stdout reader: parsed JSON-RPC messages plus
/// oversized-frame records that survived frame-size protection.
enum AppServerEvent {
    Message(Value),
    OversizedFrame {
        observed_bytes: usize,
        method: Option<String>,
        origin_kind: FrameOriginKind,
        preview: String,
    },
}

struct AppServerClient {
    stdin: Arc<Mutex<ChildStdin>>,
    child: Mutex<Child>,
    pending: Arc<Mutex<PendingRequests>>,
    next_id: AtomicU64,
    stopping: AtomicBool,
}

impl AppServerClient {
    async fn spawn(
        program: &Path,
        home: &Path,
        env: &Value,
        cwd: Option<&str>,
        max_frame_bytes: usize,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<AppServerEvent>), RuntimeFailure> {
        let max_frame_bytes = if max_frame_bytes == 0 {
            DEFAULT_MAX_FRAME_BYTES
        } else {
            max_frame_bytes
        };
        let mut command = Command::new(program);
        command
            .arg("app-server")
            .env_remove("LD_LIBRARY_PATH")
            .env_remove("LD_PRELOAD")
            .env("CODEX_HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        if let Some(environment) = env.as_object() {
            for (key, value) in environment {
                if let Some(value) = value.as_str() {
                    command.env(key, value);
                }
            }
        }
        let mut child = command.spawn().map_err(|error| {
            RuntimeFailure::new(
                "runtime_unavailable",
                format!("无法启动 Codex app-server：{error}"),
            )
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| RuntimeFailure::new("runtime_unavailable", "Codex stdin 不可用"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| RuntimeFailure::new("runtime_unavailable", "Codex stdout 不可用"))?;
        let stderr = child.stderr.take();
        let stdin_shared = Arc::new(Mutex::new(stdin));
        let writer_for_errors = stdin_shared.clone();
        let pending: Arc<Mutex<PendingRequests>> = Arc::new(Mutex::new(HashMap::new()));
        let (sender, receiver) = mpsc::unbounded_channel();
        let reader_pending = pending.clone();
        tokio::spawn(async move {
            let mut reader = BoundedLineReader::new(stdout, max_frame_bytes);
            loop {
                let frame = match reader.next_frame().await {
                    Ok(FrameRead::Eof) | Err(_) => break,
                    Ok(frame) => frame,
                };
                match frame {
                    FrameRead::Eof => break,
                    FrameRead::Line(line) => {
                        let Ok(value) = serde_json::from_slice::<Value>(&line) else {
                            continue;
                        };
                        let id = value.get("id").cloned();
                        let has_method = value.get("method").is_some();
                        if let Some(id) = id {
                            if has_method {
                                let _ = sender.send(AppServerEvent::Message(value));
                                continue;
                            }
                            let key = id
                                .as_str()
                                .map(str::to_string)
                                .unwrap_or_else(|| id.to_string());
                            let responder = reader_pending.lock().await.remove(&key);
                            if let Some(responder) = responder {
                                let result = if let Some(error) = value.get("error") {
                                    let code = error
                                        .get("code")
                                        .and_then(Value::as_i64)
                                        .map(|value| value.to_string())
                                        .unwrap_or_else(|| "codex_error".to_string());
                                    let message = error
                                        .get("message")
                                        .and_then(Value::as_str)
                                        .unwrap_or("Codex 请求失败")
                                        .to_string();
                                    Err(RuntimeFailure::new(format!("codex_{code}"), message))
                                } else {
                                    Ok(value.get("result").cloned().unwrap_or(Value::Null))
                                };
                                let _ = responder.send(result);
                            }
                            continue;
                        }
                        let _ = sender.send(AppServerEvent::Message(value));
                    }
                    FrameRead::Oversized {
                        observed_bytes,
                        prefix,
                    } => {
                        let origin = classify_frame_prefix(&prefix);
                        let preview_text = String::from_utf8_lossy(&prefix)
                            .chars()
                            .take(OVERSIZED_FRAME_PREVIEW_CHARS)
                            .collect::<String>();
                        match origin.kind {
                            FrameOriginKind::Response => {
                                // Fail only the waiter that owns this id; the
                                // app-server connection and other requests live on.
                                if let Some(id) = &origin.id {
                                    let key = id
                                        .as_str()
                                        .map(str::to_string)
                                        .unwrap_or_else(|| id.to_string());
                                    if let Some(responder) =
                                        reader_pending.lock().await.remove(&key)
                                    {
                                        let _ = responder.send(Err(RuntimeFailure::new(
                                            aa_contract::codex::FRAME_TOO_LARGE_CODE,
                                            format!(
                                                "Codex 响应超过单帧 {max_frame_bytes} 字节上限（实际 {observed_bytes} 字节），已截断丢弃并保留连接"
                                            ),
                                        )));
                                        continue;
                                    }
                                }
                                let _ = sender.send(AppServerEvent::OversizedFrame {
                                    observed_bytes,
                                    method: origin.method,
                                    origin_kind: origin.kind,
                                    preview: preview_text,
                                });
                            }
                            FrameOriginKind::ServerRequest => {
                                if let Some(id) = &origin.id {
                                    let mut stdin = writer_for_errors.lock().await;
                                    let payload = serde_json::json!({
                                        "jsonrpc": "2.0",
                                        "id": id,
                                        "error": {
                                            "code": -32600,
                                            "message": aa_contract::codex::FRAME_TOO_LARGE_CODE,
                                        }
                                    })
                                    .to_string()
                                        + "\n";
                                    let _ = stdin.write_all(payload.as_bytes()).await;
                                    let _ = stdin.flush().await;
                                }
                                let _ = sender.send(AppServerEvent::OversizedFrame {
                                    observed_bytes,
                                    method: origin.method,
                                    origin_kind: origin.kind,
                                    preview: preview_text,
                                });
                            }
                            FrameOriginKind::Notification | FrameOriginKind::Unknown => {
                                // Do NOT tear down the connection: emit a
                                // frame_too_large notice and keep processing.
                                let _ = sender.send(AppServerEvent::OversizedFrame {
                                    observed_bytes,
                                    method: origin.method,
                                    origin_kind: origin.kind,
                                    preview: preview_text,
                                });
                            }
                        }
                    }
                }
            }
            let mut map = reader_pending.lock().await;
            for (_, responder) in map.drain() {
                let _ = responder.send(Err(RuntimeFailure::new(
                    "codex_exited",
                    "Codex app-server 已退出",
                )));
            }
        });
        if let Some(stderr) = stderr {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    tracing::debug!(target: "aa_connector::codex", "{line}");
                }
            });
        }
        Ok((
            Arc::new(Self {
                stdin: stdin_shared,
                child: Mutex::new(child),
                pending,
                next_id: AtomicU64::new(1),
                stopping: AtomicBool::new(false),
            }),
            receiver,
        ))
    }

    async fn send_raw(&self, value: &Value) -> Result<(), RuntimeFailure> {
        let mut stdin = self.stdin.lock().await;
        let mut line = serde_json::to_string(value)
            .map_err(|error| RuntimeFailure::new("codex_error", error.to_string()))?;
        line.push('\n');
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|error| RuntimeFailure::new("codex_exited", error.to_string()))?;
        stdin
            .flush()
            .await
            .map_err(|error| RuntimeFailure::new("codex_exited", error.to_string()))
    }

    async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RuntimeFailure> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let key = id.to_string();
        let (responder, receiver) = oneshot::channel();
        self.pending.lock().await.insert(key.clone(), responder);
        let payload = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if let Err(error) = self.send_raw(&payload).await {
            self.pending.lock().await.remove(&key);
            return Err(error);
        }
        match tokio::time::timeout(timeout, receiver).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(RuntimeFailure::new("codex_exited", "Codex 响应通道已关闭")),
            Err(_) => {
                self.pending.lock().await.remove(&key);
                Err(RuntimeFailure::new(
                    "codex_timeout",
                    format!("{method} 超时"),
                ))
            }
        }
    }

    async fn notify(&self, method: &str, params: Value) -> Result<(), RuntimeFailure> {
        self.send_raw(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
            .await
    }

    async fn respond(&self, request_id: &Value, result: Value) -> Result<(), RuntimeFailure> {
        self.send_raw(&json!({"jsonrpc": "2.0", "id": request_id, "result": result}))
            .await
    }

    async fn respond_error(
        &self,
        request_id: &Value,
        code: i64,
        message: &str,
    ) -> Result<(), RuntimeFailure> {
        self.send_raw(&json!({
            "jsonrpc": "2.0",
            "id": request_id,
            "error": {"code": code, "message": message}
        }))
        .await
    }

    async fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let mut child = self.child.lock().await;
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
}

// ---------------------------------------------------------------------------
// runtime state and app-server events
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct CodexNotice {
    notice: Value,
    request_id: Option<Value>,
    method: String,
    thread_id: String,
    kind: String,
    /// permissions payload echoed back for approval responses
    permissions: Option<Value>,
    /// raw `request_user_input` params used to convert form answers
    input_params: Option<Value>,
    option_labels: HashMap<String, HashMap<String, String>>,
    /// answered through the Codex Desktop IPC owner instead of our app-server
    ipc: bool,
}

/// A thread followed through the Codex IPC owner/follower protocol. Codex
/// Desktop owns the writer lock; we mirror its `conversationState` and send
/// `thread-follower-*` requests to that owner.
#[derive(Debug, Clone, Default)]
struct FollowedThread {
    thread_id: String,
    status: String,
    owner: Option<String>,
    revision: Option<i64>,
    state: Option<Value>,
    /// last time a follow probe was attempted (epoch millis)
    probed_at_ms: i64,
    /// last projected metadata marker
    meta_marker: String,
    /// last projected state marker
    state_marker: String,
    /// last projected timeline marker (content hash)
    timeline_marker: String,
    /// last timeline publish time (epoch millis)
    timeline_at_ms: i64,
    /// last projection time (epoch millis)
    last_projected_at_ms: i64,
    /// a trailing projection is scheduled
    trailing_projection: bool,
}

#[derive(Debug, Clone, Default)]
struct TurnState {
    turn_id: String,
    next_position_by_lane: HashMap<String, i64>,
    position_by_item: HashMap<String, (String, i64)>,
}

#[derive(Debug, Clone, Default)]
struct CodexSession {
    session_id: String,
    external_session_id: String,
    status: String,
    active_turn_id: Option<String>,
    /// Connector-assigned run identity, independent of Codex's turn id.
    run_id: Option<String>,
    turns: HashMap<String, TurnState>,
    turn_order: Vec<String>,
    selections: HashMap<String, String>,
    title: Option<String>,
    cwd: Option<String>,
    activity_at: Option<String>,
    /// false for archived threads, which are metadata-only until unarchived.
    writable: bool,
    read_only_reason: Option<String>,
    /// thread is owned by another app-server (desktop/IDE): history is readable
    /// but writing needs an IPC follower that this build does not implement.
    foreign_writer: bool,
    /// items already accepted by the Server, keyed by item id -> content hash
    published: HashMap<String, String>,
    last_error: Option<Value>,
    history_marker: Option<String>,
    /// currently projected live items keyed by "{itemId}:{rawType}"
    live_items: HashMap<String, CodexItem>,
    /// Last live context usage snapshot (`thread/tokenUsage/updated`).
    usage: Option<aa_contract::display::UsageSnapshot>,
    /// Selection scopes accepted while a turn was active; they apply on the
    /// next turn and surface in `metadata.pendingSelectionScopes`.
    pending_selections: HashSet<String>,
    /// Last emitted plan content hash + revision (in-place plan updates).
    plan_hash: Option<String>,
    plan_revision: i64,
    /// Open `usage_limit` notice for this session (account rate limits).
    quota_notice: Option<Value>,
}

impl CodexSession {
    fn is_active(&self) -> bool {
        self.active_turn_id.is_some()
    }

    /// Starts a run identity, replacing any prior one for this session.
    fn start_run(&mut self) -> String {
        let run_id = uuid::Uuid::new_v4().to_string();
        self.run_id = Some(run_id.clone());
        run_id
    }

    fn can_send(&self) -> Option<String> {
        if !self.writable {
            return Some(
                self.read_only_reason
                    .clone()
                    .unwrap_or_else(|| "该会话当前只读".to_string()),
            );
        }
        if let Some(turn_id) = &self.active_turn_id {
            return Some(format!("Codex 正在处理当前轮次（{turn_id}）"));
        }
        None
    }
}

struct RuntimeState {
    home: PathBuf,
    namespace: String,
    client: Arc<AppServerClient>,
    catalog: tokio::sync::RwLock<Vec<Value>>,
    sessions: Mutex<HashMap<String, CodexSession>>,
    notices: Mutex<HashMap<String, CodexNotice>>,
    meta_published: Mutex<HashMap<String, String>>,
    inventory_task: Mutex<Option<tokio::task::AbortHandle>>,
    ipc: RwLock<Option<Arc<CodexIpc>>>,
    followed: Mutex<HashMap<String, FollowedThread>>,
    ipc_task: Mutex<Option<tokio::task::AbortHandle>>,
    /// threads this process loaded with thread/start or thread/resume
    loaded_threads: Mutex<HashSet<String>>,
    /// threads whose IPC follow is being discovered in the background
    follow_inflight: Mutex<HashSet<String>>,
    stopping: AtomicBool,
    /// Merged delta accumulator keyed by (threadId, turnId, itemId).
    delta_merger: Mutex<codex_delta::DeltaMerger>,
    delta_flush_task: Mutex<Option<tokio::task::AbortHandle>>,
    /// Pending trust preflight questions keyed by noticeId.
    trust_questions: Mutex<HashMap<String, PendingTrustQuestion>>,
    trust_question_seq: AtomicU64,
    /// Max accepted app-server NDJSON line bytes.
    max_frame_bytes: usize,
    /// Max wait for a trust question before giving up.
    trust_question_timeout: Duration,
}

#[derive(Debug, Clone)]
struct PendingTimelineAttachment {
    client_message_id: String,
    text: String,
    attachments: Vec<Value>,
}

fn normalize_attachment_match_text(text: &str) -> String {
    text.trim()
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A pending project-trust question. The original `session.create` or
/// `session.send_message` coroutine awaits on `receiver` and resumes
/// `thread/start` + `turn/start` itself once the user confirms trust (so a
/// slow Server RPC never orphans a thread or replays a message on timeout).
struct PendingTrustQuestion {
    canonical_cwd: PathBuf,
    session_id: String,
    sender: oneshot::Sender<TrustDecision>,
    timeout_task: tokio::task::AbortHandle,
}

pub struct CodexRuntime {
    reporter: Arc<RwLock<Option<IngestReporter>>>,
    connector_id: RwLock<String>,
    runtime_id: RwLock<String>,
    state: RwLock<Option<Arc<RuntimeState>>>,
    inventory_task: Mutex<Option<tokio::task::AbortHandle>>,
    timeline_attachments: Mutex<HashMap<String, Vec<PendingTimelineAttachment>>>,
}

impl CodexRuntime {
    pub fn new(reporter: Arc<RwLock<Option<IngestReporter>>>) -> Arc<Self> {
        Arc::new(Self {
            reporter,
            connector_id: RwLock::new(String::new()),
            runtime_id: RwLock::new(RUNTIME_CODEX.to_string()),
            state: RwLock::new(None),
            inventory_task: Mutex::new(None),
            timeline_attachments: Mutex::new(HashMap::new()),
        })
    }

    /// Remember the user-visible timeline attachments for a sent message so
    /// resumed history and live projections keep the same cards as the phone's
    /// optimistic bubble.
    async fn remember_timeline_attachments(
        &self,
        params: &Value,
        external: &str,
        content: &str,
        client_message_id: &str,
    ) {
        let Some(attachments) = params
            .get("_codexTimelineAttachments")
            .and_then(Value::as_array)
            .filter(|items| !items.is_empty())
            .cloned()
        else {
            return;
        };
        let text = strip_attachment_note_suffix(content).unwrap_or_else(|| content.to_string());
        let text = normalize_attachment_match_text(&text);
        let mut bindings = self.timeline_attachments.lock().await;
        let list = bindings.entry(external.to_string()).or_default();
        list.retain(|entry| !(entry.client_message_id == client_message_id && entry.text == text));
        list.push(PendingTimelineAttachment {
            client_message_id: client_message_id.to_string(),
            text,
            attachments,
        });
        if list.len() > 100 {
            let excess = list.len() - 100;
            list.drain(0..excess);
        }
    }

    async fn attach_timeline_attachments(&self, external: &str, item: &mut CodexItem) {
        if !matches!(
            item.raw_type.as_str(),
            "userMessage" | "steeringUserMessage"
        ) {
            return;
        }
        let Some(content) = item.content.as_object() else {
            return;
        };
        if content.get("attachments").is_some() {
            return;
        }
        let client_id = item
            .source
            .get("clientMessageId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        let text = content
            .get("text")
            .and_then(Value::as_str)
            .map(normalize_attachment_match_text)
            .unwrap_or_default();
        let bindings = self.timeline_attachments.lock().await;
        let Some(list) = bindings.get(external) else {
            return;
        };
        let matched = list.iter().rev().find(|entry| {
            client_id.is_some_and(|id| entry.client_message_id == id)
                || (!text.is_empty() && entry.text == text)
        });
        let Some(matched) = matched else {
            return;
        };
        let attachments = matched.attachments.clone();
        drop(bindings);
        if let Some(map) = item.content.as_object_mut() {
            map.insert("attachments".into(), Value::Array(attachments));
        }
    }

    async fn reporter(&self) -> Option<IngestReporter> {
        self.reporter.read().await.clone()
    }

    async fn connector_id(&self) -> String {
        self.connector_id.read().await.clone()
    }

    async fn runtime_id(&self) -> String {
        self.runtime_id.read().await.clone()
    }

    pub async fn start(
        self: &Arc<Self>,
        connector_id: &str,
        runtime_id: &str,
        config: &Value,
    ) -> Result<(), RuntimeFailure> {
        *self.connector_id.write().await = connector_id.to_string();
        *self.runtime_id.write().await = runtime_id.to_string();
        let program = codex_binary(config).ok_or_else(|| {
            RuntimeFailure::new(
                "runtime_unavailable",
                "未找到 codex 可执行文件；请安装 Codex 或在运行时配置中设置 codexExecutablePath。",
            )
        })?;
        let home = codex_home_dir(config);
        if let Err(error) = std::fs::create_dir_all(&home) {
            return Err(RuntimeFailure::new(
                "runtime_unavailable",
                format!("无法创建 Codex Home {}: {error}", home.display()),
            ));
        }
        let cwd = config
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty());
        let environment = config
            .get("environment")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let max_frame_bytes = config
            .get("maxFrameBytes")
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .filter(|v| *v >= 1024)
            .unwrap_or(DEFAULT_MAX_FRAME_BYTES);
        let trust_question_timeout = config
            .get("trustQuestionTimeoutMs")
            .and_then(Value::as_u64)
            .filter(|ms| *ms >= 50)
            .map(Duration::from_millis)
            .unwrap_or(Duration::from_secs(TRUST_QUESTION_TIMEOUT_SECS));
        let (client, mut events) =
            AppServerClient::spawn(&program, &home, &environment, cwd, max_frame_bytes).await?;
        let request = |method: &'static str, params: Value| {
            let client = client.clone();
            async move { client.request(method, params, INITIALIZE_TIMEOUT).await }
        };
        request(
            "initialize",
            json!({
                "clientInfo": {"name": "agentary", "version": env!("CARGO_PKG_VERSION")},
                "capabilities": {"experimentalApi": true}
            }),
        )
        .await?;
        client.notify("initialized", json!({})).await?;

        let namespace = codex_namespace(connector_id, runtime_id, &home);
        let runtime = Arc::new(RuntimeState {
            home,
            namespace,
            client: client.clone(),
            catalog: tokio::sync::RwLock::new(Vec::new()),
            sessions: Mutex::new(HashMap::new()),
            notices: Mutex::new(HashMap::new()),
            meta_published: Mutex::new(HashMap::new()),
            inventory_task: Mutex::new(None),
            ipc: RwLock::new(None),
            followed: Mutex::new(HashMap::new()),
            ipc_task: Mutex::new(None),
            loaded_threads: Mutex::new(HashSet::new()),
            follow_inflight: Mutex::new(HashSet::new()),
            stopping: AtomicBool::new(false),
            delta_merger: Mutex::new(codex_delta::DeltaMerger::default()),
            delta_flush_task: Mutex::new(None),
            trust_questions: Mutex::new(HashMap::new()),
            trust_question_seq: AtomicU64::new(1),
            max_frame_bytes,
            trust_question_timeout,
        });
        if let Ok(models) = client
            .request(
                "model/list",
                json!({"limit": 100, "includeHidden": false}),
                Duration::from_secs(20),
            )
            .await
        {
            if let Some(list) = models.get("data").and_then(Value::as_array) {
                *runtime.catalog.write().await = list.clone();
            }
        }
        {
            let mut state = self.state.write().await;
            if let Some(previous) = state.take() {
                previous.stopping.store(true, Ordering::SeqCst);
                if let Some(task) = previous.inventory_task.lock().await.take() {
                    task.abort();
                }
                if let Some(task) = previous.ipc_task.lock().await.take() {
                    task.abort();
                }
                if let Some(task) = previous.delta_flush_task.lock().await.take() {
                    task.abort();
                }
                previous.trust_questions.lock().await.clear();
                if let Some(ipc) = previous.ipc.write().await.take() {
                    ipc.stop().await;
                }
                previous.client.shutdown().await;
            }
            *state = Some(runtime.clone());
        }

        // Event loop: notifications + server-initiated requests. Oversized
        // frames arrive as synthetic `AppServerEvent::OversizedFrame` records
        // and are turned into `frame_too_large` notices without touching the
        // connection state.
        let this = self.clone();
        let event_runtime = runtime.clone();
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                if event_runtime.stopping.load(Ordering::SeqCst) {
                    break;
                }
                match event {
                    AppServerEvent::Message(value) => {
                        this.clone()
                            .handle_event(event_runtime.clone(), value)
                            .await;
                    }
                    AppServerEvent::OversizedFrame {
                        observed_bytes,
                        method,
                        origin_kind,
                        preview,
                    } => {
                        this.handle_oversized_frame(
                            &event_runtime,
                            observed_bytes,
                            method.as_deref(),
                            origin_kind,
                            &preview,
                        )
                        .await;
                    }
                }
            }
        });

        // IPC follower: Codex Desktop owns threads opened in its own UI, so
        // history and writes for them must go through the owner protocol.
        self.start_ipc(&runtime).await;

        let this = self.clone();
        let inventory_runtime = runtime.clone();
        if let Some(previous) = self.inventory_task.lock().await.take() {
            previous.abort();
        }
        let task = tokio::spawn(async move {
            loop {
                if inventory_runtime.stopping.load(Ordering::SeqCst) {
                    break;
                }
                if let Err(error) = this.publish_inventory(inventory_runtime.clone()).await {
                    tracing::debug!(%error.message, "codex inventory scan failed");
                }
                this.probe_ipc_threads(&inventory_runtime).await;
                tokio::time::sleep(INVENTORY_INTERVAL).await;
            }
        });
        *self.inventory_task.lock().await = Some(task.abort_handle());
        Ok(())
    }

    pub async fn stop(&self) {
        if let Some(task) = self.inventory_task.lock().await.take() {
            task.abort();
        }
        let previous = self.state.write().await.take();
        if let Some(previous) = previous {
            previous.stopping.store(true, Ordering::SeqCst);
            if let Some(task) = previous.delta_flush_task.lock().await.take() {
                task.abort();
            }
            previous.trust_questions.lock().await.clear();
            if let Some(task) = previous.inventory_task.lock().await.take() {
                task.abort();
            }
            if let Some(task) = previous.ipc_task.lock().await.take() {
                task.abort();
            }
            if let Some(ipc) = previous.ipc.write().await.take() {
                ipc.stop().await;
            }
            previous.client.shutdown().await;
        }
    }

    async fn notify_many(&self, notifications: &[Value]) -> bool {
        if notifications.is_empty() {
            return true;
        }
        if let Some(reporter) = self.reporter().await {
            match reporter
                .post_notifications(notifications, Duration::from_secs(180))
                .await
            {
                Ok(()) => return true,
                Err(error) => tracing::warn!(%error, "codex ingest failed"),
            }
        }
        false
    }

    async fn notify(&self, method: &str, params: Value) {
        self.notify_many(&[json!({"method": method, "params": params})])
            .await;
    }

    async fn state_ref(&self) -> Option<Arc<RuntimeState>> {
        self.state.read().await.clone()
    }

    /// Sync accessor for `AgentDriver::usage_snapshot`.
    pub fn usage_snapshot_sync(
        &self,
        session_id: &str,
    ) -> Option<aa_contract::display::UsageSnapshot> {
        let state = self.state.try_read().ok()?.clone()?;
        let sessions = state.sessions.try_lock().ok()?;
        sessions
            .get(session_id)
            .and_then(|session| session.usage.clone())
    }

    pub async fn running(&self) -> bool {
        self.state.read().await.is_some()
    }
}

pub fn codex_home_dir(config: &Value) -> PathBuf {
    config
        .get("codexHome")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .map(expand_home)
        .unwrap_or_else(|| {
            std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".codex")))
                .unwrap_or_else(|| PathBuf::from(".codex"))
        })
}

fn codex_state_databases(home: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(home) else {
        return Vec::new();
    };
    let mut databases: Vec<(i64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("sqlite") {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let version = if name == "state.sqlite" {
            Some(0)
        } else {
            name.strip_prefix("state_")
                .and_then(|rest| rest.strip_suffix(".sqlite"))
                .and_then(|value| value.parse::<i64>().ok())
        };
        if let Some(version) = version {
            databases.push((version, path));
        }
    }
    databases.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
    databases.into_iter().map(|(_, path)| path).collect()
}

/// Read archived thread ids directly from Codex's local state database without
/// starting `codex app-server`. Returns `None` when no readable state database
/// with a `threads` table is available, so callers retry on the next cycle.
pub fn local_archived_thread_ids(home: &Path) -> Option<BTreeSet<String>> {
    for path in codex_state_databases(home) {
        let Ok(connection) = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        ) else {
            continue;
        };
        let _ = connection.busy_timeout(Duration::from_millis(500));
        let Ok(mut statement) = connection.prepare("SELECT id FROM threads WHERE archived = 1")
        else {
            continue;
        };
        let Ok(rows) = statement.query_map([], |row| row.get::<_, String>(0)) else {
            continue;
        };
        let mut ids = BTreeSet::new();
        let mut readable = true;
        for row in rows {
            match row {
                Ok(id) if !id.trim().is_empty() => {
                    ids.insert(id);
                }
                Ok(_) => {}
                Err(_) => {
                    readable = false;
                    break;
                }
            }
        }
        if readable {
            return Some(ids);
        }
    }
    None
}

fn codex_binary(config: &Value) -> Option<PathBuf> {
    if let Some(configured) = config
        .get("codexExecutablePath")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
    {
        let path = expand_home(configured.trim());
        if path.is_file() {
            return Some(path);
        }
    }
    if config.get("useSystemCodex").and_then(Value::as_bool) == Some(false) {
        if let Some(path) = std::env::var_os("CODEX_BIN").map(PathBuf::from) {
            if path.is_file() {
                return Some(path);
            }
        }
        return None;
    }
    std::env::var_os("CODEX_BIN")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| which("codex"))
}

fn session_id_for(namespace: &str, external: &str) -> String {
    format!(
        "sess_codex_{}",
        &sha256_hex(&format!("{namespace}:codex:{external}"))[..24]
    )
}

pub fn codex_namespace(connector_id: &str, runtime_id: &str, home: &Path) -> String {
    if runtime_id == RUNTIME_CODEX {
        return connector_id.to_string();
    }
    let canonical = canonical_path(home);
    let digest = sha256_hex(&format!("codex_home\0{canonical}"));
    format!("{connector_id}:codex:{runtime_id}:{}", &digest[..24])
}

fn model_catalog_revision() -> u64 {
    3
}

fn selection_id(catalog_type: &str, identity: &Value) -> String {
    let raw = format!(
        "1:{RUNTIME_CODEX}:{catalog_type}:{}",
        canonical_json(identity)
    );
    let digest = Sha256::digest(raw.as_bytes());
    let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest);
    format!("sel_{catalog_type}_{}", &encoded[..24])
}

fn permission_modes() -> Vec<Value> {
    vec![
        json!({
            "id": "request_approval",
            "label": "Request approval",
            "description": "Always ask before editing files outside the workspace or using the internet.",
            "identity": {"permission_mode": "request_approval"},
            "runtimeSettings": {"permissionMode": "request_approval"},
            "nativeSettings": {
                "approvalPolicy": "on-request",
                "approvalsReviewer": "user",
                "sandbox": "workspace-write",
                "sandboxPolicy": {"type": "workspaceWrite", "networkAccess": false},
            },
            "i18n": {
                "labelKey": "dashboard.new.permissionModes.requestApproval.label",
                "descriptionKey": "dashboard.new.permissionModes.requestApproval.description",
            },
        }),
        json!({
            "id": "auto_review",
            "label": "Auto review",
            "description": "Only ask for approval when Codex detects a risky operation.",
            "identity": {"permission_mode": "auto_review"},
            "runtimeSettings": {"permissionMode": "auto_review"},
            "nativeSettings": {
                "approvalPolicy": "on-request",
                "approvalsReviewer": "auto_review",
                "sandbox": "workspace-write",
                "sandboxPolicy": {"type": "workspaceWrite", "networkAccess": false},
            },
            "i18n": {
                "labelKey": "dashboard.new.permissionModes.autoReview.label",
                "descriptionKey": "dashboard.new.permissionModes.autoReview.description",
            },
        }),
        json!({
            "id": "full_access",
            "label": "Full access",
            "description": "Allow unrestricted internet access and access to any file on this computer.",
            "identity": {"permission_mode": "full_access"},
            "runtimeSettings": {"permissionMode": "full_access"},
            "nativeSettings": {
                "approvalPolicy": "never",
                "sandbox": "danger-full-access",
                "sandboxPolicy": {"type": "dangerFullAccess"},
            },
            "i18n": {
                "labelKey": "dashboard.new.permissionModes.fullAccess.label",
                "descriptionKey": "dashboard.new.permissionModes.fullAccess.description",
            },
        }),
    ]
}

fn permission_selection_id(item: &Value) -> Option<String> {
    let id = item.get("id").and_then(Value::as_str)?;
    Some(selection_id("permission", &json!({"permission_mode": id})))
}

fn model_selection_ids(model_id: &str, effort: Option<&str>) -> (String, Option<String>) {
    let base = selection_id(
        "model",
        &json!({"model_id": model_id, "reasoning_id": Value::Null}),
    );
    let effort = effort.map(|effort| {
        selection_id(
            "model",
            &json!({"model_id": model_id, "reasoning_id": effort}),
        )
    });
    (base, effort)
}

fn model_catalog_payload(
    models: &[Value],
    runtime_id: &str,
    revision: u64,
    configured: &CodexConfiguredModel,
) -> Value {
    let configured_model_id = configured
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut items = Vec::new();
    let mut matched_configured = false;
    for model in models {
        let Some(model_id) = first_string(model, &["id", "model", "modelId"]) else {
            continue;
        };
        let is_configured = configured_model_id == Some(model_id.as_str());
        if is_configured {
            matched_configured = true;
        }
        // When config.toml specifies a model, that configured model is the
        // default (`default: true`); other models never claim default.
        let is_default = if configured_model_id.is_some() {
            is_configured
        } else {
            model.get("isDefault").and_then(Value::as_bool) == Some(true)
        };
        let default_effort = if is_configured {
            configured
                .reasoning_effort
                .as_deref()
                .or_else(|| model.get("defaultReasoningEffort").and_then(Value::as_str))
                .map(str::to_string)
        } else {
            model
                .get("defaultReasoningEffort")
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let mut reasoning = Vec::new();
        for effort in model
            .get("supportedReasoningEfforts")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let Some(effort_id) = first_string(&effort, &["reasoningEffort", "effort", "id"])
            else {
                continue;
            };
            let (_, selection) = model_selection_ids(&model_id, Some(&effort_id));
            reasoning.push(json!({
                "id": effort_id,
                "selectionId": selection,
                "fullModelId": model_id,
                "displayName": effort.get("displayName").cloned().unwrap_or_else(|| json!(effort_id)),
                "description": effort.get("description").cloned().unwrap_or(Value::Null),
                "default": default_effort.as_deref() == Some(effort_id.as_str()),
                "metadata": {"source": "codex.model/list", "enabled": true},
            }));
        }
        let (base_selection, _) = model_selection_ids(&model_id, None);
        items.push(json!({
            "id": model_id,
            "selectionId": if reasoning.is_empty() { json!(base_selection) } else { Value::Null },
            "displayName": model.get("displayName").cloned().unwrap_or_else(|| json!(model_id)),
            "description": model.get("description").cloned().unwrap_or(Value::Null),
            "default": is_default,
            "reasoningItems": reasoning,
            "metadata": {
                "source": "codex.model/list",
                "enabled": true,
                "configured": is_configured,
                "model": model,
            },
        }));
    }
    if let Some(model_id) = configured_model_id.filter(|_| !matched_configured) {
        let (base_selection, _) = model_selection_ids(model_id, None);
        items.insert(
            0,
            json!({
                "id": model_id,
                "selectionId": base_selection,
                "displayName": model_id,
                "description": "Configured in Codex config.toml",
                "default": true,
                "reasoningItems": [],
                "metadata": {
                    "source": "codex.config.toml",
                    "enabled": true,
                    "configured": true,
                },
            }),
        );
    }
    json!({
        "runtime": RUNTIME_CODEX,
        "runtimeId": runtime_id,
        "revision": revision,
        "models": items,
        "defaultModel": configured_model_id.map(|m| json!(m)).unwrap_or(Value::Null),
        "profile": configured.profile.clone().map(|p| json!(p)).unwrap_or(Value::Null),
        "featureFlags": configured.feature_flags,
    })
}

fn permission_catalog_payload(runtime_id: &str, revision: u64) -> Value {
    let permissions: Vec<Value> = permission_modes()
        .into_iter()
        .map(|item| {
            let selection = permission_selection_id(&item).unwrap_or_default();
            let metadata = json!({
                "source": "codex.static-permissions",
                "runtimeSettings": item.get("runtimeSettings").cloned().unwrap_or(Value::Null),
                "nativeSettings": item.get("nativeSettings").cloned().unwrap_or(Value::Null),
                "i18n": item.get("i18n").cloned().unwrap_or(Value::Null),
                "enabled": true,
            });
            json!({
                "id": item.get("id").cloned().unwrap_or(Value::Null),
                "displayName": item.get("label").cloned().unwrap_or(Value::Null),
                "selectionId": selection,
                "description": item.get("description").cloned().unwrap_or(Value::Null),
                "default": false,
                "metadata": metadata,
            })
        })
        .collect();
    json!({
        "runtime": RUNTIME_CODEX,
        "runtimeId": runtime_id,
        "revision": revision,
        "permissions": permissions,
    })
}

// ---------------------------------------------------------------------------
// item construction (history + live)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct CodexItem {
    id: String,
    raw_type: String,
    platform_type: &'static str,
    status: &'static str,
    role: Option<String>,
    content: Value,
    source: Value,
    order_seq: i64,
}

impl CodexItem {
    fn to_value(&self, session_id: &str) -> Value {
        let mut item = json!({
            "id": self.id,
            "sessionId": session_id,
            "type": self.platform_type,
            "status": self.status,
            "role": self.role,
            "content": self.content,
            "source": self.source,
            "orderSeq": self.order_seq,
            "contentHash": content_hash(&json!({
                "type": self.platform_type,
                "status": self.status,
                "role": self.role,
                "content": self.content,
            })),
        });
        if !self.role.is_some() {
            if let Some(map) = item.as_object_mut() {
                map.insert("role".into(), Value::Null);
            }
        }
        item
    }
}

fn position_turn_items(
    external: &str,
    turn_id: &str,
    items: &[Value],
    fallback_base: usize,
) -> Vec<(String, i64, String, Value)> {
    let mut next_position_by_lane: HashMap<String, i64> = HashMap::new();
    let mut result = Vec::new();
    for (index, raw) in items.iter().enumerate() {
        let raw_type = raw_type(raw);
        if matches!(raw_type.as_str(), "turnStart" | "turnEnd") {
            continue;
        }
        let role = raw_role(raw, &raw_type);
        if matches!(raw_type.as_str(), "turnStart" | "turnEnd") {
            continue;
        }
        if uses_turn_position(&raw_type) {
            let lane = turn_lane(&raw_type, role.as_deref());
            let position = if lane == "reasoning" {
                *next_position_by_lane.get("assistant-message").unwrap_or(&0)
            } else {
                let position = *next_position_by_lane.get(&lane).unwrap_or(&0);
                next_position_by_lane.insert(lane.clone(), position + 1);
                position
            };
            let id = turn_position_item_id(external, turn_id, &lane, position);
            let derived = format!("turn-item-v2-{turn_id}-{lane}-{position}");
            result.push((id, index as i64, derived, raw.clone()));
        } else {
            // contextCompaction, runtimeMessage and friends keep stable identity
            // through their explicit derived key or the old fallback formula.
            let explicit = raw
                .get("_derivedKey")
                .or_else(|| raw.get("derivedKey"))
                .or_else(|| raw.get("derived_key"))
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let derived = explicit.unwrap_or_else(|| {
                derived_fallback(
                    &raw_type,
                    role.as_deref(),
                    Some(turn_id),
                    fallback_base + index,
                )
            });
            let native = native_item_id(raw).unwrap_or_default();
            result.push((native, index as i64, derived, raw.clone()));
        }
    }
    result
}

fn build_item(
    external: &str,
    raw: &Value,
    raw_type: &str,
    position: i64,
    derived: &str,
    forced_id: Option<&str>,
    event: &str,
) -> CodexItem {
    let _ = position;
    let role = raw_role(raw, raw_type);
    let platform_type = item_type_for(raw_type);
    let status = status_for(raw.get("status").and_then(Value::as_str));
    let content = item_content(raw, raw_type, platform_type, status);
    let mut source = Map::new();
    source.insert("runtime".into(), json!("codex"));
    source.insert("event".into(), json!(event));
    source.insert("itemType".into(), json!(raw_type));
    if let Some(native) = native_item_id(raw) {
        source.insert("itemId".into(), json!(native));
    }
    source.insert("derivedKey".into(), json!(derived));
    if let Some(client_message) = client_message_id(raw) {
        source.insert("clientMessageId".into(), json!(client_message));
    }
    source.insert("sessionId".into(), json!(external));
    let id = forced_id.map(str::to_string).unwrap_or_else(|| {
        if let Some(native) = native_item_id(raw) {
            native
        } else {
            format!("codex_{}_{derived}", safe_component(external))
        }
    });
    CodexItem {
        id,
        raw_type: raw_type.to_string(),
        platform_type,
        status,
        role,
        content,
        source: Value::Object(source),
        order_seq: 0,
    }
}

fn items_from_turns(external: &str, turns: &[Value]) -> Vec<CodexItem> {
    let mut result = Vec::new();
    let mut global_index = 0usize;
    for turn in turns {
        let Some(turn_id) = turn.get("id").and_then(Value::as_str) else {
            continue;
        };
        let raw_items = turn
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let positioned = position_turn_items(external, turn_id, &raw_items, global_index);
        for (id, _index, derived, raw) in positioned {
            let raw_type = raw_type(&raw);
            if matches!(
                raw_type.as_str(),
                "turnStart" | "turnEnd" | "contextCompaction"
            ) {
                // Compaction is surfaced as the shared `compact` notice card;
                // history replay must not add a second marker row for it.
                continue;
            }
            let mut item = build_item(
                external,
                &raw,
                &raw_type,
                0,
                &derived,
                Some(&id),
                "thread/read",
            );
            if raw_type == "plan" {
                // Same stable id as the live plan item so history replay
                // updates the plan card in place instead of adding a second one.
                item.id = aa_contract::display::plan_item_id(
                    external,
                    aa_contract::display::DEFAULT_PLAN_ID,
                );
            }
            result.push(item);
        }
        global_index += raw_items.len();
    }
    // Native history repeats reasoning items that share one platform identity.
    // The old projection keeps the last value at the first occurrence order.
    let mut order: Vec<String> = Vec::new();
    let mut by_id: HashMap<String, CodexItem> = HashMap::new();
    for item in result {
        if !by_id.contains_key(&item.id) {
            order.push(item.id.clone());
        }
        by_id.insert(item.id.clone(), item);
    }
    let mut merged: Vec<CodexItem> = order
        .into_iter()
        .filter_map(|id| by_id.remove(&id))
        .collect();
    for (index, item) in merged.iter_mut().enumerate() {
        item.order_seq = index as i64;
    }
    merged
}

fn items_payload(items: &[CodexItem], session_id: &str) -> Vec<Value> {
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let mut value = item.to_value(session_id);
            if let Some(map) = value.as_object_mut() {
                map.insert("orderSeq".into(), json!(index as i64));
            }
            value
        })
        .collect()
}

async fn list_codex_threads(runtime: &RuntimeState, archived: bool) -> Vec<Value> {
    let label = if archived { "archived" } else { "active" };
    let max_pages = if archived { 200 } else { 100 };
    let mut threads = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..max_pages {
        let mut params = json!({"limit": 100});
        if archived {
            params["archived"] = json!(true);
            params["cursor"] = json!(cursor);
        } else if let Some(cursor) = &cursor {
            params["cursor"] = json!(cursor);
        }
        let result = match runtime
            .client
            .request("thread/list", params, Duration::from_secs(30))
            .await
        {
            Ok(result) => result,
            Err(error) => {
                tracing::warn!(%error.message, "codex {label} thread list failed");
                break;
            }
        };
        threads.extend(
            result
                .get("data")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        );
        let next = result
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(str::to_string);
        match next {
            Some(next) if cursor.as_deref() != Some(next.as_str()) => cursor = Some(next),
            _ => break,
        }
    }
    threads
}

impl CodexRuntime {
    async fn publish_inventory(
        self: &Arc<Self>,
        runtime: Arc<RuntimeState>,
    ) -> Result<(), RuntimeFailure> {
        let runtime_id = self.runtime_id().await;
        let connector_id = self.connector_id().await;
        let namespace = codex_namespace(&connector_id, &runtime_id, &runtime.home);
        let active = list_codex_threads(&runtime, false).await;
        let archived = list_codex_threads(&runtime, true).await;
        let now = crate::time::utc_now();
        let mut notifications = Vec::new();
        let mut inventory = Vec::new();
        let mut seen = HashSet::new();
        let mut items_to_publish: Vec<(String, String, Vec<Value>)> = Vec::new();
        let mut pending_meta_markers: Vec<(String, String)> = Vec::new();
        for (threads, availability, reason) in [
            (active, "available", "codex.thread/list active"),
            (archived, "archived", "codex.thread/list archived"),
        ] {
            for thread in threads {
                let Some(thread_id) = thread.get("id").and_then(Value::as_str) else {
                    continue;
                };
                if !seen.insert(thread_id.to_string()) {
                    continue;
                }
                let session_id = session_id_for(&namespace, thread_id);
                inventory.push(json!({
                    "sessionId": session_id,
                    "externalSessionId": thread_id,
                    "runtime": RUNTIME_CODEX,
                    "runtimeId": runtime_id,
                    "sourceState": {
                        "availability": availability,
                        "reason": reason,
                        "observedAt": now,
                        "observationOrigin": "inventory",
                    },
                }));
                let title = thread
                    .get("name")
                    .or_else(|| thread.get("title"))
                    .and_then(Value::as_str);
                let cwd = thread.get("cwd").and_then(Value::as_str);
                let activity = thread_activity_time(&thread);
                let is_active = availability == "available";
                let originator = thread
                    .get("originator")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let foreign = !originator.is_empty() && originator != "agentary";
                let followed = runtime
                    .followed
                    .lock()
                    .await
                    .get(thread_id)
                    .map(|entry| entry.status == "following")
                    .unwrap_or(false);
                // Only a live writer lock makes a thread unwritable from here;
                // an unlocked thread can be resumed and taken over by our own
                // app-server even if Codex Desktop created it.
                let locked = codex_writer_lock_held(
                    &runtime
                        .home
                        .join("thread-writer-locks")
                        .join(format!("{thread_id}.lock")),
                );
                let meta_marker = format!(
                    "{availability}|{}|{}|{}",
                    thread.get("name").and_then(Value::as_str).unwrap_or(""),
                    thread.get("cwd").and_then(Value::as_str).unwrap_or(""),
                    activity.clone().unwrap_or_default()
                );
                let meta_changed = {
                    let published = runtime.meta_published.lock().await;
                    published.get(&session_id).map(String::as_str) != Some(meta_marker.as_str())
                };
                if meta_changed {
                    let params = self.session_meta_payload(
                        &runtime_id,
                        &session_id,
                        thread_id,
                        &thread,
                        availability,
                        &now,
                    );
                    notifications.push(json!({"method": "session.meta.upsert", "params": params}));
                    pending_meta_markers.push((session_id.clone(), meta_marker));
                }
                if is_active {
                    items_to_publish.push((session_id.clone(), thread_id.to_string(), Vec::new()));
                }
                {
                    let mut sessions = runtime.sessions.lock().await;
                    let entry = sessions.entry(session_id.clone()).or_default();
                    entry.session_id = session_id.clone();
                    entry.external_session_id = thread_id.to_string();
                    entry.title = title.map(str::to_string);
                    entry.cwd = cwd.map(str::to_string);
                    entry.activity_at = activity.clone();
                    entry.writable = is_active && (!locked || followed);
                    entry.foreign_writer = foreign && locked && !followed;
                    if !is_active {
                        entry.read_only_reason = Some(
                            "该 Codex 会话已归档，请在 Codex 中取消归档后再继续。".to_string(),
                        );
                    } else if locked && !followed {
                        entry.read_only_reason = Some(
                            "该会话由 Codex 桌面端或 IDE 持有，当前实现只能查看历史记录。"
                                .to_string(),
                        );
                    } else {
                        entry.read_only_reason = None;
                    }
                }
            }
        }
        notifications.push(json!({
            "method": "session.inventory.begin",
            "params": {"runtime": RUNTIME_CODEX, "runtimeId": runtime_id},
        }));
        notifications.push(json!({
            "method": "session.inventory.complete",
            "params": {
                "runtime": RUNTIME_CODEX,
                "runtimeId": runtime_id,
                "complete": true,
                "sessions": inventory,
            },
        }));
        // Bind sessions (meta upserts) before publishing their timelines: the
        // Server rejects timeline.sync for a session it has not seen yet.
        if self.notify_many(&notifications).await {
            let mut published = runtime.meta_published.lock().await;
            for (session_id, marker) in pending_meta_markers {
                published.insert(session_id, marker);
            }
        }
        // Publish timelines for active threads lazily: only when their content
        // changed since the last snapshot. A bounded number of sessions are
        // fetched concurrently so one slow `thread/turns/list` does not hold
        // up every other session's history.
        const HISTORY_PUBLISH_CONCURRENCY: usize = 4;
        let mut pending = items_to_publish.into_iter();
        let mut in_flight = tokio::task::JoinSet::new();
        loop {
            while in_flight.len() < HISTORY_PUBLISH_CONCURRENCY {
                let Some((session_id, external, _)) = pending.next() else {
                    break;
                };
                let runtime = runtime.clone();
                let this = self.clone();
                in_flight.spawn(async move {
                    let _ = this.publish_history(&runtime, &session_id, &external).await;
                });
            }
            if in_flight.is_empty() {
                break;
            }
            if in_flight.join_next().await.is_none() {
                break;
            }
        }
        Ok(())
    }

    async fn publish_history(
        &self,
        runtime: &RuntimeState,
        session_id: &str,
        external: &str,
    ) -> Result<(), RuntimeFailure> {
        let thread = runtime
            .client
            .request(
                "thread/read",
                json!({"threadId": external, "includeTurns": false}),
                Duration::from_secs(30),
            )
            .await?;
        let thread = thread.get("thread").cloned().unwrap_or(thread);
        let status = thread
            .get("status")
            .and_then(|value| value.get("type"))
            .and_then(Value::as_str);
        if status == Some("notLoaded") {
            // Still readable through thread/turns/list.
        }
        let turns = read_turns(&runtime.client, external).await?;
        let mut items = items_from_turns(external, &turns);
        for item in &mut items {
            self.attach_timeline_attachments(external, item).await;
        }
        let payload = items_payload(&items, session_id);
        let marker = format!(
            "sha256:{}",
            sha256_hex(&canonical_json(&Value::Array(payload.clone())))
        );
        if self
            .session_history_marker(runtime, session_id)
            .await
            .as_deref()
            == Some(marker.as_str())
        {
            return Ok(());
        }
        let mut published = HashMap::new();
        for item in &items {
            if let Some(hash) = item
                .to_value(session_id)
                .get("contentHash")
                .and_then(Value::as_str)
            {
                published.insert(item.id.clone(), hash.to_string());
            }
        }
        {
            let mut sessions = runtime.sessions.lock().await;
            let entry = sessions.entry(session_id.to_string()).or_default();
            entry.session_id = session_id.to_string();
            entry.external_session_id = external.to_string();
            entry.published = published;
            entry.history_marker = Some(marker);
        }
        self.publish_snapshot(session_id, external, &payload, true)
            .await;
        Ok(())
    }

    async fn publish_snapshot(
        &self,
        session_id: &str,
        external: &str,
        items: &[Value],
        complete: bool,
    ) {
        let runtime_id = self.runtime_id().await;
        let now = crate::time::utc_now();
        self.notify(
            "timeline.sync",
            json!({
                "sessionId": session_id,
                "externalSessionId": external,
                "runtime": RUNTIME_CODEX,
                "runtimeId": runtime_id,
                "complete": complete,
                "items": items,
                "sourceObservedAt": now,
            }),
        )
        .await;
    }
}

async fn read_turns(
    client: &Arc<AppServerClient>,
    external: &str,
) -> Result<Vec<Value>, RuntimeFailure> {
    let mut turns = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..200 {
        let mut params = json!({
            "threadId": external,
            "limit": 100,
            "itemsView": "full",
            "sortDirection": "asc",
        });
        if let Some(cursor) = &cursor {
            params["cursor"] = json!(cursor);
        }
        let result = client
            .request("thread/turns/list", params, Duration::from_secs(60))
            .await?;
        turns.extend(
            result
                .get("data")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
        );
        let next = result
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(str::to_string);
        match next {
            Some(next) if cursor.as_deref() != Some(next.as_str()) => cursor = Some(next),
            _ => break,
        }
    }
    Ok(turns)
}

fn thread_availability(thread: &Value) -> &'static str {
    if thread.get("archived").and_then(Value::as_bool) == Some(true) {
        return "archived";
    }
    if thread.get("deleted").and_then(Value::as_bool) == Some(true) {
        return "deleted";
    }
    "available"
}

impl CodexRuntime {
    /// Cache one thread's metadata and (optionally) its projected turns.
    async fn remember_thread(
        &self,
        runtime: &RuntimeState,
        thread: &Value,
        availability: &str,
    ) -> String {
        let external = thread
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let session_id = session_id_for(&runtime.namespace, &external);
        let title = first_string(thread, &["name", "title", "summary"]);
        let cwd = first_string(thread, &["cwd", "workingDirectory"]);
        let activity = thread_activity_time(thread);
        let originator = thread
            .get("originator")
            .and_then(Value::as_str)
            .unwrap_or("");
        let foreign = !originator.is_empty() && originator != "agentary";
        let followed = runtime
            .followed
            .lock()
            .await
            .get(&external)
            .map(|entry| entry.status == "following")
            .unwrap_or(false);
        let writable = availability == "available";
        let mut sessions = runtime.sessions.lock().await;
        let entry = sessions.entry(session_id.clone()).or_default();
        entry.session_id = session_id.clone();
        entry.external_session_id = external;
        if title.is_some() {
            entry.title = title;
        }
        if cwd.is_some() {
            entry.cwd = cwd;
        }
        if activity.is_some() {
            entry.activity_at = activity;
        }
        entry.writable = writable;
        entry.foreign_writer = foreign && !followed;
        if !writable {
            entry.read_only_reason =
                Some("该 Codex 会话已归档，请在 Codex 中取消归档后再继续。".to_string());
        } else if foreign && !followed {
            entry.read_only_reason =
                Some("该会话由 Codex 桌面端或 IDE 持有，当前实现只能查看历史记录。".to_string());
        } else {
            entry.read_only_reason = None;
        }
        session_id
    }

    fn session_meta_payload(
        &self,
        runtime_id: &str,
        session_id: &str,
        external: &str,
        thread: &Value,
        availability: &str,
        now: &str,
    ) -> Value {
        let title = first_string(thread, &["name", "title", "summary"]);
        let cwd = first_string(thread, &["cwd", "workingDirectory"]);
        let activity = thread_activity_time(thread);
        let reason = match availability {
            "archived" => "codex.thread/list archived",
            "deleted" => "codex.thread/list deleted",
            _ => "codex.thread/list active",
        };
        let mut params = json!({
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": RUNTIME_CODEX,
            "runtimeId": runtime_id,
            "sourceObservedAt": activity,
            "lastActivityAt": activity,
            "metadata": {
                "source": "codex.thread/list",
                "hidden": availability != "available",
                "local_state": if availability == "available" { "active" } else { "archived" },
                "subagent": false,
            },
            "sourceState": {
                "availability": availability,
                "reason": reason,
                "observedAt": now,
                "observationOrigin": "inventory",
            },
        });
        if let Some(title) = title.filter(|value| !value.is_empty()) {
            params["title"] = json!(title);
        }
        if let Some(cwd) = cwd {
            params["cwd"] = json!(cwd);
        }
        params
    }

    async fn publish_meta(
        &self,
        runtime: &RuntimeState,
        session_id: &str,
        external: &str,
        thread: &Value,
        availability: &str,
    ) -> bool {
        let runtime_id = self.runtime_id().await;
        let now = crate::time::utc_now();
        let marker = format!(
            "{availability}|{}|{}|{}",
            thread.get("name").and_then(Value::as_str).unwrap_or(""),
            thread.get("cwd").and_then(Value::as_str).unwrap_or(""),
            thread_activity_time(thread).unwrap_or_default()
        );
        {
            let mut published = runtime.meta_published.lock().await;
            if published.get(session_id).map(String::as_str) == Some(marker.as_str()) {
                return false;
            }
            published.insert(session_id.to_string(), marker);
        }
        let params = self.session_meta_payload(
            &runtime_id,
            session_id,
            external,
            thread,
            availability,
            &now,
        );
        self.notify("session.meta.upsert", params).await;
        true
    }

    async fn session_history_marker(
        &self,
        runtime: &RuntimeState,
        session_id: &str,
    ) -> Option<String> {
        let sessions = runtime.sessions.lock().await;
        sessions
            .get(session_id)
            .and_then(|entry| entry.history_marker.clone())
    }

    /// Publish the single per-session plan item (stable id) in place.
    async fn publish_plan(&self, session_id: &str, external: &str, params: &Value) {
        let steps_value = params
            .get("plan")
            .or_else(|| params.get("steps"))
            .or_else(|| params.get("entries"))
            .cloned()
            .unwrap_or_else(|| json!([]));
        let steps = aa_contract::display::parse_plan_steps(&json!({"steps": steps_value}));
        let content =
            aa_contract::display::plan_content(aa_contract::display::DEFAULT_PLAN_ID, &steps);
        let status = if steps.is_empty() {
            "cancelled"
        } else {
            "done"
        };
        let id =
            aa_contract::display::plan_item_id(external, aa_contract::display::DEFAULT_PLAN_ID);
        let hash = content_hash(&json!({
            "type": "system",
            "status": status,
            "role": "assistant",
            "content": content,
        }));
        if let Some(runtime) = self.state_ref().await {
            let mut sessions = runtime.sessions.lock().await;
            if let Some(session) = sessions.get_mut(session_id) {
                if session.plan_hash.as_deref() == Some(hash.as_str()) {
                    return;
                }
                session.plan_hash = Some(hash.clone());
                session.plan_revision += 1;
            }
        }
        let item = json!({
            "id": id,
            "sessionId": session_id,
            "type": "system",
            "status": status,
            "role": "assistant",
            "content": content,
            "source": {"runtime": RUNTIME_CODEX, "event": "turn/plan/updated", "sessionId": external},
            "orderSeq": 0,
            "contentHash": hash,
        });
        self.notify(
            "timeline.itemUpsert",
            payload_with_item(
                "timeline.itemUpsert",
                session_id,
                external,
                &self.runtime_id().await,
                item,
            ),
        )
        .await;
    }

    /// Normalize `thread/tokenUsage/updated` into a `session.usage.updated`
    /// snapshot (`last.totalTokens` = current context occupancy).
    async fn publish_token_usage(&self, session_id: &str, external: &str, params: &Value) {
        let Some(mut snapshot) = codex_token_usage_snapshot(params) else {
            return;
        };
        let mut model = snapshot
            .model
            .clone()
            .or_else(|| first_string(params, &["model", "modelId"]));
        if model.is_none() {
            if let Some(runtime) = self.state_ref().await {
                let sessions = runtime.sessions.lock().await;
                model = sessions
                    .get(session_id)
                    .and_then(|session| session.selections.get("model").cloned());
            }
        }
        snapshot.model = model.clone();
        if let Some(runtime) = self.state_ref().await {
            let mut sessions = runtime.sessions.lock().await;
            if let Some(session) = sessions.get_mut(session_id) {
                if session.usage.as_ref() == Some(&snapshot) {
                    return;
                }
                session.usage = Some(snapshot.clone());
            }
        }
        let mut usage_params = json!({
            "sessionId": session_id,
            "runtime": RUNTIME_CODEX,
            "runtimeId": self.runtime_id().await,
            "externalSessionId": external,
            "usage": snapshot.to_json(),
        });
        if let Some(model) = model {
            usage_params["model"] = json!(model);
        }
        self.notify("session.usage.updated", usage_params).await;
    }

    /// Observe account-wide rate limits (`account/rateLimits/updated`). Only a
    /// reached limit surfaces a `usage_limit` notice; recovery closes it.
    async fn observe_rate_limits(self: &Arc<Self>, runtime: &RuntimeState, params: &Value) {
        let limits = params
            .get("rateLimits")
            .or_else(|| params.get("rate_limits"))
            .cloned()
            .unwrap_or(Value::Null);
        if !limits.is_object() {
            return;
        }
        if let Some(limit_id) = limits.get("limitId").and_then(Value::as_str) {
            if limit_id != "codex" {
                return;
            }
        }
        let reached = limits
            .get("rateLimitReachedType")
            .map(|value| !value.is_null())
            .unwrap_or(false)
            || ["primary", "secondary"].iter().any(|key| {
                limits
                    .pointer(&format!("/{key}/usedPercent"))
                    .and_then(Value::as_f64)
                    .is_some_and(|percent| percent >= 100.0)
            });
        let resets_at = ["primary", "secondary"]
            .iter()
            .filter_map(|key| {
                let window = limits.get(*key)?;
                let used = window
                    .get("usedPercent")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                if used < 100.0 {
                    return None;
                }
                let raw = window.get("resetsAt").and_then(Value::as_i64)?;
                let millis = if raw > 100_000_000_000 {
                    raw
                } else {
                    raw * 1000
                };
                millis_iso(Some(millis))
            })
            .max();
        let session = {
            let sessions = runtime.sessions.lock().await;
            sessions
                .values()
                .filter(|session| !session.external_session_id.is_empty())
                .max_by_key(|session| session.activity_at.clone())
                .map(|session| {
                    (
                        session.session_id.clone(),
                        session.external_session_id.clone(),
                    )
                })
        };
        let Some((session_id, external)) = session else {
            return;
        };
        let notice_id = format!("notice_codex_quota_{}", &sha256_hex(&external)[..16]);
        if reached {
            let message = format!(
                "Codex 账号用量已达上限（{}%）",
                limits
                    .pointer("/primary/usedPercent")
                    .and_then(Value::as_f64)
                    .unwrap_or(100.0)
            );
            let already = {
                let sessions = runtime.sessions.lock().await;
                sessions
                    .get(&session_id)
                    .and_then(|session| session.quota_notice.clone())
                    .filter(|previous| {
                        previous.get("status").and_then(Value::as_str) == Some("open")
                            && previous.pointer("/context/resetsAt").cloned()
                                == resets_at.clone().map(Value::String)
                    })
                    .is_some()
            };
            if already {
                return;
            }
            let mut context = json!({
                "kind": "usage_limit",
                "message": message,
                "scope": RUNTIME_CODEX,
            });
            if let Some(resets_at) = &resets_at {
                context["resetsAt"] = json!(resets_at);
            }
            if let Some(plan_type) = limits.get("planType").cloned() {
                context["planType"] = plan_type;
            }
            let mut notice = json!({
                "noticeId": notice_id,
                "sessionId": session_id,
                "runtime": RUNTIME_CODEX,
                "runtimeId": self.runtime_id().await,
                "type": "notification",
                "kind": "usage_limit",
                "title": "Codex 用量已达上限",
                "message": message,
                "severity": "error",
                "status": "open",
                "interactionType": Value::Null,
                "responseRequired": false,
                "actions": [],
                "context": context,
                "metadata": {"source": "codex.account/rateLimits/updated"},
            });
            aa_contract::display::stamp_notice_kind(
                &mut notice,
                aa_contract::display::NoticeKind::Quota,
            );
            {
                let mut sessions = runtime.sessions.lock().await;
                if let Some(session) = sessions.get_mut(&session_id) {
                    session.quota_notice = Some(notice.clone());
                }
            }
            self.notify("notice.upsert", notice).await;
        } else {
            let previous = {
                let sessions = runtime.sessions.lock().await;
                sessions
                    .get(&session_id)
                    .and_then(|session| session.quota_notice.clone())
            };
            let Some(mut previous) = previous else {
                return;
            };
            if previous.get("status").and_then(Value::as_str) != Some("open") {
                return;
            }
            previous["status"] = json!("resolved");
            previous["responseRequired"] = json!(false);
            if let Some(map) = previous.as_object_mut() {
                map.insert("actions".into(), json!([]));
            }
            {
                let mut sessions = runtime.sessions.lock().await;
                if let Some(session) = sessions.get_mut(&session_id) {
                    session.quota_notice = None;
                }
            }
            self.notify("notice.upsert", previous).await;
        }
    }

    /// Compact notice shared by `item/*` contextCompaction and `thread/compacted`.
    async fn publish_compact_notice(
        &self,
        runtime: &RuntimeState,
        session_id: &str,
        external: &str,
        state: &str,
    ) {
        let notice_id = format!("notice_compact_codex_{}", &sha256_hex(external)[..16]);
        let message = match state {
            "started" => "Codex 正在压缩上下文",
            "failed" => "上下文压缩失败",
            _ => "对话已压缩",
        };
        let mut notice = json!({
            "noticeId": notice_id,
            "sessionId": session_id,
            "runtime": RUNTIME_CODEX,
            "runtimeId": self.runtime_id().await,
            "type": "notification",
            "kind": "compact",
            "title": "上下文压缩",
            "message": message,
            "severity": if state == "failed" { "warning" } else { "info" },
            "status": "open",
            "interactionType": Value::Null,
            "responseRequired": false,
            "actions": [],
            "context": {"kind": "compact", "state": state},
            "metadata": {"source": "codex.thread/compacted"},
        });
        aa_contract::display::stamp_notice_kind(
            &mut notice,
            aa_contract::display::NoticeKind::Compact,
        );
        let _ = runtime;
        self.notify("notice.upsert", notice).await;
    }

    async fn set_session_state(
        &self,
        session_id: &str,
        external: &str,
        status: &str,
        error: Option<Value>,
    ) {
        let runtime_id = self.runtime_id().await;
        let run_id = {
            if let Some(runtime) = self.state_ref().await {
                let mut sessions = runtime.sessions.lock().await;
                let entry = sessions.entry(session_id.to_string()).or_default();
                entry.session_id = session_id.to_string();
                entry.external_session_id = external.to_string();
                entry.status = status.to_string();
                entry.last_error = error.clone();
                if status == "running" && entry.run_id.is_none() {
                    entry.start_run();
                }
                if status != "running"
                    && status != "waiting"
                    && status != "waiting_approval"
                    && entry.active_turn_id.is_none()
                {
                    entry.run_id = None;
                }
                entry.run_id.clone()
            } else {
                None
            }
        };
        let mut params = json!({
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": RUNTIME_CODEX,
            "runtimeId": runtime_id,
            "status": status,
            "runId": run_id,
        });
        if let Some(error) = error {
            params["error"] = error;
        }
        self.notify("session.state.updated", params).await;
    }

    async fn turn_ended(
        &self,
        session_id: &str,
        external: &str,
        outcome: &str,
        error: Option<&Value>,
    ) {
        let runtime_id = self.runtime_id().await;
        let run_id = match self.state_ref().await {
            Some(runtime) => runtime
                .sessions
                .lock()
                .await
                .get(session_id)
                .and_then(|entry| entry.run_id.clone()),
            None => None,
        };
        let mut params = json!({
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": RUNTIME_CODEX,
            "runtimeId": runtime_id,
            "outcome": outcome,
            "runId": run_id,
        });
        if let Some(error) = error {
            params["error"] = error.clone();
        }
        self.notify("session.turnEnded", params).await;
    }

    async fn session_for_external(
        &self,
        runtime: &RuntimeState,
        external: &str,
    ) -> Option<(String, CodexSession)> {
        let sessions = runtime.sessions.lock().await;
        for (session_id, entry) in sessions.iter() {
            if entry.external_session_id == external {
                return Some((session_id.clone(), entry.clone()));
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------
// server-initiated requests and notifications
// ---------------------------------------------------------------------------

fn params_thread_id(params: &Value) -> Option<String> {
    first_string(params, &["threadId", "thread_id", "conversationId"])
        .or_else(|| nested_string(params, &["thread", "id"]))
}

fn params_turn_id(params: &Value) -> Option<String> {
    first_string(params, &["turnId", "turn_id"]).or_else(|| nested_string(params, &["turn", "id"]))
}

fn error_payload(error: &Value) -> Value {
    if let Some(map) = error.as_object() {
        let message = map
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Codex 执行失败")
            .to_string();
        let code = map
            .get("code")
            .cloned()
            .unwrap_or_else(|| json!("codex_error"));
        return json!({"code": code, "message": message});
    }
    json!({"code": "codex_error", "message": error.as_str().unwrap_or("Codex 执行失败")})
}

impl CodexRuntime {
    async fn handle_event(self: Arc<Self>, runtime: Arc<RuntimeState>, event: Value) {
        let Some(method) = event
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return;
        };
        let params = event.get("params").cloned().unwrap_or_else(|| json!({}));
        if event.get("id").is_some() {
            self.handle_server_request(
                runtime,
                &method,
                event.get("id").cloned().unwrap_or(Value::Null),
                params,
            )
            .await;
            return;
        }
        match method.as_str() {
            "thread/started" => {
                if let Some(thread) = params.get("thread") {
                    let availability = thread_availability(thread);
                    let external = thread.get("id").and_then(Value::as_str).unwrap_or_default();
                    let session_id = self.remember_thread(&runtime, thread, availability).await;
                    self.publish_meta(&runtime, &session_id, external, thread, availability)
                        .await;
                }
            }
            "thread/status/changed" => {
                let Some(thread_id) = params_thread_id(&params) else {
                    return;
                };
                let status = params.get("status").cloned().unwrap_or(Value::Null);
                if let Some((session_id, _)) = self.session_for_external(&runtime, &thread_id).await
                {
                    let kind = status.get("type").and_then(Value::as_str).unwrap_or("idle");
                    let mapped = match kind {
                        "active" => {
                            let flags = status
                                .get("activeFlags")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            if flags
                                .iter()
                                .any(|flag| flag.as_str() == Some("waitingOnApproval"))
                            {
                                "waiting_approval"
                            } else if flags
                                .iter()
                                .any(|flag| flag.as_str() == Some("waitingOnUserInput"))
                            {
                                "waiting"
                            } else {
                                "running"
                            }
                        }
                        "systemError" => "error",
                        _ => "idle",
                    };
                    self.set_session_state(&session_id, &thread_id, mapped, None)
                        .await;
                }
            }
            "thread/name/updated" => {
                if let Some(thread_id) = params_thread_id(&params) {
                    let name = params
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if let Some((session_id, _)) =
                        self.session_for_external(&runtime, &thread_id).await
                    {
                        let runtime_id = self.runtime_id().await;
                        self.remember_thread_name(&runtime, &thread_id, &name).await;
                        self.notify(
                            "session.meta.upsert",
                            json!({
                                "sessionId": session_id,
                                "externalSessionId": thread_id,
                                "runtime": RUNTIME_CODEX,
                                "runtimeId": runtime_id,
                                "title": name,
                                "metadata": {"source": "codex.thread/name/updated"},
                            }),
                        )
                        .await;
                    }
                }
            }
            "thread/settings/updated" => {
                let Some(thread_id) = params_thread_id(&params) else {
                    return;
                };
                let settings = params
                    .get("threadSettings")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                if let Some((session_id, _)) = self.session_for_external(&runtime, &thread_id).await
                {
                    let selections = self.selections_from_settings(&settings);
                    if !selections.is_empty() {
                        if let Some(runtime) = self.state_ref().await {
                            let mut sessions = runtime.sessions.lock().await;
                            if let Some(entry) = sessions.get_mut(&session_id) {
                                for (key, value) in selections {
                                    entry.selections.insert(key, value);
                                }
                            }
                        }
                    }
                }
            }
            "turn/started" => {
                let Some(thread_id) = params_thread_id(&params) else {
                    return;
                };
                let turn_id = params
                    .get("turn")
                    .and_then(|turn| turn.get("id"))
                    .and_then(Value::as_str)
                    .or_else(|| params.get("turnId").and_then(Value::as_str))
                    .unwrap_or_default()
                    .to_string();
                if let Some((session_id, _)) = self.session_for_external(&runtime, &thread_id).await
                {
                    if let Some(runtime) = self.state_ref().await {
                        let mut sessions = runtime.sessions.lock().await;
                        let entry = sessions.entry(session_id.clone()).or_default();
                        entry.active_turn_id = Some(turn_id.clone());
                        entry.status = "running".to_string();
                        if entry.run_id.is_none() {
                            entry.start_run();
                        }
                        let turns = entry.turns.entry(turn_id.clone()).or_default();
                        turns.turn_id = turn_id.clone();
                        if !entry.turn_order.contains(&turn_id) {
                            entry.turn_order.push(turn_id.clone());
                        }
                    }
                    self.set_session_state(&session_id, &thread_id, "running", None)
                        .await;
                }
            }
            "turn/completed" => {
                let Some(thread_id) = params_thread_id(&params) else {
                    return;
                };
                let turn = params.get("turn").cloned().unwrap_or_else(|| json!({}));
                let turn_id = turn
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                if let Some((session_id, _)) = self.session_for_external(&runtime, &thread_id).await
                {
                    // Flush any debounce-pending merged deltas BEFORE the
                    // final turn projection so nothing is lost or reordered.
                    {
                        let task = runtime.delta_flush_task.lock().await.take();
                        if let Some(task) = task {
                            task.abort();
                        }
                    }
                    self.flush_deltas_for_thread(&runtime, &thread_id).await;
                    self.handle_turn_completed(&runtime, &session_id, &thread_id, &turn_id, &turn)
                        .await;
                }
            }
            "item/started" | "item/completed" => {
                let Some(thread_id) = params_thread_id(&params) else {
                    return;
                };
                let turn_id = params_turn_id(&params).unwrap_or_default();
                let item = params.get("item").cloned().unwrap_or_else(|| json!({}));
                let completed = method == "item/completed";
                if let Some((session_id, _)) = self.session_for_external(&runtime, &thread_id).await
                {
                    self.handle_item_event(
                        &runtime,
                        &session_id,
                        &thread_id,
                        &turn_id,
                        item,
                        completed,
                    )
                    .await;
                }
            }
            "item/agentMessage/delta"
            | "item/reasoning/textDelta"
            | "item/reasoning/summaryTextDelta"
            | "item/reasoning/summaryPartAdded"
            | "item/commandExecution/outputDelta"
            | "item/fileChange/outputDelta"
            | "item/fileChange/patchUpdated"
            | "item/plan/delta" => {
                let Some(thread_id) = params_thread_id(&params) else {
                    return;
                };
                let turn_id = params_turn_id(&params).unwrap_or_default();
                if let Some((session_id, _)) = self.session_for_external(&runtime, &thread_id).await
                {
                    self.handle_delta(
                        &runtime,
                        &session_id,
                        &thread_id,
                        &turn_id,
                        &method,
                        &params,
                    )
                    .await;
                }
            }
            "error" => {
                let thread_id = params_thread_id(&params);
                let error = error_payload(params.get("error").unwrap_or(&params));
                if let Some(thread_id) = thread_id {
                    if let Some((session_id, _)) =
                        self.session_for_external(&runtime, &thread_id).await
                    {
                        self.set_session_state(&session_id, &thread_id, "error", Some(error))
                            .await;
                    }
                }
            }
            "thread/compacted" => {
                if let Some(thread_id) = params_thread_id(&params) {
                    if let Some((session_id, _)) =
                        self.session_for_external(&runtime, &thread_id).await
                    {
                        let runtime_id = self.runtime_id().await;
                        self.notify(
                            "session.meta.upsert",
                            json!({
                                "sessionId": session_id,
                                "externalSessionId": thread_id,
                                "runtime": RUNTIME_CODEX,
                                "runtimeId": runtime_id,
                                "metadata": {"source": "codex.thread/compacted"},
                            }),
                        )
                        .await;
                        self.publish_compact_notice(&runtime, &session_id, &thread_id, "completed")
                            .await;
                    }
                }
            }
            "turn/plan/updated" => {
                let Some(thread_id) = params_thread_id(&params) else {
                    return;
                };
                if let Some((session_id, _)) = self.session_for_external(&runtime, &thread_id).await
                {
                    self.publish_plan(&session_id, &thread_id, &params).await;
                }
            }
            "thread/tokenUsage/updated" => {
                let Some(thread_id) = params_thread_id(&params) else {
                    return;
                };
                if let Some((session_id, _)) = self.session_for_external(&runtime, &thread_id).await
                {
                    self.publish_token_usage(&session_id, &thread_id, &params)
                        .await;
                }
            }
            "account/rateLimits/updated" => {
                self.observe_rate_limits(&runtime, &params).await;
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------------------
// server requests: approvals and user input
// ---------------------------------------------------------------------------

fn approval_notice_id(approval_id: &str) -> String {
    format!("notice_approval_{approval_id}")
}

fn stable_component(parts: &[&str]) -> String {
    format!("codex_{}", &sha256_hex(&parts.join(":"))[..24])
}

fn approval_action(decision: &str) -> Option<Value> {
    match decision {
        "accept" => Some(json!({"actionId": "approve", "label": "Approve", "style": "primary"})),
        "acceptForSession" => Some(
            json!({"actionId": "approve_for_session", "label": "Approve for session", "style": "secondary"}),
        ),
        "decline" => Some(json!({"actionId": "reject", "label": "Reject", "style": "danger"})),
        "cancel" => Some(json!({"actionId": "cancel", "label": "Cancel", "style": "secondary"})),
        _ => None,
    }
}

fn approval_actions(method: &str, params: &Value) -> Vec<Value> {
    if method == "item/permissions/requestApproval" {
        return vec![
            json!({"actionId": "approve", "label": "Approve for this turn", "style": "primary"}),
            json!({"actionId": "approve_for_session", "label": "Approve for session", "style": "secondary"}),
            json!({"actionId": "reject", "label": "Reject", "style": "danger"}),
        ];
    }
    let available: Vec<String> = params
        .get("availableDecisions")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let available = if available.is_empty() {
        vec![
            "accept".to_string(),
            "acceptForSession".to_string(),
            "decline".to_string(),
        ]
    } else {
        available
    };
    let actions: Vec<Value> = available
        .iter()
        .filter_map(|decision| approval_action(decision))
        .collect();
    if actions.is_empty() {
        vec![
            json!({"actionId": "approve", "label": "Approve", "style": "primary"}),
            json!({"actionId": "reject", "label": "Reject", "style": "danger"}),
        ]
    } else {
        actions
    }
}

fn approval_kind(method: &str) -> &'static str {
    match method {
        "item/commandExecution/requestApproval" => "command",
        "item/fileChange/requestApproval" => "file_change",
        "item/permissions/requestApproval" => "permissions",
        _ => "approval",
    }
}

fn approval_title(method: &str) -> &'static str {
    match method {
        "item/commandExecution/requestApproval" => "Codex wants to run a command",
        "item/fileChange/requestApproval" => "Codex wants to edit files",
        "item/permissions/requestApproval" => "Codex requests additional permissions",
        _ => "Codex requires approval",
    }
}

fn approval_notice_with_live(
    session_id: &str,
    method: &str,
    params: &Value,
    request_id: &Value,
    live_item_lookup: &dyn Fn(&str) -> Option<Value>,
) -> Value {
    let thread_id = params_thread_id(params).unwrap_or_default();
    let turn_id = params_turn_id(params);
    let item_id = first_string(params, &["itemId", "item_id"]);
    let approval_id = first_string(params, &["approvalId", "approval_id"]).unwrap_or_else(|| {
        stable_component(&[
            "approval",
            session_id,
            &thread_id,
            method,
            &request_id.to_string(),
            item_id.as_deref().unwrap_or(""),
        ])
    });
    let command = first_string(params, &["command", "cmd"]);
    let reason = first_string(params, &["reason", "description", "summary"]);
    let permissions = params
        .get("permissions")
        .filter(|value| value.is_object())
        .cloned();
    let message = command.clone().or_else(|| reason.clone());
    let mut source = json!({"approvalId": approval_id});
    if let Some(item_id) = &item_id {
        source["timelineItemId"] = json!(item_id);
    }
    let mut context = json!({
        "approvalId": approval_id,
        "approvalStatus": "pending",
        "approvalSource": {
            "requestId": request_id,
            "method": method,
            "threadId": thread_id,
        },
        "kind": approval_kind(method),
    });
    if let Some(command) = &command {
        context["command"] = json!(command);
    }
    if let Some(reason) = &reason {
        context["reason"] = json!(reason);
    }
    if let (Some(turn_id), Some(object)) = (&turn_id, context.as_object_mut()) {
        object.insert("turnId".into(), json!(turn_id));
    }
    if let Some(permissions) = &permissions {
        context["permissions"] = permissions.clone();
    }
    for key in ["environmentId", "cwd"] {
        if let Some(value) = params
            .get(key)
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            context[key] = json!(value);
        }
    }
    // P3 display fields: command args (tokenizer + parsedCmd actions),
    // fileChange diff summary sourced from request params or the cached
    // `item/started` fileChange item.
    for (key, value) in
        codex_approval::approval_display_fields(params, live_item_lookup).into_iter()
    {
        if let Some(obj) = context.as_object_mut() {
            obj.insert(key, value);
        }
    }
    if context.get("toolInput").is_none() {
        let mut tool_input = Map::new();
        if let Some(cmd) = context.get("command").cloned() {
            tool_input.insert("command".into(), cmd);
        }
        if let Some(args) = context.get("args").cloned() {
            tool_input.insert("args".into(), args);
        }
        if let Some(changes) = context.get("changes").cloned() {
            tool_input.insert("changes".into(), changes);
        }
        if !tool_input.is_empty() {
            context["toolInput"] = Value::Object(tool_input);
        }
    }
    let mut notice = json!({
        "noticeId": approval_notice_id(&approval_id),
        "sessionId": session_id,
        "runtime": RUNTIME_CODEX,
        "type": "interaction",
        "kind": "approval",
        "title": approval_title(method),
        "severity": "warning",
        "status": "open",
        "interactionType": "approval",
        "blocking": {"scope": "session", "targetId": session_id},
        "responseRequired": true,
        "source": source,
        "actions": approval_actions(method, params),
        "context": context,
        "metadata": {"source": method},
    });
    if let Some(message) = message {
        notice["message"] = json!(message);
    }
    notice
}

fn input_question_form(
    request_id: &str,
    params: &Value,
) -> (Value, Value, HashMap<String, HashMap<String, String>>) {
    let mut schema_questions = Vec::new();
    let mut ui_questions = Vec::new();
    let mut option_labels_by_question: HashMap<String, HashMap<String, String>> = HashMap::new();
    for question in params
        .get("questions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let Some(question_id) = question.get("id").and_then(Value::as_str) else {
            continue;
        };
        let prompt = question
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let raw_options = question
            .get("options")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let is_other = question
            .get("isOther")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut options = Vec::new();
        let mut option_ids = Vec::new();
        let mut option_labels = HashMap::new();
        for (index, option) in raw_options.iter().enumerate() {
            let option_id = format!("o_{index}");
            let label = option
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            option_ids.push(option_id.clone());
            option_labels.insert(option_id.clone(), label.clone());
            options.push(json!({
                "id": option_id,
                "label": label,
                "description": option.get("description").cloned().unwrap_or(Value::Null),
            }));
        }
        let allow_custom = is_other || raw_options.is_empty();
        let answer_schema = json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "optionIds": {
                    "type": "array",
                    "items": {"type": "string", "enum": option_ids},
                    "uniqueItems": true,
                    "maxItems": if raw_options.is_empty() { 0 } else { 1 },
                },
                "customText": {"type": "string"},
            },
            "required": ["optionIds"],
        });
        schema_questions.push(json!({
            "id": question_id,
            "title": prompt,
            "description": question.get("header").cloned().unwrap_or(Value::Null),
            "required": true,
            "answer": answer_schema,
        }));
        ui_questions.push(json!({
            "id": question_id,
            "prompt": prompt,
            "header": question.get("header").cloned().unwrap_or(Value::Null),
            "multiple": false,
            "allowCustom": allow_custom,
            "options": options,
        }));
        option_labels_by_question.insert(question_id.to_string(), option_labels);
    }
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "answers": {
                "type": "object",
                "additionalProperties": false,
                "properties": schema_questions.iter().filter_map(|question| {
                    let id = question.get("id").and_then(Value::as_str)?.to_string();
                    Some((id, question.get("answer").cloned().unwrap_or(Value::Null)))
                }).collect::<Map<String, Value>>(),
                "required": schema_questions.iter().filter_map(|question| question.get("id").cloned()).collect::<Vec<_>>(),
            },
        },
        "required": ["answers"],
    });
    let ui_schema = json!({
        "component": "inputRequest",
        "version": 1,
        "requestId": request_id,
        "questions": ui_questions,
    });
    (schema, ui_schema, option_labels_by_question)
}

fn input_notice(
    session_id: &str,
    params: &Value,
    request_id: &str,
) -> (Value, HashMap<String, HashMap<String, String>>) {
    let thread_id = params_thread_id(params).unwrap_or_default();
    let turn_id = params_turn_id(params);
    let item_id = first_string(params, &["itemId", "item_id"]);
    let is_blocking = params
        .get("isBlocking")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (schema, ui_schema, option_labels) = input_question_form(request_id, params);
    let action = json!({
        "actionId": "submit",
        "label": "Submit",
        "style": "primary",
        "input": {
            "required": true,
            "schema": schema,
            "uiSchema": ui_schema,
        },
    });
    let mut source = json!({
        "component": "codex.request_user_input",
        "threadId": thread_id,
    });
    if let Some(item_id) = &item_id {
        source["timelineItemId"] = json!(item_id);
    }
    let mut context = json!({
        "inputStatus": "pending",
        "requestKind": "questionnaire",
        "method": "item/tool/requestUserInput",
        "requestId": request_id,
        "isBlocking": is_blocking,
        "toolName": "request_user_input",
        "threadId": thread_id,
        "requestParams": params,
    });
    if let Some(turn_id) = &turn_id {
        context["turnId"] = json!(turn_id);
    }
    if let Some(item_id) = &item_id {
        context["itemId"] = json!(item_id);
    }
    let mut notice = json!({
        "noticeId": format!("notice_codex_input_{request_id}"),
        "sessionId": session_id,
        "runtime": RUNTIME_CODEX,
        "type": "interaction",
        "kind": "question",
        "title": "Codex needs your input",
        "severity": "info",
        "status": "open",
        "interactionType": "input_request",
        "responseRequired": true,
        "actions": [action, {"actionId": "cancel", "label": "Cancel", "style": "secondary"}],
        "source": source,
        "context": context,
        "metadata": {"source": "item/tool/requestUserInput"},
    });
    if is_blocking {
        notice["blocking"] = json!({"scope": "session", "targetId": session_id});
    }
    (notice, option_labels)
}

fn input_response(
    params: &Value,
    option_labels: &HashMap<String, HashMap<String, String>>,
    input_data: &Value,
) -> Value {
    let answers = input_data
        .get("answers")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut output = Map::new();
    for question in params
        .get("questions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let Some(question_id) = question.get("id").and_then(Value::as_str) else {
            continue;
        };
        let answer = answers
            .get(question_id)
            .cloned()
            .unwrap_or_else(|| json!({}));
        let mut values = Vec::new();
        let labels = option_labels.get(question_id);
        for option_id in answer
            .get("optionIds")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            if let Some(option_id) = option_id.as_str() {
                if let Some(label) = labels.and_then(|map| map.get(option_id)) {
                    values.push(json!(label));
                }
            }
        }
        if let Some(custom_text) = answer
            .get("customText")
            .or_else(|| answer.get("custom_text"))
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
        {
            values.push(json!(custom_text));
        }
        output.insert(question_id.to_string(), json!({"answers": values}));
    }
    json!({"answers": output})
}

impl CodexRuntime {
    /// Re-report the pending notice when a session state changes. The Server
    /// does not persist notice notifications, so this is a no-op for the
    /// Server and keeps the connector's own notice bookkeeping honest.
    async fn publish_notice_state(&self, notice: &Value, status: &str, reason: &str) {
        let mut updated = notice.clone();
        if let Some(map) = updated.as_object_mut() {
            map.insert("status".into(), json!(status));
            map.insert("responseRequired".into(), json!(false));
            map.insert("blocking".into(), Value::Null);
            map.insert("actions".into(), json!([]));
            let interaction_type = map
                .get("interactionType")
                .and_then(Value::as_str)
                .map(str::to_string);
            let context = map
                .entry("context".to_string())
                .or_insert_with(|| json!({}));
            if let Some(context) = context.as_object_mut() {
                let key = if interaction_type.as_deref() == Some("input_request") {
                    "inputStatus"
                } else {
                    "approvalStatus"
                };
                context.insert(key.to_string(), json!(status));
            }
            let metadata = map
                .entry("metadata".to_string())
                .or_insert_with(|| json!({}));
            if let Some(metadata) = metadata.as_object_mut() {
                metadata.insert("close_reason".into(), json!(reason));
            }
        }
        self.notify("notice.upsert", updated).await;
    }

    async fn remember_thread_name(&self, runtime: &RuntimeState, thread_id: &str, name: &str) {
        let mut sessions = runtime.sessions.lock().await;
        for entry in sessions.values_mut() {
            if entry.external_session_id == thread_id {
                entry.title = Some(name.to_string());
            }
        }
    }

    fn selections_from_settings(&self, settings: &Value) -> HashMap<String, String> {
        let mut selections = HashMap::new();
        if let Some(model) = settings
            .get("model")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
        {
            let effort = settings
                .get("effort")
                .or_else(|| settings.get("reasoningEffort"))
                .and_then(Value::as_str);
            let (base, effort_selection) = model_selection_ids(model, effort);
            selections.insert("model".to_string(), effort_selection.unwrap_or(base));
        }
        let permission = self.permission_from_settings(settings);
        if let Some(permission) = permission {
            selections.insert("permission".to_string(), permission);
        }
        selections
    }

    fn permission_from_settings(&self, settings: &Value) -> Option<String> {
        let approval = settings.get("approvalPolicy").and_then(Value::as_str);
        let reviewer = settings.get("approvalsReviewer").and_then(Value::as_str);
        let sandbox = settings
            .get("activePermissionProfile")
            .and_then(|value| value.get("id").or(Some(value)))
            .and_then(Value::as_str)
            .or_else(|| {
                settings
                    .get("permissions")
                    .and_then(|value| value.get("id").or(Some(value)))
                    .and_then(Value::as_str)
            })
            .or_else(|| settings.get("sandbox").and_then(Value::as_str));
        let sandbox_mode = match sandbox {
            Some(":read-only") | Some("read-only") => "read-only",
            Some(":workspace") | Some("workspace-write") => "workspace-write",
            Some(":danger-full-access") | Some("danger-full-access") => "danger-full-access",
            _ => "",
        };
        for mode in permission_modes() {
            let native = mode
                .get("nativeSettings")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let matches_approval = approval.is_none()
                || native.get("approvalPolicy").and_then(Value::as_str) == approval;
            let matches_reviewer = reviewer.is_none()
                || native.get("approvalsReviewer").and_then(Value::as_str) == reviewer
                || (reviewer == Some("user") && native.get("approvalsReviewer").is_none());
            let matches_sandbox = sandbox_mode.is_empty()
                || native.get("sandbox").and_then(Value::as_str) == Some(sandbox_mode);
            if matches_approval && matches_reviewer && matches_sandbox {
                return permission_selection_id(&mode);
            }
        }
        None
    }
}
impl CodexRuntime {
    async fn handle_server_request(
        self: Arc<Self>,
        runtime: Arc<RuntimeState>,
        method: &str,
        request_id: Value,
        params: Value,
    ) {
        let thread_id = params_thread_id(&params);
        let session_id = if let Some(thread_id) = &thread_id {
            self.session_for_external(&runtime, thread_id)
                .await
                .map(|(session_id, _)| session_id)
                .or_else(|| Some(session_id_for(&runtime.namespace, thread_id)))
        } else {
            None
        };
        let Some(session_id) = session_id else {
            let _ = runtime
                .client
                .respond_error(&request_id, -32602, "missing threadId")
                .await;
            return;
        };
        match method {
            "item/commandExecution/requestApproval"
            | "item/fileChange/requestApproval"
            | "item/permissions/requestApproval" => {
                let sessions = runtime.sessions.lock().await;
                let cached_items = sessions
                    .get(&session_id)
                    .map(|entry| entry.live_items.clone())
                    .unwrap_or_default();
                drop(sessions);
                let lookup = |item_id: &str| -> Option<Value> {
                    cached_items
                        .get(&format!("native:{item_id}"))
                        .map(|codex_item| {
                            let mut raw = json!({"id": item_id, "type": "fileChange"});
                            raw["patch"] = codex_item.content.get("patch").cloned().unwrap_or(json!(""));
                            raw["path"] = codex_item.content.get("path").cloned().unwrap_or(json!(""));
                            raw["changes"] = codex_item.content.get("changes").cloned().unwrap_or(json!([]));
                            raw["content"] = codex_item.content.clone();
                            raw
                        })
                        .or_else(|| {
                            cached_items
                                .iter()
                                .find(|(k, _)| k.starts_with(&format!("{item_id}:")))
                                .map(|(_, ci)| {
                                    json!({
                                        "type": "fileChange",
                                        "patch": ci.content.get("patch").cloned().unwrap_or(json!("")),
                                        "path": ci.content.get("path").cloned().unwrap_or(json!("")),
                                        "changes": ci.content.get("changes").cloned().unwrap_or(json!([])),
                                    })
                                })
                        })
                };
                let notice =
                    approval_notice_with_live(&session_id, method, &params, &request_id, &lookup);
                let notice_id = notice
                    .get("noticeId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let permissions = params
                    .get("permissions")
                    .filter(|value| value.is_object())
                    .cloned();
                let thread_id_value = thread_id.clone().unwrap_or_default();
                let entry = CodexNotice {
                    notice: notice.clone(),
                    request_id: Some(request_id),
                    method: method.to_string(),
                    thread_id: thread_id_value.clone(),
                    kind: approval_kind(method).to_string(),
                    permissions,
                    input_params: None,
                    option_labels: HashMap::new(),
                    ipc: false,
                };
                runtime.notices.lock().await.insert(notice_id, entry);
                self.publish_notice_state(&notice, "pending", "open").await;
                self.set_session_state(&session_id, &thread_id_value, "waiting_approval", None)
                    .await;
            }
            "item/tool/requestUserInput" => {
                let request_key = request_id
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| request_id.to_string());
                let (notice, option_labels) = input_notice(&session_id, &params, &request_key);
                let notice_id = notice
                    .get("noticeId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let thread_id_value = thread_id.clone().unwrap_or_default();
                let entry = CodexNotice {
                    notice: notice.clone(),
                    request_id: Some(request_id),
                    method: method.to_string(),
                    thread_id: thread_id_value.clone(),
                    kind: "input_request".to_string(),
                    permissions: None,
                    input_params: Some(params),
                    option_labels,
                    ipc: false,
                };
                runtime.notices.lock().await.insert(notice_id, entry);
                self.publish_notice_state(&notice, "pending", "open").await;
                self.set_session_state(&session_id, &thread_id_value, "waiting", None)
                    .await;
            }
            "item/tool/call" => {
                let _ = runtime
                    .client
                    .respond_error(
                        &request_id,
                        -32601,
                        "tool calls are not supported by this connector",
                    )
                    .await;
            }
            _ => {
                let _ = runtime
                    .client
                    .respond_error(&request_id, -32601, "unsupported server request")
                    .await;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// live item projection and turn completion
// ---------------------------------------------------------------------------

impl CodexRuntime {
    async fn handle_item_event(
        self: Arc<Self>,
        runtime: &RuntimeState,
        session_id: &str,
        external: &str,
        turn_id: &str,
        item: Value,
        completed: bool,
    ) {
        let raw = raw_type(&item);
        if matches!(raw.as_str(), "turnStart" | "turnEnd") {
            return;
        }
        let native_item_id = codex_delta::read_item_id(&item).unwrap_or_else(|| {
            format!(
                "anon_{}_{}",
                turn_id,
                turn_lane(&raw, raw_role(&item, &raw).as_deref()).as_str()
            )
        });
        let mut raw_item = item.clone();
        raw_item["type"] = json!(raw.as_str());
        let live_key = format!("{native_item_id}:{raw}");
        // Preserve text already accumulated from deltas when item/started
        // arrives with an empty placeholder, or when item/completed lags.
        if let Some(already) = runtime
            .delta_merger
            .lock()
            .await
            .emitted_text(external, &native_item_id)
            .map(str::to_string)
        {
            if matches!(raw.as_str(), "agentMessage" | "reasoning" | "systemMessage") {
                let current = raw_item.get("text").and_then(Value::as_str).unwrap_or("");
                if current.is_empty() || (current.len() < already.len() && !completed) {
                    raw_item["text"] = json!(already);
                }
            }
        }
        let Some(item) = self
            .project_live_item(runtime, external, turn_id, &raw_item, completed)
            .await
        else {
            return;
        };
        if raw == "contextCompaction" {
            // One `compact` notice card (stable noticeId) for start and finish,
            // the same surface Claude and Agy use. Live compaction therefore
            // does not also add a timeline marker item (history replay keeps
            // the `contextCompaction` marker for older turns).
            let compact_state = if item.status == "running" {
                "started"
            } else if item.status == "failed" {
                "failed"
            } else {
                "completed"
            };
            self.publish_compact_notice(runtime, session_id, external, compact_state)
                .await;
            return;
        }
        {
            let mut sessions = runtime.sessions.lock().await;
            if let Some(session) = sessions.get_mut(session_id) {
                session.live_items.insert(live_key.clone(), item.clone());
                // Keep native id indexed for fileChange approval lookups.
                session
                    .live_items
                    .entry(format!("native:{native_item_id}"))
                    .or_insert_with(|| {
                        let mut clone = item.clone();
                        clone.raw_type = format!("raw::{native_item_id}");
                        clone
                    });
            }
        }
        let mut payload = item.to_value(session_id);
        if let Some(map) = payload.as_object_mut() {
            map.insert("orderSeq".into(), json!(0));
        }
        self.notify(
            "timeline.itemUpsert",
            payload_with_item(
                "timeline.itemUpsert",
                session_id,
                external,
                &self.runtime_id().await,
                payload,
            ),
        )
        .await;
        let _ = (turn_id, completed);
    }

    async fn project_live_item(
        &self,
        runtime: &RuntimeState,
        external: &str,
        turn_id: &str,
        item: &Value,
        completed: bool,
    ) -> Option<CodexItem> {
        let raw = raw_type(item);
        let role = raw_role(item, &raw);
        if raw == "plan" {
            let status = status_for(item.get("status").and_then(Value::as_str));
            let content = item_content(item, "plan", "system", status);
            return Some(CodexItem {
                id: aa_contract::display::plan_item_id(
                    external,
                    aa_contract::display::DEFAULT_PLAN_ID,
                ),
                raw_type: "plan".to_string(),
                platform_type: "system",
                status,
                role: Some("assistant".to_string()),
                content,
                source: json!({
                    "runtime": "codex",
                    "event": "item/plan/delta",
                    "itemType": "plan",
                    "sessionId": external,
                }),
                order_seq: 0,
            });
        }
        let mut built = if uses_turn_position(&raw) {
            let live_key = item
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| format!("{raw}:{item}"));
            let mut sessions = runtime.sessions.lock().await;
            let session_id = self.session_id_for_external_unlocked(&sessions, external)?;
            let session = sessions.get_mut(&session_id)?;
            let state = session.turns.entry(turn_id.to_string()).or_default();
            let existing = state.position_by_item.get(&live_key).cloned();
            let (lane, position) = if let Some((lane, position)) = existing {
                (lane, position)
            } else {
                let lane = turn_lane(&raw, role.as_deref());
                let position = if lane == "reasoning" {
                    *state
                        .next_position_by_lane
                        .get("assistant-message")
                        .unwrap_or(&0)
                } else {
                    let position = *state.next_position_by_lane.get(&lane).unwrap_or(&0);
                    state
                        .next_position_by_lane
                        .insert(lane.clone(), position + 1);
                    position
                };
                state
                    .position_by_item
                    .insert(live_key, (lane.clone(), position));
                (lane, position)
            };
            let item_id = turn_position_item_id(external, turn_id, &lane, position);
            drop(sessions);
            let derived = format!("turn-item-v2-{turn_id}-{lane}-{position}");
            let mut built = build_item(
                external,
                item,
                &raw,
                position,
                &derived,
                Some(&item_id),
                if completed {
                    "item/completed"
                } else {
                    "item/started"
                },
            );
            built.status = status_for(item.get("status").and_then(Value::as_str));
            if completed && built.status == "done" && item.get("status").is_none() {
                built.status = "done";
            }
            Some(built)
        } else {
            let explicit = first_string(item, &["_derivedKey", "derivedKey", "derived_key"]);
            let derived = explicit
                .unwrap_or_else(|| derived_fallback(&raw, role.as_deref(), Some(turn_id), 0));
            let native = native_item_id(item);
            let forced =
                native.unwrap_or_else(|| format!("codex_{}_{}", safe_component(external), derived));
            let mut built = build_item(
                external,
                item,
                &raw,
                0,
                &derived,
                Some(&forced),
                if completed {
                    "item/completed"
                } else {
                    "item/started"
                },
            );
            built.raw_type = raw;
            Some(built)
        };
        let _ = runtime;
        if let Some(item) = built.as_mut() {
            self.attach_timeline_attachments(external, item).await;
        }
        built
    }

    fn session_id_for_external_unlocked(
        &self,
        sessions: &HashMap<String, CodexSession>,
        external: &str,
    ) -> Option<String> {
        sessions
            .iter()
            .find(|(_, session)| session.external_session_id == external)
            .map(|(session_id, _)| session_id.clone())
    }

    async fn handle_delta(
        self: Arc<Self>,
        runtime: &Arc<RuntimeState>,
        session_id: &str,
        external: &str,
        turn_id: &str,
        method: &str,
        params: &Value,
    ) {
        let _ = (session_id, turn_id);
        let base_item = {
            let sessions = runtime.sessions.lock().await;
            let mut found = sessions.get(session_id).cloned();
            if found.is_none() {
                found = sessions
                    .values()
                    .find(|entry| entry.external_session_id == external)
                    .cloned();
            }
            let item_id = codex_delta::read_item_id(params);
            let base = match (&found, item_id.as_deref()) {
                (Some(sess), Some(id)) => sess
                    .live_items
                    .get(&format!("native:{id}"))
                    .map(|item| {
                        let mut raw = json!({"id": id, "type": codex_delta::DeltaKind::from_method(method).map(|k| k.raw_type()).unwrap_or("agentMessage")});
                        if let Some(text) = text_from_value(&item.content) {
                            raw["text"] = json!(text);
                        }
                        if let Some(patch) = item.content.get("patch").and_then(Value::as_str) {
                            raw["patch"] = json!(patch);
                        }
                        if let Some(output) = item.content.get("output").and_then(Value::as_str) {
                            raw["aggregatedOutput"] = json!(output);
                        }
                        raw
                    }),
                _ => None,
            };
            base
        };
        let pushed_ok = {
            let mut merger = runtime.delta_merger.lock().await;
            merger.push(method, params, base_item).is_some()
        };
        if pushed_ok {
            let needs_spawn = runtime.delta_flush_task.lock().await.is_none();
            if needs_spawn {
                let this = self.clone();
                let rt = runtime.clone();
                let external_owned = external.to_string();
                let handle = tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(12)).await;
                    *rt.delta_flush_task.lock().await = None;
                    this.flush_deltas_for_thread(&rt, &external_owned).await;
                });
                let mut slot = runtime.delta_flush_task.lock().await;
                if slot.is_none() {
                    *slot = Some(handle.abort_handle());
                } else {
                    handle.abort();
                }
            }
        }
    }

    async fn flush_deltas_for_thread(&self, runtime: &Arc<RuntimeState>, external: &str) {
        let merged_list = {
            let mut merger = runtime.delta_merger.lock().await;
            merger.flush_thread(external)
        };
        let Some((session_id, _)) = self.session_for_external(runtime, external).await else {
            return;
        };
        for merged in merged_list {
            runtime.delta_merger.lock().await.record_emitted(
                external,
                &merged.key.item_id,
                &merged.merged_text,
            );
            self.publish_merged_delta(runtime, &session_id, external, &merged)
                .await;
        }
    }

    async fn publish_merged_delta(
        &self,
        runtime: &Arc<RuntimeState>,
        session_id: &str,
        external: &str,
        merged: &codex_delta::MergedDelta,
    ) {
        let turn_id = merged.key.turn_id.as_str();
        if let Some(built) = self
            .project_live_item(runtime, external, turn_id, &merged.raw_item, false)
            .await
        {
            {
                let mut sessions = runtime.sessions.lock().await;
                if let Some(session) = sessions.get_mut(session_id) {
                    let raw = built.raw_type.clone();
                    session
                        .live_items
                        .insert(format!("{}:{}", merged.key.item_id, raw), built.clone());
                }
            }
            let mut payload = built.to_value(session_id);
            if let Some(map) = payload.as_object_mut() {
                map.insert("orderSeq".into(), json!(0));
            }
            self.notify(
                "timeline.itemUpsert",
                payload_with_item(
                    "timeline.itemUpsert",
                    session_id,
                    external,
                    &self.runtime_id().await,
                    payload,
                ),
            )
            .await;
        }
    }

    async fn handle_turn_completed(
        self: Arc<Self>,
        runtime: &RuntimeState,
        session_id: &str,
        external: &str,
        turn_id: &str,
        turn: &Value,
    ) {
        let status = turn
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("completed");
        let error = turn.get("error").cloned().filter(|value| !value.is_null());
        {
            let mut sessions = runtime.sessions.lock().await;
            if let Some(session) = sessions.get_mut(session_id) {
                // A late completion for an older turn must not clear the newer
                // turn that took over this session.
                let current = session.active_turn_id.as_deref() == Some(turn_id)
                    || session.active_turn_id.is_none();
                if !current {
                    return;
                }
                session.active_turn_id = None;
                session.status = if status == "failed" { "error" } else { "idle" }.to_string();
            }
        }
        let outcome = match status {
            "failed" => "failed",
            "interrupted" => "interrupted",
            "cancelled" => "cancelled",
            _ => "completed",
        };
        self.turn_ended(session_id, external, outcome, error.as_ref())
            .await;
        let state_status = if outcome == "failed" { "error" } else { "idle" };
        self.set_session_state(session_id, external, state_status, error)
            .await;
        // Close still-open approvals and inputs when the turn ended.
        let notices: Vec<(String, CodexNotice)> = {
            let notices = runtime.notices.lock().await;
            notices
                .iter()
                .filter(|(_, entry)| entry.thread_id == external)
                .filter(|(_, entry)| {
                    entry.notice.get("status").and_then(Value::as_str) == Some("open")
                })
                .map(|(id, entry)| (id.clone(), entry.clone()))
                .collect()
        };
        for (notice_id, entry) in notices {
            let status = if entry.kind == "input_request" {
                "closed"
            } else {
                "resolved"
            };
            self.publish_notice_state(&entry.notice, status, outcome)
                .await;
            runtime.notices.lock().await.remove(&notice_id);
        }
    }
}

// ---------------------------------------------------------------------------
// session operations
// ---------------------------------------------------------------------------

impl CodexRuntime {
    /// Whether this RPC caller can interactively answer a question card.
    /// Server marks background queue dispatches with `interactive: false`
    /// (or `headless: true` / `trustInteraction: false`).
    fn trust_interactive(params: &Value) -> bool {
        if params.get("interactive").and_then(Value::as_bool) == Some(false) {
            return false;
        }
        if params.get("headless").and_then(Value::as_bool) == Some(true) {
            return false;
        }
        if params.get("trustInteraction").and_then(Value::as_bool) == Some(false) {
            return false;
        }
        // One-shot retry requests from Server after an interactive grant
        // already ran (or a caller that just wants hard failure):
        // `trustPrompt: "never"`.
        if params.get("trustPrompt").and_then(Value::as_str) == Some("never") {
            return false;
        }
        true
    }

    pub fn project_untrusted_error(cwd: &str, detail: &str) -> RuntimeFailure {
        RuntimeFailure::new(
            PROJECT_UNTRUSTED_CODE,
            format!("项目目录尚未被信任：{cwd}（{detail}）。请先确认信任该目录后重试。"),
        )
    }

    async fn ensure_project_trusted(
        self: &Arc<Self>,
        runtime: &Arc<RuntimeState>,
        cwd: &str,
        session_id: &str,
        params: &Value,
    ) -> Result<(), RuntimeFailure> {
        let cwd_path = Path::new(cwd);
        if params.get("trustGrant").and_then(Value::as_bool) == Some(true) {
            codex_trust::grant_project_trust(&runtime.home, cwd_path)?;
        }
        if codex_trust::project_trust_state(&runtime.home, cwd_path)
            == codex_trust::ProjectTrustState::Trusted
        {
            return Ok(());
        }
        if !Self::trust_interactive(params) {
            return Err(Self::project_untrusted_error(
                cwd,
                "当前调用来源不支持交互确认信任",
            ));
        }

        // Serialize concurrent requests for the same directory: if a trust
        // question is already open for this canonical cwd + session, await it
        // instead of opening a duplicate card.
        let canonical = codex_trust::canonical_project_path(cwd_path);
        let existing_notice_id = {
            let questions = runtime.trust_questions.lock().await;
            questions
                .iter()
                .find(|(_, q)| {
                    q.canonical_cwd == canonical
                        && (q.session_id == session_id || session_id.is_empty())
                })
                .map(|(id, _)| id.clone())
        };

        let (notice_id, receiver) = if let Some(existing_id) = existing_notice_id {
            // Reuse an in-flight card for the same session via a broadcast-less
            // short poll loop (existing entries resolve within 40s).
            let _ = existing_id;
            return self
                .await_existing_trust(runtime, &canonical, cwd, params)
                .await;
        } else {
            let seq = runtime.trust_question_seq.fetch_add(1, Ordering::Relaxed);
            let notice_id = format!(
                "notice_question_codex_trust_{}",
                &sha256_hex(&format!("{session_id}:{cwd}:{seq}"))[..20]
            );
            let (tx, rx) = oneshot::channel();
            let notice = codex_trust::trust_question_notice(
                session_id,
                &self.runtime_id().await,
                &canonical,
                cwd,
                &notice_id,
            );
            runtime.notices.lock().await.insert(
                notice_id.clone(),
                CodexNotice {
                    notice: notice.clone(),
                    request_id: None,
                    method: "codex/projectTrust".to_string(),
                    thread_id: String::new(),
                    kind: "question".to_string(),
                    permissions: None,
                    input_params: None,
                    option_labels: HashMap::new(),
                    ipc: false,
                },
            );

            let this = Arc::clone(self);
            let rt = Arc::clone(runtime);
            let trust_wait = runtime.trust_question_timeout;
            let timeout_notice_id = notice_id.clone();
            let timeout_handle = tokio::spawn(async move {
                tokio::time::sleep(trust_wait).await;
                this.close_trust_question(
                    &rt,
                    &timeout_notice_id,
                    TrustDecision::Cancel,
                    "timeout",
                )
                .await;
            });
            runtime.trust_questions.lock().await.insert(
                notice_id.clone(),
                PendingTrustQuestion {
                    canonical_cwd: canonical.clone(),
                    session_id: session_id.to_string(),
                    sender: tx,
                    timeout_task: timeout_handle.abort_handle(),
                },
            );
            self.notify("notice.upsert", notice).await;
            self.set_trust_waiting_state(runtime, session_id, true)
                .await;
            (notice_id, rx)
        };

        let decision = match tokio::time::timeout(
            runtime.trust_question_timeout + Duration::from_secs(5),
            receiver,
        )
        .await
        {
            Ok(Ok(decision)) => decision,
            _ => TrustDecision::Cancel,
        };
        self.close_trust_question(runtime, &notice_id, decision, "completed")
            .await;

        match decision {
            TrustDecision::Trust => {
                codex_trust::grant_project_trust(&runtime.home, &canonical)?;
                if codex_trust::project_trust_state(&runtime.home, cwd_path)
                    == codex_trust::ProjectTrustState::Trusted
                {
                    self.set_trust_waiting_state(runtime, session_id, false)
                        .await;
                    Ok(())
                } else {
                    Err(Self::project_untrusted_error(
                        cwd,
                        "信任配置已写入但校验仍未通过",
                    ))
                }
            }
            TrustDecision::Reject => Err(Self::project_untrusted_error(cwd, "用户拒绝信任该目录")),
            TrustDecision::Cancel => {
                Err(Self::project_untrusted_error(cwd, "信任确认已取消或超时"))
            }
        }
    }

    async fn await_existing_trust(
        &self,
        runtime: &Arc<RuntimeState>,
        canonical: &Path,
        cwd: &str,
        params: &Value,
    ) -> Result<(), RuntimeFailure> {
        let deadline = tokio::time::Instant::now() + runtime.trust_question_timeout;
        loop {
            if codex_trust::project_trust_state(&runtime.home, Path::new(cwd))
                == codex_trust::ProjectTrustState::Trusted
            {
                return Ok(());
            }
            let still_open = runtime
                .trust_questions
                .lock()
                .await
                .values()
                .any(|q| q.canonical_cwd == canonical);
            if !still_open || tokio::time::Instant::now() >= deadline {
                return Err(Self::project_untrusted_error(
                    cwd,
                    if params.get("interactive").and_then(Value::as_bool) == Some(false) {
                        "无交互来源"
                    } else {
                        "并行信任确认已取消或超时"
                    },
                ));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn set_trust_waiting_state(
        &self,
        runtime: &Arc<RuntimeState>,
        session_id: &str,
        waiting: bool,
    ) {
        let external = {
            let sessions = runtime.sessions.lock().await;
            sessions
                .get(session_id)
                .map(|s| s.external_session_id.clone())
                .unwrap_or_default()
        };
        let status = if waiting { "waiting_approval" } else { "idle" };
        if !external.is_empty() {
            self.set_session_state(session_id, &external, status, None)
                .await;
        } else {
            self.notify(
                "session.state.updated",
                json!({
                    "sessionId": session_id,
                    "runtime": RUNTIME_CODEX,
                    "runtimeId": self.runtime_id().await,
                    "status": status,
                }),
            )
            .await;
        }
    }

    /// Resolve or close a trust question notice, unblock the waiting coroutine,
    /// and publish the closed notice state. Idempotent.
    async fn close_trust_question(
        &self,
        runtime: &Arc<RuntimeState>,
        notice_id: &str,
        decision: TrustDecision,
        reason: &str,
    ) {
        let pending = runtime.trust_questions.lock().await.remove(notice_id);
        if let Some(pending) = pending {
            pending.timeout_task.abort();
            let _ = pending.sender.send(decision);
        }
        let entry = runtime.notices.lock().await.remove(notice_id);
        if let Some(entry) = entry {
            let status = match decision {
                TrustDecision::Trust => "resolved",
                TrustDecision::Reject => "cancelled",
                TrustDecision::Cancel => {
                    if reason == "completed" {
                        "resolved"
                    } else {
                        "cancelled"
                    }
                }
            };
            self.publish_notice_state(&entry.notice, status, reason)
                .await;
        }
    }

    async fn respond_trust_question(
        &self,
        runtime: &Arc<RuntimeState>,
        notice_id: &str,
        action_id: &str,
        input_data: &Value,
    ) -> Result<Value, RuntimeFailure> {
        let decision = codex_trust::trust_decision_from_response(action_id, input_data);
        let canonical = runtime
            .trust_questions
            .lock()
            .await
            .get(notice_id)
            .map(|q| q.canonical_cwd.clone());
        let session_id = runtime
            .notices
            .lock()
            .await
            .get(notice_id)
            .and_then(|n| n.notice.get("sessionId").and_then(Value::as_str))
            .unwrap_or("")
            .to_string();

        // Write trust before waking the waiting coroutine so its retry of
        // thread/start sees `trust_level = "trusted"` immediately.
        if decision == TrustDecision::Trust {
            if let Some(canon) = &canonical {
                codex_trust::grant_project_trust(&runtime.home, canon)?;
            }
        }
        self.close_trust_question(
            runtime,
            notice_id,
            decision,
            if decision == TrustDecision::Trust {
                "granted"
            } else {
                "rejected"
            },
        )
        .await;

        Ok(json!({
            "ok": true,
            "result": {
                "resolved": true,
                "noticeId": notice_id,
                "sessionId": session_id,
                "decision": match decision {
                    TrustDecision::Trust => "trusted",
                    _ => "rejected",
                },
            },
            "runtime": RUNTIME_CODEX,
            "runtimeId": self.runtime_id().await,
        }))
    }

    async fn handle_oversized_frame(
        &self,
        runtime: &Arc<RuntimeState>,
        observed_bytes: usize,
        method: Option<&str>,
        origin_kind: FrameOriginKind,
        preview: &str,
    ) {
        let runtime_id = self.runtime_id().await;
        let kind_str = match origin_kind {
            FrameOriginKind::Response => "response",
            FrameOriginKind::ServerRequest => "server_request",
            FrameOriginKind::Notification => "notification",
            FrameOriginKind::Unknown => "message",
        };
        tracing::warn!(
            target: "aa_connector::codex",
            observed_bytes,
            max_bytes = runtime.max_frame_bytes,
            method = method.unwrap_or(""),
            kind = kind_str,
            "codex app-server frame exceeded size limit; truncated and continuing"
        );
        let now = crate::time::utc_now();
        let dedupe_key = format!(
            "{observed_bytes}:{method_name}:{bucket}",
            method_name = method.unwrap_or("unknown"),
            bucket = now.as_str().get(..16).unwrap_or(now.as_str())
        );
        let notice = json!({
            "noticeId": format!("notice_codex_frame_{}", &sha256_hex(&dedupe_key)[..20]),
            "runtime": RUNTIME_CODEX,
            "runtimeId": runtime_id,
            "type": "notification",
            "kind": aa_contract::codex::FRAME_TOO_LARGE_CODE,
            "title": "Codex 单帧超出大小上限（已截断，连接保持）",
            "message": format!(
                "Codex {} 帧超过 {} 字节上限（{} 字节），已截断展示并继续后续事件。",
                method.unwrap_or(kind_str),
                runtime.max_frame_bytes,
                observed_bytes
            ),
            "severity": "warning",
            "status": "open",
            "interactionType": Value::Null,
            "responseRequired": false,
            "actions": [],
            "context": {
                "kind": aa_contract::codex::FRAME_TOO_LARGE_CODE,
                "code": aa_contract::codex::FRAME_TOO_LARGE_CODE,
                "method": method,
                "frameKind": kind_str,
                "observedBytes": observed_bytes,
                "maxBytes": runtime.max_frame_bytes,
                "truncated": true,
                "preview": preview,
            },
            "metadata": {"source": "codex.app-server.frame_guard"},
        });
        // Try to attribute the oversized frame to a recently active session
        // (or emit unbound session notice with an active sessionId so Server
        // persists it rather than inventing an orphan session).
        let candidate_session: Option<(String, String)> = {
            let sessions = runtime.sessions.lock().await;
            sessions
                .values()
                .filter(|s| !s.external_session_id.is_empty())
                .max_by_key(|s| s.activity_at.clone())
                .map(|s| (s.session_id.clone(), s.external_session_id.clone()))
        };
        if let Some((session_id, external)) = candidate_session {
            let mut bound = notice;
            bound["sessionId"] = json!(session_id);
            bound["externalSessionId"] = json!(external);
            self.notify("notice.upsert", bound).await;
        }
        // If a thread_id is recoverable from the prefix JSON, surface a
        // truncated session item on that thread so users see where output cut.
        if let Some(thread_id) = preview.find("\"threadId\":\"").and_then(|start| {
            let rest = &preview[start + "\"threadId\":\"".len()..];
            rest.find('"').map(|end| &rest[..end])
        }) {
            if let Some((session_id, _)) = self.session_for_external(runtime, thread_id).await {
                let item = CodexItem {
                    id: format!("codex_truncated_{}", &sha256_hex(&dedupe_key)[..16]),
                    raw_type: "error".to_string(),
                    platform_type: "system",
                    status: "done",
                    role: Some("system".to_string()),
                    content: json!({
                        "kind": "error",
                        "text": format!("… [frame_too_large: 超大输出帧已截断，保留 {} 字节预览]
                    {}", preview.len(), preview),
                        "code": aa_contract::codex::FRAME_TOO_LARGE_CODE,
                    }),
                    source: json!({"runtime": "codex", "event": "frame_too_large"}),
                    order_seq: 0,
                };
                let mut payload = item.to_value(&session_id);
                if let Some(map) = payload.as_object_mut() {
                    map.insert("orderSeq".into(), json!(0));
                }
                self.notify(
                    "timeline.itemUpsert",
                    payload_with_item(
                        "timeline.itemUpsert",
                        &session_id,
                        thread_id,
                        &runtime_id,
                        payload,
                    ),
                )
                .await;
            }
        }
    }
}

fn turn_start_input(content: &str) -> Value {
    if content.is_empty() {
        json!([])
    } else {
        json!([{"type": "text", "text": content}])
    }
}

/// Build Codex `input` items from text plus materialized attachment items
/// (`localImage` for images). With no attachments this is identical to
/// [`turn_start_input`].
fn codex_input(content: &str, extra: Option<&Value>) -> Value {
    let extras: Vec<Value> = extra.and_then(Value::as_array).cloned().unwrap_or_default();
    if extras.is_empty() {
        return turn_start_input(content);
    }
    let mut items = Vec::new();
    if !content.is_empty() || !extras.is_empty() {
        items.push(json!({"type": "text", "text": content, "text_elements": []}));
    }
    items.extend(extras);
    Value::Array(items)
}

impl CodexRuntime {
    async fn check_started(&self) -> Result<Arc<RuntimeState>, RuntimeFailure> {
        self.state
            .read()
            .await
            .clone()
            .ok_or_else(|| RuntimeFailure::new("runtime_unavailable", "Codex 运行时尚未启动。"))
    }

    async fn session_record(
        &self,
        runtime: &RuntimeState,
        session_id: &str,
        external: Option<&str>,
    ) -> Option<(String, CodexSession)> {
        let external = external?;
        let sessions = runtime.sessions.lock().await;
        if let Some(session) = sessions.get(session_id) {
            return Some((session_id.to_string(), session.clone()));
        }
        for (id, session) in sessions.iter() {
            if session.external_session_id == external {
                return Some((id.clone(), session.clone()));
            }
        }
        None
    }

    async fn state_payload(
        &self,
        runtime: &RuntimeState,
        session_id: &str,
        external: &str,
    ) -> Value {
        let runtime_id = self.runtime_id().await;
        let session = runtime.sessions.lock().await.get(session_id).cloned();
        let active = session.as_ref().is_some_and(CodexSession::is_active);
        let pending_scopes: Vec<String> = session
            .as_ref()
            .map(|session| {
                let mut scopes: Vec<String> = session.pending_selections.iter().cloned().collect();
                scopes.sort();
                scopes
            })
            .unwrap_or_default();
        let (status, selections, error) = match &session {
            Some(session) => (
                if active {
                    if session.status == "waiting_approval" || session.status == "waiting" {
                        session.status.clone()
                    } else {
                        "running".to_string()
                    }
                } else if session.status == "error" {
                    "error".to_string()
                } else {
                    "idle".to_string()
                },
                session.selections.clone(),
                session.last_error.clone(),
            ),
            None => ("idle".to_string(), HashMap::new(), None),
        };
        json!({
            "sessionId": session_id,
            "runtime": RUNTIME_CODEX,
            "runtimeId": runtime_id,
            "runtimeType": RUNTIME_CODEX,
            "externalSessionId": external,
            "status": status,
            "runId": session.as_ref().and_then(|session| session.run_id.clone()),
            "selections": selections,
            "statusReason": null,
            "error": error,
            "metadata": {
                "source": "codex.runtime",
                "pendingSelectionScopes": pending_scopes,
                "hasActiveTurn": active,
            },
        })
    }

    pub async fn runtime_capabilities(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime_id = self.runtime_id().await;
        let available = self.state_ref().await.is_some();
        let capability_set = codex_capability_set(&runtime_id, None, available, false, None, None);
        let _ = params;
        Ok(json!({
            "capabilitySet": capability_set,
            "runtime": RUNTIME_CODEX,
            "runtimeId": runtime_id,
        }))
    }

    pub async fn model_catalog(&self) -> Result<Value, RuntimeFailure> {
        let runtime = self.check_started().await?;
        let runtime_id = self.runtime_id().await;
        let models = runtime.catalog.read().await.clone();
        let configured = codex_config::load_codex_config(&runtime.home);
        Ok(json!({
            "catalog": model_catalog_payload(&models, &runtime_id, model_catalog_revision(), &configured),
            "runtime": RUNTIME_CODEX,
            "runtimeId": runtime_id,
        }))
    }

    pub async fn permission_catalog(&self) -> Result<Value, RuntimeFailure> {
        let runtime_id = self.runtime_id().await;
        Ok(json!({
            "catalog": permission_catalog_payload(&runtime_id, model_catalog_revision()),
            "runtime": RUNTIME_CODEX,
            "runtimeId": runtime_id,
        }))
    }

    pub async fn session_state(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime = self.check_started().await?;
        let runtime_id = self.runtime_id().await;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let external = params
            .get("externalSessionId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let Some((session_id, session)) = self
            .session_record(&runtime, &session_id, external.as_deref())
            .await
        else {
            return Ok(json!({
                "state": {
                    "sessionId": session_id,
                    "runtime": RUNTIME_CODEX,
                    "runtimeId": runtime_id,
                    "status": "idle",
                    "selections": {},
                    "metadata": {},
                },
                "runtime": RUNTIME_CODEX,
                "runtimeId": runtime_id,
            }));
        };
        Ok(json!({
            "state": self.state_payload(&runtime, &session_id, &session.external_session_id).await,
            "runtime": RUNTIME_CODEX,
            "runtimeId": runtime_id,
        }))
    }

    pub async fn session_capabilities(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime = self.check_started().await?;
        let runtime_id = self.runtime_id().await;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let external = params
            .get("externalSessionId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let can_log = self
            .session_record(&runtime, &session_id, external.as_deref())
            .await;
        let (loaded, active, status, writable, foreign) = match &can_log {
            Some((_, session)) => (
                true,
                session.is_active(),
                if session.is_active() {
                    session.status.clone()
                } else {
                    "idle".to_string()
                },
                session.writable && !session.foreign_writer,
                session.foreign_writer,
            ),
            None => (false, false, "idle".to_string(), false, false),
        };
        let capability_set = codex_capability_set(
            &runtime_id,
            Some(&session_id),
            true,
            loaded,
            Some(active),
            Some((&status, writable, foreign)),
        );
        Ok(json!({
            "capabilitySet": capability_set,
            "runtime": RUNTIME_CODEX,
            "runtimeId": runtime_id,
        }))
    }

    pub async fn session_notices(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime = self.check_started().await?;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let notices: Vec<Value> = runtime
            .notices
            .lock()
            .await
            .values()
            .filter(|notice| {
                notice.notice.get("sessionId").and_then(Value::as_str) == Some(session_id)
            })
            .map(|notice| notice.notice.clone())
            .collect();
        Ok(
            json!({"notices": notices, "runtime": RUNTIME_CODEX, "runtimeId": self.runtime_id().await}),
        )
    }

    pub async fn session_create(self: &Arc<Self>, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime = self.check_started().await?;
        let runtime_id = self.runtime_id().await;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| RuntimeFailure::new("invalid_request", "sessionId is required"))?
            .to_string();
        let content = params
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let input_extra = params.get("_codexInputExtra").cloned();
        let has_input = !content.is_empty()
            || input_extra
                .as_ref()
                .and_then(Value::as_array)
                .is_some_and(|items| !items.is_empty());
        let client_message_id = params
            .get("clientMessageId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let cwd = params
            .get("cwd")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| std::env::var("HOME").ok())
            .unwrap_or_else(|| ".".to_string());
        let selections = params
            .get("selections")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut start_params = json!({
            "cwd": cwd,
            "approvalPolicy": "on-request",
            "approvalsReviewer": "user",
            "permissions": ":workspace",
        });
        if let Some(model_selection) = selections.get("model").and_then(Value::as_str) {
            if let Some((model, effort)) = self.resolve_model_selection(model_selection).await {
                start_params["model"] = json!(model);
                if let Some(effort) = effort {
                    start_params["effort"] = json!(effort);
                }
            }
        }
        if let Some(permission) = selections.get("permission").and_then(Value::as_str) {
            if let Some(settings) = permission_protocol_settings(permission) {
                for (key, value) in settings {
                    start_params[key] = value;
                }
            }
        }
        self.ensure_project_trusted(&runtime, &cwd, &session_id, params)
            .await?;
        let started = runtime
            .client
            .request("thread/start", start_params, Duration::from_secs(60))
            .await?;
        let thread = started
            .get("thread")
            .cloned()
            .unwrap_or_else(|| started.clone());
        let external = thread
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                RuntimeFailure::new("codex_error", "thread/start returned no thread id")
            })?
            .to_string();
        runtime.loaded_threads.lock().await.insert(external.clone());
        {
            let mut sessions = runtime.sessions.lock().await;
            let entry = sessions.entry(session_id.clone()).or_default();
            entry.session_id = session_id.clone();
            entry.external_session_id = external.clone();
            entry.status = "running".to_string();
            entry.selections = selections
                .iter()
                .filter_map(|(key, value)| {
                    value.as_str().map(|value| (key.clone(), value.to_string()))
                })
                .collect();
            if let Some(title) = content
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(120)
                .collect::<String>()
                .into()
            {
                entry.title = Some(title);
            }
            entry.writable = true;
            entry.foreign_writer = false;
            entry.cwd = Some(cwd.clone());
            entry.activity_at = Some(crate::time::utc_now());
        }
        self.publish_meta_for_new_thread(&runtime, &session_id, &external, &thread)
            .await;
        let mut result = json!({
            "ok": true,
            "created": true,
            "messageAccepted": has_input,
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": RUNTIME_CODEX,
            "runtimeId": runtime_id,
            "phase": {"code": "running", "message": "Codex 会话已创建", "retryable": false},
        });
        if !has_input {
            self.set_session_state(&session_id, &external, "idle", None)
                .await;
            return Ok(result);
        }
        self.remember_timeline_attachments(params, &external, &content, &client_message_id)
            .await;
        self.start_turn(
            &runtime,
            &session_id,
            &external,
            &content,
            &client_message_id,
            Some(&selections),
            input_extra.as_ref(),
        )
        .await?;
        result["phase"] =
            json!({"code": "running", "message": "Codex 正在处理", "retryable": false});
        Ok(result)
    }

    async fn publish_meta_for_new_thread(
        &self,
        runtime: &RuntimeState,
        session_id: &str,
        external: &str,
        thread: &Value,
    ) {
        let runtime_id = self.runtime_id().await;
        let now = crate::time::utc_now();
        let mut params = json!({
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": RUNTIME_CODEX,
            "runtimeId": runtime_id,
            "sourceObservedAt": now,
            "lastActivityAt": now,
            "sourceState": {
                "availability": "available",
                "reason": "codex.thread/start",
                "observedAt": now,
                "observationOrigin": "operation",
            },
            "metadata": {"source": "codex.thread/start"},
            "lastSyncedAt": now,
        });
        if let Some(title) = thread.get("name").and_then(Value::as_str) {
            params["title"] = json!(title);
        }
        if let Some(cwd) = thread.get("cwd").and_then(Value::as_str) {
            params["cwd"] = json!(cwd);
        }
        self.notify("session.meta.upsert", params).await;
        let _ = runtime;
    }

    async fn resolve_model_selection(&self, selection: &str) -> Option<(String, Option<String>)> {
        let runtime = self.state_ref().await?;
        let models = runtime.catalog.read().await.clone();
        let configured = codex_config::load_codex_config(&runtime.home);
        let catalog = model_catalog_payload(&models, "", model_catalog_revision(), &configured);
        for model in catalog.get("models").and_then(Value::as_array)? {
            let model_id = model.get("id").and_then(Value::as_str)?.to_string();
            if model.get("selectionId").and_then(Value::as_str) == Some(selection) {
                return Some((model_id, None));
            }
            for reasoning in model
                .get("reasoningItems")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if reasoning.get("selectionId").and_then(Value::as_str) == Some(selection) {
                    return Some((
                        model_id,
                        reasoning
                            .get("id")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    ));
                }
            }
        }
        None
    }

    fn resolve_permission_selection(&self, selection: &str) -> Option<Map<String, Value>> {
        for mode in permission_modes() {
            if permission_selection_id(&mode).as_deref() != Some(selection) {
                continue;
            }
            let mut map = Map::new();
            if let Some(native) = mode.get("nativeSettings").and_then(Value::as_object) {
                for key in ["approvalPolicy", "approvalsReviewer", "sandbox"] {
                    if let Some(value) = native.get(key) {
                        map.insert(key.to_string(), value.clone());
                    }
                }
            }
            return Some(map);
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    async fn ipc_start_turn(
        self: &Arc<Self>,
        runtime: &Arc<RuntimeState>,
        session_id: &str,
        thread: &FollowedThread,
        content: &str,
        client_message_id: &str,
        input_extra: Option<&Value>,
        deadline: tokio::time::Instant,
    ) -> Result<Value, RuntimeFailure> {
        let external = thread.thread_id.clone();
        let request = self.ipc_turn_request(
            &external,
            thread.state.as_ref().unwrap_or(&Value::Null),
            content,
            client_message_id,
            input_extra,
        );
        self.set_session_state(session_id, &external, "running", None)
            .await;
        let result = self
            .ipc_send(
                runtime,
                thread,
                "thread-follower-start-turn",
                json!({
                    "conversationId": external,
                    "turnStart": {
                        "request": request,
                        "context": {"inheritThreadSettings": true},
                    },
                }),
                Self::remaining_ack(deadline)?,
            )
            .await
            .map_err(Self::timeout_is_unknown)?;
        let turn = result
            .get("result")
            .and_then(|value| value.get("turn"))
            .cloned()
            .or_else(|| result.get("turn").cloned())
            .unwrap_or(Value::Null);
        let turn_id = turn
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                result
                    .get("turnId")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        if let Some(turn_id) = &turn_id {
            let mut sessions = runtime.sessions.lock().await;
            let entry = sessions.entry(session_id.to_string()).or_default();
            entry.session_id = session_id.to_string();
            entry.external_session_id = external.clone();
            entry.active_turn_id = Some(turn_id.clone());
            entry.status = "running".to_string();
            if entry.run_id.is_none() {
                entry.start_run();
            }
        }
        Ok(json!({
            "ok": true,
            "created": true,
            "messageAccepted": true,
            "sessionId": session_id,
            "externalSessionId": external,
            "runtime": RUNTIME_CODEX,
            "runtimeId": self.runtime_id().await,
            "turnId": turn_id.clone().map(Value::String).unwrap_or(Value::Null),
            "turn": turn,
            "transport": "ipc",
        }))
    }

    fn remaining_ack(deadline: tokio::time::Instant) -> Result<Duration, RuntimeFailure> {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            Err(RuntimeFailure::new(
                "outcome_unknown",
                "the runtime write acknowledgement deadline expired",
            ))
        } else {
            Ok(remaining)
        }
    }

    fn timeout_is_unknown(error: RuntimeFailure) -> RuntimeFailure {
        if matches!(error.code.as_str(), "codex_timeout" | "codex_ipc_timeout") {
            RuntimeFailure::new("outcome_unknown", error.message)
        } else {
            error
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_turn(
        self: &Arc<Self>,
        runtime: &Arc<RuntimeState>,
        session_id: &str,
        external: &str,
        content: &str,
        client_message_id: &str,
        selections: Option<&Map<String, Value>>,
        input_extra: Option<&Value>,
    ) -> Result<Value, RuntimeFailure> {
        let deadline = tokio::time::Instant::now() + super::RUNTIME_WRITE_ACK_TIMEOUT;
        let mut payload = json!({
            "threadId": external,
            "input": codex_input(content, input_extra),
            "clientUserMessageId": client_message_id,
        });
        // Selections confirmed through `session.selections.update` live on the
        // session record; the Server's message send carries none, so a change
        // queued during a running turn takes effect on this next turn.
        let mut effective_selections: HashMap<String, String> = {
            let sessions = runtime.sessions.lock().await;
            sessions
                .get(session_id)
                .map(|entry| entry.selections.clone())
                .unwrap_or_default()
        };
        if let Some(map) = selections {
            for (key, value) in map {
                if let Some(value) = value.as_str() {
                    effective_selections.insert(key.clone(), value.to_string());
                }
            }
        }
        {
            let mut sessions = runtime.sessions.lock().await;
            if let Some(entry) = sessions.get_mut(session_id) {
                entry.pending_selections.clear();
            }
        }
        if let Some(model_selection) = effective_selections.get("model") {
            if let Some((model, effort)) = self.resolve_model_selection(model_selection).await {
                payload["model"] = json!(model);
                if let Some(effort) = effort {
                    payload["effort"] = json!(effort);
                }
            }
        }
        if let Some(permission_selection) = effective_selections.get("permission") {
            if let Some(settings) = permission_protocol_settings(permission_selection) {
                for (key, value) in settings {
                    payload[key] = value;
                }
            }
        }
        // A thread owned by Codex Desktop/IDE cannot be resumed here; drive it
        // through the owner's follower protocol instead.
        let followed = runtime.followed.lock().await.get(external).cloned();
        if let Some(thread) = followed.filter(|thread| {
            thread.status == "following" && thread.owner.is_some() && thread.state.is_some()
        }) {
            return self
                .ipc_start_turn(
                    runtime,
                    session_id,
                    &thread,
                    content,
                    client_message_id,
                    input_extra,
                    deadline,
                )
                .await;
        }
        // Local app-server: resume an existing thread once before starting a turn.
        if !runtime.loaded_threads.lock().await.contains(external) {
            let mut resume = json!({"threadId": external});
            if let Some(model) = payload.get("model").filter(|value| !value.is_null()) {
                resume["model"] = model.clone();
            }
            if let Some(effort) = payload.get("effort").filter(|value| !value.is_null()) {
                resume["effort"] = effort.clone();
            }
            if let Some(approval) = payload
                .get("approvalPolicy")
                .filter(|value| !value.is_null())
            {
                resume["approvalPolicy"] = approval.clone();
            }
            if let Some(reviewer) = payload
                .get("approvalsReviewer")
                .filter(|value| !value.is_null())
            {
                resume["approvalsReviewer"] = reviewer.clone();
            }
            if let Some(permissions) = payload.get("permissions").filter(|value| !value.is_null()) {
                resume["permissions"] = permissions.clone();
            }
            match runtime
                .client
                .request("thread/resume", resume, Self::remaining_ack(deadline)?)
                .await
            {
                Ok(_) => {
                    runtime
                        .loaded_threads
                        .lock()
                        .await
                        .insert(external.to_string());
                }
                Err(error) if error.message.contains("active writer") => {
                    // Another process holds the thread; follow its owner if possible.
                    if let Some(thread) = self.attach_ipc_thread(runtime, external).await {
                        return self
                            .ipc_start_turn(
                                runtime,
                                session_id,
                                &thread,
                                content,
                                client_message_id,
                                input_extra,
                                deadline,
                            )
                            .await;
                    }
                    return Err(RuntimeFailure::new(
                        "codex_session_busy",
                        "该 Codex 会话正由其他进程持有写入权限，且未能连接到持有它的窗口。请在 Codex 中打开该会话后重试。",
                    ));
                }
                Err(error) => return Err(Self::timeout_is_unknown(error)),
            }
        }
        self.set_session_state(session_id, external, "running", None)
            .await;
        let result = runtime
            .client
            .request("turn/start", payload, Self::remaining_ack(deadline)?)
            .await;
        match result {
            Ok(result) => {
                let turn_id = result
                    .get("turn")
                    .and_then(|turn| turn.get("id"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| {
                        result
                            .get("turnId")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    });
                if let Some(turn_id) = turn_id {
                    let mut sessions = runtime.sessions.lock().await;
                    let entry = sessions.entry(session_id.to_string()).or_default();
                    entry.session_id = session_id.to_string();
                    entry.external_session_id = external.to_string();
                    entry.active_turn_id = Some(turn_id.clone());
                    entry.status = "running".to_string();
                    if entry.run_id.is_none() {
                        entry.start_run();
                    }
                    let turns = entry.turns.entry(turn_id.clone()).or_default();
                    turns.turn_id = turn_id.clone();
                    if !entry.turn_order.contains(&turn_id) {
                        entry.turn_order.push(turn_id.clone());
                    }
                }
                Ok(json!({
                    "ok": true,
                    "created": true,
                    "messageAccepted": true,
                    "sessionId": session_id,
                    "externalSessionId": external,
                    "runtime": RUNTIME_CODEX,
                    "runtimeId": self.runtime_id().await,
                    "turnId": result
                        .get("turn")
                        .and_then(|turn| turn.get("id"))
                        .cloned()
                        .or_else(|| result.get("turnId").cloned())
                        .unwrap_or(Value::Null),
                    "turn": result.get("turn").cloned().unwrap_or(Value::Null),
                }))
            }
            Err(error) => {
                let error = Self::timeout_is_unknown(error);
                if error.code == "outcome_unknown" {
                    // The request may have reached Codex even though the
                    // acknowledgement deadline expired; leaving the state
                    // running lets a later retry deduplicate via the ledger.
                    return Err(error);
                }
                self.set_session_state(
                    session_id,
                    external,
                    "error",
                    Some(error_payload(&json!({"message": error.message.clone()}))),
                )
                .await;
                Err(error)
            }
        }
    }

    pub async fn session_send_message(
        self: &Arc<Self>,
        params: &Value,
    ) -> Result<Value, RuntimeFailure> {
        let runtime = self.check_started().await?;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let external = params
            .get("externalSessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let content = params
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let input_extra = params.get("_codexInputExtra").cloned();
        let has_input = !content.is_empty()
            || input_extra
                .as_ref()
                .and_then(Value::as_array)
                .is_some_and(|items| !items.is_empty());
        if !has_input {
            return Ok(
                json!({"ok": true, "messageAccepted": false, "sessionId": session_id, "externalSessionId": external, "runtime": RUNTIME_CODEX, "runtimeId": self.runtime_id().await}),
            );
        }
        let (record_id, record) = self
            .session_record(&runtime, &session_id, Some(&external))
            .await
            .ok_or_else(|| {
                RuntimeFailure::new("session_not_found", "Codex 会话不存在或尚未加载。")
            })?;
        let external = record.external_session_id.clone();
        if let Some(reason) = record.can_send() {
            // A thread held by Codex Desktop/IDE can still be driven through
            // its owner (IPC follower). Attach on demand before refusing.
            if (record.foreign_writer || record.writable)
                && self.ensure_ipc_followed(&runtime, &record).await.is_some()
            {
                let refreshed = runtime.sessions.lock().await.get(&record_id).cloned();
                if let Some(refreshed) = refreshed {
                    if refreshed.can_send().is_none() {
                        let selections =
                            params.get("selections").and_then(Value::as_object).cloned();
                        let client_message_id = params
                            .get("clientMessageId")
                            .and_then(Value::as_str)
                            .filter(|value| !value.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                        self.remember_timeline_attachments(
                            params,
                            &external,
                            &content,
                            &client_message_id,
                        )
                        .await;
                        return self
                            .start_turn(
                                &runtime,
                                &record_id,
                                &external,
                                &content,
                                &client_message_id,
                                selections.as_ref(),
                                input_extra.as_ref(),
                            )
                            .await;
                    }
                }
            }
            return Ok(json!({
                "ok": false,
                "code": "codex_session_unavailable",
                "message": reason,
                "sessionId": record_id,
                "externalSessionId": external,
                "runtime": RUNTIME_CODEX,
                "runtimeId": self.runtime_id().await,
            }));
        }
        let client_message_id = params
            .get("clientMessageId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let target_cwd = record
            .cwd
            .clone()
            .or_else(|| {
                params
                    .get("cwd")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        if !target_cwd.is_empty() {
            self.ensure_project_trusted(&runtime, &target_cwd, &record_id, params)
                .await?;
        }
        let selections = params.get("selections").and_then(Value::as_object).cloned();
        self.remember_timeline_attachments(params, &external, &content, &client_message_id)
            .await;
        self.start_turn(
            &runtime,
            &record_id,
            &external,
            &content,
            &client_message_id,
            selections.as_ref(),
            input_extra.as_ref(),
        )
        .await
    }

    pub async fn session_steer(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime = self.check_started().await?;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let external = params
            .get("externalSessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let content = params
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let input_extra = params.get("_codexInputExtra").cloned();
        let has_extra = input_extra
            .as_ref()
            .and_then(Value::as_array)
            .is_some_and(|items| !items.is_empty());
        let (record_id, record) = self
            .session_record(&runtime, &session_id, Some(&external))
            .await
            .ok_or_else(|| {
                RuntimeFailure::new("session_not_found", "Codex 会话不存在或尚未加载。")
            })?;
        if let Some(expected) = params.get("expectedRunId").and_then(Value::as_str) {
            if record.run_id.as_deref() != Some(expected) {
                return Ok(json!({
                    "ok": false,
                    "code": "run_mismatch",
                    "message": "the targeted run is no longer active",
                    "sessionId": record_id,
                    "externalSessionId": external,
                    "runtime": RUNTIME_CODEX,
                    "runtimeId": self.runtime_id().await,
                }));
            }
        }
        let Some(turn_id) = record.active_turn_id.clone() else {
            return Ok(json!({
                "ok": false,
                "code": "codex_no_active_turn",
                "message": "Codex 当前没有正在运行的轮次。",
                "sessionId": record_id,
                "externalSessionId": external,
                "runtime": RUNTIME_CODEX,
                "runtimeId": self.runtime_id().await,
            }));
        };
        let deadline = tokio::time::Instant::now() + super::RUNTIME_WRITE_ACK_TIMEOUT;
        if content.trim().is_empty() && !has_extra {
            return Ok(
                json!({"ok": false, "code": "invalid_request", "message": "追加指令不能为空。", "sessionId": record_id}),
            );
        }
        let client_message_id = params
            .get("clientMessageId")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        self.remember_timeline_attachments(
            params,
            &record.external_session_id,
            &content,
            &client_message_id,
        )
        .await;
        if let Some((_, _, thread)) = self
            .ipc_followed_record(&runtime, &record_id, &record.external_session_id)
            .await
        {
            let result = self
                .ipc_send(
                    &runtime,
                    &thread,
                    "thread-follower-steer-turn",
                    json!({
                        "conversationId": record.external_session_id,
                        "input": codex_input(&content, input_extra.as_ref()),
                        "clientUserMessageId": client_message_id,
                    }),
                    Self::remaining_ack(deadline)?,
                )
                .await
                .map_err(Self::timeout_is_unknown)?;
            let turn = result
                .get("result")
                .and_then(|value| value.get("turn"))
                .cloned()
                .or_else(|| result.get("turn").cloned())
                .unwrap_or(Value::Null);
            return Ok(json!({
                "ok": true,
                "steered": true,
                "turnId": turn_id,
                "turn": turn,
                "sessionId": record_id,
                "externalSessionId": record.external_session_id,
                "runtime": RUNTIME_CODEX,
                "runtimeId": self.runtime_id().await,
                "transport": "ipc",
            }));
        }
        let result = runtime
            .client
            .request(
                "turn/steer",
                json!({
                    "threadId": record.external_session_id,
                    "expectedTurnId": turn_id,
                    "input": codex_input(&content, input_extra.as_ref()),
                    "clientUserMessageId": client_message_id,
                }),
                Self::remaining_ack(deadline)?,
            )
            .await
            .map_err(Self::timeout_is_unknown)?;
        Ok(json!({
            "ok": true,
            "steered": true,
            "turnId": turn_id,
            "turn": result.get("turn").cloned().unwrap_or(Value::Null),
            "sessionId": record_id,
            "externalSessionId": record.external_session_id,
            "runtime": RUNTIME_CODEX,
            "runtimeId": self.runtime_id().await,
        }))
    }

    pub async fn session_interrupt(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime = self.check_started().await?;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let external = params
            .get("externalSessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let (record_id, record) = self
            .session_record(&runtime, &session_id, Some(&external))
            .await
            .ok_or_else(|| {
                RuntimeFailure::new("session_not_found", "Codex 会话不存在或尚未加载。")
            })?;
        if let Some(expected) = params.get("expectedRunId").and_then(Value::as_str) {
            if record.run_id.as_deref() != Some(expected) {
                return Ok(json!({
                    "ok": false,
                    "code": "run_mismatch",
                    "message": "the targeted run is no longer active",
                    "sessionId": record_id,
                    "externalSessionId": external,
                    "runtime": RUNTIME_CODEX,
                    "runtimeId": self.runtime_id().await,
                }));
            }
        }
        let Some(turn_id) = record.active_turn_id.clone() else {
            return Ok(json!({
                "ok": false,
                "code": "codex_no_active_turn",
                "message": "Codex 当前没有正在运行的轮次。",
                "sessionId": record_id,
                "externalSessionId": external,
                "runtime": RUNTIME_CODEX,
                "runtimeId": self.runtime_id().await,
            }));
        };
        if let Some((_, _, thread)) = self
            .ipc_followed_record(&runtime, &record_id, &record.external_session_id)
            .await
        {
            let result = self
                .ipc_send(
                    &runtime,
                    &thread,
                    "thread-follower-interrupt-turn",
                    json!({
                        "conversationId": record.external_session_id,
                        "mode": "user-stop",
                        "expectedTurnId": turn_id,
                    }),
                    Duration::from_secs(30),
                )
                .await?;
            let interrupted = result
                .get("interruptedTurnId")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or(turn_id);
            return Ok(json!({
                "ok": true,
                "interrupted": true,
                "turnId": interrupted,
                "sessionId": record_id,
                "externalSessionId": record.external_session_id,
                "runtime": RUNTIME_CODEX,
                "runtimeId": self.runtime_id().await,
                "transport": "ipc",
            }));
        }
        runtime
            .client
            .request(
                "turn/interrupt",
                json!({"threadId": record.external_session_id, "turnId": turn_id}),
                Duration::from_secs(30),
            )
            .await?;
        Ok(json!({
            "ok": true,
            "interrupted": true,
            "turnId": turn_id,
            "sessionId": record_id,
            "externalSessionId": record.external_session_id,
            "runtime": RUNTIME_CODEX,
            "runtimeId": self.runtime_id().await,
        }))
    }

    pub async fn session_close(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime = self.check_started().await?;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let external = params
            .get("externalSessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let (record_id, record) = self
            .session_record(&runtime, &session_id, Some(&external))
            .await
            .ok_or_else(|| {
                RuntimeFailure::new("session_not_found", "Codex 会话不存在或尚未加载。")
            })?;
        let followed = runtime
            .followed
            .lock()
            .await
            .get(&record.external_session_id)
            .map(|thread| thread.status == "following")
            .unwrap_or(false);
        if followed {
            self.unfollow_thread(&runtime, &record.external_session_id)
                .await;
        } else {
            let _ = runtime
                .client
                .request(
                    "thread/unsubscribe",
                    json!({"threadId": record.external_session_id}),
                    Duration::from_secs(15),
                )
                .await;
        }
        runtime
            .notices
            .lock()
            .await
            .retain(|_, notice| notice.thread_id != record.external_session_id);
        let pending_keys: Vec<String> = runtime
            .trust_questions
            .lock()
            .await
            .iter()
            .filter(|(_, q)| q.session_id == session_id)
            .map(|(k, _)| k.clone())
            .collect();
        for key in pending_keys {
            self.close_trust_question(&runtime, &key, TrustDecision::Reject, "session_closed")
                .await;
        }
        Ok(json!({
            "ok": true,
            "closed": true,
            "sessionId": record_id,
            "externalSessionId": record.external_session_id,
            "runtime": RUNTIME_CODEX,
            "runtimeId": self.runtime_id().await,
        }))
    }

    pub async fn session_selections_update(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime = self.check_started().await?;
        let runtime_id = self.runtime_id().await;
        let session_id = params
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let external = params
            .get("externalSessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let selections = params
            .get("selections")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if selections.is_empty() {
            return Ok(json!({
                "ok": false,
                "code": "codex_empty_selection_update",
                "message": "At least one selection scope is required.",
                "sessionId": session_id,
                "runtime": RUNTIME_CODEX,
                "runtimeId": runtime_id,
            }));
        }
        let Some((record_id, record)) = self
            .session_record(&runtime, &session_id, Some(&external))
            .await
        else {
            return Ok(json!({
                "ok": false,
                "code": "session_not_found",
                "message": "Codex 会话不存在或尚未加载。",
                "sessionId": session_id,
                "runtime": RUNTIME_CODEX,
                "runtimeId": runtime_id,
            }));
        };
        let mut settings = Map::new();
        if let Some(model_selection) = selections.get("model").and_then(Value::as_str) {
            let Some((model, effort)) = self.resolve_model_selection(model_selection).await else {
                return Ok(json!({
                    "ok": false,
                    "code": "codex_invalid_selection",
                    "message": "未知的 Codex 模型选择。",
                    "sessionId": record_id,
                    "runtime": RUNTIME_CODEX,
                    "runtimeId": runtime_id,
                }));
            };
            settings.insert("model".into(), json!(model));
            if let Some(effort) = effort {
                settings.insert("effort".into(), json!(effort));
            }
        }
        if let Some(permission_selection) = selections.get("permission").and_then(Value::as_str) {
            if self
                .resolve_permission_selection(permission_selection)
                .is_none()
            {
                return Ok(json!({
                    "ok": false,
                    "code": "codex_invalid_selection",
                    "message": "未知的 Codex 权限选择。",
                    "sessionId": record_id,
                    "runtime": RUNTIME_CODEX,
                    "runtimeId": runtime_id,
                }));
            }
            for key in ["approvalPolicy", "approvalsReviewer", "permissions"] {
                if let Some(value) = mode_value_for_permission(permission_selection, key) {
                    settings.insert(key.into(), value);
                }
            }
        }
        let mut applied = false;
        if let Some((_, _, thread)) = self
            .ipc_followed_record(&runtime, &record_id, &record.external_session_id)
            .await
        {
            let mut thread_settings = Map::new();
            if let Some(model) = settings.get("model").cloned() {
                thread_settings.insert("model".into(), model);
            }
            if let Some(effort) = settings.get("effort").cloned() {
                thread_settings.insert("effort".into(), effort);
            }
            for key in ["approvalPolicy", "approvalsReviewer", "permissions"] {
                if let Some(value) = settings.get(key).cloned() {
                    thread_settings.insert(key.into(), value);
                }
            }
            let active_turn_id = if record.active_turn_id.is_some() {
                record
                    .active_turn_id
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            let result = self
                .ipc_send(
                    &runtime,
                    &thread,
                    "thread-follower-update-thread-settings",
                    json!({
                        "conversationId": record.external_session_id,
                        "threadSettings": Value::Object(thread_settings),
                        "condition": Value::Null,
                        "activeTurnId": active_turn_id,
                    }),
                    Duration::from_secs(30),
                )
                .await?;
            applied = result
                .get("result")
                .and_then(|value| value.get("applied"))
                .and_then(Value::as_bool)
                .or_else(|| result.get("applied").and_then(Value::as_bool))
                .unwrap_or(true);
        } else if record.active_turn_id.is_none() && record.writable && !record.foreign_writer {
            match runtime
                .client
                .request(
                    "thread/settings/update",
                    json!({"threadId": record.external_session_id, "settings": settings}),
                    Duration::from_secs(30),
                )
                .await
            {
                Ok(_) => applied = true,
                Err(error) => {
                    return Ok(json!({
                        "ok": false,
                        "code": "codex_thread_settings_rejected",
                        "message": error.message,
                        "sessionId": record_id,
                        "runtime": RUNTIME_CODEX,
                        "runtimeId": runtime_id,
                    }));
                }
            }
        }
        let active_turn = record.active_turn_id.is_some();
        {
            let mut sessions = runtime.sessions.lock().await;
            if let Some(entry) = sessions.get_mut(&record_id) {
                for (key, value) in &selections {
                    if let Some(value) = value.as_str() {
                        entry.selections.insert(key.clone(), value.to_string());
                        if active_turn && !applied {
                            // Codex only accepts thread settings between turns;
                            // remember the scope so the UI can label it as
                            // applying on the next turn (and start_turn applies it).
                            entry.pending_selections.insert(key.clone());
                        }
                    }
                }
            }
        }
        let state = self
            .state_payload(&runtime, &record_id, &record.external_session_id)
            .await;
        Ok(json!({
            "ok": true,
            "result": {
                "updated": true,
                "applied": applied,
                "pendingSelectionScopes": state
                    .pointer("/metadata/pendingSelectionScopes")
                    .cloned()
                    .unwrap_or_else(|| json!([])),
                "sessionId": record_id,
                "externalSessionId": record.external_session_id,
                "selections": selections,
                "state": state,
            },
            "state": state,
        }))
    }
}

fn payload_with_item(
    method: &str,
    session_id: &str,
    external: &str,
    runtime_id: &str,
    item: Value,
) -> Value {
    let _ = method;
    json!({
        "sessionId": session_id,
        "externalSessionId": external,
        "runtime": RUNTIME_CODEX,
        "runtimeId": runtime_id,
        "item": item,
    })
}

fn codex_capability(
    runtime_id: &str,
    capability_id: &str,
    scope: &str,
    session_id: Option<&str>,
    available: bool,
    reason: Option<&str>,
) -> Value {
    let mut item = Map::new();
    item.insert("capabilityId".into(), json!(capability_id));
    item.insert("version".into(), json!("1"));
    item.insert("scope".into(), json!(scope));
    item.insert("runtime".into(), json!(RUNTIME_CODEX));
    item.insert("runtimeId".into(), json!(runtime_id));
    if let Some(session_id) = session_id {
        item.insert("sessionId".into(), json!(session_id));
    }
    item.insert("supported".into(), json!(true));
    item.insert("available".into(), json!(available));
    item.insert("allowed".into(), json!(available));
    if let Some(reason) = reason.filter(|_| !available) {
        item.insert("unavailableReason".into(), json!(reason));
    }
    item.insert("metadata".into(), json!({}));
    Value::Object(item)
}

pub fn codex_capability_set(
    runtime_id: &str,
    session_id: Option<&str>,
    client_available: bool,
    loaded: bool,
    active: Option<bool>,
    session: Option<(&str, bool, bool)>,
) -> Value {
    let active = active.unwrap_or(false);
    let (status, writable, foreign) = session.unwrap_or(("idle", false, false));
    let mut capabilities = Vec::new();
    if session_id.is_none() {
        capabilities.push(codex_capability(
            runtime_id,
            "runtime.config",
            "runtime",
            None,
            true,
            None,
        ));
        capabilities.push(codex_capability(
            runtime_id,
            "catalog.model",
            "runtime",
            None,
            client_available,
            Some("Codex 尚未启动"),
        ));
        capabilities.push(codex_capability(
            runtime_id,
            "catalog.permission",
            "runtime",
            None,
            true,
            None,
        ));
        capabilities.push(codex_capability(
            runtime_id,
            "catalog.effort",
            "runtime",
            None,
            client_available,
            Some("Codex 尚未启动"),
        ));
    } else {
        let session = session_id;
        let can_send =
            loaded && !active && matches!(status, "idle" | "error") && writable && !foreign;
        let can_interrupt = loaded
            && active
            && matches!(
                status,
                "running" | "waiting_approval" | "waiting" | "blocked"
            )
            && writable
            && !foreign;
        let can_steer = loaded && active && status == "running" && writable && !foreign;
        let can_interact = loaded && writable && !foreign;
        capabilities.push(codex_capability(
            runtime_id,
            "session.send_message",
            "session",
            session,
            can_send,
            Some(if !writable {
                "该会话当前只读，请在 Codex 中继续。"
            } else if foreign {
                "该会话由 Codex 桌面端或 IDE 持有。"
            } else if active {
                "Codex 正在处理当前轮次。"
            } else {
                "Codex 运行时尚未加载该会话。"
            }),
        ));
        capabilities.push(codex_capability(
            runtime_id,
            "session.interrupt",
            "session",
            session,
            can_interrupt,
            Some("Codex 当前没有可中断的轮次。"),
        ));
        capabilities.push(codex_capability(
            runtime_id,
            "session.steer",
            "session",
            session,
            can_steer,
            Some("Codex 当前轮次还不能追加指令。"),
        ));
        capabilities.push(codex_capability(
            runtime_id,
            "session.interaction.approval",
            "session",
            session,
            can_interact,
            Some("该会话当前不接受交互。"),
        ));
        capabilities.push(codex_capability(
            runtime_id,
            "session.close",
            "session",
            session,
            true,
            None,
        ));
        capabilities.push(codex_capability(
            runtime_id,
            "catalog.model",
            "session",
            session,
            client_available,
            Some("Codex 尚未启动"),
        ));
        capabilities.push(codex_capability(
            runtime_id,
            "catalog.permission",
            "session",
            session,
            true,
            None,
        ));
        capabilities.push(codex_capability(
            runtime_id,
            "catalog.effort",
            "session",
            session,
            client_available,
            Some("Codex 尚未启动"),
        ));
    }
    let mut set = json!({
        "runtime": RUNTIME_CODEX,
        "runtimeId": runtime_id,
        "revision": 1,
        "capabilities": capabilities,
        "metadata": {"source": "codex.capabilities"},
    });
    if let Some(session_id) = session_id {
        set["sessionId"] = json!(session_id);
    }
    set
}

fn mode_value_for_permission(selection: &str, key: &str) -> Option<Value> {
    for mode in permission_modes() {
        if permission_selection_id(&mode).as_deref() != Some(selection) {
            continue;
        }
        let native = mode.get("nativeSettings")?.as_object()?;
        match key {
            "permissions" => {
                return native
                    .get("sandbox")
                    .and_then(Value::as_str)
                    .map(|sandbox| {
                        json!(match sandbox {
                            "read-only" => ":read-only",
                            "danger-full-access" => ":danger-full-access",
                            _ => ":workspace",
                        })
                    });
            }
            "approvalPolicy" | "approvalsReviewer" => return native.get(key).cloned(),
            _ => {}
        }
    }
    None
}

/// Protocol fields accepted by Codex `thread/start`, `thread/resume` and
/// `turn/start` for a permission selection. `permissions` is a named profile
/// id; `sandboxPolicy` must be an object, never a bare sandbox mode string.
fn permission_protocol_settings(selection: &str) -> Option<Map<String, Value>> {
    let mut settings = Map::new();
    let mut matched = false;
    for mode in permission_modes() {
        if permission_selection_id(&mode).as_deref() != Some(selection) {
            continue;
        }
        matched = true;
        if let Some(native) = mode.get("nativeSettings").and_then(Value::as_object) {
            for key in ["approvalPolicy", "approvalsReviewer"] {
                if let Some(value) = native.get(key) {
                    settings.insert(key.to_string(), value.clone());
                }
            }
        }
        break;
    }
    if !matched {
        return None;
    }
    settings.insert(
        "permissions".into(),
        mode_value_for_permission(selection, "permissions")?,
    );
    Some(settings)
}

// ---------------------------------------------------------------------------
// interaction.respond
// ---------------------------------------------------------------------------

impl CodexRuntime {
    pub async fn interaction_respond(&self, params: &Value) -> Result<Value, RuntimeFailure> {
        let runtime = self.check_started().await?;
        let notice_id = params
            .get("noticeId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let action_id = params
            .get("actionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let input_data = params
            .get("inputData")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let is_trust_question = runtime
            .trust_questions
            .lock()
            .await
            .contains_key(&notice_id);
        if is_trust_question {
            return self
                .respond_trust_question(&runtime, &notice_id, &action_id, &input_data)
                .await;
        }
        let entry = runtime.notices.lock().await.get(&notice_id).cloned();
        let Some(entry) = entry else {
            return Ok(json!({
                "ok": false,
                "code": "notice_not_found",
                "message": "这个待处理请求已失效，请刷新会话。",
                "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null),
                "runtime": RUNTIME_CODEX,
                "runtimeId": self.runtime_id().await,
            }));
        };
        let Some(request_id) = entry.request_id.clone() else {
            return Ok(json!({
                "ok": false,
                "code": "notice_not_found",
                "message": "这个待处理请求没有可响应的请求标识。",
                "sessionId": entry.notice.get("sessionId").cloned().unwrap_or(Value::Null),
                "runtime": RUNTIME_CODEX,
                "runtimeId": self.runtime_id().await,
            }));
        };
        let session_id = entry
            .notice
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if entry.ipc {
            return self
                .interaction_respond_ipc(
                    &runtime,
                    &entry,
                    &notice_id,
                    &session_id,
                    &action_id,
                    &input_data,
                )
                .await;
        }
        let response = if entry.kind == "input_request" {
            if matches!(
                action_id.as_str(),
                "cancel" | "cancelled" | "reject" | "declined"
            ) {
                json!({"answers": {}})
            } else {
                let Some(input_params) = entry.input_params.as_ref() else {
                    return Ok(json!({
                        "ok": false,
                        "code": "invalid_request",
                        "message": "缺少请求参数，无法提交答案。",
                        "sessionId": session_id,
                        "runtime": RUNTIME_CODEX,
                        "runtimeId": self.runtime_id().await,
                    }));
                };
                input_response(input_params, &entry.option_labels, &input_data)
            }
        } else {
            match entry.method.as_str() {
                "item/permissions/requestApproval" => {
                    let permissions = entry.permissions.clone().unwrap_or_else(|| json!({}));
                    if action_id == "approve_for_session" {
                        json!({"scope": "session", "permissions": permissions})
                    } else if action_id == "approve" {
                        json!({"scope": "turn", "permissions": permissions})
                    } else {
                        json!({"scope": "turn", "permissions": {}})
                    }
                }
                _ => {
                    let decision = match action_id.as_str() {
                        "approve" | "approved" => "accept",
                        "approve_for_session" | "approved_for_session" => "acceptForSession",
                        "cancel" | "cancelled" => "cancel",
                        _ => "decline",
                    };
                    json!({"decision": decision})
                }
            }
        };
        if let Err(error) = runtime.client.respond(&request_id, response.clone()).await {
            return Ok(json!({
                "ok": false,
                "code": error.code,
                "message": error.message,
                "sessionId": session_id,
                "runtime": RUNTIME_CODEX,
                "runtimeId": self.runtime_id().await,
            }));
        }
        runtime.notices.lock().await.remove(&notice_id);
        let decision = response
            .get("decision")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                response
                    .get("scope")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| {
                if action_id.starts_with("cancel") {
                    "cancelled".to_string()
                } else {
                    "submitted".to_string()
                }
            });
        let status = if entry.kind == "input_request" {
            if action_id.starts_with("cancel") {
                "cancelled"
            } else {
                "resolved"
            }
        } else {
            "resolved"
        };
        let mut updated = entry.notice.clone();
        if let Some(map) = updated.as_object_mut() {
            map.insert("status".into(), json!(status));
            map.insert("responseRequired".into(), json!(false));
            map.insert("blocking".into(), Value::Null);
            map.insert("actions".into(), json!([]));
            if let Some(context) = map.get_mut("context").and_then(Value::as_object_mut) {
                if entry.kind == "input_request" {
                    context.insert("inputStatus".into(), json!(status));
                } else {
                    context.insert("approvalStatus".into(), json!(status));
                }
                context.insert("decision".into(), json!(decision));
            }
            if let Some(metadata) = map.get_mut("metadata").and_then(Value::as_object_mut) {
                metadata.insert("decision".into(), json!(decision));
            }
        }
        self.notify("notice.upsert", updated).await;
        let remaining_blocking = runtime.notices.lock().await.values().any(|notice| {
            notice.thread_id == entry.thread_id
                && notice
                    .notice
                    .get("blocking")
                    .is_some_and(|value| !value.is_null())
        });
        let active_turn = runtime
            .sessions
            .lock()
            .await
            .get(&session_id)
            .is_some_and(CodexSession::is_active);
        let next_status = if remaining_blocking {
            "waiting_approval"
        } else if active_turn {
            "running"
        } else {
            "idle"
        };
        if let Some(session) = runtime.sessions.lock().await.get_mut(&session_id) {
            session.status = next_status.to_string();
        }
        self.set_session_state(&session_id, &entry.thread_id, next_status, None)
            .await;
        Ok(json!({
            "ok": true,
            "result": {
                "resolved": true,
                "noticeId": notice_id,
                "sessionId": session_id,
                "decision": decision,
                "response": response,
            },
            "runtime": RUNTIME_CODEX,
            "runtimeId": self.runtime_id().await,
        }))
    }
}

// ---------------------------------------------------------------------------
// Codex Desktop IPC follower
// ---------------------------------------------------------------------------

fn ipc_turn_entities(state: &Value) -> Vec<(String, Value)> {
    let Some(entities) = state
        .get("turnHistory")
        .and_then(|value| value.get("history"))
        .and_then(|value| value.get("entitiesByKey"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut ordered = Vec::new();
    let mut seen = HashSet::new();
    if let Some(islands) = state
        .get("turnHistory")
        .and_then(|value| value.get("history"))
        .and_then(|value| value.get("islands"))
        .and_then(Value::as_array)
    {
        for island in islands {
            for entry in island
                .get("entries")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
            {
                let Some(key) = entry.get("key").and_then(Value::as_str) else {
                    continue;
                };
                if let Some(entity) = entities.get(key) {
                    if seen.insert(key.to_string()) {
                        ordered.push((key.to_string(), entity.clone()));
                    }
                }
            }
        }
    }
    for (key, entity) in entities {
        if seen.insert(key.clone()) {
            ordered.push((key.clone(), entity.clone()));
        }
    }
    ordered
}

fn ipc_turn_id(key: &str, entity: &Value) -> String {
    entity
        .get("turnId")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| key.to_string())
}

fn ipc_terminal_turn_status(status: Option<&str>) -> bool {
    matches!(
        status,
        Some("completed" | "failed" | "interrupted" | "cancelled" | "aborted")
    )
}

fn ipc_active_turn_id(state: &Value) -> Option<String> {
    for (key, entity) in ipc_turn_entities(state).into_iter().rev() {
        if !ipc_terminal_turn_status(entity.get("status").and_then(Value::as_str)) {
            return Some(ipc_turn_id(&key, &entity));
        }
    }
    None
}

/// Convert the desktop owner's `conversationState` into an app-server style
/// thread with turns, so the existing item projection can be reused.
fn ipc_thread_snapshot(state: &Value) -> Value {
    let mut turns = Vec::new();
    for (key, entity) in ipc_turn_entities(state) {
        let turn_id = ipc_turn_id(&key, &entity);
        let mut items = Vec::new();
        for mut raw in entity
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            if let Some(map) = raw.as_object_mut() {
                map.entry("turnId").or_insert_with(|| json!(turn_id));
            }
            items.push(raw);
        }
        let mut turn = json!({
            "id": turn_id,
            "status": entity.get("status").cloned().unwrap_or(Value::Null),
            "items": items,
        });
        if let Some(error) = entity.get("error").filter(|value| !value.is_null()) {
            turn["error"] = error.clone();
        }
        turns.push(turn);
    }
    if turns.is_empty() {
        if let Some(legacy) = state.get("turns").and_then(Value::as_array) {
            turns = legacy.clone();
        }
    }
    json!({
        "id": state.get("id"),
        "cwd": state.get("cwd"),
        "name": state.get("title"),
        "status": state.get("threadRuntimeStatus"),
        "turns": turns,
    })
}

fn ipc_pending_requests(state: &Value) -> Vec<Value> {
    state
        .get("requests")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn ipc_runtime_status(state: &Value, has_pending: bool) -> &'static str {
    if has_pending {
        return "waiting_approval";
    }
    let runtime = state.get("threadRuntimeStatus");
    let kind = runtime
        .and_then(|value| value.get("type"))
        .and_then(Value::as_str);
    match kind {
        Some("active") => {
            let flags = runtime
                .and_then(|value| value.get("activeFlags"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if flags
                .iter()
                .any(|flag| flag.as_str() == Some("waitingOnApproval"))
            {
                "waiting_approval"
            } else if flags
                .iter()
                .any(|flag| flag.as_str() == Some("waitingOnUserInput"))
            {
                "waiting"
            } else {
                "running"
            }
        }
        Some("systemError") => "error",
        _ => "idle",
    }
}

fn ipc_settings_state(state: &Value) -> Value {
    let settings = state
        .get("latestThreadSettings")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let permissions = state
        .get("currentPermissions")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let collaboration = state
        .get("latestCollaborationMode")
        .cloned()
        .unwrap_or(Value::Null);
    let collab_settings = collaboration
        .get("settings")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let mut flat = Map::new();
    let model = settings
        .get("model")
        .and_then(Value::as_str)
        .or_else(|| state.get("latestModel").and_then(Value::as_str))
        .or_else(|| collab_settings.get("model").and_then(Value::as_str));
    if let Some(model) = model.filter(|value| !value.is_empty()) {
        flat.insert("model".into(), json!(model));
    }
    let effort = settings
        .get("effort")
        .and_then(Value::as_str)
        .or_else(|| state.get("latestReasoningEffort").and_then(Value::as_str))
        .or_else(|| {
            collab_settings
                .get("reasoning_effort")
                .and_then(Value::as_str)
        });
    if let Some(effort) = effort.filter(|value| !value.is_empty()) {
        flat.insert("reasoningEffort".into(), json!(effort));
    }
    for key in [
        "approvalPolicy",
        "approvalsReviewer",
        "sandboxPolicy",
        "activePermissionProfile",
        "permissions",
    ] {
        let value = settings
            .get(key)
            .filter(|value| !value.is_null())
            .or_else(|| permissions.get(key).filter(|value| !value.is_null()));
        if let Some(value) = value {
            flat.insert(key.into(), value.clone());
        }
    }
    Value::Object(flat)
}

fn ipc_apply_patches(document: &Value, patches: &[Value]) -> Option<Value> {
    let mut document = document.clone();
    for patch in patches {
        let operation = patch.get("op").and_then(Value::as_str)?;
        let path = patch
            .get("path")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        match operation {
            "add" | "replace" => {
                let value = patch.get("value").cloned().unwrap_or(Value::Null);
                ipc_set(&mut document, &path, value, operation == "add")?;
            }
            "remove" => {
                ipc_remove(&mut document, &path)?;
            }
            _ => return None,
        }
    }
    Some(document)
}

fn ipc_path_key(key: &Value) -> Option<usize> {
    key.as_u64().map(|value| value as usize).or_else(|| {
        key.as_str()
            .filter(|value| value.chars().all(|character| character.is_ascii_digit()))
            .and_then(|value| value.parse::<usize>().ok())
    })
}

fn ipc_set(document: &mut Value, path: &[Value], value: Value, insert: bool) -> Option<()> {
    if path.is_empty() {
        *document = value;
        return Some(());
    }
    let (first, rest) = path.split_first()?;
    match document {
        Value::Object(map) => {
            let key = first.as_str()?;
            if rest.is_empty() {
                map.insert(key.to_string(), value);
                return Some(());
            }
            ipc_set(map.get_mut(key)?, rest, value, insert)
        }
        Value::Array(items) => {
            let index = ipc_path_key(first)?;
            if rest.is_empty() {
                if insert {
                    if index > items.len() {
                        return None;
                    }
                    items.insert(index, value);
                } else {
                    *items.get_mut(index)? = value;
                }
                return Some(());
            }
            ipc_set(items.get_mut(index)?, rest, value, insert)
        }
        _ => None,
    }
}

fn ipc_remove(document: &mut Value, path: &[Value]) -> Option<()> {
    let (last, parent_path) = path.split_last()?;
    let mut parent = document;
    for key in parent_path {
        parent = match parent {
            Value::Object(map) => map.get_mut(key.as_str()?)?,
            Value::Array(items) => items.get_mut(ipc_path_key(key)?)?,
            _ => return None,
        };
    }
    match parent {
        Value::Object(map) => {
            map.remove(last.as_str()?);
            Some(())
        }
        Value::Array(items) => {
            items.remove(ipc_path_key(last)?);
            Some(())
        }
        _ => None,
    }
}

impl CodexRuntime {
    async fn ipc(&self, runtime: &RuntimeState) -> Option<Arc<CodexIpc>> {
        runtime.ipc.read().await.clone()
    }

    async fn start_ipc(self: &Arc<Self>, runtime: &Arc<RuntimeState>) {
        let (ipc, mut events) = CodexIpc::start(&runtime.home).await;
        *runtime.ipc.write().await = Some(ipc.clone());
        let this = self.clone();
        let event_runtime = runtime.clone();
        let task = tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                if event_runtime.stopping.load(Ordering::SeqCst) {
                    break;
                }
                this.clone()
                    .handle_ipc_event(event_runtime.clone(), event)
                    .await;
            }
        });
        *runtime.ipc_task.lock().await = Some(task.abort_handle());
    }

    async fn handle_ipc_event(self: Arc<Self>, runtime: Arc<RuntimeState>, event: IpcEvent) {
        match event {
            IpcEvent::Connected => {
                let this = self.clone();
                let runtime = runtime.clone();
                tokio::spawn(async move {
                    this.refollow_all(&runtime).await;
                    this.probe_ipc_threads(&runtime).await;
                });
            }
            IpcEvent::Disconnected => {
                let mut followed = runtime.followed.lock().await;
                for thread in followed.values_mut() {
                    if thread.status == "following" {
                        thread.status = "offline".to_string();
                        thread.owner = None;
                    }
                }
            }
            IpcEvent::Broadcast {
                method,
                params,
                source,
            } => match method.as_str() {
                "thread-stream-state-changed" => {
                    self.handle_ipc_state(&runtime, source.as_deref(), &params)
                        .await;
                }
                "thread-stream-following-status-requested" => {
                    let thread_id = params.get("conversationId").and_then(Value::as_str);
                    let target = source.or_else(|| {
                        params
                            .get("sourceClientId")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    });
                    if let (Some(thread_id), Some(target)) = (thread_id, target) {
                        if let Some(ipc) = self.ipc(&runtime).await {
                            let _ = ipc
                                .broadcast(
                                    "thread-stream-following-changed",
                                    json!({
                                        "conversationId": thread_id,
                                        "hostId": "local",
                                        "following": true,
                                    }),
                                    Some(target),
                                )
                                .await;
                        }
                    }
                }
                "client-status-changed" => {
                    let disconnected = params
                        .get("status")
                        .and_then(Value::as_str)
                        .map(|status| status == "disconnected")
                        .unwrap_or(false);
                    if disconnected {
                        if let Some(client_id) = params
                            .get("clientId")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                        {
                            let lost: Vec<String> = runtime
                                .followed
                                .lock()
                                .await
                                .values()
                                .filter(|thread| {
                                    thread.owner.as_deref() == Some(client_id.as_str())
                                })
                                .map(|thread| thread.thread_id.clone())
                                .collect();
                            for thread_id in lost {
                                if let Some(thread) =
                                    runtime.followed.lock().await.get_mut(&thread_id)
                                {
                                    thread.status = "owner_lost".to_string();
                                    thread.owner = None;
                                }
                            }
                        }
                    }
                }
                _ => {}
            },
        }
    }

    async fn refollow_all(&self, runtime: &RuntimeState) {
        let ids: Vec<String> = runtime
            .followed
            .lock()
            .await
            .values()
            .filter(|thread| thread.status != "no_owner")
            .map(|thread| thread.thread_id.clone())
            .collect();
        for thread_id in ids {
            let _ = self.follow_thread(runtime, &thread_id).await;
        }
    }

    /// Threads worth probing: those with a live writer lock and recent sessions.
    async fn probe_ipc_threads(&self, runtime: &RuntimeState) {
        let mut candidates = Vec::new();
        let lock_dir = runtime.home.join("thread-writer-locks");
        if let Ok(entries) = std::fs::read_dir(&lock_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|value| value.to_str()) != Some("lock") {
                    continue;
                }
                let Some(stem) = path.file_stem().and_then(|value| value.to_str()) else {
                    continue;
                };
                if stem.starts_with('.') {
                    continue;
                }
                if !codex_writer_lock_held(&path) {
                    continue;
                }
                candidates.push(stem.to_string());
            }
        }
        let index = runtime.home.join("session_index.jsonl");
        if let Ok(text) = std::fs::read_to_string(index) {
            for line in text.lines().rev().take(10) {
                if let Ok(row) = serde_json::from_str::<Value>(line) {
                    if let Some(id) = row.get("id").and_then(Value::as_str) {
                        if !candidates.iter().any(|candidate| candidate == id) {
                            candidates.push(id.to_string());
                        }
                    }
                }
            }
        }
        for thread_id in candidates {
            if runtime.followed.lock().await.contains_key(&thread_id) {
                continue;
            }
            let _ = self.follow_thread(runtime, &thread_id).await;
        }
    }

    async fn follow_thread(
        &self,
        runtime: &RuntimeState,
        thread_id: &str,
    ) -> Result<FollowedThread, RuntimeFailure> {
        let Some(ipc) = self.ipc(runtime).await else {
            return Err(RuntimeFailure::new("codex_ipc_offline", "Codex IPC 未启动"));
        };
        if ipc.client_id().await.is_none() {
            return Err(RuntimeFailure::new("codex_ipc_offline", "Codex IPC 未连接"));
        }
        {
            let followed = runtime.followed.lock().await;
            if let Some(thread) = followed.get(thread_id) {
                if thread.status == "no_owner" && now_millis() - thread.probed_at_ms < 300_000 {
                    return Ok(thread.clone());
                }
            }
        }
        let response = ipc
            .request(
                "thread-owner-discovery",
                json!({"hostId": "local", "conversationId": thread_id}),
                None,
                Duration::from_secs(12),
            )
            .await?;
        if !response.ok {
            let thread = FollowedThread {
                thread_id: thread_id.to_string(),
                status: "no_owner".to_string(),
                probed_at_ms: now_millis(),
                ..Default::default()
            };
            runtime
                .followed
                .lock()
                .await
                .insert(thread_id.to_string(), thread.clone());
            return Ok(thread);
        }
        let Some(owner) = response.handled_by.clone() else {
            let thread = FollowedThread {
                thread_id: thread_id.to_string(),
                status: "no_owner".to_string(),
                probed_at_ms: now_millis(),
                ..Default::default()
            };
            runtime
                .followed
                .lock()
                .await
                .insert(thread_id.to_string(), thread.clone());
            return Ok(thread);
        };
        let existing = runtime.followed.lock().await.get(thread_id).cloned();
        let thread = FollowedThread {
            thread_id: thread_id.to_string(),
            status: "following".to_string(),
            owner: Some(owner.clone()),
            revision: existing.as_ref().and_then(|thread| thread.revision),
            state: existing.as_ref().and_then(|thread| thread.state.clone()),
            probed_at_ms: now_millis(),
            meta_marker: existing
                .as_ref()
                .map(|thread| thread.meta_marker.clone())
                .unwrap_or_default(),
            state_marker: existing
                .as_ref()
                .map(|thread| thread.state_marker.clone())
                .unwrap_or_default(),
            timeline_marker: existing
                .as_ref()
                .map(|thread| thread.timeline_marker.clone())
                .unwrap_or_default(),
            timeline_at_ms: existing
                .as_ref()
                .map(|thread| thread.timeline_at_ms)
                .unwrap_or(0),
            last_projected_at_ms: existing
                .as_ref()
                .map(|thread| thread.last_projected_at_ms)
                .unwrap_or(0),
            trailing_projection: false,
        };
        runtime
            .followed
            .lock()
            .await
            .insert(thread_id.to_string(), thread.clone());
        let _ = ipc
            .broadcast(
                "thread-stream-following-changed",
                json!({
                    "conversationId": thread_id,
                    "hostId": "local",
                    "following": true,
                }),
                Some(owner),
            )
            .await;
        Ok(thread)
    }

    async fn unfollow_thread(&self, runtime: &RuntimeState, thread_id: &str) {
        let thread = runtime.followed.lock().await.remove(thread_id);
        if let (Some(thread), Some(ipc)) = (thread, self.ipc(runtime).await) {
            if let Some(owner) = thread.owner {
                let _ = ipc
                    .broadcast(
                        "thread-stream-following-changed",
                        json!({
                            "conversationId": thread_id,
                            "hostId": "local",
                            "following": false,
                        }),
                        Some(owner),
                    )
                    .await;
            }
        }
    }

    async fn handle_ipc_state(
        self: &Arc<Self>,
        runtime: &Arc<RuntimeState>,
        source: Option<&str>,
        params: &Value,
    ) {
        let Some(thread_id) = params.get("conversationId").and_then(Value::as_str) else {
            return;
        };
        let Some(change) = params.get("change") else {
            return;
        };
        let kind = change.get("type").and_then(Value::as_str);
        let mut resync = false;
        let mut schedule_trailing = false;
        let projected = {
            let mut followed = runtime.followed.lock().await;
            let Some(thread) = followed.get_mut(thread_id) else {
                return;
            };
            let previous_owner = thread.owner.clone();
            match kind {
                Some("snapshot") => {
                    let Some(state) = change.get("conversationState").cloned() else {
                        return;
                    };
                    thread.state = Some(state);
                    thread.revision = change.get("revision").and_then(Value::as_i64);
                    thread.status = "following".to_string();
                    thread.owner = source
                        .map(str::to_string)
                        .or_else(|| previous_owner.clone());
                    None
                }
                Some("patches") => {
                    let base = change.get("baseRevision").and_then(Value::as_i64);
                    let revision = change.get("revision").and_then(Value::as_i64);
                    if (thread.revision.is_some() && base.is_some() && thread.revision != base)
                        || thread.state.is_none()
                    {
                        resync = true;
                        None
                    } else {
                        let current = thread.state.clone().unwrap_or(Value::Null);
                        let patches = change
                            .get("patches")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        // Only project patches that touch state we mirror;
                        // streaming deltas arrive many times a second.
                        let relevant = patches.iter().any(|patch| {
                            let Some(path) = patch.get("path").and_then(Value::as_array) else {
                                return true;
                            };
                            matches!(
                                path.first().and_then(Value::as_str),
                                Some(
                                    "turnHistory"
                                        | "turns"
                                        | "requests"
                                        | "title"
                                        | "cwd"
                                        | "latestModel"
                                        | "latestReasoningEffort"
                                        | "recencyAt"
                                        | "updatedAt"
                                        | "createdAt"
                                        | "originator"
                                        | "source"
                                        | "resumeState"
                                        | "latestThreadSettings"
                                        | "latestCollaborationMode"
                                        | "currentPermissions"
                                        | "threadRuntimeStatus"
                                )
                            )
                        });
                        if !relevant {
                            None
                        } else {
                            match ipc_apply_patches(&current, &patches) {
                                Some(state) => {
                                    thread.state = Some(state);
                                    thread.revision = revision.or(thread.revision);
                                    let now = now_millis();
                                    if now - thread.last_projected_at_ms < 300 {
                                        schedule_trailing = !thread.trailing_projection;
                                        if schedule_trailing {
                                            thread.trailing_projection = true;
                                        }
                                        None
                                    } else {
                                        Some(thread.clone())
                                    }
                                }
                                None => {
                                    resync = true;
                                    None
                                }
                            }
                        }
                    }
                }
                _ => return,
            }
        };
        if resync {
            let _ = self.resync_thread(runtime, thread_id).await;
            return;
        }
        if schedule_trailing {
            let this = self.clone();
            let runtime = runtime.clone();
            let thread_id = thread_id.to_string();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(320)).await;
                let thread = {
                    let mut followed = runtime.followed.lock().await;
                    match followed.get_mut(&thread_id) {
                        Some(entry) => {
                            entry.trailing_projection = false;
                            Some(entry.clone())
                        }
                        None => None,
                    }
                };
                if let Some(thread) = thread {
                    this.project_followed_thread(&runtime, &thread).await;
                }
            });
            return;
        }
        if let Some(thread) = projected {
            self.project_followed_thread(runtime, &thread).await;
        }
    }

    async fn resync_thread(&self, runtime: &RuntimeState, thread_id: &str) {
        let thread = runtime.followed.lock().await.get(thread_id).cloned();
        let (Some(thread), Some(ipc)) = (thread, self.ipc(runtime).await) else {
            return;
        };
        if let Some(owner) = thread.owner {
            let _ = ipc
                .broadcast(
                    "thread-stream-following-changed",
                    json!({
                        "conversationId": thread_id,
                        "hostId": "local",
                        "following": true,
                    }),
                    Some(owner),
                )
                .await;
        }
    }

    /// Mirror one followed thread into session records and Server notifications.
    async fn project_followed_thread(&self, runtime: &RuntimeState, thread: &FollowedThread) {
        let Some(state) = thread.state.as_ref() else {
            return;
        };
        let runtime_id = self.runtime_id().await;
        let session_id = session_id_for(&runtime.namespace, &thread.thread_id);
        let pending = ipc_pending_requests(state);
        let status = ipc_runtime_status(state, !pending.is_empty());
        let active_turn = ipc_active_turn_id(state);
        let title = first_string(state, &["title", "name"]);
        let cwd = first_string(state, &["cwd"]);
        let activity = thread_activity_time(state);
        let settings = ipc_settings_state(state);
        let selections = self.selections_from_settings(&settings);
        {
            let mut sessions = runtime.sessions.lock().await;
            let entry = sessions.entry(session_id.clone()).or_default();
            entry.session_id = session_id.clone();
            entry.external_session_id = thread.thread_id.clone();
            entry.status = status.to_string();
            entry.writable = true;
            entry.foreign_writer = false;
            entry.read_only_reason = None;
            entry.active_turn_id = active_turn.clone();
            if title.is_some() {
                entry.title = title.clone();
            }
            if cwd.is_some() {
                entry.cwd = cwd.clone();
            }
            if activity.is_some() {
                entry.activity_at = activity.clone();
            }
            for (key, value) in selections {
                entry.selections.insert(key, value);
            }
        }
        let meta_marker = format!("{title:?}|{cwd:?}|{activity:?}|{settings:?}");
        let state_marker = format!("{status}|{active_turn:?}");
        let mut followed = runtime.followed.lock().await;
        let previous_meta = followed
            .get(&thread.thread_id)
            .map(|entry| entry.meta_marker.clone())
            .unwrap_or_default();
        let previous_state = followed
            .get(&thread.thread_id)
            .map(|entry| entry.state_marker.clone())
            .unwrap_or_default();
        let previous_timeline = followed
            .get(&thread.thread_id)
            .map(|entry| entry.timeline_marker.clone())
            .unwrap_or_default();
        let previous_timeline_at = followed
            .get(&thread.thread_id)
            .map(|entry| entry.timeline_at_ms)
            .unwrap_or(0);
        if let Some(entry) = followed.get_mut(&thread.thread_id) {
            entry.meta_marker = meta_marker.clone();
            entry.state_marker = state_marker.clone();
            entry.last_projected_at_ms = now_millis();
        }
        drop(followed);
        if previous_meta != meta_marker {
            let mut meta = json!({
                "sessionId": session_id,
                "externalSessionId": thread.thread_id,
                "runtime": RUNTIME_CODEX,
                "runtimeId": runtime_id,
                "metadata": {
                    "source": "codex.ipc",
                    "attachment": "ipc",
                    "owner_client_id": thread.owner,
                },
            });
            if let Some(title) = title.filter(|value| !value.is_empty()) {
                meta["title"] = json!(title);
            }
            if let Some(cwd) = cwd {
                meta["cwd"] = json!(cwd);
            }
            if let Some(activity) = activity {
                meta["lastActivityAt"] = json!(activity);
                meta["sortAt"] = json!(activity);
            }
            self.notify("session.meta.upsert", meta).await;
        }
        if previous_state != state_marker {
            self.set_session_state(&session_id, &thread.thread_id, status, None)
                .await;
        }
        self.project_ipc_notices(runtime, &session_id, &thread.thread_id, &pending)
            .await;
        // Timeline: the owner's state carries complete turn history. Only
        // publish when the projected items actually changed, or when a turn is
        // running (streaming item updates are not visible through snapshots).
        let snapshot = ipc_thread_snapshot(state);
        let turns = snapshot
            .get("turns")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut items = items_from_turns(&thread.thread_id, &turns);
        for item in &mut items {
            self.attach_timeline_attachments(&thread.thread_id, item)
                .await;
        }
        let payload = items_payload(&items, &session_id);
        let timeline_marker = content_hash(&Value::Array(payload.clone()));
        let now = now_millis();
        let should_publish = previous_timeline != timeline_marker
            || (active_turn.is_some() && now - previous_timeline_at >= 2000);
        if should_publish {
            {
                let mut followed = runtime.followed.lock().await;
                if let Some(entry) = followed.get_mut(&thread.thread_id) {
                    entry.timeline_marker = timeline_marker;
                    entry.timeline_at_ms = now;
                }
            }
            self.publish_snapshot(&session_id, &thread.thread_id, &payload, true)
                .await;
        }
    }

    async fn project_ipc_notices(
        &self,
        runtime: &RuntimeState,
        session_id: &str,
        thread_id: &str,
        pending: &[Value],
    ) {
        let mut current = HashSet::new();
        let mut labels_by_notice: HashMap<String, HashMap<String, HashMap<String, String>>> =
            HashMap::new();
        for request in pending {
            let method = request
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
            let request_id = request
                .get("requestId")
                .cloned()
                .unwrap_or_else(|| request.get("id").cloned().unwrap_or(Value::Null));
            if request_id.is_null() {
                continue;
            }
            let request_key = request_id
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| request_id.to_string());
            let notice = match method {
                "item/commandExecution/requestApproval"
                | "item/fileChange/requestApproval"
                | "item/permissions/requestApproval" => {
                    let mut notice = approval_notice_with_live(
                        session_id,
                        method,
                        &params,
                        &request_id,
                        &|_| None,
                    );
                    if let Some(context) = notice.get_mut("context").and_then(Value::as_object_mut)
                    {
                        context.insert("transport".into(), json!("ipc"));
                    }
                    notice
                }
                "item/tool/requestUserInput" => {
                    let (notice, labels) = input_notice(session_id, &params, &request_key);
                    labels_by_notice.insert(
                        notice
                            .get("noticeId")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                        labels,
                    );
                    notice
                }
                _ => continue,
            };
            let Some(notice_id) = notice
                .get("noticeId")
                .and_then(Value::as_str)
                .map(str::to_string)
            else {
                continue;
            };
            current.insert(notice_id.clone());
            let existing = runtime.notices.lock().await.get(&notice_id).cloned();
            if existing.as_ref().is_some_and(|entry| {
                entry.notice.get("status").and_then(Value::as_str) != Some("open")
            }) {
                continue;
            }
            let entry = CodexNotice {
                notice: notice.clone(),
                request_id: Some(request_id),
                method: method.to_string(),
                thread_id: thread_id.to_string(),
                kind: if method == "item/tool/requestUserInput" {
                    "input_request".to_string()
                } else {
                    approval_kind(method).to_string()
                },
                permissions: params
                    .get("permissions")
                    .filter(|value| value.is_object())
                    .cloned(),
                input_params: if method == "item/tool/requestUserInput" {
                    Some(params)
                } else {
                    None
                },
                option_labels: labels_by_notice.remove(&notice_id).unwrap_or_default(),
                ipc: true,
            };
            runtime.notices.lock().await.insert(notice_id, entry);
            if existing.is_none() {
                self.notify("notice.upsert", notice).await;
            }
        }
        // Close IPC notices whose request is no longer pending.
        let stale: Vec<String> = runtime
            .notices
            .lock()
            .await
            .iter()
            .filter(|(_, entry)| {
                entry.ipc
                    && entry.thread_id == thread_id
                    && entry.notice.get("status").and_then(Value::as_str) == Some("open")
                    && !current.contains(
                        entry
                            .notice
                            .get("noticeId")
                            .and_then(Value::as_str)
                            .unwrap_or_default(),
                    )
            })
            .map(|(notice_id, _)| notice_id.clone())
            .collect();
        for notice_id in stale {
            let entry = runtime.notices.lock().await.remove(&notice_id);
            if let Some(entry) = entry {
                self.publish_notice_state(&entry.notice, "resolved", "request no longer pending")
                    .await;
            }
        }
    }

    /// Start discovering the owner of a thread in the background. The result
    /// arrives through the IPC event loop (snapshot) and projects the thread.
    async fn request_follow(self: &Arc<Self>, runtime: &Arc<RuntimeState>, thread_id: &str) {
        {
            let followed = runtime.followed.lock().await;
            if followed
                .get(thread_id)
                .is_some_and(|thread| thread.status == "following" && thread.state.is_some())
            {
                return;
            }
        }
        if !runtime
            .follow_inflight
            .lock()
            .await
            .insert(thread_id.to_string())
        {
            return;
        }
        let this = self.clone();
        let runtime = runtime.clone();
        let thread_id = thread_id.to_string();
        tokio::spawn(async move {
            let result = this.follow_thread(&runtime, &thread_id).await;
            runtime.follow_inflight.lock().await.remove(&thread_id);
            if let Err(error) = result {
                tracing::debug!(%error.message, thread_id, "codex ipc follow failed");
            }
        });
    }

    /// Follow the thread through the desktop owner, if one is reachable.
    async fn attach_ipc_thread(
        self: &Arc<Self>,
        runtime: &Arc<RuntimeState>,
        thread_id: &str,
    ) -> Option<FollowedThread> {
        let existing = runtime.followed.lock().await.get(thread_id).cloned();
        if let Some(thread) = existing {
            if thread.status == "following" && thread.state.is_some() {
                return Some(thread);
            }
        }
        self.request_follow(runtime, thread_id).await;
        // Wait briefly for the owner's first snapshot; discovery of a thread
        // without an owner can take longer, in which case the caller keeps its
        // current view and the background follow completes later.
        for _ in 0..15 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let thread = runtime.followed.lock().await.get(thread_id).cloned()?;
            if thread.status == "following" && thread.state.is_some() {
                return Some(thread);
            }
            if thread.status == "no_owner" {
                return None;
            }
        }
        None
    }

    fn ipc_turn_request(
        &self,
        thread_id: &str,
        state: &Value,
        content: &str,
        client_message_id: &str,
        input_extra: Option<&Value>,
    ) -> Value {
        let settings = state
            .get("latestThreadSettings")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let permissions = state
            .get("currentPermissions")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let permission = |key: &str| {
            settings
                .get(key)
                .filter(|value| !value.is_null())
                .or_else(|| permissions.get(key).filter(|value| !value.is_null()))
                .cloned()
                .unwrap_or(Value::Null)
        };
        let collaboration = state
            .get("latestCollaborationMode")
            .cloned()
            .unwrap_or(Value::Null);
        json!({
            "threadId": thread_id,
            "turnTrigger": "composer",
            "responsesapiClientMetadata": {"source": "codex", "client_type": "extension"},
            "clientUserMessageId": client_message_id,
            "input": codex_input(content, input_extra),
            "cwd": state.get("cwd").cloned().unwrap_or(Value::Null),
            "model": Value::Null,
            "effort": Value::Null,
            "multiAgentMode": "explicitRequestOnly",
            "serviceTier": Value::Null,
            "collaborationMode": collaboration,
            "approvalPolicy": permission("approvalPolicy"),
            "approvalsReviewer": permission("approvalsReviewer"),
            "sandboxPolicy": permission("sandboxPolicy"),
            "permissions": Value::Null,
            "runtimeWorkspaceRoots": Value::Null,
            "summary": "none",
            "personality": Value::Null,
            "outputSchema": Value::Null,
            "attachments": [],
            "commentAttachments": [],
            "useAppServerPermissionDefault": true,
        })
    }

    async fn ipc_send(
        &self,
        runtime: &RuntimeState,
        thread: &FollowedThread,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, RuntimeFailure> {
        let Some(ipc) = self.ipc(runtime).await else {
            return Err(RuntimeFailure::new("codex_ipc_offline", "Codex IPC 未启动"));
        };
        let response = ipc
            .request(method, params, thread.owner.clone(), timeout)
            .await?;
        if !response.ok {
            let error = response.error.unwrap_or_else(|| "error".to_string());
            if error == "no-client-found" {
                let mut followed = runtime.followed.lock().await;
                if let Some(entry) = followed.get_mut(&thread.thread_id) {
                    entry.status = "owner_lost".to_string();
                    entry.owner = None;
                }
            }
            return Err(RuntimeFailure::new(
                format!("codex_ipc_{}", error.replace(['-', ' '], "_")),
                format!("Codex 桌面端拒绝了请求：{error}"),
            ));
        }
        Ok(response.result)
    }

    async fn ipc_followed_record(
        &self,
        runtime: &RuntimeState,
        session_id: &str,
        external: &str,
    ) -> Option<(String, CodexSession, FollowedThread)> {
        let (record_id, record) = self
            .session_record(runtime, session_id, Some(external))
            .await?;
        let thread = runtime
            .followed
            .lock()
            .await
            .get(&record.external_session_id)
            .cloned()?;
        if thread.status != "following" || thread.state.is_none() {
            return None;
        }
        Some((record_id, record, thread))
    }

    /// Follow a foreign thread so it becomes operable, if an owner answers.
    async fn ensure_ipc_followed(
        self: &Arc<Self>,
        runtime: &Arc<RuntimeState>,
        record: &CodexSession,
    ) -> Option<FollowedThread> {
        let thread = self
            .attach_ipc_thread(runtime, &record.external_session_id)
            .await?;
        if let Some(state) = &thread.state {
            let session_id = if record.session_id.is_empty() {
                session_id_for(&runtime.namespace, &thread.thread_id)
            } else {
                record.session_id.clone()
            };
            let status = ipc_runtime_status(state, !ipc_pending_requests(state).is_empty());
            let active_turn = ipc_active_turn_id(state);
            let mut sessions = runtime.sessions.lock().await;
            if let Some(entry) = sessions.get_mut(&session_id) {
                entry.writable = true;
                entry.foreign_writer = false;
                entry.read_only_reason = None;
                entry.status = status.to_string();
                entry.active_turn_id = active_turn;
            }
        }
        Some(thread)
    }
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn codex_writer_lock_held(path: &Path) -> bool {
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
    else {
        return false;
    };
    file.try_lock().is_err()
}

impl CodexRuntime {
    async fn interaction_respond_ipc(
        &self,
        runtime: &Arc<RuntimeState>,
        entry: &CodexNotice,
        notice_id: &str,
        session_id: &str,
        action_id: &str,
        input_data: &Value,
    ) -> Result<Value, RuntimeFailure> {
        let runtime_id = self.runtime_id().await;
        let Some((_, _, thread)) = self
            .ipc_followed_record(runtime, session_id, &entry.thread_id)
            .await
        else {
            return Ok(json!({
                "ok": false,
                "code": "codex_ipc_owner_unavailable",
                "message": "Codex 桌面端已不再持有这个会话，请重新打开会话后再试。",
                "sessionId": session_id,
                "runtime": RUNTIME_CODEX,
                "runtimeId": runtime_id,
            }));
        };
        let request_id = entry.request_id.clone().unwrap_or(Value::Null);
        let (method, params, response_for_log) = match entry.method.as_str() {
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                let decision = match action_id {
                    "approve" | "approved" => "accept",
                    "approve_for_session" | "approved_for_session" => "acceptForSession",
                    "cancel" | "cancelled" => "cancel",
                    _ => "decline",
                };
                (
                    "thread-follower-command-approval-decision".to_string(),
                    json!({
                        "conversationId": entry.thread_id,
                        "requestId": request_id,
                        "decision": decision,
                    }),
                    json!({"decision": decision}),
                )
            }
            "item/permissions/requestApproval" => {
                let permissions = entry.permissions.clone().unwrap_or_else(|| json!({}));
                let response = if action_id == "approve_for_session" {
                    json!({"scope": "session", "permissions": permissions})
                } else if action_id == "approve" {
                    json!({"scope": "turn", "permissions": permissions})
                } else {
                    json!({"scope": "turn", "permissions": {}})
                };
                (
                    "thread-follower-permissions-request-approval-response".to_string(),
                    json!({
                        "conversationId": entry.thread_id,
                        "requestId": request_id,
                        "response": response,
                    }),
                    response,
                )
            }
            "item/tool/requestUserInput" => {
                let response =
                    if matches!(action_id, "cancel" | "cancelled" | "reject" | "declined") {
                        json!({"answers": {}})
                    } else {
                        let Some(input_params) = entry.input_params.as_ref() else {
                            return Ok(json!({
                                "ok": false,
                                "code": "invalid_request",
                                "message": "缺少请求参数，无法提交答案。",
                                "sessionId": session_id,
                                "runtime": RUNTIME_CODEX,
                                "runtimeId": runtime_id,
                            }));
                        };
                        input_response(input_params, &entry.option_labels, input_data)
                    };
                (
                    "thread-follower-submit-user-input".to_string(),
                    json!({
                        "conversationId": entry.thread_id,
                        "requestId": request_id,
                        "response": response,
                    }),
                    response,
                )
            }
            other => {
                return Err(RuntimeFailure::new(
                    "unsupported_method",
                    format!("Codex IPC 不支持响应 {other}"),
                ))
            }
        };
        let sent = self
            .ipc_send(runtime, &thread, &method, params, Duration::from_secs(30))
            .await;
        if let Err(error) = sent {
            return Ok(json!({
                "ok": false,
                "code": error.code,
                "message": error.message,
                "sessionId": session_id,
                "runtime": RUNTIME_CODEX,
                "runtimeId": runtime_id,
            }));
        }
        runtime.notices.lock().await.remove(notice_id);
        let status = if entry.kind == "input_request" && action_id.starts_with("cancel") {
            "cancelled"
        } else {
            "resolved"
        };
        let mut updated = entry.notice.clone();
        if let Some(map) = updated.as_object_mut() {
            map.insert("status".into(), json!(status));
            map.insert("responseRequired".into(), json!(false));
            map.insert("blocking".into(), Value::Null);
            map.insert("actions".into(), json!([]));
            if let Some(context) = map.get_mut("context").and_then(Value::as_object_mut) {
                if entry.kind == "input_request" {
                    context.insert("inputStatus".into(), json!(status));
                } else {
                    context.insert("approvalStatus".into(), json!(status));
                }
                context.insert("decision".into(), json!(action_id));
            }
        }
        self.notify("notice.upsert", updated).await;
        Ok(json!({
            "ok": true,
            "result": {
                "resolved": true,
                "noticeId": notice_id,
                "sessionId": session_id,
                "decision": action_id,
                "response": response_for_log,
                "transport": "ipc",
            },
            "runtime": RUNTIME_CODEX,
            "runtimeId": runtime_id,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_usage_snapshot_accepts_camel_and_snake_shapes() {
        let camel = json!({
            "tokenUsage": {
                "last": {"totalTokens": 45200, "inputTokens": 40000, "cachedInputTokens": 5000, "outputTokens": 200},
                "total": {"totalTokens": 120000},
                "modelContextWindow": 200000
            }
        });
        let snapshot = codex_token_usage_snapshot(&camel).unwrap();
        assert_eq!(snapshot.context_tokens, 45200);
        assert_eq!(snapshot.context_window, Some(200000));
        assert_eq!(snapshot.input_tokens, 40000);
        assert_eq!(snapshot.output_tokens, 200);
        let snake = json!({
            "token_usage": {
                "last": {"total_tokens": 1200, "input_tokens": 1000},
                "model_context_window": 128000
            }
        });
        let snapshot = codex_token_usage_snapshot(&snake).unwrap();
        assert_eq!(snapshot.context_tokens, 1200);
        assert_eq!(snapshot.context_window, Some(128000));
        assert!(
            codex_token_usage_snapshot(&json!({"tokenUsage": {"last": {"totalTokens": 0}}}))
                .is_none()
        );
    }

    #[test]
    fn plan_document_text_parses_checkboxes_and_plain_lines() {
        let steps =
            plan_steps_from_text("- [x] Read code\n- [ ] Write fix\n* [X] Ship\n- plain step\n\n");
        let statuses: Vec<&str> = steps.iter().map(|step| step.status.as_str()).collect();
        assert_eq!(
            statuses,
            vec!["completed", "pending", "completed", "pending"]
        );
        assert_eq!(steps[0].title, "Read code");
        assert_eq!(steps[3].title, "plain step");
        assert!(plan_steps_from_text("").is_empty());
    }

    #[test]
    fn session_ids_match_legacy_codex_namespace() {
        let namespace = "conn_-hxrAnWXxP_t9w:codex:rti_8nf1Emp3q-H6XQU8:0e23ff8851cbfee111eb6972";
        assert_eq!(
            session_id_for(namespace, "01a1f42d-a23a-7541-bc25-c8bd993c96f2"),
            "sess_codex_bd7a9b270c977acef5cfb285"
        );
    }

    #[test]
    fn model_selection_ids_are_stable() {
        let (base, effort) = model_selection_ids("gpt-6.3-astra", Some("high"));
        assert!(base.starts_with("sel_model_"));
        assert_eq!(base.len(), "sel_model_".len() + 24);
        assert!(effort.unwrap().starts_with("sel_model_"));
        assert_ne!(
            base,
            model_selection_ids("gpt-6.3-astra", Some("medium"))
                .1
                .unwrap()
        );
    }

    #[test]
    fn permission_selection_ids_are_stable() {
        let first = permission_selection_id(&permission_modes()[0]).unwrap();
        assert!(first.starts_with("sel_permission_"));
        assert_eq!(first.len(), "sel_permission_".len() + 24);
    }

    #[test]
    fn permission_protocol_settings_use_named_profiles() {
        let modes = permission_modes();
        for (index, mode) in modes.iter().enumerate() {
            let selection = permission_selection_id(mode).unwrap();
            let settings = permission_protocol_settings(&selection).unwrap();
            assert!(settings.get("sandboxPolicy").is_none());
            assert!(settings.get("approvalPolicy").is_some());
            assert!(settings["permissions"].as_str().unwrap().starts_with(':'));
            let expected = match index {
                2 => ":danger-full-access",
                _ => ":workspace",
            };
            assert_eq!(settings["permissions"], json!(expected));
        }
        assert!(permission_protocol_settings("sel_permission_unknown").is_none());
    }

    #[test]
    fn ack_deadline_and_timeout_errors_become_outcome_unknown() {
        let past = tokio::time::Instant::now() - Duration::from_millis(5);
        assert_eq!(
            CodexRuntime::remaining_ack(past).unwrap_err().code,
            "outcome_unknown"
        );
        let timeout = CodexRuntime::timeout_is_unknown(RuntimeFailure::new(
            "codex_timeout",
            "thread/resume timed out",
        ));
        assert_eq!(timeout.code, "outcome_unknown");
        let ipc = CodexRuntime::timeout_is_unknown(RuntimeFailure::new(
            "codex_ipc_timeout",
            "ipc timed out",
        ));
        assert_eq!(ipc.code, "outcome_unknown");
        let unchanged =
            CodexRuntime::timeout_is_unknown(RuntimeFailure::new("codex_session_busy", "busy"));
        assert_eq!(unchanged.code, "codex_session_busy");
    }
}
