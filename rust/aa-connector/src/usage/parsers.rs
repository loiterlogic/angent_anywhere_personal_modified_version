//! Streaming DSH/Raccoon JSONL usage parsers, kept faithful to the Python
//! `connector/usage/{dsh,raccoon}.py` allowlisted projections.

use super::record::{
    call, count, label, timestamp, tool_counts, workspace, CallInput, ToolCounts, UsageRecord,
};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParserKind {
    Dsh,
    Raccoon,
}

pub struct ParserState {
    kind: ParserKind,
    session: Option<String>,
    project: Option<String>,
    model: Option<String>,
    channel: Option<String>,
}

impl ParserState {
    pub fn new(kind: ParserKind) -> Self {
        Self {
            kind,
            session: None,
            project: None,
            model: None,
            channel: None,
        }
    }

    pub fn process(&mut self, row: &Value) -> Option<UsageRecord> {
        let object = row.as_object()?;
        match self.kind {
            ParserKind::Dsh => self.process_dsh(object),
            ParserKind::Raccoon => self.process_raccoon(object),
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
}
