//! Session display contract shared by Connector, Server, Android and Desktop
//! (design doc `docs/design/adapters-and-orchestration.md` §2.5, P4).
//!
//! Every runtime (Claude, Codex, Antigravity) maps its native events into the
//! same small set of timeline item shapes and notice shapes declared here so
//! clients never branch on provider names. The string constants below are the
//! single source of truth; producers and consumers reference them instead of
//! repeating literals.
//!
//! # Timeline items
//!
//! `type` is one of [`ITEM_TYPE_MESSAGE`], [`ITEM_TYPE_TOOL`],
//! [`ITEM_TYPE_ARTIFACT`], [`ITEM_TYPE_SYSTEM`] or [`ITEM_TYPE_MARKER`].
//! `content.kind` selects the renderer:
//!
//! | `content.kind`            | `type`    | fields |
//! |---------------------------|-----------|--------|
//! | `markdown`                | `message` | `text`, `format` |
//! | `thinking` / `reasoning`  | `message` / `system` | `text` (or `summaries[]`), `collapsed = true` |
//! | `tool` / `command` / `file_change` / `web_search` / `mcp` / `agent_call` | `tool` / `artifact` | see [`ToolContent`] |
//! | `plan`                    | `system`  | `planId`, `steps[{id,title,status}]` — see [`PlanContent`] |
//! | `compact`                 | `system` / `marker` | `state` (`started`/`completed`/`failed`) |
//!
//! Tool items share one content envelope ([`tool_content`]): `name`, `tool`,
//! `toolKind` (provider category such as ACP `kind`), `category` (normalized
//! renderer kind: `tool` / `command` / `file_change` / `web_search` / `mcp` /
//! `agent_call`), `status`, `input`, optional `target`, `command`, `output`,
//! `error`, `exitCode`, `diff`, `changes`, `callId`, `provider`.
//!
//! Plan items are a single item per session (id derived from
//! `(externalSessionId, "plan", planId)`) that is updated in place on every
//! plan event; `planId` is stable for the session (`plan` by default), the
//! steps carry `pending` / `in_progress` / `completed` (normalized to
//! `pending` / `in_progress` / `completed` via [`normalize_plan_status`]).
//!
//! # Notices
//!
//! One primary discriminator: top-level `kind` (a [`NoticeKind`] string).
//! Legacy persisted rows may only carry `context.kind` or
//! `metadata.kind`; clients read `kind` first and fall back to
//! `context.kind` / `metadata.kind` for historical data only. New Connector
//! output MUST set top-level `kind` (the Connector `DriverHost` stamps it).
//! `context.kind` repeats the notice category for notifications (`usage_limit`,
//! `compact`, `auth_error`, `retry`, `question`, `form`) and carries the tool
//! category for approvals; `interactionType` stays `approval` /
//! `input_request` for interactions.
//!
//! - `approval`: `kind = "approval"`, `interactionType = "approval"`; `context`
//!   carries `approvalSource{requestId,method,toolName,toolUseId}`, `command`,
//!   `args`, `cwd`, `reason`, `diffSummary`, `diff`, `changes`,
//!   `securityWarning`, `toolInput`, `permissions`, and `context.kind` = the
//!   tool category (`command`/`file_change`/`permissions`/`tool`, or the ACP
//!   tool kind for Antigravity) — NOT the notice category.
//! - `question` / `form`: `interactionType = "input_request"` with an
//!   `inputRequest` v1 `uiSchema` (`component:"inputRequest"`,
//!   `version:1`, `questions[{id,prompt,header,multiple,allowCustom,required,options}]`).
//!   Answers are submitted as `{answers:{<questionId>:{optionIds:[...],customText?}}}`.
//! - `usage_limit` (emitted as [`NoticeKind::Quota`]): `type = "notification"`,
//!   `context.kind = "usage_limit"`, `context.resetsAt` = ISO-8601 UTC
//!   millisecond timestamp, `context.message`.
//! - `compact`: `type = "notification"`, `kind = "compact"`,
//!   `context.kind = "compact"`, `context.state` (`started`/`completed`/`failed`),
//!   `context.tokensBefore?`. Status stays `open`; the same `noticeId`
//!   (`notice_compact_<runtime>_<hash>`) is re-upserted as the state moves to
//!   `completed`/`failed`, so start and finish collapse into one card.
//! - `auth_error`: `type = "notification"`, `context.kind = "auth_error"`,
//!   `context.code` (`auth_required`), `context.message`.
//! - `retry`: `type = "notification"`, `context.kind = "retry"`,
//!   `context.attempt`, `context.maxRetries`, `context.error`.
//!
//! Non-interactive notices carry `actions: []`, `responseRequired: false` and
//! `interactionType: null`.
//!
//! # Usage snapshot & realtime
//!
//! [`UsageSnapshot`] is the normalized live context usage; the Server stores
//! it and broadcasts [`USAGE_EVENT_TYPE`] on the session realtime channel
//! (`runtime.usage.updated`, payload `{usage, sessionId, model?, updatedAt}`).
//! `GET /api/v2/sessions/{id}/runtime/usage` returns
//! `{sessionId, usage: <snapshot>|null, serverTime}`.

use crate::canonical::sha256_hex;
use serde_json::{json, Map, Value};

// --- timeline item types ---------------------------------------------------

pub const ITEM_TYPE_MESSAGE: &str = "message";
pub const ITEM_TYPE_TOOL: &str = "tool";
pub const ITEM_TYPE_ARTIFACT: &str = "artifact";
pub const ITEM_TYPE_SYSTEM: &str = "system";
pub const ITEM_TYPE_MARKER: &str = "marker";

// --- content.kind values ---------------------------------------------------

pub const CONTENT_KIND_MARKDOWN: &str = "markdown";
pub const CONTENT_KIND_THINKING: &str = "thinking";
pub const CONTENT_KIND_REASONING: &str = "reasoning";
pub const CONTENT_KIND_TOOL: &str = "tool";
pub const CONTENT_KIND_COMMAND: &str = "command";
pub const CONTENT_KIND_FILE_CHANGE: &str = "file_change";
pub const CONTENT_KIND_WEB_SEARCH: &str = "web_search";
pub const CONTENT_KIND_MCP: &str = "mcp";
pub const CONTENT_KIND_AGENT_CALL: &str = "agent_call";
pub const CONTENT_KIND_PLAN: &str = "plan";
pub const CONTENT_KIND_COMPACT: &str = "compact";
pub const CONTENT_KIND_ERROR: &str = "error";
pub const CONTENT_KIND_SYSTEM: &str = "system";

/// Normalized tool categories (the renderer branch on the client). A provider
/// category that has no dedicated renderer (e.g. ACP `execute`, `read`) maps
/// to [`CONTENT_KIND_TOOL`] here while the raw provider category stays in
/// `content.toolKind`.
pub const TOOL_CATEGORIES: &[&str] = &[
    CONTENT_KIND_TOOL,
    CONTENT_KIND_COMMAND,
    CONTENT_KIND_FILE_CHANGE,
    CONTENT_KIND_WEB_SEARCH,
    CONTENT_KIND_MCP,
    CONTENT_KIND_AGENT_CALL,
];

// --- plan ------------------------------------------------------------------

/// Default plan identity inside one session (Claude `TodoWrite` / Codex plan /
/// Agy plan all replace the same task list).
pub const DEFAULT_PLAN_ID: &str = "plan";
pub const PLAN_STATUS_PENDING: &str = "pending";
pub const PLAN_STATUS_IN_PROGRESS: &str = "in_progress";
pub const PLAN_STATUS_COMPLETED: &str = "completed";

/// Normalize provider step statuses to `pending` / `in_progress` / `completed`.
pub fn normalize_plan_status(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "completed" | "complete" | "done" | "finished" => PLAN_STATUS_COMPLETED,
        "in_progress" | "inprogress" | "in-progress" | "running" | "active" | "inProgress" => {
            PLAN_STATUS_IN_PROGRESS
        }
        _ => PLAN_STATUS_PENDING,
    }
}

/// One plan step on the wire: `{id, title, status}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanStep {
    pub id: String,
    pub title: String,
    pub status: String,
}

impl PlanStep {
    pub fn new(id: impl Into<String>, title: impl Into<String>, status: &str) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            status: normalize_plan_status(status).to_string(),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({"id": self.id, "title": self.title, "status": self.status})
    }
}

/// `content` of a plan timeline item:
/// `{"kind":"plan","planId":"plan","steps":[{id,title,status}]}`.
pub fn plan_content(plan_id: &str, steps: &[PlanStep]) -> Value {
    json!({
        "kind": CONTENT_KIND_PLAN,
        "planId": if plan_id.is_empty() { DEFAULT_PLAN_ID } else { plan_id },
        "steps": steps.iter().map(PlanStep::to_json).collect::<Vec<_>>(),
    })
}

/// Stable per-session plan item id shared by live events and history replay:
/// `plan_<32 hex>` of `(externalSessionId, "plan", planId)`. Updating the same
/// plan keeps the same id so clients update the card in place.
pub fn plan_item_id(external_session_id: &str, plan_id: &str) -> String {
    let plan_id = if plan_id.is_empty() {
        DEFAULT_PLAN_ID
    } else {
        plan_id
    };
    let digest = sha256_hex(format!("{external_session_id}\0plan\0{plan_id}").as_bytes());
    format!("plan_{}", &digest[..32])
}

/// Parse `content.steps` from a plan item (tolerant of string statuses).
pub fn parse_plan_steps(content: &Value) -> Vec<PlanStep> {
    content
        .get("steps")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .enumerate()
                .filter_map(|(index, step)| {
                    let title = step
                        .get("title")
                        .or_else(|| step.get("content"))
                        .or_else(|| step.get("step"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|value| !value.is_empty())?
                        .to_string();
                    let id = step
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("step-{}", index + 1));
                    let status = step
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or(PLAN_STATUS_PENDING);
                    Some(PlanStep::new(id, title, status))
                })
                .collect()
        })
        .unwrap_or_default()
}

// --- tool content ----------------------------------------------------------

/// Normalize a provider tool category (`proto::tool_kind` for Claude, ACP
/// `tool_call.kind` for Antigravity, Codex raw item type) to the renderer
/// category in [`TOOL_CATEGORIES`].
pub fn normalize_tool_category(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "command" | "execute" | "shell" | "bash" | "terminal" | "commandexecution" => {
            CONTENT_KIND_COMMAND
        }
        "file_change" | "edit" | "write" | "delete" | "move" | "rename" | "filechange"
        | "apply_patch" => CONTENT_KIND_FILE_CHANGE,
        "web_search" | "websearch" | "search" | "fetch" | "webfetch" => CONTENT_KIND_WEB_SEARCH,
        "mcp" | "mcptoolcall" | "dynamictoolcall" | "function_call" => CONTENT_KIND_MCP,
        "agent_call" | "task" | "agent" | "collabagenttoolcall" | "subagent" => {
            CONTENT_KIND_AGENT_CALL
        }
        "read" | "grep" | "glob" | "ls" | "think" | "other" | "tool" | "tool_call"
        | "tool_call_update" => CONTENT_KIND_TOOL,
        _ => CONTENT_KIND_TOOL,
    }
}

/// Build the normalized tool item `content` envelope shared by all runtimes.
///
/// `name` is the human tool name, `provider_kind` the provider's own category
/// (`toolKind`), `category` overrides the normalized category when the caller
/// already knows it (otherwise derived from `provider_kind`).
#[allow(clippy::too_many_arguments)]
pub fn tool_content(
    name: &str,
    provider_kind: &str,
    category: Option<&str>,
    status: &str,
    input: &Value,
    output: Option<&str>,
    error: Option<&str>,
    exit_code: Option<i32>,
    target: Option<&str>,
    provider: &str,
) -> Value {
    let normalized = category
        .map(normalize_tool_category)
        .unwrap_or_else(|| normalize_tool_category(provider_kind));
    let mut content = Map::new();
    content.insert("kind".into(), json!(normalized));
    content.insert("category".into(), json!(normalized));
    content.insert("toolKind".into(), json!(provider_kind));
    content.insert("tool".into(), json!(name));
    content.insert("name".into(), json!(name));
    content.insert("status".into(), json!(status));
    content.insert("input".into(), json!(input));
    content.insert("provider".into(), json!(provider));
    let target = target
        .map(str::to_string)
        .or_else(|| tool_target_from_input(input));
    if let Some(target) = target.filter(|value| !value.is_empty()) {
        content.insert("target".into(), json!(target));
    }
    if normalized == CONTENT_KIND_COMMAND {
        if let Some(command) = command_from_input(input) {
            content.insert("command".into(), json!(command));
        }
    }
    if normalized == CONTENT_KIND_MCP {
        if let Some(name) = input.get("tool").and_then(Value::as_str) {
            content.insert("tool".into(), json!(name));
        }
        if let Some(server) = input.get("server").and_then(Value::as_str) {
            content.insert("server".into(), json!(server));
        }
    }
    if normalized == CONTENT_KIND_FILE_CHANGE {
        let changes = derive_file_changes(name, input);
        if !changes.is_empty() {
            content.insert("changes".into(), Value::Array(changes));
            if content.get("target").is_none() {
                if let Some(path) = content
                    .get("changes")
                    .and_then(Value::as_array)
                    .and_then(|items| items.first())
                    .and_then(|change| change.get("path"))
                    .and_then(Value::as_str)
                {
                    content.insert("target".into(), json!(path));
                }
            }
        }
    }
    if let Some(output) = output {
        content.insert("output".into(), json!(output));
    }
    if let Some(error) = error {
        content.insert("error".into(), json!(error));
    }
    if let Some(code) = exit_code {
        content.insert("exitCode".into(), json!(code));
    }
    Value::Object(content)
}

/// Infer the `target` summary from common tool input shapes.
pub fn tool_target_from_input(input: &Value) -> Option<String> {
    for key in [
        "command",
        "cmd",
        "file_path",
        "filePath",
        "path",
        "pattern",
        "query",
        "url",
        "description",
        "prompt",
    ] {
        let raw = match input.get(key) {
            Some(Value::String(text)) => Some(text.clone()),
            Some(Value::Array(items)) if matches!(key, "command" | "cmd") => {
                let parts: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
                (!parts.is_empty()).then(|| parts.join(" "))
            }
            _ => None,
        };
        if let Some(value) = raw {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(
                    trimmed
                        .lines()
                        .next()
                        .unwrap_or(trimmed)
                        .chars()
                        .take(160)
                        .collect(),
                );
            }
        }
    }
    None
}

/// Command text from a tool input (`command` / `cmd`, string or argv array).
pub fn command_from_input(input: &Value) -> Option<String> {
    for key in [
        "command",
        "cmd",
        "CommandLine",
        "command_line",
        "commandLine",
    ] {
        match input.get(key) {
            Some(Value::String(text)) if !text.trim().is_empty() => return Some(text.clone()),
            Some(Value::Array(items)) => {
                let parts: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
                if !parts.is_empty() {
                    return Some(parts.join(" "));
                }
            }
            _ => {}
        }
    }
    None
}

fn unified_file_diff(path: &str, old_text: Option<&str>, new_text: &str) -> String {
    let mut diff = format!("--- a/{path}\n+++ b/{path}\n@@\n");
    if let Some(old) = old_text {
        for line in old.lines() {
            diff.push('-');
            diff.push_str(line);
            diff.push('\n');
        }
    }
    for line in new_text.lines() {
        diff.push('+');
        diff.push_str(line);
        diff.push('\n');
    }
    diff
}

/// Derive `changes[{action, path, diff}]` for file-change tools from the
/// provider input shapes: Claude `Edit`/`Write`/`MultiEdit` (`file_path`,
/// `old_string`, `new_string`, `content`, `edits[]`), Agy `edit` (`file_path`,
/// `edits[]`/`old_string`/`new_string`), Codex `apply_patch` (`patch`).
pub fn derive_file_changes(name: &str, input: &Value) -> Vec<Value> {
    let path = ["file_path", "filePath", "path", "target_file", "TargetFile"]
        .iter()
        .find_map(|key| input.get(*key).and_then(Value::as_str))
        .unwrap_or("");
    let mut changes = Vec::new();
    let edits = input
        .get("edits")
        .or_else(|| input.get("Edits"))
        .and_then(Value::as_array);
    if let Some(edits) = edits {
        for edit in edits {
            let old = edit
                .get("old_string")
                .or_else(|| edit.get("oldString"))
                .or_else(|| edit.get("TargetContent"))
                .and_then(Value::as_str);
            let new = edit
                .get("new_string")
                .or_else(|| edit.get("newString"))
                .or_else(|| edit.get("ReplacementContent"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let edit_path = edit
                .get("file_path")
                .or_else(|| edit.get("path"))
                .and_then(Value::as_str)
                .unwrap_or(path);
            changes.push(json!({
                "action": if old.is_none() { "add" } else { "modify" },
                "path": edit_path,
                "diff": unified_file_diff(edit_path, old, new),
            }));
        }
        if !changes.is_empty() {
            return changes;
        }
    }
    if let Some(new) = input
        .get("new_string")
        .or_else(|| input.get("newString"))
        .and_then(Value::as_str)
    {
        let old = input
            .get("old_string")
            .or_else(|| input.get("oldString"))
            .and_then(Value::as_str);
        changes.push(json!({
            "action": if old.is_none() { "add" } else { "modify" },
            "path": path,
            "diff": unified_file_diff(path, old, new),
        }));
        return changes;
    }
    if let Some(content) = input.get("content").and_then(Value::as_str) {
        changes.push(json!({
            "action": if name.eq_ignore_ascii_case("write") { "add" } else { "modify" },
            "path": path,
            "diff": unified_file_diff(path, None, content),
        }));
        return changes;
    }
    if let Some(patch) = input
        .get("patch")
        .or_else(|| input.get("diff"))
        .and_then(Value::as_str)
    {
        changes.push(json!({
            "action": "modify",
            "path": path,
            "diff": patch,
        }));
    }
    changes
}

// --- notices ---------------------------------------------------------------

/// Primary notice discriminator (`notice.kind`, also `context.kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Approval,
    Question,
    Form,
    /// Quota / usage-limit card (`context.kind = "usage_limit"`).
    Quota,
    AuthError,
    Retry,
    Compact,
    /// Non-interactive informational notice (e.g. `frame_too_large`).
    Notice,
}

impl NoticeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approval => "approval",
            Self::Question => "question",
            Self::Form => "form",
            Self::Quota => "usage_limit",
            Self::AuthError => "auth_error",
            Self::Retry => "retry",
            Self::Compact => "compact",
            Self::Notice => "notice",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "approval" => Some(Self::Approval),
            "question" => Some(Self::Question),
            "form" => Some(Self::Form),
            "quota" | "usage_limit" => Some(Self::Quota),
            "auth_error" => Some(Self::AuthError),
            "retry" => Some(Self::Retry),
            "compact" => Some(Self::Compact),
            "notice" | "frame_too_large" => Some(Self::Notice),
            _ => None,
        }
    }
}

/// `context.kind` value written for a [`NoticeKind::Quota`] card.
pub const CONTEXT_KIND_USAGE_LIMIT: &str = "usage_limit";

/// Stamp the primary `kind` on a notice payload without overwriting an
/// explicit non-empty value.
pub fn stamp_notice_kind(notice: &mut Value, kind: NoticeKind) {
    let Some(map) = notice.as_object_mut() else {
        return;
    };
    let existing = map
        .get("kind")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    map.insert(
        "kind".into(),
        json!(existing.unwrap_or_else(|| kind.as_str().to_string())),
    );
    if kind == NoticeKind::Quota {
        let context = map.entry("context").or_insert_with(|| json!({}));
        if let Some(context) = context.as_object_mut() {
            context
                .entry("kind")
                .or_insert_with(|| json!(CONTEXT_KIND_USAGE_LIMIT));
        }
    }
}

/// Read the primary notice kind, accepting historical `context.kind` /
/// `metadata.kind` only as a fallback.
pub fn notice_kind(notice: &Value) -> Option<String> {
    let direct = notice
        .get("kind")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty());
    if let Some(value) = direct {
        return Some(value.to_string());
    }
    notice
        .pointer("/context/kind")
        .and_then(Value::as_str)
        .or_else(|| notice.pointer("/metadata/kind").and_then(Value::as_str))
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

// --- usage snapshot --------------------------------------------------------

/// Live context usage snapshot, wire shape shared by `session.usage.updated`,
/// the Server `runtime/usage` endpoint and the realtime event payload.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsageSnapshot {
    pub input_tokens: u64,
    pub cache_creation_input_tokens: u64,
    pub cache_read_input_tokens: u64,
    pub output_tokens: u64,
    /// Tokens occupying the context window (input + cache read + cache creation).
    pub context_tokens: u64,
    /// Context window size when the provider reports it; `null` otherwise.
    pub context_window: Option<u64>,
    pub model: Option<String>,
}

impl UsageSnapshot {
    pub fn total(&self) -> u64 {
        self.input_tokens
            + self.cache_creation_input_tokens
            + self.cache_read_input_tokens
            + self.output_tokens
    }

    /// Build a snapshot from a provider usage object (Claude / Codex / Agy
    /// token keys). Returns `None` when every counter is zero/absent.
    pub fn from_provider_usage(usage: &Value, model: Option<&str>) -> Option<Self> {
        let positive = |key: &str| -> Option<u64> {
            usage
                .get(key)
                .and_then(Value::as_u64)
                .filter(|value| *value > 0)
        };
        let input = positive("input_tokens");
        let cache_creation = positive("cache_creation_input_tokens");
        let cache_read = positive("cache_read_input_tokens");
        let output = positive("output_tokens");
        if input.is_none() && cache_creation.is_none() && cache_read.is_none() && output.is_none() {
            return None;
        }
        let input = input.unwrap_or(0);
        let cache_creation = cache_creation.unwrap_or(0);
        let cache_read = cache_read.unwrap_or(0);
        Some(Self {
            input_tokens: input,
            cache_creation_input_tokens: cache_creation,
            cache_read_input_tokens: cache_read,
            output_tokens: output.unwrap_or(0),
            context_tokens: input + cache_creation + cache_read,
            context_window: None,
            model: model.map(str::to_string),
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "inputTokens": self.input_tokens,
            "cacheCreationInputTokens": self.cache_creation_input_tokens,
            "cacheReadInputTokens": self.cache_read_input_tokens,
            "outputTokens": self.output_tokens,
            "contextTokens": self.context_tokens,
            "contextWindow": self.context_window,
            "model": self.model,
        })
    }
}

/// Realtime event type for usage changes on the session channel.
pub const USAGE_EVENT_TYPE: &str = "runtime.usage.updated";

/// Build the `runtime.usage.updated` payload.
pub fn usage_event_payload(session_id: &str, usage: &Value, updated_at: &str) -> Value {
    json!({
        "sessionId": session_id,
        "usage": usage,
        "updatedAt": updated_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_status_normalization() {
        assert_eq!(normalize_plan_status("completed"), "completed");
        assert_eq!(normalize_plan_status("inProgress"), "in_progress");
        assert_eq!(normalize_plan_status("in-progress"), "in_progress");
        assert_eq!(normalize_plan_status("pending"), "pending");
        assert_eq!(normalize_plan_status("weird"), "pending");
    }

    #[test]
    fn plan_content_round_trips() {
        let steps = vec![
            PlanStep::new("s1", "Read", "done"),
            PlanStep::new("s2", "Write", "in_progress"),
        ];
        let content = plan_content("plan", &steps);
        assert_eq!(content["kind"], "plan");
        assert_eq!(content["planId"], "plan");
        let parsed = parse_plan_steps(&content);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].status, "completed");
        assert_eq!(parsed[1].status, "in_progress");
    }

    #[test]
    fn tool_categories_normalize_provider_kinds() {
        assert_eq!(normalize_tool_category("execute"), "command");
        assert_eq!(normalize_tool_category("read"), "tool");
        assert_eq!(normalize_tool_category("edit"), "file_change");
        assert_eq!(normalize_tool_category("web_search"), "web_search");
        assert_eq!(normalize_tool_category("mcp__x"), "tool");
        assert_eq!(normalize_tool_category("mcp"), "mcp");
    }

    #[test]
    fn tool_content_carries_provider_and_category() {
        let content = tool_content(
            "run_command",
            "execute",
            None,
            "running",
            &json!({"command": "echo hi"}),
            None,
            None,
            None,
            Some("echo hi"),
            "antigravity-acp",
        );
        assert_eq!(content["kind"], "command");
        assert_eq!(content["category"], "command");
        assert_eq!(content["toolKind"], "execute");
        assert_eq!(content["name"], "run_command");
        assert_eq!(content["target"], "echo hi");
        assert_eq!(content["provider"], "antigravity-acp");
    }

    #[test]
    fn plan_item_id_is_stable_per_session_and_plan() {
        let first = plan_item_id("ext-1", "plan");
        assert_eq!(first, plan_item_id("ext-1", "plan"));
        assert_ne!(first, plan_item_id("ext-2", "plan"));
        assert_ne!(first, plan_item_id("ext-1", "plan-doc"));
        assert!(first.starts_with("plan_"));
    }

    #[test]
    fn file_change_tools_derive_changes_and_commands() {
        let edit = tool_content(
            "Edit",
            "file_change",
            None,
            "done",
            &json!({"file_path": "/tmp/a.rs", "old_string": "a", "new_string": "b"}),
            None,
            None,
            None,
            None,
            "claude",
        );
        assert_eq!(edit["kind"], "file_change");
        let changes = edit["changes"].as_array().unwrap();
        assert_eq!(changes[0]["path"], "/tmp/a.rs");
        assert!(changes[0]["diff"].as_str().unwrap().contains("-a"));
        let bash = tool_content(
            "run_command",
            "execute",
            None,
            "running",
            &json!({"command": "ls -la"}),
            None,
            None,
            None,
            None,
            "antigravity-acp",
        );
        assert_eq!(bash["kind"], "command");
        assert_eq!(bash["command"], "ls -la");
    }

    #[test]
    fn notice_kind_falls_back_for_historical_rows() {
        let modern = json!({"kind": "approval", "context": {"kind": "command"}});
        assert_eq!(notice_kind(&modern).as_deref(), Some("approval"));
        let legacy = json!({"context": {"kind": "usage_limit"}});
        assert_eq!(notice_kind(&legacy).as_deref(), Some("usage_limit"));
        let metadata = json!({"metadata": {"kind": "form"}});
        assert_eq!(notice_kind(&metadata).as_deref(), Some("form"));
    }

    #[test]
    fn stamp_notice_kind_keeps_existing_and_fills_quota_context() {
        let mut notice = json!({"context": {"kind": "usage_limit"}});
        stamp_notice_kind(&mut notice, NoticeKind::Quota);
        assert_eq!(notice["kind"], "usage_limit");
        assert_eq!(notice["context"]["kind"], "usage_limit");
        let mut explicit = json!({"kind": "question"});
        stamp_notice_kind(&mut explicit, NoticeKind::Question);
        assert_eq!(explicit["kind"], "question");
    }
}
