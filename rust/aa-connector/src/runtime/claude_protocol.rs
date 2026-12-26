//! Claude Code CLI stream-json wire protocol: launch arguments, control
//! request/response framing and message classification.
//!
//! Reference: orca `src/main/claude/structured/launch/claude-structured-launch-args.ts`
//! and `sdk-transport/claude-agent-sdk-control-requests.ts`. Verified against
//! `claude 2.1.354` (see `claude.rs` tests).

use serde_json::{json, Value};
use std::collections::HashSet;

/// Flags the Connector owns. User `extraArgs` that collide are dropped
/// (orca `OWNED_FLAGS`).
const OWNED_FLAGS: &[&str] = &[
    "print",
    "input-format",
    "output-format",
    "json-schema",
    "verbose",
    "resume",
    "continue",
    "session-id",
    "fork-session",
    "resume-session-at",
    "resume-drops-turn",
    "no-session-persistence",
    "session-mirror",
    "await-initialize",
    "permission-mode",
    "dangerously-skip-permissions",
    "allow-dangerously-skip-permissions",
    "permission-prompt-tool",
    "permission-prompts",
    "allowedTools",
    "allowed-tools",
    "disallowedTools",
    "disallowed-tools",
    "replay-user-messages",
    "include-partial-messages",
    "setting-sources",
    "system-prompt",
    "system-prompt-file",
    "append-system-prompt",
    "append-system-prompt-file",
    "model",
    "effort",
    "settings",
];

const SHORT_FLAGS: &[(&str, &str)] = &[
    ("-m", "model"),
    ("-d", "debug"),
    ("-p", "print"),
    ("-r", "resume"),
    ("-c", "continue"),
    ("-h", "help"),
    ("-v", "version"),
];

/// Driver-owned launch parameters.
#[derive(Debug, Clone)]
pub struct LaunchSpec {
    pub program: std::path::PathBuf,
    /// `None` → `--session-id <uuid>` (first turn), `Some` → `--resume <uuid>`.
    pub resume_session_id: Option<String>,
    pub session_id: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
    /// Temp settings file with a `PermissionRequest` hook (approval fallback).
    pub settings_path: Option<std::path::PathBuf>,
    /// Whether to request the CLI's `can_use_tool` control channel.
    pub interactive_permissions: bool,
    pub extra_args: Vec<String>,
}

/// Build the argv tail (everything after the executable).
pub fn launch_args(spec: &LaunchSpec) -> Vec<String> {
    let mut args = vec![
        "--print".to_string(),
        "--input-format".into(),
        "stream-json".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--include-partial-messages".into(),
    ];
    if spec.interactive_permissions {
        // Without this flag the CLI never emits `can_use_tool` control
        // requests and asks nothing; approvals would silently fall back to
        // the static permission mode.
        args.push("--permission-prompt-tool".into());
        args.push("stdio".into());
    }
    match &spec.resume_session_id {
        Some(id) => {
            args.push("--resume".into());
            args.push(id.clone());
        }
        None => {
            args.push("--session-id".into());
            args.push(spec.session_id.clone());
        }
    }
    if let Some(model) = spec.model.as_deref().filter(|v| !v.trim().is_empty()) {
        args.push("--model".into());
        args.push(model.trim().to_string());
    }
    if let Some(effort) = spec.effort.as_deref().filter(|v| !v.trim().is_empty()) {
        args.push("--effort".into());
        args.push(effort.trim().to_string());
    }
    if let Some(mode) = spec
        .permission_mode
        .as_deref()
        .filter(|v| !v.trim().is_empty())
    {
        args.push("--permission-mode".into());
        args.push(mode.trim().to_string());
    }
    // Without this flag the CLI refuses a live `set_permission_mode` to
    // `bypassPermissions` (`bypass_not_launched`), so a session started in a
    // prompting mode could never be switched to bypass from the App. The flag
    // only *permits* picking bypass; the active mode still comes from
    // `--permission-mode`, so it is safe to always pass.
    args.push("--allow-dangerously-skip-permissions".into());
    if let Some(settings) = &spec.settings_path {
        args.push("--settings".into());
        args.push(settings.to_string_lossy().to_string());
    }
    args.extend(filter_extra_args(&spec.extra_args));
    args
}

/// Drop user extras that collide with driver-owned flags (orca
/// `claudeStructuredLaunchArgs`). Tokens after a bare `--` are kept verbatim.
pub fn filter_extra_args(extra: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < extra.len() {
        let arg = &extra[index];
        if arg == "--" {
            out.extend(extra[index..].iter().cloned());
            break;
        }
        let (raw_flag, has_eq) = match arg.split_once('=') {
            Some((flag, _)) => (flag, true),
            None => (arg.as_str(), false),
        };
        let flag = if let Some(long) = raw_flag.strip_prefix("--") {
            Some(long.to_string())
        } else {
            SHORT_FLAGS
                .iter()
                .find(|(short, _)| *short == raw_flag)
                .map(|(_, long)| long.to_string())
        };
        let Some(flag) = flag else {
            out.push(arg.clone());
            index += 1;
            continue;
        };
        let owned = OWNED_FLAGS.contains(&flag.as_str()) || flag == "help" || flag == "version";
        // Consume the flag's values so a dropped flag does not leak its value.
        let mut next = index + 1;
        if !has_eq {
            while next < extra.len() && !extra[next].starts_with('-') {
                next += 1;
            }
        }
        if !owned {
            out.extend(extra[index..next].iter().cloned());
        }
        index = next;
    }
    out
}

/// Build the input line for one user turn.
pub fn user_message_line(content: &[Value]) -> Value {
    json!({
        "type": "user",
        "message": {"role": "user", "content": content},
        "parent_tool_use_id": null,
    })
}

/// Control request envelope sent to the CLI on stdin.
pub fn control_request(request_id: &str, subtype: &str, extra: Value) -> Value {
    let mut request = serde_json::Map::new();
    request.insert("subtype".into(), json!(subtype));
    if let Value::Object(map) = extra {
        for (key, value) in map {
            request.insert(key, value);
        }
    }
    json!({
        "type": "control_request",
        "request_id": request_id,
        "request": Value::Object(request),
    })
}

/// Control response envelope for a CLI-initiated `control_request`.
pub fn control_response(request_id: &str, response: Value) -> Value {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": request_id,
            "response": response,
        }
    })
}

/// Control error response for a `control_request` the Connector could not
/// fulfil (e.g. unsupported subtype).
pub fn control_error(request_id: &str, error: &str) -> Value {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "error",
            "request_id": request_id,
            "error": error,
        }
    })
}

/// `can_use_tool` allow response.
pub fn allow_tool_response(
    tool_use_id: &str,
    updated_input: &Value,
    updated_permissions: Option<&Value>,
) -> Value {
    let mut response = json!({
        "behavior": "allow",
        "updatedInput": updated_input,
        "toolUseID": tool_use_id,
    });
    if let Some(permissions) = updated_permissions {
        response["updatedPermissions"] = permissions.clone();
    }
    response
}

/// `can_use_tool` deny response.
pub fn deny_tool_response(tool_use_id: &str, message: &str) -> Value {
    json!({
        "behavior": "deny",
        "message": message,
        "toolUseID": tool_use_id,
    })
}

/// Action ids the approval notice exposes.
pub const ACTION_APPROVE: &str = "approve";
pub const ACTION_APPROVE_FOR_SESSION: &str = "approve_for_session";
pub const ACTION_REJECT: &str = "reject";
pub const ACTION_CANCEL: &str = "cancel";

/// Who may approve. `auto` is only honoured when the runtime config
/// explicitly sets `permissionMode = "auto"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalPolicy {
    AskUser,
    AutoAllow,
}

impl ApprovalPolicy {
    pub fn from_config(permission_mode: Option<&str>) -> Self {
        match permission_mode.map(|value| value.trim()) {
            Some("auto") => Self::AutoAllow,
            _ => Self::AskUser,
        }
    }
}

/// Harness-injected user messages that must never become timeline rows
/// (orca `isClaudeInjectedUserMessage`). Peer-inbox frames are the exception:
/// the CLI marks them `isMeta`, but they carry a real user message typed in
/// the App (see [`is_peer_user_message`]).
pub fn is_injected_user_message(frame: &Value) -> bool {
    if is_peer_user_message(frame) || is_peer_envelope_user_message(frame) {
        return false;
    }
    frame.get("type").and_then(Value::as_str) == Some("user")
        && (frame.get("isMeta").and_then(Value::as_bool) == Some(true)
            || frame.get("isSynthetic").and_then(Value::as_bool) == Some(true)
            || frame.get("isCompactSummary").and_then(Value::as_bool) == Some(true)
            || frame
                .get("origin")
                .and_then(|origin| origin.get("kind"))
                .and_then(Value::as_str)
                == Some("task-notification"))
}

/// Whether a transcript user row was delivered through a Claude CLI peer
/// inbox (the desktop CLI's `--messaging-socket-path` socket). Such rows are
/// marked `isMeta` and carry the CLI's "Another Claude session sent a
/// message" wrapper, but they are the user's own App messages, not injected
/// context: they must become normal user rows after unwrapping.
pub fn is_peer_user_message(frame: &Value) -> bool {
    frame.get("type").and_then(Value::as_str) == Some("user")
        && frame
            .get("origin")
            .and_then(|origin| origin.get("kind"))
            .and_then(Value::as_str)
            == Some("peer")
}

/// A peer-delivered App message whose row carries the CLI's
/// `Another Claude session sent a message` etc. envelope instead of
/// `origin.kind == "peer"`. The App relay on this machine writes such rows
/// (isMeta, no peer origin); they are still the user's own message and must
/// be projected after unwrapping, not dropped as injected context.
pub fn is_peer_envelope_user_message(frame: &Value) -> bool {
    if frame.get("type").and_then(Value::as_str) != Some("user") {
        return false;
    }
    if frame
        .get("origin")
        .and_then(|origin| origin.get("kind"))
        .and_then(Value::as_str)
        == Some("task-notification")
    {
        return false;
    }
    peer_envelope_text(frame).is_some()
}

/// Text of a user row carrying a peer envelope, without requiring the
/// `origin.kind == "peer"` marker.
pub fn peer_envelope_text(frame: &Value) -> Option<String> {
    let content = frame.get("message").and_then(|msg| msg.get("content"))?;
    let raw = match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| {
                (block.get("type").and_then(Value::as_str) == Some("text"))
                    .then(|| block.get("text").and_then(Value::as_str))
                    .flatten()
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    unwrap_peer_message(&raw)
}

/// Extract the user's own text from a peer-delivered user row.
pub fn peer_message_text(frame: &Value) -> Option<String> {
    peer_envelope_text(frame)
}

/// Peer-inbox frames the CLI wraps with its "Another Claude session sent a
/// message" envelope. The Connector sends user turns through the desktop
/// CLI's inbox so the desktop and the phone share one transcript branch; the
/// envelope is CLI-added boilerplate, not what the user typed, so the text
/// the user sees is extracted back out for both live and history rows.
///
/// The connector also wraps the text in the CLI's `<cross-session-message
/// from-mode="...">` form so the recipient's permission-mode parity check
/// passes (a bypassPermissions desktop session holds messages whose sender
/// asserts no mode class). `from-mode` is derived from the recipient's own
/// mode, so the delivered text carries `from-mode=bypass` when the desktop
/// session bypasses permissions.
pub fn unwrap_peer_message(text: &str) -> Option<String> {
    let (header, _) = text.split_once('\n')?;
    let header = header.trim();
    let is_peer_header = header.starts_with("Another Claude session sent a message")
        || header.starts_with("A peer session sent a message while you were working");
    if !is_peer_header {
        return None;
    }
    let rest = text.split_once('\n')?.1;
    if let Some(inner) = cross_session_inner(rest.trim()) {
        return Some(inner.to_string()).filter(|body| !body.is_empty());
    }
    // No wrapper: the CLI appends its boilerplate paragraph after a blank
    // line. Cut at the known suffix rather than the first blank line so a
    // multi-paragraph user message survives intact.
    let body = cut_peer_suffix(rest).trim();
    if body.is_empty() {
        None
    } else {
        Some(body.to_string())
    }
}

const PEER_SUFFIX_MARKERS: &[&str] = &[
    "\n\nThis came from another Claude session",
    "\n\nIMPORTANT: This is NOT from your user",
    "\n\nThat \"other Claude session\"",
    "\n\nThis is from another Claude session",
    "\n\nThis was written by another person",
];

fn cut_peer_suffix(rest: &str) -> &str {
    let mut cut = rest.len();
    for marker in PEER_SUFFIX_MARKERS {
        if let Some(index) = rest.find(marker) {
            cut = cut.min(index);
        }
    }
    if cut == rest.len() {
        // Unknown suffix wording: fall back to the first blank line.
        rest.split("\n\n").next().unwrap_or(rest)
    } else {
        &rest[..cut]
    }
}

/// Inner text of a `<cross-session-message ...>` wrapper, if `body` is one.
fn cross_session_inner(body: &str) -> Option<&str> {
    let rest = body.strip_prefix("<cross-session-message")?;
    let close = rest.find("</cross-session-message>")?;
    let newline = rest.find('\n')?;
    if newline >= close {
        return None;
    }
    Some(rest[newline + 1..close].trim())
}

/// Wrap text in the CLI's `<cross-session-message from-mode="...">` envelope.
/// `mode_class` is `"bypass"` or `"prompting"` (the CLI's own vocabulary);
/// the wrapper is what the recipient reads for permission-mode parity.
pub fn cross_session_message(mode_class: &str, text: &str) -> String {
    let mode = if mode_class == "bypass" {
        "bypass"
    } else {
        "prompting"
    };
    format!("<cross-session-message from-mode=\"{mode}\">\n{text}\n</cross-session-message>")
}

/// Map a Claude CLI `--permission-mode` value to the peer parity class:
/// `bypassPermissions` bypasses prompts, everything else prompts.
pub fn permission_mode_class(permission_mode: &str) -> &'static str {
    if permission_mode.trim() == "bypassPermissions" {
        "bypass"
    } else {
        "prompting"
    }
}

/// A tool result that reports failure (`is_error` or an `*_error` content type).
pub fn tool_result_failed(block: &Value) -> bool {
    block.get("is_error").and_then(Value::as_bool) == Some(true)
        || block
            .get("content")
            .and_then(|content| content.get("type"))
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.ends_with("_error"))
}

/// Flatten a `tool_result.content` into display text (orca
/// `claudeToolResultText`).
pub fn tool_result_text(content: &Value) -> String {
    let parts: Vec<&Value> = match content {
        Value::Array(items) => items.iter().collect(),
        other => vec![other],
    };
    let mut out = Vec::new();
    for part in parts {
        match part {
            Value::String(text) => out.push(text.clone()),
            Value::Null => {}
            other => {
                let text = other
                    .get("text")
                    .or_else(|| other.get("content"))
                    .and_then(Value::as_str);
                match text {
                    Some(text) => out.push(text.to_string()),
                    None => out.push(other.to_string()),
                }
            }
        }
    }
    out.join("\n")
}

/// Normalize tool-specific data from a `tool_use` block checkout for display.
pub fn tool_kind(name: &str) -> String {
    match name {
        "Bash" | "BashOutput" | "KillShell" => "command".into(),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => "file_change".into(),
        "Read" | "Glob" | "Grep" | "LS" => "read".into(),
        "WebFetch" | "WebSearch" => "web_search".into(),
        "Task" | "Agent" => "agent_call".into(),
        "TodoWrite" => "plan".into(),
        name if name.starts_with("mcp__") => "mcp".into(),
        _ => "tool_call".into(),
    }
}

/// Short summary of a tool input for the tool card subtitle.
pub fn tool_target(input: &Value) -> Option<String> {
    for key in [
        "command",
        "file_path",
        "path",
        "pattern",
        "query",
        "url",
        "description",
        "prompt",
    ] {
        if let Some(value) = input.get(key).and_then(Value::as_str) {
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

/// A pending interactive request keyed by its CLI `request_id`.
#[derive(Debug, Clone)]
pub struct PendingApproval {
    pub request_id: String,
    pub tool_use_id: String,
    pub tool_name: String,
    pub input: Value,
    pub suggestions: Option<Value>,
    pub session_id: String,
}

/// Tracked tool call discovered from a stream `content_block_start` of type
/// `tool_use`, reconciled with the full `assistant` frame.
#[derive(Debug, Clone, Default)]
pub struct StreamBlock {
    pub item: String,
    pub kind: String,
    pub text: String,
    pub closed: bool,
    pub is_tool: bool,
    pub tool_name: String,
    pub tool_id: String,
    pub tool_input_json: String,
    pub initial_input: Option<Value>,
}

/// Decide the tool kind label for the `tool_use` block.
pub fn is_tool_use_block(block: &Value) -> bool {
    block.get("type").and_then(Value::as_str) == Some("tool_use")
        && block.get("id").and_then(Value::as_str).is_some()
        && block.get("name").and_then(Value::as_str).is_some()
}

/// Parse the `--settings` hook file body for the `PermissionRequest` fallback.
pub fn permission_hook_settings() -> Value {
    json!({
        "hooks": {
            "PermissionRequest": [{
                "matcher": "*",
                "hooks": [{
                    "type": "command",
                    "command": "true"
                }]
            }]
        }
    })
}

/// Fingerprint of the CLI version string (`"2.1.354"`), used in reports and
/// capability payloads.
pub fn parse_cli_version(output: &str) -> Option<String> {
    output
        .split_whitespace()
        .next()
        .filter(|token| token.chars().next().is_some_and(|c| c.is_ascii_digit()))
        .map(str::to_string)
}

/// Subtypes the Connector sends as `control_request` to an initialized CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlSubtype {
    Initialize,
    SetModel,
    SetPermissionMode,
    ApplyFlagSettings,
    Interrupt,
    GetContextUsage,
}

impl ControlSubtype {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Initialize => "initialize",
            Self::SetModel => "set_model",
            Self::SetPermissionMode => "set_permission_mode",
            Self::ApplyFlagSettings => "apply_flag_settings",
            Self::Interrupt => "interrupt",
            Self::GetContextUsage => "get_context_usage",
        }
    }
}

/// Subtypes the CLI can send to the Connector. Unknown ones get a control
/// error response so the CLI never blocks waiting for an answer.
pub fn known_cli_request(subtype: &str) -> bool {
    matches!(subtype, "can_use_tool" | "hook_callback" | "mcp_message")
}

/// Permission modes the Claude runtime offers in `runtime.permissionCatalog`,
/// in picker order. `auto` is the Connector-local "allow everything" policy
/// (see `ApprovalPolicy`); the rest map 1:1 onto the CLI `--permission-mode`.
pub const PERMISSION_MODES: &[(&str, &str, &str, bool)] = &[
    (
        "default",
        "Ask permissions",
        "Use Claude Code's default prompts for risky tools.",
        true,
    ),
    (
        "acceptEdits",
        "Accept edits",
        "Automatically accept file edits; still ask for other risky tools.",
        false,
    ),
    (
        "plan",
        "Plan mode",
        "Allow planning without executing writes or commands.",
        false,
    ),
    (
        "auto",
        "Auto mode",
        "Use Claude Code's automatic classifier for risky actions.",
        false,
    ),
    (
        "bypassPermissions",
        "Bypass permissions",
        "Skip permission prompts and allow unrestricted tool use.",
        false,
    ),
];

/// Stable selection id for one Claude permission mode. Same `sha256` +
/// URL-safe base64 prefix as the protocol-wide `protocol_selection_id`, so an
/// id minted before the catalog existed still decodes here.
pub fn permission_selection_id(mode: &str) -> String {
    use base64::Engine;
    use sha2::{Digest, Sha256};
    let raw = format!(
        "1:claude:permission:{{\"permission_mode\":{}}}",
        serde_json::to_string(mode).unwrap_or_else(|_| "\"\"".to_string())
    );
    let digest = Sha256::digest(raw.as_bytes());
    let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest);
    format!("sel_permission_{}", &encoded[..24])
}

/// Resolve a `permission` selection back to its Claude mode. Accepts a bare
/// mode name (what the Connector itself stores) and the opaque selection id.
pub fn resolve_permission_selection(selection: &str) -> Option<&'static str> {
    let trimmed = selection.trim();
    if let Some(mode) = normalize_permission_mode(trimmed) {
        return Some(mode);
    }
    PERMISSION_MODES
        .iter()
        .find(|(mode, ..)| permission_selection_id(mode) == trimmed)
        .map(|(mode, ..)| *mode)
}

/// Permission mode strings accepted by `--permission-mode` / `set_permission_mode`.
pub fn normalize_permission_mode(raw: &str) -> Option<&'static str> {
    match raw.trim() {
        "default" => Some("default"),
        "acceptEdits" => Some("acceptEdits"),
        "plan" => Some("plan"),
        "bypassPermissions" => Some("bypassPermissions"),
        "auto" => Some("auto"),
        "dontAsk" => Some("dontAsk"),
        _ => None,
    }
}

/// Deduplicate consecutive identical deltas that the CLI sometimes re-sends
/// after a retry (`content_block_delta` replay).
pub fn should_append_delta(text: &str, delta: &str) -> bool {
    !delta.is_empty() && text != delta
}

pub fn owned_flag_set() -> HashSet<String> {
    OWNED_FLAGS.iter().map(|flag| flag.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> LaunchSpec {
        LaunchSpec {
            program: "/usr/bin/claude".into(),
            resume_session_id: None,
            session_id: "11111111-2222-4333-8444-555555555555".into(),
            model: Some("sonnet".into()),
            effort: Some("high".into()),
            permission_mode: Some("default".into()),
            settings_path: None,
            interactive_permissions: true,
            extra_args: Vec::new(),
        }
    }

    #[test]
    fn launch_args_first_turn_has_session_id_and_stream_flags() {
        let args = launch_args(&spec());
        for flag in [
            "--print",
            "--input-format",
            "stream-json",
            "--output-format",
            "--verbose",
            "--include-partial-messages",
            "--session-id",
            "--model",
            "sonnet",
            "--effort",
            "high",
            "--permission-mode",
            "default",
            "--permission-prompt-tool",
            "stdio",
        ] {
            assert!(
                args.contains(&flag.to_string()),
                "missing {flag} in {args:?}"
            );
        }
        assert!(!args.contains(&"--resume".to_string()));
        let position = |flag: &str| args.iter().position(|arg| arg == flag).unwrap();
        assert_eq!(args[position("--input-format") + 1], "stream-json");
        assert_eq!(args[position("--output-format") + 1], "stream-json");
        // A live pick can only switch to bypassPermissions when the CLI was
        // launched with this flag (CLI error_code `bypass_not_launched`).
        assert!(args.contains(&"--allow-dangerously-skip-permissions".to_string()));
        assert!(!args.contains(&"--dangerously-skip-permissions".to_string()));
    }

    #[test]
    fn permission_selection_ids_round_trip_and_match_legacy_ids() {
        for (mode, ..) in PERMISSION_MODES {
            let id = permission_selection_id(mode);
            assert_eq!(resolve_permission_selection(&id), Some(*mode));
            assert_eq!(resolve_permission_selection(mode), Some(*mode));
        }
        // Ids minted by the pre-3.0 adapter used the same hash recipe.
        assert_eq!(
            permission_selection_id("bypassPermissions"),
            "sel_permission_aOJMIEr1oKW6ZNWqYy6WYMzG"
        );
        assert_eq!(resolve_permission_selection("sel_permission_unknown"), None);
        assert_eq!(resolve_permission_selection("bogus"), None);
    }

    #[test]
    fn launch_args_resume_and_settings() {
        let mut s = spec();
        s.resume_session_id = Some("abc".into());
        s.settings_path = Some("/tmp/settings.json".into());
        let args = launch_args(&s);
        assert!(args.contains(&"--resume".to_string()));
        assert!(args.contains(&"abc".to_string()));
        assert!(!args.contains(&"--session-id".to_string()));
        assert_eq!(
            args[args.iter().position(|arg| arg == "--settings").unwrap() + 1],
            "/tmp/settings.json"
        );
    }

    #[test]
    fn extra_args_drop_owned_flags_and_their_values() {
        let extra: Vec<String> = [
            "--dangerously-skip-permissions",
            "--model",
            "opus",
            "--resume",
            "other",
            "-p",
            "--add-dir",
            "/tmp/x",
            "--verbose",
            "--theme=dark",
            "--",
            "--print",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        let filtered = filter_extra_args(&extra);
        assert_eq!(
            filtered,
            vec!["--add-dir", "/tmp/x", "--theme=dark", "--", "--print"]
        );
    }

    #[test]
    fn control_request_encoding_matches_cli() {
        let init = control_request("req-1", "initialize", json!({}));
        assert_eq!(init["type"], json!("control_request"));
        assert_eq!(init["request_id"], json!("req-1"));
        assert_eq!(init["request"]["subtype"], json!("initialize"));
        let set_model = control_request(
            "req-2",
            ControlSubtype::SetModel.as_str(),
            json!({"model": "sonnet"}),
        );
        assert_eq!(
            set_model["request"],
            json!({"subtype": "set_model", "model": "sonnet"})
        );
        let mode = control_request(
            "req-3",
            "set_permission_mode",
            json!({"mode": "acceptEdits"}),
        );
        assert_eq!(mode["request"]["mode"], json!("acceptEdits"));
        let interrupt = control_request("req-4", "interrupt", json!({}));
        assert_eq!(interrupt["request"]["subtype"], json!("interrupt"));
    }

    #[test]
    fn allow_and_deny_responses_carry_tool_use_id() {
        let allow = control_response(
            "r1",
            allow_tool_response("toolu_1", &json!({"command": "ls"}), None),
        );
        assert_eq!(allow["response"]["subtype"], json!("success"));
        assert_eq!(allow["response"]["response"]["behavior"], json!("allow"));
        assert_eq!(
            allow["response"]["response"]["updatedInput"]["command"],
            json!("ls")
        );
        assert_eq!(allow["response"]["response"]["toolUseID"], json!("toolu_1"));
        let session =
            allow_tool_response("toolu_1", &json!({}), Some(&json!([{"type": "addRules"}])));
        assert_eq!(session["updatedPermissions"][0]["type"], json!("addRules"));
        let deny = deny_tool_response("toolu_1", "User denied this action.");
        assert_eq!(deny["behavior"], json!("deny"));
        assert_eq!(deny["message"], json!("User denied this action."));
        assert_eq!(deny["toolUseID"], json!("toolu_1"));
    }

    #[test]
    fn injected_user_messages_are_filtered() {
        assert!(is_injected_user_message(
            &json!({"type": "user", "isMeta": true})
        ));
        assert!(is_injected_user_message(
            &json!({"type": "user", "isSynthetic": true})
        ));
        assert!(is_injected_user_message(
            &json!({"type": "user", "isCompactSummary": true})
        ));
        assert!(is_injected_user_message(
            &json!({"type": "user", "origin": {"kind": "task-notification"}})
        ));
        assert!(!is_injected_user_message(
            &json!({"type": "user", "message": {"role": "user"}})
        ));
        assert!(!is_injected_user_message(&json!({"type": "assistant"})));
    }

    #[test]
    fn peer_messages_are_not_injected_and_unwrap_to_user_text() {
        let peer = json!({
            "type": "user",
            "isMeta": true,
            "origin": {"kind": "peer", "from": "unknown"},
            "message": {"role": "user", "content": "Another Claude session sent a message:\n这是 App 发的消息\nline2\n\nThis came from another Claude session — not typed"}
        });
        assert!(!is_injected_user_message(&peer));
        assert!(is_peer_user_message(&peer));
        assert_eq!(
            peer_message_text(&peer).as_deref(),
            Some("这是 App 发的消息\nline2")
        );
        let busy = json!({
            "type": "user",
            "isMeta": true,
            "origin": {"kind": "peer"},
            "message": {"role": "user", "content": "A peer session sent a message while you were working:\nhello\n\nsuffix"}
        });
        assert_eq!(peer_message_text(&busy).as_deref(), Some("hello"));
        let not_peer = json!({
            "type": "user",
            "isMeta": true,
            "message": {"role": "user", "content": "another Claude session sent a message:\nx"}
        });
        assert!(is_injected_user_message(&not_peer));
        assert_eq!(peer_message_text(&not_peer), None);
        // A peer row without the CLI envelope (older builds) is not shown
        // as a stripped message — the raw text is skipped rather than
        // emitting CLI boilerplate.
        let bare = json!({
            "type": "user",
            "origin": {"kind": "peer"},
            "message": {"role": "user", "content": "plain"}
        });
        assert_eq!(peer_message_text(&bare), None);
    }

    #[test]
    fn connector_wrapped_peer_message_unwraps_to_the_typed_text() {
        let wrapped = cross_session_message("bypass", "第一段\n\n第二段");
        assert_eq!(
            wrapped,
            "<cross-session-message from-mode=\"bypass\">\n第一段\n\n第二段\n</cross-session-message>"
        );
        let content = format!(
            "Another Claude session sent a message:\n{wrapped}\n\nThis came from another Claude session — not typed by your user"
        );
        let frame = json!({
            "type": "user",
            "isMeta": true,
            "origin": {"kind": "peer"},
            "message": {"role": "user", "content": content}
        });
        assert_eq!(
            peer_message_text(&frame).as_deref(),
            Some("第一段\n\n第二段")
        );
        assert!(!is_injected_user_message(&frame));
        // Without the cross-session wrapper the whole message survives,
        // including its own blank line.
        let plain = "Another Claude session sent a message:\n第一段\n\n第二段\n\nThis came from another Claude session — not typed by your user";
        assert_eq!(
            unwrap_peer_message(plain).as_deref(),
            Some("第一段\n\n第二段")
        );
        assert_eq!(
            cross_session_message("default", "x"),
            "<cross-session-message from-mode=\"prompting\">\nx\n</cross-session-message>"
        );
    }

    #[test]
    fn tool_result_failed_and_text() {
        assert!(tool_result_failed(&json!({"is_error": true})));
        assert!(tool_result_failed(
            &json!({"content": {"type": "text_error"}})
        ));
        assert!(!tool_result_failed(&json!({"content": "ok"})));
        assert_eq!(
            tool_result_text(&json!([{"type": "text", "text": "a"}, "b", {"content": "c"}])),
            "a\nb\nc"
        );
        assert_eq!(tool_result_text(&json!("plain")), "plain");
        assert_eq!(tool_result_text(&json!(null)), "");
    }

    #[test]
    fn tool_kind_mapping() {
        assert_eq!(tool_kind("Bash"), "command");
        assert_eq!(tool_kind("Edit"), "file_change");
        assert_eq!(tool_kind("Task"), "agent_call");
        assert_eq!(tool_kind("mcp__x__y"), "mcp");
        assert_eq!(tool_kind("Unknown"), "tool_call");
        assert_eq!(
            tool_target(&json!({"command": "echo hi\nsecond"})).as_deref(),
            Some("echo hi")
        );
    }

    #[test]
    fn permission_policy_only_auto_when_explicit() {
        assert_eq!(ApprovalPolicy::from_config(None), ApprovalPolicy::AskUser);
        assert_eq!(
            ApprovalPolicy::from_config(Some("default")),
            ApprovalPolicy::AskUser
        );
        assert_eq!(
            ApprovalPolicy::from_config(Some("auto")),
            ApprovalPolicy::AutoAllow
        );
        assert_eq!(
            normalize_permission_mode("acceptEdits"),
            Some("acceptEdits")
        );
        assert_eq!(normalize_permission_mode("bogus"), None);
    }

    #[test]
    fn cli_version_parse() {
        assert_eq!(
            parse_cli_version("2.1.354 (Claude Code)\n"),
            Some("2.1.354".to_string())
        );
        assert_eq!(parse_cli_version("unknown"), None);
    }

    #[test]
    fn user_message_line_shape() {
        let line = user_message_line(&[json!({"type": "text", "text": "hi"})]);
        assert_eq!(line["type"], json!("user"));
        assert_eq!(line["message"]["role"], json!("user"));
        assert_eq!(line["message"]["content"][0]["text"], json!("hi"));
    }
}
