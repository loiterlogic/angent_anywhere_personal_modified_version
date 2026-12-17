//! Streaming DSH/Raccoon/Codex/Antigravity JSONL usage parsers, kept faithful
//! to the Python `connector/usage/{dsh,raccoon,codex,antigravity}.py`
//! allowlisted projections.

use super::record::{
    call, count, label, timestamp, tool_counts, workspace, CallInput, ToolCounts, UsageRecord,
};
use serde_json::{Map, Value};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParserKind {
    Dsh,
    Raccoon,
    Codex,
    Antigravity,
}

/// Antigravity `PROJECT` comes from `conversation_summaries.db`; the parser is
/// created with the resolved workspace so streamed rows stay stateless.
pub struct ParserState {
    kind: ParserKind,
    session: Option<String>,
    project: Option<String>,
    model: Option<String>,
    channel: Option<String>,
    /// Codex cumulative-total dedupe and rich/legacy mirror ordering.
    last_total: HashMap<String, [Option<i64>; 6]>,
    rich: Vec<(String, UsageRecord)>,
    legacy: Vec<(String, String, UsageRecord)>,
    /// Antigravity turn tracking.
    turn: Option<String>,
    user_step: Option<i64>,
}

impl ParserState {
    pub fn new(kind: ParserKind) -> Self {
        Self {
            kind,
            session: None,
            project: None,
            model: None,
            channel: None,
            last_total: HashMap::new(),
            rich: Vec::new(),
            legacy: Vec::new(),
            turn: None,
            user_step: None,
        }
    }

    pub fn with_context(
        kind: ParserKind,
        session: Option<String>,
        project: Option<String>,
    ) -> Self {
        let mut parser = Self::new(kind);
        parser.session = session;
        parser.project = project;
        parser
    }

    pub fn set_session(&mut self, session: String) {
        self.session = Some(session);
    }

    pub fn process(&mut self, row: &Value) -> Option<UsageRecord> {
        let object = row.as_object()?;
        match self.kind {
            ParserKind::Dsh => self.process_dsh(object),
            ParserKind::Raccoon => self.process_raccoon(object),
            ParserKind::Codex => self.process_codex(object),
            ParserKind::Antigravity => self.process_antigravity(object),
        }
    }

    fn process_dsh(&mut self, row: &Map<String, Value>) -> Option<UsageRecord> {
        let kind = row.get("type").and_then(Value::as_str);
        let empty = Map::new();
        let data = row.get("data").and_then(Value::as_object).unwrap_or(&empty);
        match kind {
            Some("session") => {
                self.session = label(row.get("id"), 256);
                self.project = workspace(row.get("cwd"));
                self.model = None;
                self.channel = None;
            }
            Some("model/selection") | Some("request/context") => {
                if let Some(model) = label(data.get("model"), 256) {
                    self.model = Some(model);
                }
                if let Some(channel) = label(data.get("provider"), 256) {
                    self.channel = Some(channel);
                }
            }
            Some("request/header") => {
                let config = data
                    .get("header")
                    .and_then(Value::as_object)
                    .and_then(|header| header.get("config"))
                    .and_then(Value::as_object);
                if let Some(config) = config {
                    if let Some(model) = label(config.get("model"), 256) {
                        self.model = Some(model);
                    }
                    if let Some(channel) = label(config.get("provider"), 256) {
                        self.channel = Some(channel);
                    }
                }
            }
            Some("assistant/message") => {
                let session = self.session.clone()?;
                let seq = count(row.get("seq"))?;
                let at = timestamp(row.get("time"))?;
                let usage = data.get("usage").and_then(Value::as_object)?;
                if usage.is_empty() {
                    return None;
                }
                let message = data.get("message").and_then(Value::as_object);
                let (replies, tools) = match message.and_then(|value| value.get("content")) {
                    Some(Value::Array(parts)) => {
                        let objects: Vec<&Map<String, Value>> =
                            parts.iter().filter_map(Value::as_object).collect();
                        let replies = i64::from(objects.iter().any(|part| {
                            part.get("type").and_then(Value::as_str) == Some("text")
                                && truthy(part.get("text"))
                        }));
                        let names = objects
                            .iter()
                            .filter(|part| {
                                part.get("type").and_then(Value::as_str) == Some("tool-call")
                            })
                            .map(|part| {
                                part.get("name").and_then(Value::as_str).map(str::to_string)
                            });
                        (Some(replies), Some(tool_counts(names)))
                    }
                    _ => (None, None),
                };
                let turn = count(data.get("turn"))
                    .map(|value| value.to_string())
                    .or_else(|| label(data.get("turn"), 256));
                let tokens = [
                    count(usage.get("inputTokens")),
                    count(usage.get("outputTokens")),
                    count(usage.get("cacheReadTokens")),
                    count(usage.get("cacheWriteTokens")),
                    count(usage.get("reasoningTokens")),
                ];
                return Some(call(CallInput {
                    tool: "dsh",
                    session: &session,
                    event: seq,
                    at,
                    project: self.project.clone(),
                    model: self.model.clone(),
                    turn,
                    channel: self.channel.clone(),
                    tokens,
                    replies,
                    tools,
                }));
            }
            _ => {}
        }
        None
    }

    fn process_raccoon(&mut self, row: &Map<String, Value>) -> Option<UsageRecord> {
        let kind = row.get("type").and_then(Value::as_str);
        let empty = Map::new();
        let data = row.get("data").and_then(Value::as_object).unwrap_or(&empty);
        match kind {
            Some("session") => {
                self.session = label(row.get("id"), 256);
                self.project = workspace(row.get("cwd"));
                self.model = None;
            }
            Some("request/header") => {
                let config = data
                    .get("header")
                    .and_then(Value::as_object)
                    .and_then(|header| header.get("config"))
                    .and_then(Value::as_object);
                if let Some(config) = config {
                    if let Some(model) = label(config.get("model"), 256) {
                        self.model = Some(model);
                    }
                }
            }
            Some("assistant/message") => {
                let session = self.session.clone()?;
                let seq = count(row.get("seq"))?;
                let at = timestamp(row.get("time"))?;
                let message = data.get("message").and_then(Value::as_object);
                let usage = message
                    .and_then(|value| value.get("usage"))
                    .and_then(Value::as_object)?;
                if usage.is_empty() {
                    return None;
                }
                let tools = match message.and_then(|value| value.get("tool_calls")) {
                    Some(Value::Array(calls)) => {
                        let names = calls.iter().map(|item| {
                            item.as_object()
                                .and_then(|object| object.get("function"))
                                .and_then(Value::as_object)
                                .and_then(|function| function.get("name"))
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        });
                        Some(tool_counts(names))
                    }
                    _ => None,
                };
                let turn = count(data.get("turn")).map(|value| value.to_string());
                let replies = message
                    .and_then(|value| value.get("content"))
                    .map(|content| i64::from(truthy(Some(content))));
                let tokens = [
                    count(usage.get("prompt_tokens")),
                    count(usage.get("completion_tokens")),
                    count(usage.get("cached_tokens")),
                    None,
                    None,
                ];
                return Some(call(CallInput {
                    tool: "raccoon",
                    session: &session,
                    event: seq,
                    at,
                    project: self.project.clone(),
                    model: self.model.clone(),
                    turn,
                    channel: None,
                    tokens,
                    replies,
                    tools,
                }));
            }
            _ => {}
        }
        None
    }

    /// Codex rollout rows. Mirrors `usage/codex.py` including the rich/legacy
    /// mirror ordering (last rich write wins, legacy rows keyed by record id).
    fn process_codex(&mut self, row: &Map<String, Value>) -> Option<UsageRecord> {
        let kind = row.get("type").and_then(Value::as_str);
        let payload = row.get("payload").and_then(Value::as_object);
        let payload = payload?;
        let subtype = payload.get("type").and_then(Value::as_str);
        match kind {
            Some("session_meta") => {
                if let Some(id) = label(payload.get("id"), 256) {
                    self.session = Some(id);
                }
                if let Some(project) = workspace(payload.get("cwd")) {
                    self.project = Some(project);
                }
                if let Some(channel) = label(payload.get("model_provider"), 256) {
                    self.channel = Some(channel);
                }
                if let Some(model) = label(payload.get("model"), 256) {
                    self.model = Some(model);
                }
                return None;
            }
            Some("turn_context") => {
                if let Some(turn) = label(payload.get("turn_id"), 256) {
                    self.turn = Some(turn);
                }
                if let Some(project) = workspace(payload.get("cwd")) {
                    self.project = Some(project);
                }
                if let Some(model) = label(payload.get("model"), 256) {
                    self.model = Some(model);
                }
                if let Some(channel) = label(payload.get("model_provider"), 256) {
                    self.channel = Some(channel);
                }
                return None;
            }
            Some("event_msg") if matches!(subtype, Some("task_started" | "turn_started")) => {
                if let Some(turn) = label(payload.get("turn_id"), 256) {
                    self.turn = Some(turn);
                }
                return None;
            }
            Some("token_usage_record") | Some("event_msg") if self.session.is_some() => {}
            _ => return None,
        }
        if subtype != Some("token_count") && kind != Some("token_usage_record") {
            return None;
        }
        let modern = kind == Some("token_usage_record");
        let session = self.session.clone()?;
        if modern {
            if let Some(thread) = payload.get("thread_id").and_then(Value::as_str) {
                if thread != session {
                    return None;
                }
            }
        }
        let info = payload.get("info").and_then(Value::as_object);
        let usage = codex_totals(if modern {
            payload.get("usage")
        } else {
            info.and_then(|value| value.get("last_token_usage"))
        })?;
        let total = codex_totals(if modern {
            payload.get("thread_token_usage")
        } else {
            info.and_then(|value| value.get("total_token_usage"))
        });
        let at = timestamp(row.get("timestamp"))?;
        let native_turn = label(payload.get("turn_id"), 256).or_else(|| self.turn.clone());
        let mut identity = if modern {
            label(payload.get("response_id"), 256)
        } else {
            None
        };
        if !modern {
            if let Some(total) = total {
                if self.last_total.get(&session) == Some(&total) {
                    // Codex can repeat the last usage and unchanged cumulative counters.
                    return None;
                }
                self.last_total.insert(session.clone(), total);
            }
        }
        if identity.is_none() {
            let ordinal = count(row.get("ordinal"));
            let sums = total.unwrap_or(usage);
            let digest = codex_identity(ordinal, &at, &sums);
            identity = Some(format!("token:{digest}"));
        }
        let [input_tokens, output, cache_read, cache_write, reasoning, _] = usage;
        let uncached = input_tokens.map(|value| value - cache_read.unwrap_or(0));
        let mut record = call(CallInput {
            tool: "codex",
            session: &session,
            event: 0,
            at,
            project: self.project.clone(),
            model: self.model.clone(),
            turn: native_turn,
            channel: self.channel.clone(),
            tokens: [uncached, output, cache_read, cache_write, reasoning],
            replies: None,
            tools: None,
        });
        let identity = identity.unwrap_or_default();
        record.id = codex_mirror_id(&session, &identity);
        if modern && total.is_none() {
            return Some(record);
        }
        let key = codex_mirror_key(&session, &total.unwrap_or([None; 6]));
        if modern {
            if let Some(existing) = self
                .rich
                .iter_mut()
                .find(|(existing_key, _)| *existing_key == key)
            {
                existing.1 = record;
            } else {
                self.rich.push((key, record));
            }
        } else {
            let id = record.id.clone();
            if let Some((_, existing_key, existing_record)) = self
                .legacy
                .iter_mut()
                .find(|(existing_id, _, _)| *existing_id == id)
            {
                *existing_key = key;
                *existing_record = record;
            } else {
                self.legacy.push((id, key, record));
            }
        }
        None
    }

    /// Antigravity transcript rows (`PLANNER_RESPONSE` with token counts).
    fn process_antigravity(&mut self, row: &Map<String, Value>) -> Option<UsageRecord> {
        let kind = row.get("type").and_then(Value::as_str);
        let step = count(row.get("step_index"))?;
        if kind == Some("USER_INPUT") {
            self.user_step = Some(step);
            self.turn = label(row.get("turn_id"), 256);
            return None;
        }
        if kind != Some("PLANNER_RESPONSE")
            || matches!(
                row.get("status").and_then(Value::as_str),
                Some("RUNNING" | "PENDING" | "STREAMING")
            )
        {
            return None;
        }
        let at = timestamp(row.get("created_at"))?;
        let tokens = [
            count(row.get("input_tokens")),
            count(row.get("output_tokens")),
            count(row.get("cache_read_tokens")),
            count(row.get("cache_write_tokens")),
            count(row.get("reasoning_tokens")),
        ];
        if tokens.iter().all(Option::is_none) {
            return None;
        }
        let session = self.session.clone()?;
        let mut native_turn = label(row.get("turn_id"), 256).or_else(|| self.turn.clone());
        if native_turn.is_none() {
            native_turn = self.user_step.map(|value| value.to_string());
        }
        let tools = row
            .get("tool_calls")
            .and_then(Value::as_array)
            .map(|calls| {
                tool_counts(calls.iter().map(|item| {
                    item.as_object()
                        .and_then(|object| object.get("name"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                }))
            });
        let replies = i64::from(
            row.get("content")
                .is_some_and(|content| truthy(Some(content))),
        );
        let mut record = call(CallInput {
            tool: "antigravity",
            session: &session,
            event: step,
            at,
            project: self.project.clone(),
            model: label(row.get("model"), 256),
            turn: native_turn,
            channel: None,
            tokens,
            replies: Some(replies),
            tools,
        });
        // Python `call()` hashes (session, step); the model is not part of the id.
        record.tool = "antigravity".to_string();
        Some(record)
    }

    /// True when at least one pending record is buffered by the mirror pass.
    pub fn has_pending_mirrors(&self) -> bool {
        !self.rich.is_empty() || !self.legacy.is_empty()
    }

    /// Flush the Codex mirror pass in Python ordering: rich rows by insertion
    /// then legacy rows whose mirror key was not satisfied.
    pub fn take_mirror_records(&mut self) -> Vec<UsageRecord> {
        let mut rich_keys: Vec<String> = Vec::with_capacity(self.rich.len());
        let mut out = Vec::new();
        for (key, record) in self.rich.drain(..) {
            rich_keys.push(key);
            out.push(record);
        }
        for (_, key, record) in self.legacy.drain(..) {
            if !rich_keys.contains(&key) {
                out.push(record);
            }
        }
        out
    }
}

fn codex_totals(value: Option<&Value>) -> Option<[Option<i64>; 6]> {
    let usage = value?.as_object()?;
    if usage.is_empty() {
        return None;
    }
    let keys = [
        "input_tokens",
        "output_tokens",
        "cached_input_tokens",
        "cache_write_input_tokens",
        "reasoning_output_tokens",
        "total_tokens",
    ];
    Some([
        count(usage.get(keys[0])),
        count(usage.get(keys[1])),
        count(usage.get(keys[2])),
        count(usage.get(keys[3])),
        count(usage.get(keys[4])),
        count(usage.get(keys[5])),
    ])
}

/// Python `stable_id(first, *(-1 for None))`: keeps an integer ordinal as a
/// JSON number and falls back to the quoted timestamp.
fn codex_identity(ordinal: Option<i64>, at: &str, totals: &[Option<i64>; 6]) -> String {
    let first = ordinal
        .map(|value| value.to_string())
        .unwrap_or_else(|| crate::usage::record::json_string_ascii(at));
    let counts: Vec<String> = totals
        .iter()
        .map(|value| {
            value
                .map(|item| item.to_string())
                .unwrap_or_else(|| "-1".to_string())
        })
        .collect();
    let payload = format!("[{first},{}]", counts.join(","));
    crate::usage::record::sha256_hex(payload.as_bytes())
}

fn codex_mirror_id(session: &str, identity: &str) -> String {
    let payload = format!(
        "[{},{}]",
        crate::usage::record::json_string_ascii(session),
        crate::usage::record::json_string_ascii(identity)
    );
    crate::usage::record::sha256_hex(payload.as_bytes())
}

/// Python `json.dumps((session, totals))` with None rendered as null.
fn codex_mirror_key(session: &str, totals: &[Option<i64>; 6]) -> String {
    let counts: Vec<String> = totals
        .iter()
        .map(|value| {
            value
                .map(|item| item.to_string())
                .unwrap_or_else(|| "null".to_string())
        })
        .collect();
    format!(
        "[{},[{}]]",
        crate::usage::record::json_string_ascii(session),
        counts.join(",")
    )
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(number)) => number.as_f64().map(|value| value != 0.0).unwrap_or(false),
        Some(Value::String(value)) => !value.is_empty(),
        Some(Value::Array(value)) => !value.is_empty(),
        Some(Value::Object(value)) => !value.is_empty(),
    }
}

#[allow(dead_code)]
fn _assert_tool_counts_type(_: ToolCounts) {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dsh_fixture() -> Vec<Value> {
        vec![
            json!({"type": "session", "id": "sess-1", "cwd": "/work/project"}),
            json!({"type": "request/header", "data": {"header": {"config": {"model": "gpt-5", "provider": "openai"}}}}),
            json!({
                "type": "assistant/message",
                "seq": 3,
                "time": "2026-01-01T00:00:02Z",
                "data": {
                    "turn": 2,
                    "usage": {"inputTokens": 10, "outputTokens": 5, "cacheReadTokens": 2},
                    "message": {"content": [
                        {"type": "text", "text": "hello"},
                        {"type": "tool-call", "name": "read_file"},
                        {"type": "tool-call", "name": "bash"}
                    ]}
                }
            }),
            // Empty usage is skipped.
            json!({"type": "assistant/message", "seq": 4, "time": "2026-01-01T00:00:03Z", "data": {"usage": {}}}),
        ]
    }

    #[test]
    fn dsh_projection_matches_python_fields() {
        let mut parser = ParserState::new(ParserKind::Dsh);
        let records: Vec<_> = dsh_fixture()
            .iter()
            .filter_map(|row| parser.process(row))
            .collect();
        assert_eq!(records.len(), 1);
        let record = &records[0];
        assert_eq!(record.tool, "dsh");
        assert_eq!(record.session_id.as_deref(), Some("sess-1"));
        assert_eq!(record.project.as_deref(), Some("/work/project"));
        assert_eq!(record.model.as_deref(), Some("gpt-5"));
        assert_eq!(record.channel.as_deref(), Some("openai"));
        assert_eq!(record.turn_id.as_deref(), Some("2"));
        assert_eq!(record.at, "2026-01-01T00:00:02Z");
        assert_eq!(record.input_tokens, Some(10));
        assert_eq!(record.output_tokens, Some(5));
        assert_eq!(record.cache_read_tokens, Some(2));
        assert_eq!(record.replies, Some(1));
        assert_eq!(record.tool_calls, Some(2));
        assert_eq!(record.file_reads, Some(1));
        assert_eq!(record.shell_commands, Some(1));
        assert_eq!(
            record.id,
            "97842c8abaec5d2142d872328e4479a42909d90b46fb1d1b072aa1a3450df75c"
        );
    }

    #[test]
    fn raccoon_projection_matches_python_fields() {
        let mut parser = ParserState::new(ParserKind::Raccoon);
        let rows = [
            json!({"type": "session", "id": "r-sess", "cwd": "/tmp/work"}),
            json!({"type": "request/header", "data": {"header": {"config": {"model": "raccoon-1"}}}}),
            json!({
                "type": "assistant/message",
                "seq": 9,
                "time": "2026-01-01T00:00:05+00:00",
                "data": {
                    "turn": "t1",
                    "message": {
                        "content": "done",
                        "usage": {"prompt_tokens": 20, "completion_tokens": 7, "cached_tokens": 3},
                        "tool_calls": [{"function": {"name": "execute_command"}}]
                    }
                }
            }),
        ];
        let record = rows
            .iter()
            .filter_map(|row| parser.process(row))
            .next()
            .expect("record");
        assert_eq!(record.tool, "raccoon");
        assert_eq!(record.session_id.as_deref(), Some("r-sess"));
        assert_eq!(record.project.as_deref(), Some("/tmp/work"));
        assert_eq!(record.model.as_deref(), Some("raccoon-1"));
        assert_eq!(record.turn_id, None);
        assert_eq!(record.input_tokens, Some(20));
        assert_eq!(record.output_tokens, Some(7));
        assert_eq!(record.cache_read_tokens, Some(3));
        assert_eq!(record.cache_write_tokens, None);
        assert_eq!(record.reasoning_tokens, None);
        assert_eq!(record.replies, Some(1));
        assert_eq!(record.tool_calls, Some(1));
        assert_eq!(record.shell_commands, Some(1));
    }

    #[test]
    fn codex_projection_matches_python_fields() {
        let mut parser = ParserState::new(ParserKind::Codex);
        let rows = [
            json!({"type": "session_meta", "payload": {"id": "codex-1", "cwd": "/work/c", "model": "gpt-5", "model_provider": "openai"}}),
            json!({"type": "turn_context", "payload": {"turn_id": "turn-1", "cwd": "/work/c", "model": "gpt-5", "model_provider": "openai"}}),
            json!({"type": "event_msg", "payload": {"type": "task_started", "turn_id": "turn-1"}}),
            json!({
                "type": "event_msg", "ordinal": 7, "timestamp": "2026-01-01T00:00:02Z",
                "payload": {"type": "token_count", "info": {"last_token_usage": {"input_tokens": 100, "output_tokens": 20, "cached_input_tokens": 30, "cache_write_input_tokens": 5, "reasoning_output_tokens": 7, "total_tokens": 120}}}
            }),
        ];
        let mut out = Vec::new();
        for row in &rows {
            if let Some(record) = parser.process(row) {
                out.push(record);
            }
        }
        out.extend(parser.take_mirror_records());
        assert_eq!(out.len(), 1);
        let record = &out[0];
        assert_eq!(record.tool, "codex");
        assert_eq!(record.session_id.as_deref(), Some("codex-1"));
        assert_eq!(record.project.as_deref(), Some("/work/c"));
        assert_eq!(record.model.as_deref(), Some("gpt-5"));
        assert_eq!(record.channel.as_deref(), Some("openai"));
        assert_eq!(record.turn_id.as_deref(), Some("turn-1"));
        assert_eq!(record.input_tokens, Some(70));
        assert_eq!(record.output_tokens, Some(20));
        assert_eq!(record.cache_read_tokens, Some(30));
        assert_eq!(record.cache_write_tokens, Some(5));
        assert_eq!(record.reasoning_tokens, Some(7));
        assert_eq!(record.calls, Some(1));
    }

    #[test]
    fn antigravity_projection_matches_python_fields() {
        let mut parser = ParserState::with_context(
            ParserKind::Antigravity,
            Some("session-uuid".to_string()),
            Some("/work/a".to_string()),
        );
        let rows = [
            json!({"type": "USER_INPUT", "step_index": 1, "turn_id": "turn-1"}),
            json!({
                "type": "PLANNER_RESPONSE", "step_index": 2, "created_at": "2026-01-01T00:00:05Z",
                "input_tokens": 11, "output_tokens": 4, "cache_read_tokens": 2,
                "tool_calls": [{"name": "read_file"}], "content": "done"
            }),
            json!({"type": "PLANNER_RESPONSE", "step_index": 3, "status": "RUNNING"}),
        ];
        let mut out: Vec<UsageRecord> = rows.iter().filter_map(|row| parser.process(row)).collect();
        assert_eq!(out.len(), 1);
        let record = out.pop().unwrap();
        assert_eq!(record.tool, "antigravity");
        assert_eq!(record.project.as_deref(), Some("/work/a"));
        assert_eq!(record.session_id.as_deref(), Some("session-uuid"));
        assert_eq!(record.turn_id.as_deref(), Some("turn-1"));
        assert_eq!(record.input_tokens, Some(11));
        assert_eq!(record.output_tokens, Some(4));
        assert_eq!(record.file_reads, Some(1));
        assert_eq!(record.replies, Some(1));
    }
}
