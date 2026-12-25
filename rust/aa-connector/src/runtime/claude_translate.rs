//! Pure translation of Claude CLI stream-json frames into [`DriverEvent`]s.
//!
//! One [`ClaudeTranslator`] per session connection. It owns:
//! * streaming block state (`stream_event` → item deltas), keyed by
//!   `message_id` + `parent_tool_use_id` + block index;
//! * tool call registry (`assistant.tool_use` ↔ `user.tool_result`);
//! * usage / context snapshot, rate limit and failure classification;
//! * pending `can_use_tool` approvals (as notice payloads).
//!
//! Nothing here touches IO, so the whole translation is unit-testable with
//! fixture lines. Reference: orca `structured/journal/*`.

use super::claude_protocol as proto;
use super::driver::{item_id, DriverEvent, NoticeKind, PlanStep, UsageSnapshot};
use super::RuntimeFailure;
use serde_json::{json, Value};
use std::collections::HashMap;

/// One block observed in a streamed message.
#[derive(Debug, Clone)]
struct OpenBlock {
    item: String,
    kind: BlockKind,
    text: String,
    started: bool,
    /// A final `Message`/`Thinking` was already emitted for this block.
    finalized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum BlockKind {
    Text,
    Thinking,
    Tool,
    Other,
}

#[derive(Debug, Clone, Default)]
struct MessageStream {
    message_id: String,
    parent: Option<String>,
    blocks: HashMap<u64, OpenBlock>,
}

#[derive(Debug, Clone)]
pub struct ToolCall {
    pub item: String,
    pub name: String,
    pub input: Value,
    pub output: Option<String>,
    pub status: String,
    pub exit_code: Option<i32>,
}

/// Classification of a failed `result` / synthetic assistant frame.
#[derive(Debug, Clone)]
pub struct FailureClass {
    pub code: String,
    pub message: String,
    pub resets_at: Option<String>,
}

pub struct ClaudeTranslator {
    external_id: String,
    pub model: Option<String>,
    /// Current open streamed messages by `(message_id, parent_tool_use_id)`.
    streams: HashMap<String, MessageStream>,
    /// Streamed blocks awaiting the full `assistant` frame, in arrival order.
    awaiting_final: HashMap<String, Vec<(String, BlockKind, u64)>>,
    /// Tool calls by `tool_use.id`.
    pub tools: HashMap<String, ToolCall>,
    /// Tool item ids whose final frame already marked them complete.
    usage: Option<UsageSnapshot>,
    /// Last context window size (from init/result when present).
    context_window: Option<u64>,
    /// Pending approvals keyed by CLI request id → notice payload.
    pub pending: HashMap<String, Value>,
    /// Whether a usage_limit notice is already open (avoid spam on retries).
    usage_limit_open: bool,
    /// Last reported rate_limit resetsAt (dedupe notices).
    last_rate_limit: Option<String>,
    /// Platform send id of the turn currently in flight (echoed on the user
    /// message row and on the turn-end notice so clients can retire the
    /// optimistic row and the "working" indicator).
    turn_client_message_id: Option<String>,
}

const MAX_TOOL_OUTPUT: usize = 64 * 1024;
const MAX_REASONING_ITEM: usize = 64 * 1024;

impl ClaudeTranslator {
    pub fn new(external_id: impl Into<String>) -> Self {
        Self {
            external_id: external_id.into(),
            model: None,
            streams: HashMap::new(),
            awaiting_final: HashMap::new(),
            tools: HashMap::new(),
            usage: None,
            context_window: None,
            pending: HashMap::new(),
            usage_limit_open: false,
            last_rate_limit: None,
            turn_client_message_id: None,
        }
    }

    pub fn item_for(&self, kind: &str, key: &str) -> String {
        item_id(&self.external_id, kind, key)
    }

    /// Close a streamed content block: text/thinking become final items;
    /// a tool block's accumulated `input_json_delta` becomes the tool input.
    fn finalize_block(&mut self, block: Option<(String, BlockKind, String)>) -> Vec<DriverEvent> {
        match block {
            Some((item, BlockKind::Text, text)) if !text.is_empty() => {
                vec![DriverEvent::Message { item, text }]
            }
            Some((item, BlockKind::Thinking, text)) if !text.is_empty() => {
                vec![DriverEvent::Thinking { item, text }]
            }
            Some((item, BlockKind::Tool, text)) => {
                let Ok(input) = serde_json::from_str::<Value>(&text) else {
                    return Vec::new();
                };
                if !input.is_object() {
                    return Vec::new();
                }
                let Some((call_id, call)) =
                    self.tools.iter_mut().find(|(_, call)| call.item == item)
                else {
                    return Vec::new();
                };
                call.input = input.clone();
                vec![DriverEvent::ToolUpdate {
                    item,
                    call_id: call_id.clone(),
                    status: call.status.clone(),
                    output: None,
                    exit_code: None,
                    input: Some(input),
                }]
            }
            _ => Vec::new(),
        }
    }

    /// Record the send id of the turn the driver just wrote to the CLI. The
    /// `user` frame the CLI echoes back and the closing `result` frame both
    /// carry it through to the platform notifications.
    pub fn set_turn_client_message_id(&mut self, client_message_id: Option<String>) {
        self.turn_client_message_id = client_message_id;
    }

    pub fn usage(&self) -> Option<UsageSnapshot> {
        self.usage.clone()
    }

    /// Feed one decoded stdout line. Returns the driver events it produces.
    pub fn on_frame(&mut self, frame: &Value) -> Vec<DriverEvent> {
        match frame.get("type").and_then(Value::as_str) {
            Some("system") => self.on_system(frame),
            Some("stream_event") => self.on_stream_event(frame),
            Some("assistant") => self.on_assistant(frame),
            Some("user") => self.on_user(frame),
            Some("result") => self.on_result(frame),
            Some("rate_limit_event") => self.on_rate_limit_event(frame),
            Some("control_request") => self.on_control_request(frame),
            Some("control_cancel_request") => self.on_control_cancel(frame),
            _ => Vec::new(),
        }
    }

    // -- system -------------------------------------------------------------

    fn on_system(&mut self, frame: &Value) -> Vec<DriverEvent> {
        match frame.get("subtype").and_then(Value::as_str) {
            Some("init") => {
                if let Some(model) = frame.get("model").and_then(Value::as_str) {
                    self.model = Some(model.to_string());
                }
                self.observe_init_context_window(frame);
                Vec::new()
            }
            Some("api_retry") => {
                let attempt = frame.get("attempt").and_then(Value::as_u64).unwrap_or(0);
                let max = frame
                    .get("max_retries")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let status = frame.get("error_status").and_then(Value::as_u64);
                let error = frame
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                let mut payload = self.notice_base(
                    "retry",
                    "notification",
                    format!("notice_claude_retry_{}", self.external_id),
                    "warning",
                    format!("Retrying request (attempt {attempt}/{max})"),
                    None,
                );
                payload["message"] = json!(format!(
                    "Request failed with {error}{} — retrying (attempt {attempt}/{max})",
                    status
                        .map(|code| format!(" (HTTP {code})"))
                        .unwrap_or_default()
                ));
                payload["context"]["error"] = json!(error);
                payload["context"]["attempt"] = json!(attempt);
                payload["context"]["maxRetries"] = json!(max);
                if let Some(status) = status {
                    payload["context"]["status"] = json!(status);
                }
                vec![DriverEvent::Notice {
                    kind: NoticeKind::Retry,
                    payload,
                }]
            }
            Some("api_error") | Some("error") => {
                let message = frame
                    .get("error")
                    .or_else(|| frame.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("Claude API error")
                    .to_string();
                if let Some(limit) = self.classify_usage_limit(&message, None) {
                    return self.usage_limit_notice(limit);
                }
                vec![DriverEvent::Notice {
                    kind: NoticeKind::Retry,
                    payload: self.notice_base(
                        "failure",
                        "notification",
                        format!("notice_claude_failure_{}", self.external_id),
                        "error",
                        "Claude 请求失败".into(),
                        Some(message),
                    ),
                }]
            }
            Some("compact_boundary") | Some("compaction") => {
                let trigger = frame
                    .get("trigger")
                    .or_else(|| {
                        frame
                            .get("compact_meta")
                            .and_then(|meta| meta.get("trigger"))
                    })
                    .and_then(Value::as_str)
                    .unwrap_or("auto");
                let pre = frame
                    .get("pre_tokens")
                    .and_then(Value::as_u64)
                    .map(|tokens| format!(" · {tokens} tokens"));
                vec![DriverEvent::Notice {
                    kind: NoticeKind::Compact,
                    payload: self.notice_base(
                        "compact",
                        "notification",
                        format!("notice_claude_compact_{}_{}", self.external_id, trigger),
                        "info",
                        "上下文已压缩".into(),
                        Some(format!("Compaction ({trigger}){}", pre.unwrap_or_default())),
                    ),
                }]
            }
            Some("model_fallback") => {
                let original = frame.get("original_model").and_then(Value::as_str);
                let fallback = frame.get("fallback_model").and_then(Value::as_str);
                let content = frame.get("content").and_then(Value::as_str).unwrap_or("");
                let mut text = content.to_string();
                if text.is_empty() {
                    if let (Some(original), Some(fallback)) = (original, fallback) {
                        text = format!("Switched to {fallback} because {original} was unavailable");
                    }
                }
                if let Some(limit) = self.classify_usage_limit(&text, None) {
                    return self.usage_limit_notice(limit);
                }
                vec![DriverEvent::Notice {
                    kind: NoticeKind::Retry,
                    payload: self.notice_base(
                        "model_fallback",
                        "notification",
                        format!("notice_claude_model_fallback_{}", self.external_id),
                        "warning",
                        format!(
                            "Model fallback: {} → {}",
                            original.unwrap_or("?"),
                            fallback.unwrap_or("?")
                        ),
                        Some(text),
                    ),
                }]
            }
            _ => Vec::new(),
        }
    }

    // -- stream_event -------------------------------------------------------

    fn on_stream_event(&mut self, frame: &Value) -> Vec<DriverEvent> {
        let Some(event) = frame.get("event") else {
            return Vec::new();
        };
        let parent = frame
            .get("parent_tool_use_id")
            .and_then(Value::as_str)
            .map(str::to_string);
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                let message_id = event
                    .get("message")
                    .and_then(|message| message.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if let Some(model) = event
                    .get("message")
                    .and_then(|message| message.get("model"))
                    .and_then(Value::as_str)
                    .filter(|model| !model.is_empty() && *model != "<synthetic>")
                {
                    self.model = Some(model.to_string());
                }
                let scope = scope_key(&message_id, parent.as_deref());
                self.streams.insert(
                    scope.clone(),
                    MessageStream {
                        message_id,
                        parent,
                        blocks: HashMap::new(),
                    },
                );
                // A restarted message abandons unfinished blocks in the same scope.
                Vec::new()
            }
            Some("content_block_start") => {
                let index = event.get("index").and_then(Value::as_u64).unwrap_or(0);
                let block = event.get("content_block").cloned().unwrap_or(Value::Null);
                let block_type = block.get("type").and_then(Value::as_str).unwrap_or("");
                let scope = self.scope_for(frame);
                let message_id = self
                    .streams
                    .get(&scope)
                    .map(|stream| stream.message_id.clone())
                    .unwrap_or_default();
                match block_type {
                    "text" | "thinking" => {
                        let kind = if block_type == "thinking" {
                            BlockKind::Thinking
                        } else {
                            BlockKind::Text
                        };
                        let key = block_key(&message_id, index);
                        let item = self.item_for(
                            if kind == BlockKind::Thinking {
                                "thinking"
                            } else {
                                "message"
                            },
                            &key,
                        );
                        let initial = block
                            .get(while_text_field(&kind))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if let Some(stream) = self.streams.get_mut(&scope) {
                            stream.blocks.insert(
                                index,
                                OpenBlock {
                                    item: item.clone(),
                                    kind: kind.clone(),
                                    text: initial.clone(),
                                    started: true,
                                    finalized: false,
                                },
                            );
                        }
                        self.awaiting_final.entry(scope.clone()).or_default().push((
                            item.clone(),
                            kind.clone(),
                            index,
                        ));
                        if initial.is_empty() {
                            Vec::new()
                        } else if kind == BlockKind::Thinking {
                            vec![DriverEvent::ThinkingDelta {
                                item,
                                text: initial.chars().take(MAX_REASONING_ITEM).collect(),
                            }]
                        } else {
                            vec![DriverEvent::TextDelta {
                                item,
                                text: initial,
                            }]
                        }
                    }
                    "tool_use" => {
                        let tool_id = block
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let name = block
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let item = self.item_for("tool", &tool_id);
                        if let Some(stream) = self.streams.get_mut(&scope) {
                            stream.blocks.insert(
                                index,
                                OpenBlock {
                                    item: item.clone(),
                                    kind: BlockKind::Tool,
                                    text: String::new(),
                                    started: true,
                                    finalized: false,
                                },
                            );
                        }
                        self.awaiting_final.entry(scope).or_default().push((
                            item.clone(),
                            BlockKind::Tool,
                            index,
                        ));
                        let input = block.get("input").cloned().unwrap_or(json!({}));
                        let call = ToolCall {
                            item: item.clone(),
                            name: name.clone(),
                            input: input.clone(),
                            output: None,
                            status: "running".into(),
                            exit_code: None,
                        };
                        if !tool_id.is_empty() {
                            self.tools.insert(tool_id.clone(), call);
                        }
                        vec![DriverEvent::ToolStart {
                            item,
                            call_id: tool_id,
                            kind: proto::tool_kind(&name),
                            name,
                            input,
                        }]
                    }
                    _ => {
                        if let Some(stream) = self.streams.get_mut(&scope) {
                            stream.blocks.insert(
                                index,
                                OpenBlock {
                                    item: String::new(),
                                    kind: BlockKind::Other,
                                    text: String::new(),
                                    started: true,
                                    finalized: false,
                                },
                            );
                        }
                        Vec::new()
                    }
                }
            }
            Some("content_block_delta") => {
                let index = event.get("index").and_then(Value::as_u64).unwrap_or(0);
                let delta = event.get("delta").cloned().unwrap_or(Value::Null);
                let delta_type = delta.get("type").and_then(Value::as_str).unwrap_or("");
                let scope = self.scope_for(frame);
                let message_id = self
                    .streams
                    .get(&scope)
                    .map(|stream| stream.message_id.clone())
                    .unwrap_or_default();
                match delta_type {
                    "text_delta" | "thinking_delta" => {
                        let text = delta
                            .get(if delta_type == "text_delta" {
                                "text"
                            } else {
                                "thinking"
                            })
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        if text.is_empty() {
                            return Vec::new();
                        }
                        let thinking = delta_type == "thinking_delta";
                        let block = self.blocks_mut(&scope, index, &message_id, thinking);
                        block.text.push_str(text);
                        if thinking && block.text.len() > MAX_REASONING_ITEM {
                            block.text.truncate(MAX_REASONING_ITEM);
                        }
                        if thinking {
                            vec![DriverEvent::ThinkingDelta {
                                item: block.item.clone(),
                                text: text.to_string(),
                            }]
                        } else {
                            vec![DriverEvent::TextDelta {
                                item: block.item.clone(),
                                text: text.to_string(),
                            }]
                        }
                    }
                    "input_json_delta" => {
                        let partial = delta
                            .get("partial_json")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        if let Some(OpenBlock {
                            kind: BlockKind::Tool,
                            text,
                            ..
                        }) = self
                            .streams
                            .get_mut(&scope)
                            .and_then(|stream| stream.blocks.get_mut(&index))
                        {
                            text.push_str(partial);
                        }
                        Vec::new()
                    }
                    _ => Vec::new(),
                }
            }
            Some("content_block_stop") => {
                let index = event.get("index").and_then(Value::as_u64).unwrap_or(0);
                let scope = self.scope_for(frame);
                let block = self
                    .streams
                    .get_mut(&scope)
                    .and_then(|stream| stream.blocks.get_mut(&index))
                    .map(|block| {
                        block.started = false;
                        block.finalized = true;
                        (block.item.clone(), block.kind.clone(), block.text.clone())
                    });
                self.finalize_block(block)
            }
            Some("message_stop") | Some("message_delta") => {
                // Claude can end a streamed message with `message_delta
                // stop_reason` without ever sending `content_block_stop` for
                // the last block (seen with workbuddy models). Close any
                // blocking text/thinking block here.
                let scope = self.scope_for(frame);
                let mut events = Vec::new();
                if let Some(stream) = self.streams.remove(&scope) {
                    let mut blocks: Vec<(u64, OpenBlock)> = stream.blocks.into_iter().collect();
                    blocks.sort_by_key(|(index, _)| *index);
                    for (_, block) in blocks {
                        if block.finalized || block.text.is_empty() {
                            continue;
                        }
                        events.extend(
                            self.finalize_block(Some((block.item, block.kind, block.text))),
                        );
                    }
                }
                events
            }
            _ => Vec::new(),
        }
    }

    fn blocks_mut(
        &mut self,
        scope: &str,
        index: u64,
        message_id: &str,
        thinking: bool,
    ) -> &mut OpenBlock {
        let item_key = block_key(message_id, index);
        let item = self.item_for(if thinking { "thinking" } else { "message" }, &item_key);
        let stream = self
            .streams
            .entry(scope.to_string())
            .or_insert_with(|| MessageStream {
                message_id: message_id.to_string(),
                parent: None,
                blocks: HashMap::new(),
            });
        stream.blocks.entry(index).or_insert_with(|| OpenBlock {
            item,
            kind: if thinking {
                BlockKind::Thinking
            } else {
                BlockKind::Text
            },
            text: String::new(),
            started: true,
            finalized: false,
        })
    }

    fn scope_for(&self, frame: &Value) -> String {
        let parent = frame.get("parent_tool_use_id").and_then(Value::as_str);
        for (scope, stream) in &self.streams {
            if stream.parent.as_deref() == parent {
                return scope.clone();
            }
        }
        scope_key("", parent)
    }

    // -- assistant ----------------------------------------------------------

    fn on_assistant(&mut self, frame: &Value) -> Vec<DriverEvent> {
        let mut events = Vec::new();
        let message = frame.get("message").cloned().unwrap_or(Value::Null);
        let model = message
            .get("model")
            .and_then(Value::as_str)
            .filter(|model| !model.is_empty() && *model != "<synthetic>");
        let synthetic = model.is_none() && message.get("model").is_some();
        if let Some(model) = model {
            self.model = Some(model.to_string());
        }
        if let Some(snapshot) = self.take_usage(&message) {
            events.push(DriverEvent::Usage {
                snapshot: snapshot.clone(),
            });
        }
        let parent_tool_use_id = frame
            .get("parent_tool_use_id")
            .and_then(Value::as_str)
            .map(str::to_string);
        // Synthetic API-error frames carry the failure text as a text block.
        if let Some(error) = frame.get("error").and_then(Value::as_str) {
            let text = message
                .get("content")
                .and_then(Value::as_array)
                .map(|blocks| {
                    blocks
                        .iter()
                        .filter_map(|block| block.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            if let Some(limit) = self.classify_usage_limit(&text, Some(error)) {
                events.extend(self.usage_limit_notice(limit));
            } else if let Some(failure) = self.classify_auth(&text, error) {
                let mut notice = self.notice_base(
                    "auth_error",
                    "notification",
                    format!("notice_claude_auth_{}", self.external_id),
                    "error",
                    "Claude 需要重新登录或检查凭据".into(),
                    Some(failure.message.clone()),
                );
                notice["context"]["code"] = json!(failure.code);
                notice["context"]["message"] = json!(failure.message);
                events.push(DriverEvent::Notice {
                    kind: NoticeKind::AuthError,
                    payload: notice,
                });
            }
            // Synthetic frames are not conversation content.
            return events;
        }
        if synthetic {
            return events;
        }
        let Some(blocks) = message.get("content").and_then(Value::as_array) else {
            return events;
        };
        let message_id = message.get("id").and_then(Value::as_str).unwrap_or("");
        let scope = scope_key(message_id, parent_tool_use_id.as_deref());
        let mut queued = self.awaiting_final.remove(&scope).unwrap_or_default();
        queued.reverse();
        let mut block_index: u64 = 0;
        for block in blocks {
            let queued_index = block_index;
            match block.get("type").and_then(Value::as_str) {
                Some("text") => {
                    let text = block.get("text").and_then(Value::as_str).unwrap_or("");
                    if let Some((item, kind, _)) =
                        take_next_at(&mut queued, BlockKind::Text, queued_index)
                    {
                        if !text.is_empty() || !kind.eq(&BlockKind::Text) {
                            events.push(DriverEvent::Message {
                                item,
                                text: text.to_string(),
                            });
                        }
                    } else if !text.trim().is_empty() {
                        let key = block_key(message_id, block_index);
                        let item = self.item_for("message", &key);
                        events.push(DriverEvent::Message {
                            item,
                            text: text.to_string(),
                        });
                    }
                }
                Some("thinking") => {
                    let text = block.get("thinking").and_then(Value::as_str).unwrap_or("");
                    if let Some((item, _, _)) =
                        take_next_at(&mut queued, BlockKind::Thinking, queued_index)
                    {
                        if !text.is_empty() {
                            events.push(DriverEvent::Thinking {
                                item,
                                text: text.to_string(),
                            });
                        }
                    } else if !text.is_empty() {
                        let key = block_key(message_id, block_index);
                        let item = self.item_for("thinking", &key);
                        events.push(DriverEvent::Thinking {
                            item,
                            text: text.to_string(),
                        });
                    }
                }
                Some("tool_use") => {
                    let call_id = block.get("id").and_then(Value::as_str).unwrap_or("");
                    let name = block.get("name").and_then(Value::as_str).unwrap_or("tool");
                    let input = block.get("input").cloned().unwrap_or(json!({}));
                    let item = self.item_for("tool", call_id);
                    take_next_at(&mut queued, BlockKind::Tool, queued_index);
                    let known = self.tools.get_mut(call_id);
                    match known {
                        Some(call) => {
                            call.name = name.to_string();
                            if call.input != input {
                                call.input = input.clone();
                                events.push(DriverEvent::ToolUpdate {
                                    item: item.clone(),
                                    call_id: call_id.to_string(),
                                    status: call.status.clone(),
                                    output: None,
                                    exit_code: None,
                                    input: Some(input.clone()),
                                });
                            }
                        }
                        None => {
                            self.tools.insert(
                                call_id.to_string(),
                                ToolCall {
                                    item: item.clone(),
                                    name: name.to_string(),
                                    input: input.clone(),
                                    output: None,
                                    status: "running".into(),
                                    exit_code: None,
                                },
                            );
                            events.push(DriverEvent::ToolStart {
                                item: item.clone(),
                                call_id: call_id.to_string(),
                                kind: proto::tool_kind(name),
                                name: name.to_string(),
                                input: input.clone(),
                            });
                        }
                    }
                    if name == "TodoWrite" || name == "ExitPlanMode" {
                        if let Some(steps) = plan_steps(&input) {
                            events.push(DriverEvent::Plan {
                                plan_id: aa_contract::display::DEFAULT_PLAN_ID.to_string(),
                                steps,
                            });
                        }
                    }
                }
                _ => {}
            }
            block_index += 1;
        }
        // Complete any streamed block the final frame did not carry. Thinking
        // models can stream a text block after a thinking-only `assistant`
        // frame arrives; `content_block_stop` already finalizes that block, so
        // had we dropped the stream here the following deltas would mint a
        // different item id. The stream stays alive until `message_stop` /
        // `message_delta`.
        if let Some(stream) = self.streams.get(&scope) {
            for (item, kind, index) in queued {
                let Some(block) = stream.blocks.get(&index) else {
                    continue;
                };
                if block.text.is_empty() {
                    continue;
                }
                match kind {
                    BlockKind::Text => events.push(DriverEvent::Message {
                        item,
                        text: block.text.clone(),
                    }),
                    BlockKind::Thinking => events.push(DriverEvent::Thinking {
                        item,
                        text: block.text.clone(),
                    }),
                    _ => {}
                }
            }
        }
        let _ = &mut block_index;
        events
    }

    // -- user ---------------------------------------------------------------

    fn on_user(&mut self, frame: &Value) -> Vec<DriverEvent> {
        if proto::is_injected_user_message(frame) {
            return Vec::new();
        }
        let message = frame.get("message").cloned().unwrap_or(Value::Null);
        let mut events = Vec::new();
        // A plain human turn arrives as a user frame with text blocks (the CLI
        // echoes our own `user_message_line` back). Emit it once so clients
        // can render the user side; tool_result blocks are handled below.
        if let Some(text) = human_user_text(frame, &message) {
            let key = frame
                .get("uuid")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    format!("user:{}", &crate::runtime::dsh::sha256_hex(&text)[..16])
                });
            events.push(DriverEvent::UserMessage {
                item: self.item_for("message", &format!("user:{key}")),
                text,
                client_message_id: self.turn_client_message_id.clone(),
            });
        }
        let Some(blocks) = message.get("content").and_then(Value::as_array) else {
            return events;
        };
        for block in blocks {
            if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                continue;
            }
            let call_id = block
                .get("tool_use_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            if call_id.is_empty() {
                continue;
            }
            let mut output = proto::tool_result_text(block.get("content").unwrap_or(&Value::Null));
            if output.len() > MAX_TOOL_OUTPUT {
                output.truncate(MAX_TOOL_OUTPUT);
                output.push_str("\n…[truncated]");
            }
            let failed = proto::tool_result_failed(block);
            let exit_code = block
                .get("tool_use_result")
                .and_then(|result| result.get("exitCode").or_else(|| result.get("exit_code")))
                .and_then(Value::as_i64)
                .and_then(|code| i32::try_from(code).ok());
            let item = self.item_for("tool", call_id);
            match self.tools.get_mut(call_id) {
                Some(call) => {
                    call.output = Some(output.clone());
                    call.status = if failed { "failed" } else { "completed" }.into();
                    call.exit_code = exit_code;
                }
                None => {
                    self.tools.insert(
                        call_id.to_string(),
                        ToolCall {
                            item: item.clone(),
                            name: "tool".into(),
                            input: json!({}),
                            output: Some(output.clone()),
                            status: if failed { "failed" } else { "completed" }.into(),
                            exit_code,
                        },
                    );
                }
            }
            events.push(DriverEvent::ToolUpdate {
                item,
                call_id: call_id.to_string(),
                status: if failed { "failed" } else { "completed" }.into(),
                output: Some(output),
                exit_code,
                input: None,
            });
        }
        events
    }

    // -- result -------------------------------------------------------------

    fn on_result(&mut self, frame: &Value) -> Vec<DriverEvent> {
        let mut events = Vec::new();
        let subtype = frame.get("subtype").and_then(Value::as_str).unwrap_or("");
        let is_error = frame
            .get("is_error")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || subtype == "error"
            || subtype.starts_with("error_");
        if let Some(window) = claude_context_window_from_result(frame, self.model.as_deref()) {
            self.context_window = Some(window);
        }
        if let Some(usage) = frame.get("usage") {
            if let Some(mut snapshot) =
                UsageSnapshot::from_provider_usage(usage, self.model.as_deref())
            {
                if let Some(window) = self.context_window {
                    snapshot.context_window = Some(window);
                }
                self.usage = Some(snapshot.clone());
                events.push(DriverEvent::Usage { snapshot });
            }
        }
        let result_text = frame.get("result").and_then(Value::as_str).unwrap_or("");
        let terminal_reason = frame
            .get("terminal_reason")
            .and_then(Value::as_str)
            .unwrap_or("");
        let mut error: Option<RuntimeFailure> = None;
        if is_error || terminal_reason == "api_error" || terminal_reason == "stop_failure" {
            let api_error = frame.get("api_error").and_then(Value::as_str).unwrap_or("");
            let message = if !result_text.is_empty() {
                result_text.to_string()
            } else if !api_error.is_empty() {
                api_error.to_string()
            } else {
                "Claude reported a failed turn".to_string()
            };
            if let Some(limit) = self.classify_usage_limit(&message, Some(api_error)) {
                events.extend(self.usage_limit_notice(limit.clone()));
                error = Some(RuntimeFailure::new("usage_limit", limit.message));
            } else if let Some(auth) = self.classify_auth(&message, api_error) {
                error = Some(RuntimeFailure::new("auth_required", auth.message));
            } else if matches!(
                terminal_reason,
                "interrupted" | "aborted_streaming" | "aborted_tools"
            ) || subtype == "interrupted"
            {
                error = None;
            } else if api_error == "rate_limit" || is_rate_limit_text(&message) {
                error = Some(RuntimeFailure::new("rate_limit", message));
            } else if message.contains("model")
                && (message.contains("not found")
                    || message.contains("unavailable")
                    || message.contains("权限")
                    || message.contains("无可用"))
            {
                error = Some(RuntimeFailure::new("model_unavailable", message));
            } else {
                error = Some(RuntimeFailure::new("runtime_upstream_error", message));
            }
        }
        let outcome = if frame.get("subtype").and_then(Value::as_str) == Some("interrupted")
            || matches!(
                terminal_reason,
                "interrupted" | "aborted_streaming" | "aborted_tools"
            ) {
            "interrupted".to_string()
        } else if error.is_some() {
            "failed".to_string()
        } else {
            "completed".to_string()
        };
        // Clear streaming state for the finished turn.
        self.streams.clear();
        self.awaiting_final.clear();
        if outcome == "completed" {
            self.usage_limit_open = false;
        }
        events.push(DriverEvent::TurnEnd {
            outcome,
            usage: self.usage.clone(),
            model: self.model.clone(),
            error,
            client_message_id: self.turn_client_message_id.take(),
        });
        events
    }

    // -- rate_limit_event / control_request ---------------------------------

    fn on_rate_limit_event(&mut self, frame: &Value) -> Vec<DriverEvent> {
        let info = frame
            .get("rate_limit_info")
            .cloned()
            .unwrap_or(frame.clone());
        let status = info.get("status").and_then(Value::as_str).unwrap_or("");
        let resets_at = parse_resets_at(info.get("resetsAt"));
        let overage = info
            .get("isUsingOverage")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if status == "allowed" || status == "allowed_warning" {
            if !overage {
                self.usage_limit_open = false;
            }
            if status == "allowed_warning" {
                let scope = info
                    .get("rateLimitType")
                    .and_then(Value::as_str)
                    .unwrap_or("limit");
                if resets_at.is_some() {
                    return vec![DriverEvent::Notice {
                        kind: NoticeKind::Quota,
                        payload: self.usage_limit_payload(
                            resets_at.clone(),
                            "warning",
                            format!("Claude usage limit nearly reached ({scope})"),
                        ),
                    }];
                }
            }
            return Vec::new();
        }
        // rejected
        let scope = info
            .get("rateLimitType")
            .and_then(Value::as_str)
            .unwrap_or("usage_limit");
        if self.usage_limit_open && self.last_rate_limit == resets_at {
            return Vec::new();
        }
        vec![DriverEvent::Notice {
            kind: NoticeKind::Quota,
            payload: self.usage_limit_payload(
                resets_at.clone(),
                "error",
                format!("Claude usage limit reached ({scope})"),
            ),
        }]
    }

    fn on_control_request(&mut self, frame: &Value) -> Vec<DriverEvent> {
        let request_id = frame
            .get("request_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let request = frame.get("request").cloned().unwrap_or(Value::Null);
        match request.get("subtype").and_then(Value::as_str) {
            Some("can_use_tool") => {
                let tool_name = request
                    .get("tool_name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_string();
                let tool_use_id = request
                    .get("tool_use_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let input = request.get("input").cloned().unwrap_or(json!({}));
                let description = request
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let suggestions = request
                    .get("permission_suggestions")
                    .filter(|value| value.is_array())
                    .cloned();
                let approval_id = format!(
                    "claude_{}",
                    &super::dsh::sha256_hex(&format!("{}:{request_id}", self.external_id))[..24]
                );
                let notice_id = format!("notice_approval_{approval_id}");
                let kind = proto::tool_kind(&tool_name);
                let command = input
                    .get("command")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let message = command
                    .clone()
                    .or_else(|| description.clone())
                    .or_else(|| proto::tool_target(&input));
                let title = approval_title(&tool_name);
                let mut actions = vec![
                    json!({"actionId": "approve", "label": "Allow", "style": "primary"}),
                    json!({"actionId": "reject", "label": "Deny", "style": "danger"}),
                ];
                if suggestions
                    .as_ref()
                    .and_then(Value::as_array)
                    .is_some_and(|items| !items.is_empty())
                {
                    actions.insert(
                        1,
                        json!({"actionId": "approve_for_session", "label": "Allow for session", "style": "secondary"}),
                    );
                }
                let mut context = json!({
                    "approvalId": approval_id,
                    "approvalStatus": "pending",
                    "approvalSource": {
                        "requestId": request_id,
                        "method": "can_use_tool",
                        "toolName": tool_name,
                        "toolUseId": tool_use_id,
                    },
                    "kind": kind,
                    "toolName": tool_name,
                    "toolInput": input,
                });
                if let Some(command) = &command {
                    context["command"] = json!(command);
                }
                if let Some(description) = &description {
                    context["reason"] = json!(description);
                }
                if let Some(path) = request.get("blocked_path").and_then(Value::as_str) {
                    context["blockedPath"] = json!(path);
                }
                if let Some(suggestions) = &suggestions {
                    context["permissionSuggestions"] = suggestions.clone();
                }
                let mut notice = json!({
                    "noticeId": notice_id,
                    "sessionId": self.external_id,
                    "runtime": "claude",
                    "type": "interaction",
                    "title": title,
                    "severity": "warning",
                    "status": "open",
                    "interactionType": "approval",
                    "blocking": {"scope": "session", "targetId": self.external_id},
                    "responseRequired": true,
                    "source": {"approvalId": context["approvalId"], "timelineItemId": self.item_for("tool", &tool_use_id)},
                    "actions": actions,
                    "context": context,
                    "metadata": {"source": "can_use_tool"},
                });
                if let Some(message) = message {
                    notice["message"] = json!(message);
                }
                self.pending.insert(request_id.clone(), notice.clone());
                vec![DriverEvent::Notice {
                    kind: NoticeKind::Approval,
                    payload: notice,
                }]
            }
            Some("hook_callback") => {
                // PermissionRequest hook: respond with `proceed` so the CLI
                // falls through to the normal permission flow, or emit the
                // hook output as-is when it carries a decision already.
                let hook_request_id = request_id.clone();
                let _ = hook_request_id;
                Vec::new()
            }
            Some(other) => {
                tracing::debug!(
                    subtype = other,
                    "ignoring unsupported claude control_request"
                );
                Vec::new()
            }
            None => Vec::new(),
        }
    }

    fn on_control_cancel(&mut self, frame: &Value) -> Vec<DriverEvent> {
        let request_id = frame
            .get("request_id")
            .and_then(Value::as_str)
            .unwrap_or("");
        if let Some(mut notice) = self.pending.remove(request_id) {
            notice["status"] = json!("cancelled");
            return vec![DriverEvent::NoticeUpdate { payload: notice }];
        }
        Vec::new()
    }

    // -- helpers ------------------------------------------------------------

    fn take_usage(&mut self, message: &Value) -> Option<UsageSnapshot> {
        let usage = message.get("usage")?;
        let mut snapshot = UsageSnapshot::from_provider_usage(usage, self.model.as_deref())?;
        if let Some(window) = self.context_window {
            snapshot.context_window = Some(window);
        }
        // The context window that the next request will occupy is the input
        // side of this response.
        self.usage = Some(snapshot.clone());
        Some(snapshot)
    }

    pub fn set_context_window(&mut self, window: u64) {
        self.context_window = Some(window);
    }

    /// Fill the context window from the `system/init` frame when the CLI
    /// reports it (model catalog entries may carry `contextWindow`).
    fn observe_init_context_window(&mut self, frame: &Value) {
        let window = frame
            .get("contextWindow")
            .or_else(|| frame.get("context_window"))
            .and_then(Value::as_u64)
            .filter(|value| *value > 0)
            .or_else(|| claude_context_window_hint(self.model.as_deref().unwrap_or("")));
        if let Some(window) = window {
            self.context_window = Some(window);
        }
    }

    fn notice_base(
        &self,
        kind: &str,
        notice_type: &str,
        notice_id: String,
        severity: &str,
        title: String,
        message: Option<String>,
    ) -> Value {
        let mut notice = json!({
            "noticeId": notice_id,
            "sessionId": self.external_id,
            "runtime": "claude",
            "type": notice_type,
            "title": title,
            "severity": severity,
            "status": "open",
            "interactionType": Value::Null,
            "responseRequired": false,
            "actions": [],
            "context": {"kind": kind},
            "metadata": {"source": "claude"},
        });
        if let Some(message) = message {
            notice["message"] = json!(message);
        }
        notice
    }

    fn usage_limit_notice(&mut self, class: FailureClass) -> Vec<DriverEvent> {
        if self.usage_limit_open && self.last_rate_limit == class.resets_at {
            return Vec::new();
        }
        vec![DriverEvent::Notice {
            kind: NoticeKind::Quota,
            payload: self.usage_limit_payload(class.resets_at.clone(), "error", class.message),
        }]
    }

    fn usage_limit_payload(
        &mut self,
        resets_at: Option<String>,
        severity: &str,
        message: String,
    ) -> Value {
        self.usage_limit_open = true;
        self.last_rate_limit = resets_at.clone();
        let mut notice = self.notice_base(
            "usage_limit",
            "notification",
            format!("notice_claude_usage_limit_{}", self.external_id),
            severity,
            "Claude 用量已达上限".into(),
            Some(message.clone()),
        );
        notice["context"]["kind"] = json!("usage_limit");
        notice["context"]["message"] = json!(message);
        if let Some(resets_at) = &resets_at {
            notice["context"]["resetsAt"] = json!(resets_at);
        }
        notice
    }

    /// Recognise a usage-limit line in assistant / result text. `api_error`
    /// is the CLI's typed error string when present.
    fn classify_usage_limit(&self, text: &str, api_error: Option<&str>) -> Option<FailureClass> {
        if api_error == Some("rate_limit") || api_error == Some("usage_limit") {
            if let Some(resets_at) = claude_limit_line(text) {
                return Some(FailureClass {
                    code: "usage_limit".into(),
                    message: text.trim().to_string(),
                    resets_at: Some(resets_at),
                });
            }
        }
        // Pooled-account 429 prose (orca `claudePooledUsageLimit`).
        if text
            .to_lowercase()
            .contains("all available accounts have exhausted")
        {
            let resets_at = pooled_reset(text);
            return Some(FailureClass {
                code: "usage_limit".into(),
                message: text.trim().to_string(),
                resets_at: resets_at.map(iso_millis),
            });
        }
        if let Some(resets_at) = claude_limit_line(text) {
            return Some(FailureClass {
                code: "usage_limit".into(),
                message: text.trim().to_string(),
                resets_at: Some(resets_at),
            });
        }
        None
    }

    fn classify_auth(&self, text: &str, api_error: &str) -> Option<FailureClass> {
        let lower = text.to_lowercase();
        let auth = api_error == "authentication_failed"
            || api_error == "no_credential"
            || api_error == "token_revoked"
            || api_error == "api_key_auth_disabled"
            || lower.contains("not logged in")
            || lower.contains("failed to authenticate")
            || lower.contains("invalid api key")
            || lower.contains("api error: 401")
            || lower.contains("api error: 403") && lower.contains("auth");
        if auth {
            return Some(FailureClass {
                code: "auth_required".into(),
                message: text.trim().to_string(),
                resets_at: None,
            });
        }
        None
    }
}

/// Plain human text of a `user` frame, or `None` when the frame only carries
/// tool results or machine-injected content. Human prompts arrive as either a
/// string `content` or an array of `text` blocks, optionally tagged with
/// `origin.kind == "human"`.
fn human_user_text(frame: &Value, message: &Value) -> Option<String> {
    let origin_kind = frame
        .get("origin")
        .and_then(|o| o.get("kind"))
        .and_then(Value::as_str);
    if origin_kind == Some("peer") {
        // Peer-inbox delivery of an App message: the CLI wraps it in its
        // "Another Claude session sent a message" envelope; show the typed
        // text, the same as `project_history` does for the transcript row.
        return proto::peer_message_text(frame).filter(|text| !text.trim().is_empty());
    }
    if let Some(origin) = origin_kind {
        if origin != "human" {
            return None;
        }
    }
    let content = message.get("content")?;
    let text = match content {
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
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn is_rate_limit_text(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("rate limit") || lower.contains("rate_limit") || lower.contains("429")
}

fn while_text_field(kind: &BlockKind) -> &'static str {
    if *kind == BlockKind::Thinking {
        "thinking"
    } else {
        "text"
    }
}

pub fn scope_key(message_id: &str, parent: Option<&str>) -> String {
    format!("{message_id}\0{}", parent.unwrap_or(""))
}

fn block_key(message_id: &str, index: u64) -> String {
    if message_id.is_empty() {
        format!("anon:{index}")
    } else {
        format!("block:{message_id}:{index}")
    }
}

/// Take the queued streamed block for this kind, preferring the same block
/// index as the final frame's block.
fn take_next_at(
    queue: &mut Vec<(String, BlockKind, u64)>,
    kind: BlockKind,
    index: u64,
) -> Option<(String, BlockKind, u64)> {
    let exact = queue
        .iter()
        .position(|(_, block_kind, block_index)| *block_kind == kind && *block_index == index);
    let position = exact.or_else(|| {
        queue
            .iter()
            .position(|(_, block_kind, _)| *block_kind == kind)
    })?;
    Some(queue.remove(position))
}

fn approval_title(tool_name: &str) -> String {
    match tool_name {
        "Bash" | "BashOutput" | "KillShell" => "Claude wants to run a command".into(),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => "Claude wants to edit files".into(),
        "WebFetch" | "WebSearch" => "Claude wants to use the web".into(),
        other => format!("Claude wants to use {other}"),
    }
}

fn plan_steps(input: &Value) -> Option<Vec<PlanStep>> {
    let items = input.get("todos").and_then(Value::as_array)?;
    Some(
        items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                let title = item
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let status = item
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("pending")
                    .to_string();
                let id = item
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("step-{}", index + 1));
                (!title.is_empty()).then_some(PlanStep { id, title, status })
            })
            .collect(),
    )
}

/// Parse `rate_limit_info.resetsAt` (epoch seconds or ms) to ISO.
fn parse_resets_at(value: Option<&Value>) -> Option<String> {
    let value = value?;
    let ms = match value {
        Value::Number(number) => {
            let raw = number.as_f64()?;
            if raw > 1e12 {
                raw as i64
            } else {
                (raw * 1000.0) as i64
            }
        }
        Value::String(text) => {
            if let Ok(secs) = text.trim().parse::<f64>() {
                if secs > 1e12 {
                    secs as i64
                } else {
                    (secs * 1000.0) as i64
                }
            } else {
                chrono::DateTime::parse_from_rfc3339(text.trim())
                    .ok()?
                    .timestamp_millis()
            }
        }
        _ => return None,
    };
    Some(iso_millis(ms))
}

fn iso_millis(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|moment| moment.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
        .unwrap_or_default()
}

/// Explicit `[1m]` model suffix is the only reliable bare-name hint
/// (orca `claudeContextWindowHint`).
fn claude_context_window_hint(model: &str) -> Option<u64> {
    model
        .trim()
        .to_ascii_lowercase()
        .ends_with("[1m]")
        .then_some(1_000_000)
}

/// Context window from a Claude `result` frame's `modelUsage` (largest window
/// among entries whose key matches the current model; falls back to the
/// largest reported window — orca `claudeContextWindowFromResult`).
fn claude_context_window_from_result(frame: &Value, model: Option<&str>) -> Option<u64> {
    let usage = frame.get("modelUsage").and_then(Value::as_object)?;
    let entries: Vec<(String, u64)> = usage
        .iter()
        .filter_map(|(key, value)| {
            let window = value.get("contextWindow").and_then(Value::as_u64)?;
            (window > 0).then(|| (key.clone(), window))
        })
        .collect();
    if entries.is_empty() {
        return None;
    }
    let base = |name: &str| name.split('[').next().unwrap_or(name).trim().to_string();
    if let Some(model) = model.map(str::trim).filter(|value| !value.is_empty()) {
        if let Some((_, window)) = entries
            .iter()
            .filter(|(key, _)| key == model || base(key) == base(model))
            .max_by_key(|(_, window)| *window)
        {
            return Some(*window);
        }
    }
    entries.iter().map(|(_, window)| *window).max()
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// The CLI's own limit line:
/// * `Claude AI usage limit reached|<epoch s>` (legacy)
/// * `You've hit your session limit · resets 3pm (America/New_York)`
/// * `You've hit your weekly limit · resets Nov 20 at 3pm`
pub fn claude_limit_line(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix("Claude AI usage limit reached|") {
        let epoch = rest.trim().parse::<i64>().ok()?;
        return Some(iso_millis(epoch * 1000));
    }
    let lower = trimmed.to_lowercase();
    if !lower.starts_with("you've hit your ") && !lower.starts_with("you’ve hit your ") {
        return None;
    }
    let reset_index = lower.find("resets ")?;
    let rest = &trimmed[reset_index + "resets ".len()..];
    let mut rest = rest.trim();
    // Optional date "Nov 20, 2026 at " / "Nov 20 at ".
    let mut month_day: Option<(u32, u32, Option<i32>, u32)> = None;
    for (month, name) in MONTHS.iter().enumerate() {
        if rest.to_lowercase().starts_with(name) {
            let after_month = rest[name.len()..].trim_start();
            let (day_text, after_day) = split_digits(after_month);
            if let Ok(day) = day_text.parse::<u32>() {
                let after = after_day.trim_start_matches(',').trim_start();
                let (year, after) =
                    if after.len() >= 4 && after[..4].chars().all(|c| c.is_ascii_digit()) {
                        (Some(after[..4].parse().ok()?), after[4..].trim_start())
                    } else {
                        (None, after)
                    };
                let after = after.strip_prefix("at ").unwrap_or(after);
                month_day = Some((month as u32, day, year, 0));
                rest = after;
                break;
            }
        }
    }
    let _ = &mut month_day;
    // Time "3pm" / "3:30pm".
    let (hour_text, rest_after_hour) = split_digits(rest);
    let hour_hint: u32 = hour_text.parse().ok()?;
    let mut rest2 = rest_after_hour;
    let mut minute = 0u32;
    if let Some(after_colon) = rest2.strip_prefix(':') {
        let (minute_text, after_minute) = split_digits(after_colon);
        minute = minute_text.parse().ok()?;
        rest2 = after_minute;
    }
    let meridiem = if rest2.to_lowercase().starts_with("am") {
        "am"
    } else if rest2.to_lowercase().starts_with("pm") {
        "pm"
    } else {
        return None;
    };
    let zone = rest2[2..]
        .trim_start()
        .strip_prefix('(')
        .and_then(|z| z.split(')').next())
        .map(str::to_string);
    let _ = zone;
    // Local time on this machine (the CLI also resolves in its own local zone).
    use chrono::{Datelike, Local, TimeZone};
    let now = Local::now();
    let date = if let Some((month, day, year, _)) = month_day {
        let year = year.unwrap_or(now.year());
        chrono::NaiveDate::from_ymd_opt(year, month + 1, day)?
    } else {
        now.date_naive()
    };
    let mut hour24 = (hour_hint % 12) + if meridiem == "pm" { 12 } else { 0 };
    if hour24 > 23 || minute > 59 {
        return None;
    }
    let mut naive = date.and_hms_opt(hour24, minute, 0)?;
    if month_day.is_none() && naive < now.naive_local() && hour24 < 24 {
        // reset time has passed today → tomorrow
        naive += chrono::Duration::days(1);
    }
    let _ = &mut hour24;
    let local = Local.from_local_datetime(&naive).single()?;
    Some(iso_millis(local.timestamp_millis()))
}

fn split_digits(text: &str) -> (&str, &str) {
    let end = text
        .char_indices()
        .take_while(|(_, c)| c.is_ascii_digit())
        .map(|(index, c)| index + c.len_utf8())
        .last()
        .unwrap_or(0);
    (&text[..end], &text[end..])
}

/// `earliest reset at 2026-12-24T02:00Z`.
fn pooled_reset(text: &str) -> Option<i64> {
    let lower = text.to_lowercase();
    let index = lower.find("earliest reset at ")?;
    let rest = text[index + "earliest reset at ".len()..].trim_start();
    let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
    let stamp = rest[..end].trim_end_matches('.');
    chrono::DateTime::parse_from_rfc3339(stamp)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_delta(_message: &str, index: u64, text: &str) -> Value {
        json!({"type": "stream_event", "session_id": "ext", "event": {"type": "content_block_delta", "index": index, "delta": {"type": "text_delta", "text": text}}})
    }

    #[test]
    fn user_frame_echoes_in_flight_client_message_id_through_turn_end() {
        // The App sends `clientMessageId`; the CLI echoes the user frame and
        // later closes the turn with a `result` frame. Both notifications must
        // carry the id so the phone can retire its optimistic row.
        let mut t = ClaudeTranslator::new("ext");
        t.set_turn_client_message_id(Some("opt_123".into()));
        let user = t.on_frame(&json!({
            "type": "user",
            "uuid": "u1",
            "origin": {"kind": "human"},
            "message": {"role": "user", "content": [{"type": "text", "text": "你好"}]}
        }));
        let echoed = user
            .iter()
            .find_map(|event| match event {
                DriverEvent::UserMessage {
                    item,
                    text,
                    client_message_id,
                } => Some((item.clone(), text.clone(), client_message_id.clone())),
                _ => None,
            })
            .expect("user message");
        assert_eq!(echoed.1, "你好");
        assert_eq!(echoed.2.as_deref(), Some("opt_123"));
        let result = t.on_frame(&json!({"type": "result", "subtype": "success", "result": "ok"}));
        let ended = result
            .iter()
            .find_map(|event| match event {
                DriverEvent::TurnEnd {
                    outcome,
                    client_message_id,
                    ..
                } => Some((outcome.clone(), client_message_id.clone())),
                _ => None,
            })
            .expect("turn end");
        assert_eq!(ended.0, "completed");
        assert_eq!(ended.1.as_deref(), Some("opt_123"));
        // The id belongs to one turn only: a stale result must not carry it.
        let next = t.on_frame(&json!({"type": "result", "subtype": "success", "result": "ok"}));
        let stale = next
            .iter()
            .find_map(|event| match event {
                DriverEvent::TurnEnd {
                    client_message_id, ..
                } => Some(client_message_id.clone()),
                _ => None,
            })
            .expect("second turn end");
        assert_eq!(stale, None);
    }

    #[test]
    fn streamed_text_deltas_merge_into_final_message_item() {
        let mut t = ClaudeTranslator::new("ext");
        let start = json!({"type": "stream_event", "session_id": "ext", "event": {"type": "message_start", "message": {"id": "msg_1", "model": "claude-opus-5-6"}}});
        assert!(t.on_frame(&start).is_empty());
        let block_start = json!({"type": "stream_event", "session_id": "ext", "event": {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}});
        assert!(t.on_frame(&block_start).is_empty());
        let a = t.on_frame(&text_delta("msg_1", 0, "Hel"));
        let b = t.on_frame(&text_delta("msg_1", 0, "lo"));
        let item_a = match &a[0] {
            DriverEvent::TextDelta { item, text } => (item.clone(), text.clone()),
            other => panic!("unexpected {other:?}"),
        };
        let item_b = match &b[0] {
            DriverEvent::TextDelta { item, text } => (item.clone(), text.clone()),
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(item_a.1, "Hel");
        assert_eq!(item_b.1, "lo");
        assert_eq!(item_a.0, item_b.0);
        let stop = json!({"type": "stream_event", "session_id": "ext", "event": {"type": "content_block_stop", "index": 0}});
        let stopped = t.on_frame(&stop);
        match &stopped[0] {
            DriverEvent::Message { item, text } => {
                assert_eq!(item, &item_a.0);
                assert_eq!(text, "Hello");
            }
            other => panic!("unexpected {other:?}"),
        }
        let final_frame = json!({"type": "assistant", "session_id": "ext", "message": {"id": "msg_1", "model": "claude-opus-5-6", "content": [{"type": "text", "text": "Hello"}]}});
        let events = t.on_frame(&final_frame);
        let message = events
            .iter()
            .find_map(|event| match event {
                DriverEvent::Message { item, text } => Some((item.clone(), text.clone())),
                _ => None,
            })
            .expect("final message");
        assert_eq!(message.0, item_a.0);
        assert_eq!(message.1, "Hello");
    }

    #[test]
    fn text_block_streamed_after_assistant_frame_keeps_message_identity() {
        // Real capture (deepseek-v4.1-flash): a thinking-only assistant frame
        // arrives mid-stream, then a text block on the same message id starts
        // and streams. The text block must keep the same item id as the final
        // `assistant` frame would.
        let mut t = ClaudeTranslator::new("ext");
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "message_start", "message": {"id": "msg_x"}}}));
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}}));
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "t"}}}));
        let thinking = t.on_frame(&json!({"type": "assistant", "message": {"id": "msg_x", "model": "m", "content": [{"type": "thinking", "thinking": "t"}]}}));
        let thinking_item = match &thinking[0] {
            DriverEvent::Thinking { item, .. } => item.clone(),
            other => panic!("unexpected {other:?}"),
        };
        t.on_frame(
            &json!({"type": "stream_event", "event": {"type": "content_block_stop", "index": 0}}),
        );
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}}));
        let delta = t.on_frame(&text_delta("msg_x", 1, "po"));
        let text_item = match &delta[0] {
            DriverEvent::TextDelta { item, .. } => item.clone(),
            other => panic!("unexpected {other:?}"),
        };
        t.on_frame(&text_delta("msg_x", 1, "ng"));
        let stopped = t.on_frame(
            &json!({"type": "stream_event", "event": {"type": "content_block_stop", "index": 1}}),
        );
        match &stopped[0] {
            DriverEvent::Message { item, text } => {
                assert_eq!(item, &text_item);
                assert_eq!(text, "pong");
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_ne!(thinking_item, text_item);
        assert_eq!(text_item, t.item_for("message", "block:msg_x:1"));
        // message_stop ends the stream cleanly; a second message starts fresh.
        assert!(t
            .on_frame(&json!({"type": "stream_event", "event": {"type": "message_stop"}}))
            .is_empty());
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "message_start", "message": {"id": "msg_y"}}}));
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}}));
        let second = t.on_frame(&text_delta("msg_y", 1, "pong"));
        match &second[0] {
            DriverEvent::TextDelta { item, .. } => {
                assert_eq!(item, &t.item_for("message", "block:msg_y:1"));
                assert_ne!(item, &text_item);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn streamed_thinking_delta_goes_to_thinking_item() {
        let mut t = ClaudeTranslator::new("ext");
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "message_start", "message": {"id": "msg_t"}}}));
        let start = json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}});
        assert!(t.on_frame(&start).is_empty());
        let delta = json!({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "hmm"}}});
        let events = t.on_frame(&delta);
        match &events[0] {
            DriverEvent::ThinkingDelta { text, .. } => assert_eq!(text, "hmm"),
            other => panic!("unexpected {other:?}"),
        }
        let final_frame = json!({"type": "assistant", "message": {"id": "msg_t", "model": "claude-opus-5-6", "content": [{"type": "thinking", "thinking": "hmm done"}]}});
        let events = t.on_frame(&final_frame);
        match &events[0] {
            DriverEvent::Thinking { text, .. } => assert_eq!(text, "hmm done"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn tool_use_start_and_result_pair_into_one_card() {
        let mut t = ClaudeTranslator::new("ext");
        let start = json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {}}}});
        let started = t.on_frame(&start);
        assert!(matches!(
            &started[0],
            DriverEvent::ToolStart { call_id, kind, name, .. } if call_id == "toolu_1" && kind == "command" && name == "Bash"
        ));
        let partial = json!({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": "{\"command\":\"echo "}}});
        t.on_frame(&partial);
        let partial2 = json!({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0, "delta": {"type": "input_json_delta", "partial_json": "hi\"}"}}});
        t.on_frame(&partial2);
        let final_assistant = json!({"type": "assistant", "message": {"id": "msg_1", "model": "claude-opus-5-6", "content": [{"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {"command": "echo hi"}}]}});
        let events = t.on_frame(&final_assistant);
        assert!(events
            .iter()
            .all(|event| !matches!(event, DriverEvent::ToolStart { .. })));
        assert_eq!(
            t.tools.get("toolu_1").unwrap().input["command"],
            json!("echo hi")
        );
        let result = json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_1", "content": "hi\n"}]}});
        let events = t.on_frame(&result);
        match &events[0] {
            DriverEvent::ToolUpdate {
                item,
                call_id,
                status,
                output,
                ..
            } => {
                assert_eq!(item, &t.item_for("tool", "toolu_1"));
                assert_eq!(call_id, "toolu_1");
                assert_eq!(status, "completed");
                assert_eq!(output.as_deref(), Some("hi\n"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn failed_tool_result_marks_failed() {
        let mut t = ClaudeTranslator::new("ext");
        let result = json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "toolu_2", "is_error": true, "content": [{"type": "text", "text": "boom"}]}]}});
        let events = t.on_frame(&result);
        match &events[0] {
            DriverEvent::ToolUpdate { status, output, .. } => {
                assert_eq!(status, "failed");
                assert_eq!(output.as_deref(), Some("boom"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn injected_user_frames_and_meta_are_dropped() {
        let mut t = ClaudeTranslator::new("ext");
        let meta = json!({"type": "user", "isMeta": true, "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "x", "content": "y"}]}});
        assert!(t.on_frame(&meta).is_empty());
        let notification = json!({"type": "user", "origin": {"kind": "task-notification"}, "message": {"role": "user", "content": "note"}});
        assert!(t.on_frame(&notification).is_empty());
    }

    #[test]
    fn human_user_frame_emits_user_message() {
        let mut t = ClaudeTranslator::new("ext");
        let frame = json!({"type": "user", "uuid": "u-1", "origin": {"kind": "human"},
            "message": {"role": "user", "content": [{"type": "text", "text": "hello"}]}});
        let events = t.on_frame(&frame);
        let message = events.iter().find_map(|event| match event {
            DriverEvent::UserMessage { item, text, .. } => Some((item.clone(), text.clone())),
            _ => None,
        });
        let (item, text) = message.expect("user message event");
        assert_eq!(text, "hello");
        assert_eq!(item, t.item_for("message", "user:u-1"));
        // A tool_result-only frame must not emit a user message.
        let tool_result = json!({"type": "user", "message": {"role": "user",
            "content": [{"type": "tool_result", "tool_use_id": "call_1", "content": "ok"}]}});
        let events = t.on_frame(&tool_result);
        assert!(events
            .iter()
            .all(|event| !matches!(event, DriverEvent::UserMessage { .. })));
    }

    #[test]
    fn usage_and_context_snapshot_from_assistant_frames() {
        let mut t = ClaudeTranslator::new("ext");
        let frame = json!({"type": "assistant", "message": {"id": "msg_u", "model": "claude-opus-5-6", "usage": {"input_tokens": 5, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 1000, "output_tokens": 12}, "content": [{"type": "text", "text": "ok"}]}});
        let events = t.on_frame(&frame);
        let snapshot = events
            .iter()
            .find_map(|event| match event {
                DriverEvent::Usage { snapshot } => Some(snapshot.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(snapshot.context_tokens, 1105);
        assert_eq!(snapshot.output_tokens, 12);
        assert_eq!(snapshot.model.as_deref(), Some("claude-opus-5-6"));
        assert_eq!(t.usage().unwrap().output_tokens, 12);
    }

    #[test]
    fn result_frame_ends_turn_and_classifies_usage_limit() {
        let mut t = ClaudeTranslator::new("ext");
        let limit = json!({"type": "result", "subtype": "success", "is_error": true, "result": "You've hit your session limit · resets 3pm (America/New_York)", "terminal_reason": "api_error", "api_error": "rate_limit"});
        let events = t.on_frame(&limit);
        let notice = events.iter().find_map(|event| match event {
            DriverEvent::Notice {
                kind: NoticeKind::Quota,
                payload,
            } => Some(payload.clone()),
            _ => None,
        });
        let notice = notice.expect("quota notice");
        assert_eq!(notice["context"]["kind"], json!("usage_limit"));
        assert!(notice["context"]["resetsAt"].as_str().is_some());
        let turn_end = events.iter().find_map(|event| match event {
            DriverEvent::TurnEnd { outcome, error, .. } => Some((outcome.clone(), error.clone())),
            _ => None,
        });
        let (outcome, error) = turn_end.unwrap();
        assert_eq!(outcome, "failed");
        assert_eq!(error.unwrap().code, "usage_limit");
    }

    #[test]
    fn result_frame_auth_error() {
        let mut t = ClaudeTranslator::new("ext");
        let frame = json!({"type": "result", "subtype": "success", "is_error": true, "result": "Invalid API key · Please run /login", "terminal_reason": "api_error", "api_error": "authentication_failed"});
        let events = t.on_frame(&frame);
        let error = events.iter().find_map(|event| match event {
            DriverEvent::TurnEnd {
                error: Some(error), ..
            } => Some(error.code.clone()),
            _ => None,
        });
        assert_eq!(error.as_deref(), Some("auth_required"));
    }

    #[test]
    fn rate_limit_event_rejected_emits_usage_limit_notice_once() {
        let mut t = ClaudeTranslator::new("ext");
        let frame = json!({"type": "rate_limit_event", "rate_limit_info": {"status": "rejected", "resetsAt": 1798000000, "rateLimitType": "five_hour"}});
        let first = t.on_frame(&frame);
        assert!(
            matches!(&first[0], DriverEvent::Notice { kind: NoticeKind::Quota, payload } if payload["context"]["resetsAt"].as_str().is_some())
        );
        let second = t.on_frame(&frame);
        assert!(second.is_empty());
        // Allowed clears it.
        let allowed = json!({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed"}});
        assert!(t.on_frame(&allowed).is_empty());
        let third = t.on_frame(&frame);
        assert_eq!(third.len(), 1);
    }

    #[test]
    fn pooled_account_429_text_recognised() {
        let mut t = ClaudeTranslator::new("ext");
        let frame = json!({"type": "result", "subtype": "success", "is_error": true, "result": "All available accounts have exhausted a shared session or weekly usage limit. Earliest reset at 2026-12-25T00:00:00Z", "terminal_reason": "api_error", "api_error": "rate_limit"});
        let events = t.on_frame(&frame);
        let resets = events.iter().find_map(|event| match event {
            DriverEvent::Notice {
                kind: NoticeKind::Quota,
                payload,
            } => payload["context"]["resetsAt"].as_str().map(str::to_string),
            _ => None,
        });
        assert_eq!(resets.as_deref(), Some("2026-12-25T00:00:00.000Z"));
    }

    #[test]
    fn can_use_tool_becomes_approval_notice_with_actions() {
        let mut t = ClaudeTranslator::new("ext");
        let frame = json!({"type": "control_request", "request_id": "req_1", "request": {"subtype": "can_use_tool", "tool_name": "Bash", "input": {"command": "rm -rf /tmp/x"}, "tool_use_id": "toolu_9", "description": "Remove temp", "permission_suggestions": [{"type": "addRules"}]}});
        let events = t.on_frame(&frame);
        let notice = match &events[0] {
            DriverEvent::Notice {
                kind: NoticeKind::Approval,
                payload,
            } => payload.clone(),
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(notice["type"], json!("interaction"));
        assert_eq!(notice["interactionType"], json!("approval"));
        assert_eq!(notice["status"], json!("open"));
        assert_eq!(notice["context"]["kind"], json!("command"));
        assert_eq!(notice["context"]["command"], json!("rm -rf /tmp/x"));
        assert_eq!(notice["message"], json!("rm -rf /tmp/x"));
        let actions: Vec<&str> = notice["actions"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|action| action["actionId"].as_str())
            .collect();
        assert_eq!(actions, vec!["approve", "approve_for_session", "reject"]);
        assert!(t.pending.contains_key("req_1"));
        // Cancel from the CLI resolves the notice.
        let cancel = json!({"type": "control_cancel_request", "request_id": "req_1"});
        let events = t.on_frame(&cancel);
        match &events[0] {
            DriverEvent::NoticeUpdate { payload } => {
                assert_eq!(payload["status"], json!("cancelled"))
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn compaction_and_retry_events_emit_notices() {
        let mut t = ClaudeTranslator::new("ext");
        let compact = json!({"type": "system", "subtype": "compact_boundary", "trigger": "auto"});
        assert!(matches!(
            &t.on_frame(&compact)[0],
            DriverEvent::Notice {
                kind: NoticeKind::Compact,
                ..
            }
        ));
        let retry = json!({"type": "system", "subtype": "api_retry", "attempt": 1, "max_retries": 10, "error_status": 429, "error": "rate_limit"});
        assert!(matches!(
            &t.on_frame(&retry)[0],
            DriverEvent::Notice {
                kind: NoticeKind::Retry,
                ..
            }
        ));
    }

    #[test]
    fn final_frame_missing_streamed_text_completes_preview_item() {
        let mut t = ClaudeTranslator::new("ext");
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "message_start", "message": {"id": "msg_m"}}}));
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}}));
        let delta = t.on_frame(&text_delta("msg_m", 0, "pong"));
        let item = match &delta[0] {
            DriverEvent::TextDelta { item, .. } => item.clone(),
            other => panic!("unexpected {other:?}"),
        };
        // Final frame only carries a thinking block.
        let frame = json!({"type": "assistant", "message": {"id": "msg_m", "model": "m", "content": [{"type": "thinking", "thinking": "hm"}]}});
        let events = t.on_frame(&frame);
        let completed = events.iter().find_map(|event| match event {
            DriverEvent::Message {
                item: completed_item,
                text,
            } => Some((completed_item.clone(), text.clone())),
            _ => None,
        });
        let (completed_item, text) = completed.expect("streamed text completed from stream");
        assert_eq!(completed_item, item);
        assert_eq!(text, "pong");
    }

    #[test]
    fn message_delta_without_block_stop_finalizes_text_block() {
        let mut t = ClaudeTranslator::new("ext");
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "message_start", "message": {"id": "msg_d"}}}));
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}}));
        t.on_frame(&text_delta("msg_d", 1, "pong"));
        let events = t.on_frame(&json!({"type": "stream_event", "event": {"type": "message_delta", "delta": {"stop_reason": "end_turn"}}}));
        match &events[0] {
            DriverEvent::Message { item, text } => {
                assert_eq!(item, &t.item_for("message", "block:msg_d:1"));
                assert_eq!(text, "pong");
            }
            other => panic!("unexpected {other:?}"),
        }
        // `message_stop` afterwards must not emit again.
        assert!(t
            .on_frame(&json!({"type": "stream_event", "event": {"type": "message_stop"}}))
            .is_empty());
    }

    #[test]
    fn streamed_tool_input_json_is_finalized_at_block_stop() {
        let mut t = ClaudeTranslator::new("ext");
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "message_start", "message": {"id": "msg_ti"}}}));
        let start = t.on_frame(&json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 1, "content_block": {"type": "tool_use", "id": "toolu_ti", "name": "Bash", "input": {}}}}));
        assert!(
            matches!(&start[0], DriverEvent::ToolStart { call_id, .. } if call_id == "toolu_ti")
        );
        for part in ["{\"command\":", "\"echo ", "approval-test\"}"] {
            t.on_frame(&json!({"type": "stream_event", "event": {"type": "content_block_delta", "index": 1, "delta": {"type": "input_json_delta", "partial_json": part}}}));
        }
        let stop = t.on_frame(
            &json!({"type": "stream_event", "event": {"type": "content_block_stop", "index": 1}}),
        );
        match &stop[0] {
            DriverEvent::ToolUpdate {
                item,
                call_id,
                input,
                ..
            } => {
                assert_eq!(item, &t.item_for("tool", "toolu_ti"));
                assert_eq!(call_id, "toolu_ti");
                assert_eq!(
                    input.as_ref().unwrap()["command"],
                    json!("echo approval-test")
                );
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(
            t.tools.get("toolu_ti").unwrap().input["command"],
            json!("echo approval-test")
        );
    }

    #[test]
    fn assistant_frame_with_full_tool_input_emits_input_update() {
        let mut t = ClaudeTranslator::new("ext");
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "message_start", "message": {"id": "msg_fi"}}}));
        t.on_frame(&json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 0, "content_block": {"type": "tool_use", "id": "toolu_fi", "name": "Bash", "input": {}}}}));
        let events = t.on_frame(&json!({"type": "assistant", "message": {"id": "msg_fi", "model": "m", "content": [{"type": "tool_use", "id": "toolu_fi", "name": "Bash", "input": {"command": "echo hi"}}]}}));
        match &events[0] {
            DriverEvent::ToolUpdate {
                input,
                call_id,
                status,
                ..
            } => {
                assert_eq!(call_id, "toolu_fi");
                assert_eq!(status, "running");
                assert_eq!(input.as_ref().unwrap()["command"], json!("echo hi"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn todo_write_emits_plan() {
        let mut t = ClaudeTranslator::new("ext");
        let frame = json!({"type": "assistant", "message": {"id": "m", "model": "x", "content": [{"type": "tool_use", "id": "t1", "name": "TodoWrite", "input": {"todos": [{"content": "a", "status": "completed"}, {"content": "b", "status": "in_progress"}]}}]}});
        let events = t.on_frame(&frame);
        let steps = events.iter().find_map(|event| match event {
            DriverEvent::Plan { steps, .. } => Some(steps.clone()),
            _ => None,
        });
        let steps = steps.unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[1].title, "b");
        assert_eq!(steps[1].status, "in_progress");
    }

    #[test]
    fn limit_line_variants() {
        assert_eq!(
            claude_limit_line("Claude AI usage limit reached|1798000000"),
            Some("2026-12-23T04:26:40.000Z".to_string())
        );
        let line =
            claude_limit_line("You've hit your weekly limit · resets Nov 20 at 3pm").unwrap();
        assert!(line.contains("2026-11-20") || line.contains("T15:00:00"));
        assert!(claude_limit_line("hello").is_none());
        assert!(claude_limit_line("You've hit your session limit resets 3:30pm").is_some());
    }

    #[test]
    fn parse_resets_at_accepts_seconds_and_iso() {
        assert_eq!(
            parse_resets_at(Some(&json!(1798000000))),
            Some("2026-12-23T04:26:40.000Z".to_string())
        );
        assert_eq!(
            parse_resets_at(Some(&json!(1798000000000u64))),
            Some("2026-12-23T04:26:40.000Z".to_string())
        );
        assert_eq!(
            parse_resets_at(Some(&json!("2026-12-25T00:00:00Z"))),
            Some("2026-12-25T00:00:00.000Z".to_string())
        );
        assert_eq!(parse_resets_at(None), None);
    }
}

#[test]
fn aborted_streaming_result_is_an_interrupt_not_a_failure() {
    let mut t = ClaudeTranslator::new("ext-abort");
    let events = t.on_frame(&json!({
        "type": "result",
        "subtype": "error_during_execution",
        "is_error": true,
        "terminal_reason": "aborted_streaming",
        "errors": ["[ede_diagnostic] result_type=user"],
        "usage": {"input_tokens": 0, "output_tokens": 0}
    }));
    let end = events
        .iter()
        .find_map(|event| match event {
            DriverEvent::TurnEnd { outcome, error, .. } => Some((outcome.clone(), error.clone())),
            _ => None,
        })
        .expect("turn end");
    assert_eq!(end.0, "interrupted");
    assert!(end.1.is_none());
}
