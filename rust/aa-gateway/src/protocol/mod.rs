//! Protocol adapters: OpenAI Chat Completions, Anthropic Messages and Responses API.

use axum::response::sse::Event;
use serde_json::{json, Value};

use crate::error::{GatewayError, GatewayResult};
use crate::model::{
    ChatRequest, ChatResponse, ContentPart, Message, ModelEntry, ReasoningConfig, Role,
    StreamEvent, ToolCall, ToolDef, Usage,
};

fn value_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(""),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn image_part(url: &str, detail: Option<&str>) -> ContentPart {
    ContentPart::Image {
        url: url.to_string(),
        detail: detail.map(|d| d.to_string()),
    }
}

/// Parse an OpenAI `POST /v1/chat/completions` body.
pub fn parse_openai_chat(body: &Value, default_model: Option<&str>) -> GatewayResult<ChatRequest> {
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .or(default_model)
        .unwrap_or("")
        .to_string();
    if model.is_empty() {
        return Err(GatewayError::BadRequest("缺少 model 字段".into()));
    }
    let mut messages = Vec::new();
    if let Some(list) = body.get("messages").and_then(Value::as_array) {
        for raw in list {
            let mut message = Message {
                role: role_from_openai(raw.get("role").and_then(Value::as_str).unwrap_or("user")),
                content: Vec::new(),
                tool_calls: Vec::new(),
                tool_call_id: raw
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string()),
                name: raw
                    .get("name")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string()),
            };
            match raw.get("content") {
                Some(Value::String(text)) => message.content.push(ContentPart::text(text.clone())),
                Some(Value::Array(parts)) => {
                    for part in parts {
                        match part.get("type").and_then(Value::as_str).unwrap_or("") {
                            "text" | "input_text" | "output_text" => {
                                if let Some(text) = part.get("text").and_then(Value::as_str) {
                                    message.content.push(ContentPart::text(text));
                                }
                            }
                            "image_url" => {
                                let image = part.get("image_url");
                                let url = image
                                    .and_then(|i| i.get("url"))
                                    .or(image)
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                let detail =
                                    image.and_then(|i| i.get("detail")).and_then(Value::as_str);
                                if !url.is_empty() {
                                    message.content.push(image_part(url, detail));
                                }
                            }
                            "thinking" | "reasoning" => {
                                if let Some(text) = part.get("text").and_then(Value::as_str) {
                                    message.content.push(ContentPart::Thinking {
                                        text: text.to_string(),
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Some(Value::Null) | None => {}
                Some(other) => message.content.push(ContentPart::text(value_text(other))),
            }
            if let Some(reasoning) = raw
                .get("reasoning_content")
                .or_else(|| raw.get("reasoning"))
                .and_then(Value::as_str)
            {
                if !reasoning.is_empty() {
                    message.content.push(ContentPart::Thinking {
                        text: reasoning.to_string(),
                    });
                }
            }
            if let Some(calls) = raw.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    let id = call
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let function = call.get("function").cloned().unwrap_or(Value::Null);
                    message.tool_calls.push(ToolCall {
                        id,
                        name: function
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        arguments: function
                            .get("arguments")
                            .and_then(Value::as_str)
                            .unwrap_or("{}")
                            .to_string(),
                    });
                }
            }
            messages.push(message);
        }
    }
    let mut tools = Vec::new();
    if let Some(list) = body.get("tools").and_then(Value::as_array) {
        for tool in list {
            let function = tool.get("function").cloned().unwrap_or(Value::Null);
            let name = function.get("name").and_then(Value::as_str).unwrap_or("");
            if name.is_empty() {
                continue;
            }
            tools.push(ToolDef {
                name: name.to_string(),
                description: function
                    .get("description")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string()),
                parameters: function
                    .get("parameters")
                    .cloned()
                    .unwrap_or_else(|| json!({})),
            });
        }
    }
    let mut reasoning = ReasoningConfig::default();
    if let Some(effort) = body
        .get("reasoning_effort")
        .or_else(|| body.get("reasoning").and_then(|r| r.get("effort")))
        .and_then(Value::as_str)
    {
        if !effort.is_empty() {
            reasoning.effort = Some(effort.to_string());
        }
    }
    Ok(ChatRequest {
        model,
        messages,
        tools,
        tool_choice: body.get("tool_choice").cloned(),
        max_tokens: body
            .get("max_tokens")
            .or_else(|| body.get("max_completion_tokens"))
            .and_then(Value::as_u64)
            .map(|n| n as u32),
        temperature: body
            .get("temperature")
            .and_then(Value::as_f64)
            .map(|n| n as f32),
        top_p: body.get("top_p").and_then(Value::as_f64).map(|n| n as f32),
        stop: parse_stop(body.get("stop")),
        stream: body.get("stream").and_then(Value::as_bool).unwrap_or(false),
        reasoning,
    })
}

fn parse_stop(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(s)) => vec![s.clone()],
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(Value::as_str)
            .map(|s| s.to_string())
            .collect(),
        _ => Vec::new(),
    }
}

fn role_from_openai(role: &str) -> Role {
    match role {
        "system" => Role::System,
        "developer" => Role::Developer,
        "assistant" => Role::Assistant,
        "tool" => Role::Tool,
        _ => Role::User,
    }
}

fn text_of(parts: &[ContentPart]) -> String {
    parts
        .iter()
        .filter_map(|part| match part {
            ContentPart::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("")
}

fn thinking_of(parts: &[ContentPart]) -> String {
    parts
        .iter()
        .filter_map(|part| match part {
            ContentPart::Thinking { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("")
}

fn openai_usage(usage: &Usage) -> Value {
    json!({
        "prompt_tokens": usage.input_tokens,
        "completion_tokens": usage.output_tokens,
        "total_tokens": usage.total(),
        "prompt_tokens_details": {"cached_tokens": usage.cache_read_tokens},
        "completion_tokens_details": {"reasoning_tokens": usage.reasoning_tokens},
    })
}

/// Build the non-streaming OpenAI chat completion response.
pub fn openai_chat_response(response: &ChatResponse) -> Value {
    let text = text_of(&response.content);
    let mut message = json!({
        "role": "assistant",
        "content": text,
    });
    let reasoning = thinking_of(&response.content);
    if !reasoning.is_empty() {
        message["reasoning_content"] = json!(reasoning);
    }
    if !response.tool_calls.is_empty() {
        message["tool_calls"] = Value::Array(tool_calls_to_openai(&response.tool_calls));
        if text.is_empty() {
            message["content"] = Value::Null;
        }
    }
    let finish = if !response.tool_calls.is_empty() && response.finish_reason == "stop" {
        "tool_calls"
    } else {
        response.finish_reason.as_str()
    };
    json!({
        "id": response.id,
        "object": "chat.completion",
        "created": now_secs(),
        "model": response.model,
        "choices": [{
            "index": 0,
            "message": message,
            "finish_reason": finish,
        }],
        "usage": openai_usage(&response.usage),
    })
}

fn tool_calls_to_openai(calls: &[ToolCall]) -> Vec<Value> {
    calls
        .iter()
        .enumerate()
        .map(|(index, call)| {
            json!({
                "index": index,
                "id": if call.id.is_empty() { format!("call_{index}") } else { call.id.clone() },
                "type": "function",
                "function": {"name": call.name, "arguments": call.arguments},
            })
        })
        .collect()
}

/// Encode a unified stream event as an OpenAI SSE frame.
pub fn openai_stream_event(event: &StreamEvent, model: &str) -> Option<Event> {
    let data = match event {
        StreamEvent::Start { id, model } => json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": now_secs(),
            "model": model,
            "choices": [{"index": 0, "delta": {"role": "assistant", "content": ""}, "finish_reason": null}],
        }),
        StreamEvent::TextDelta { text } => chunk(model, json!({"content": text})),
        StreamEvent::ThinkingDelta { text } => chunk(model, json!({"reasoning_content": text})),
        StreamEvent::ToolCallStart { index, id, name } => chunk(
            model,
            json!({"tool_calls": [{"index": index, "id": id, "type": "function", "function": {"name": name, "arguments": ""}}]}),
        ),
        StreamEvent::ToolCallDelta { index, arguments } => chunk(
            model,
            json!({"tool_calls": [{"index": index, "function": {"arguments": arguments}}]}),
        ),
        StreamEvent::ToolCallEnd { .. } => return None,
        StreamEvent::Usage { usage } => json!({
            "id": format!("{model}-usage"),
            "object": "chat.completion.chunk",
            "created": now_secs(),
            "model": model,
            "choices": [],
            "usage": openai_usage(usage),
        }),
        StreamEvent::Done { finish_reason } => {
            let reason = if finish_reason == "stop" {
                "stop"
            } else {
                finish_reason.as_str()
            };
            json!({
                "id": format!("{model}-done"),
                "object": "chat.completion.chunk",
                "created": now_secs(),
                "model": model,
                "choices": [{"index": 0, "delta": {}, "finish_reason": reason}],
            })
        }
        StreamEvent::Error { message } => {
            json!({"error": {"message": message, "type": "upstream_error"}})
        }
    };
    Some(Event::default().data(data.to_string()))
}

fn chunk(model: &str, delta: Value) -> Value {
    json!({
        "id": format!("{model}-chunk"),
        "object": "chat.completion.chunk",
        "created": now_secs(),
        "model": model,
        "choices": [{"index": 0, "delta": delta, "finish_reason": null}],
    })
}

/// Parse an Anthropic `POST /v1/messages` body.
pub fn parse_anthropic_messages(body: &Value) -> GatewayResult<ChatRequest> {
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if model.is_empty() {
        return Err(GatewayError::BadRequest("缺少 model 字段".into()));
    }
    let mut messages = Vec::new();
    if let Some(system) = body.get("system") {
        let text = value_text(system);
        if !text.is_empty() {
            messages.push(Message {
                role: Role::System,
                content: vec![ContentPart::text(text)],
                tool_calls: Vec::new(),
                tool_call_id: None,
                name: None,
            });
        }
    }
    if let Some(list) = body.get("messages").and_then(Value::as_array) {
        for raw in list {
            let role = raw.get("role").and_then(Value::as_str).unwrap_or("user");
            let mut content = Vec::new();
            let mut tool_result_blocks = Vec::new();
            match raw.get("content") {
                Some(Value::String(text)) => content.push(ContentPart::text(text.clone())),
                Some(Value::Array(parts)) => {
                    for part in parts {
                        match part.get("type").and_then(Value::as_str).unwrap_or("") {
                            "text" => {
                                if let Some(text) = part.get("text").and_then(Value::as_str) {
                                    content.push(ContentPart::text(text));
                                }
                            }
                            "thinking" => {
                                if let Some(text) = part.get("thinking").and_then(Value::as_str) {
                                    content.push(ContentPart::Thinking {
                                        text: text.to_string(),
                                    });
                                }
                            }
                            "image" => {
                                let source = part.get("source").cloned().unwrap_or(Value::Null);
                                let media = source
                                    .get("media_type")
                                    .and_then(Value::as_str)
                                    .unwrap_or("image/png");
                                if let Some(data) = source.get("data").and_then(Value::as_str) {
                                    content.push(image_part(
                                        &format!("data:{media};base64,{data}"),
                                        None,
                                    ));
                                }
                            }
                            "tool_use" => {
                                let id = part
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let name = part
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let input = part.get("input").cloned().unwrap_or_else(|| json!({}));
                                messages.push(Message {
                                    role: Role::Assistant,
                                    content: vec![],
                                    tool_calls: vec![ToolCall {
                                        id,
                                        name,
                                        arguments: input.to_string(),
                                    }],
                                    tool_call_id: None,
                                    name: None,
                                });
                            }
                            "tool_result" => {
                                let id = part
                                    .get("tool_use_id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let text = value_text(part.get("content").unwrap_or(&Value::Null));
                                tool_result_blocks.push(Message {
                                    role: Role::Tool,
                                    content: vec![ContentPart::text(text)],
                                    tool_calls: vec![],
                                    tool_call_id: Some(id),
                                    name: None,
                                });
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            if !content.is_empty() || !raw.get("tool_calls").is_some() {
                let mut tool_calls = Vec::new();
                if let Some(calls) = raw.get("tool_calls").and_then(Value::as_array) {
                    for call in calls {
                        let function = call.get("function").cloned().unwrap_or(Value::Null);
                        tool_calls.push(ToolCall {
                            id: call
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            name: function
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            arguments: function
                                .get("arguments")
                                .and_then(Value::as_str)
                                .unwrap_or("{}")
                                .to_string(),
                        });
                    }
                }
                let message_role = match role {
                    "assistant" => Role::Assistant,
                    _ => Role::User,
                };
                if !content.is_empty() || !tool_calls.is_empty() {
                    messages.push(Message {
                        role: message_role,
                        content,
                        tool_calls,
                        tool_call_id: None,
                        name: None,
                    });
                }
            }
            messages.extend(tool_result_blocks);
        }
    }
    let mut tools = Vec::new();
    if let Some(list) = body.get("tools").and_then(Value::as_array) {
        for tool in list {
            let name = tool.get("name").and_then(Value::as_str).unwrap_or("");
            if name.is_empty() {
                continue;
            }
            tools.push(ToolDef {
                name: name.to_string(),
                description: tool
                    .get("description")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string()),
                parameters: tool
                    .get("input_schema")
                    .cloned()
                    .unwrap_or_else(|| json!({})),
            });
        }
    }
    let mut reasoning = ReasoningConfig::default();
    if let Some(effort) = body
        .get("output_config")
        .and_then(|c| c.get("effort"))
        .and_then(Value::as_str)
    {
        reasoning.effort = Some(effort.to_string());
    }
    if let Some(thinking) = body.get("thinking") {
        if thinking.get("type").and_then(Value::as_str) == Some("enabled")
            && reasoning.effort.is_none()
        {
            reasoning.effort = Some("high".into());
        }
        if thinking.get("type").and_then(Value::as_str) == Some("disabled") {
            reasoning.enabled = Some(false);
        }
    }
    Ok(ChatRequest {
        model,
        messages,
        tools,
        tool_choice: body.get("tool_choice").cloned(),
        max_tokens: body
            .get("max_tokens")
            .and_then(Value::as_u64)
            .map(|n| n as u32),
        temperature: body
            .get("temperature")
            .and_then(Value::as_f64)
            .map(|n| n as f32),
        top_p: body.get("top_p").and_then(Value::as_f64).map(|n| n as f32),
        stop: parse_stop(body.get("stop_sequences")),
        stream: body.get("stream").and_then(Value::as_bool).unwrap_or(false),
        reasoning,
    })
}

/// Build the non-streaming Anthropic message response.
pub fn anthropic_message_response(response: &ChatResponse) -> Value {
    let mut content = Vec::new();
    let thinking = thinking_of(&response.content);
    if !thinking.is_empty() {
        content.push(json!({"type": "thinking", "thinking": thinking}));
    }
    let text = text_of(&response.content);
    if !text.is_empty() || response.tool_calls.is_empty() {
        content.push(json!({"type": "text", "text": text}));
    }
    for call in &response.tool_calls {
        let input: Value = serde_json::from_str(&call.arguments)
            .unwrap_or_else(|_| json!({"raw": call.arguments}));
        content.push(json!({
            "type": "tool_use",
            "id": call.id,
            "name": call.name,
            "input": input,
        }));
    }
    let stop_reason = if !response.tool_calls.is_empty() {
        "tool_use"
    } else if response.finish_reason == "length" {
        "max_tokens"
    } else {
        "end_turn"
    };
    json!({
        "id": response.id,
        "type": "message",
        "role": "assistant",
        "model": response.model,
        "content": content,
        "stop_reason": stop_reason,
        "stop_sequence": null,
        "usage": {
            "input_tokens": response.usage.input_tokens,
            "output_tokens": response.usage.output_tokens,
            "cache_read_input_tokens": response.usage.cache_read_tokens,
            "cache_creation_input_tokens": response.usage.cache_write_tokens,
        },
    })
}

/// Encode a unified stream event as Anthropic SSE frames. Returns every frame
/// that event maps to (text deltas etc.).
pub fn anthropic_stream_events(event: &StreamEvent, model: &str, index: &mut usize) -> Vec<Event> {
    let mut out = Vec::new();
    match event {
        StreamEvent::Start {
            id,
            model: event_model,
        } => {
            *index = 0;
            out.push(
                Event::default().event("message_start").data(
                    json!({
                        "type": "message_start",
                        "message": {
                            "id": id,
                            "type": "message",
                            "role": "assistant",
                            "model": event_model,
                            "content": [],
                            "stop_reason": null,
                            "stop_sequence": null,
                            "usage": {"input_tokens": 0, "output_tokens": 0}
                        }
                    })
                    .to_string(),
                ),
            );
            out.push(
                Event::default().event("content_block_start").data(
                    json!({
                        "type": "content_block_start",
                        "index": 0,
                        "content_block": {"type": "thinking", "thinking": ""}
                    })
                    .to_string(),
                ),
            );
        }
        StreamEvent::ThinkingDelta { text } => {
            if *index == 0 {
                out.push(
                    Event::default().event("content_block_delta").data(
                        json!({
                            "type": "content_block_delta",
                            "index": 0,
                            "delta": {"type": "thinking_delta", "thinking": text}
                        })
                        .to_string(),
                    ),
                );
            }
        }
        StreamEvent::TextDelta { text } => {
            if *index == 0 {
                out.push(
                    Event::default().event("content_block_stop").data(
                        json!({
                            "type": "content_block_stop", "index": 0
                        })
                        .to_string(),
                    ),
                );
                *index = 1;
                out.push(
                    Event::default().event("content_block_start").data(
                        json!({
                            "type": "content_block_start",
                            "index": 1,
                            "content_block": {"type": "text", "text": ""}
                        })
                        .to_string(),
                    ),
                );
            }
            out.push(
                Event::default().event("content_block_delta").data(
                    json!({
                        "type": "content_block_delta",
                        "index": 1,
                        "delta": {"type": "text_delta", "text": text}
                    })
                    .to_string(),
                ),
            );
        }
        StreamEvent::ToolCallStart {
            index: tool_index,
            id,
            name,
        } => {
            if *index == 0 {
                out.push(
                    Event::default().event("content_block_stop").data(
                        json!({
                            "type": "content_block_stop", "index": 0
                        })
                        .to_string(),
                    ),
                );
                *index = 1;
            }
            let block_index = 1 + tool_index;
            out.push(
                Event::default().event("content_block_start").data(
                    json!({
                        "type": "content_block_start",
                        "index": block_index,
                        "content_block": {"type": "tool_use", "id": id, "name": name, "input": {}}
                    })
                    .to_string(),
                ),
            );
            let _ = model;
        }
        StreamEvent::ToolCallDelta {
            index: tool_index,
            arguments,
        } => {
            let block_index = 1 + tool_index;
            out.push(
                Event::default().event("content_block_delta").data(
                    json!({
                        "type": "content_block_delta",
                        "index": block_index,
                        "delta": {"type": "input_json_delta", "partial_json": arguments}
                    })
                    .to_string(),
                ),
            );
        }
        StreamEvent::ToolCallEnd { .. } => {}
        StreamEvent::Usage { usage } => {
            out.push(Event::default().event("message_delta").data(json!({
                "type": "message_delta",
                "delta": {"stop_reason": "end_turn", "stop_sequence": null},
                "usage": {"input_tokens": usage.input_tokens, "output_tokens": usage.output_tokens}
            }).to_string()));
        }
        StreamEvent::Done { finish_reason } => {
            let stop_reason = if finish_reason == "length" {
                "max_tokens"
            } else {
                "end_turn"
            };
            out.push(
                Event::default().event("message_delta").data(
                    json!({
                        "type": "message_delta",
                        "delta": {"stop_reason": stop_reason, "stop_sequence": null},
                        "usage": {"output_tokens": 0}
                    })
                    .to_string(),
                ),
            );
            out.push(
                Event::default().event("message_stop").data(
                    json!({
                        "type": "message_stop"
                    })
                    .to_string(),
                ),
            );
        }
        StreamEvent::Error { message } => {
            out.push(
                Event::default().event("error").data(
                    json!({
                        "type": "error",
                        "error": {"type": "api_error", "message": message}
                    })
                    .to_string(),
                ),
            );
        }
    }
    out
}

/// `POST /v1/messages/count_tokens` — approximate token counting.
pub fn count_tokens(request: &ChatRequest) -> u32 {
    let mut total: usize = 0;
    for message in &request.messages {
        for part in &message.content {
            match part {
                ContentPart::Text { text } | ContentPart::Thinking { text } => {
                    total += estimate_tokens(text)
                }
                ContentPart::Image { .. } => total += 1000,
            }
        }
        if !message.tool_calls.is_empty() {
            total +=
                estimate_tokens(&serde_json::to_string(&message.tool_calls).unwrap_or_default());
        }
    }
    for tool in &request.tools {
        total += estimate_tokens(&serde_json::to_string(tool).unwrap_or_default());
    }
    total.max(1) as u32
}

fn estimate_tokens(text: &str) -> usize {
    let chars = text.chars().count();
    let ascii = text.chars().filter(|c| c.is_ascii()).count();
    let non_ascii = chars - ascii;
    (ascii / 4) + non_ascii + 1
}

/// Parse an OpenAI Responses API `POST /v1/responses` body into our request.
pub fn parse_responses(body: &Value) -> GatewayResult<ChatRequest> {
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if model.is_empty() {
        return Err(GatewayError::BadRequest("缺少 model 字段".into()));
    }
    let mut messages = Vec::new();
    if let Some(instructions) = body.get("instructions").and_then(Value::as_str) {
        if !instructions.is_empty() {
            messages.push(Message {
                role: Role::System,
                content: vec![ContentPart::text(instructions)],
                tool_calls: Vec::new(),
                tool_call_id: None,
                name: None,
            });
        }
    }
    if let Some(input) = body.get("input") {
        match input {
            Value::String(text) => messages.push(Message {
                role: Role::User,
                content: vec![ContentPart::text(text.clone())],
                tool_calls: Vec::new(),
                tool_call_id: None,
                name: None,
            }),
            Value::Array(items) => {
                for item in items {
                    let item_type = item
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("message");
                    match item_type {
                        "function_call" => {
                            messages.push(Message {
                                role: Role::Assistant,
                                content: vec![],
                                tool_calls: vec![ToolCall {
                                    id: item
                                        .get("call_id")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string(),
                                    name: item
                                        .get("name")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string(),
                                    arguments: item
                                        .get("arguments")
                                        .and_then(Value::as_str)
                                        .unwrap_or("{}")
                                        .to_string(),
                                }],
                                tool_call_id: None,
                                name: None,
                            });
                        }
                        "function_call_output" => {
                            messages.push(Message {
                                role: Role::Tool,
                                content: vec![ContentPart::text(value_text(
                                    item.get("output").unwrap_or(&Value::Null),
                                ))],
                                tool_calls: vec![],
                                tool_call_id: item
                                    .get("call_id")
                                    .and_then(Value::as_str)
                                    .map(|s| s.to_string()),
                                name: None,
                            });
                        }
                        _ => {
                            let role = role_from_openai(
                                item.get("role").and_then(Value::as_str).unwrap_or("user"),
                            );
                            let mut content = Vec::new();
                            if let Some(parts) = item.get("content").and_then(Value::as_array) {
                                for part in parts {
                                    match part.get("type").and_then(Value::as_str).unwrap_or("") {
                                        "input_text" | "output_text" | "text" => {
                                            if let Some(text) =
                                                part.get("text").and_then(Value::as_str)
                                            {
                                                content.push(ContentPart::text(text));
                                            }
                                        }
                                        "input_image" => {
                                            if let Some(url) =
                                                part.get("image_url").and_then(Value::as_str)
                                            {
                                                content.push(image_part(url, None));
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            } else if let Some(text) = item.get("content").and_then(Value::as_str) {
                                content.push(ContentPart::text(text));
                            }
                            messages.push(Message {
                                role,
                                content,
                                tool_calls: Vec::new(),
                                tool_call_id: None,
                                name: None,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut tools = Vec::new();
    if let Some(list) = body.get("tools").and_then(Value::as_array) {
        for tool in list {
            if tool.get("type").and_then(Value::as_str) == Some("function") {
                let name = tool.get("name").and_then(Value::as_str).unwrap_or("");
                if name.is_empty() {
                    continue;
                }
                tools.push(ToolDef {
                    name: name.to_string(),
                    description: tool
                        .get("description")
                        .and_then(Value::as_str)
                        .map(|s| s.to_string()),
                    parameters: tool.get("parameters").cloned().unwrap_or_else(|| json!({})),
                });
            }
        }
    }
    Ok(ChatRequest {
        model,
        messages,
        tools,
        tool_choice: body.get("tool_choice").cloned(),
        max_tokens: body
            .get("max_output_tokens")
            .and_then(Value::as_u64)
            .map(|n| n as u32),
        temperature: body
            .get("temperature")
            .and_then(Value::as_f64)
            .map(|n| n as f32),
        top_p: body.get("top_p").and_then(Value::as_f64).map(|n| n as f32),
        stop: vec![],
        stream: body.get("stream").and_then(Value::as_bool).unwrap_or(false),
        reasoning: ReasoningConfig {
            effort: body
                .get("reasoning")
                .and_then(|r| r.get("effort"))
                .and_then(Value::as_str)
                .map(|s| s.to_string()),
            enabled: None,
        },
    })
}

/// Build the non-streaming Responses API object.
pub fn responses_object(response: &ChatResponse) -> Value {
    let mut output = Vec::new();
    let thinking = thinking_of(&response.content);
    if !thinking.is_empty() {
        output.push(json!({
            "type": "reasoning",
            "id": format!("rs_{}", response.id),
            "summary": [{"type": "summary_text", "text": thinking}],
        }));
    }
    let text = text_of(&response.content);
    if !text.is_empty() || response.tool_calls.is_empty() {
        output.push(json!({
            "type": "message",
            "id": format!("msg_{}", response.id),
            "role": "assistant",
            "status": "completed",
            "content": [{"type": "output_text", "text": text, "annotations": []}],
        }));
    }
    for call in &response.tool_calls {
        output.push(json!({
            "type": "function_call",
            "id": format!("fc_{}", call.id),
            "call_id": call.id,
            "name": call.name,
            "arguments": call.arguments,
            "status": "completed",
        }));
    }
    json!({
        "id": response.id,
        "object": "response",
        "created_at": now_secs(),
        "status": "completed",
        "model": response.model,
        "output": output,
        "output_text": text,
        "usage": {
            "input_tokens": response.usage.input_tokens,
            "output_tokens": response.usage.output_tokens,
            "total_tokens": response.usage.total(),
            "input_tokens_details": {"cached_tokens": response.usage.cache_read_tokens},
            "output_tokens_details": {"reasoning_tokens": response.usage.reasoning_tokens},
        },
    })
}

/// Encode a unified stream event as Responses API SSE frames.
pub fn responses_stream_events(event: &StreamEvent, model: &str) -> Vec<Event> {
    let mut out = Vec::new();
    match event {
        StreamEvent::Start { id, .. } => {
            out.push(Event::default().event("response.created").data(json!({
                "type": "response.created",
                "response": {"id": id, "object": "response", "status": "in_progress", "model": model, "output": []}
            }).to_string()));
        }
        StreamEvent::TextDelta { text } => {
            out.push(
                Event::default().event("response.output_text.delta").data(
                    json!({
                        "type": "response.output_text.delta",
                        "delta": text,
                        "output_index": 0,
                    })
                    .to_string(),
                ),
            );
        }
        StreamEvent::ThinkingDelta { text } => {
            out.push(
                Event::default()
                    .event("response.reasoning_summary_text.delta")
                    .data(
                        json!({
                            "type": "response.reasoning_summary_text.delta",
                            "delta": text,
                            "output_index": 0,
                        })
                        .to_string(),
                    ),
            );
        }
        StreamEvent::ToolCallStart { index, id, name } => {
            out.push(Event::default().event("response.output_item.added").data(json!({
                "type": "response.output_item.added",
                "output_index": index,
                "item": {"type": "function_call", "id": format!("fc_{id}"), "call_id": id, "name": name, "arguments": ""}
            }).to_string()));
        }
        StreamEvent::ToolCallDelta { index, arguments } => {
            out.push(
                Event::default()
                    .event("response.function_call_arguments.delta")
                    .data(
                        json!({
                            "type": "response.function_call_arguments.delta",
                            "output_index": index,
                            "delta": arguments,
                        })
                        .to_string(),
                    ),
            );
        }
        StreamEvent::ToolCallEnd { index } => {
            out.push(
                Event::default()
                    .event("response.function_call_arguments.done")
                    .data(
                        json!({
                            "type": "response.function_call_arguments.done",
                            "output_index": index,
                        })
                        .to_string(),
                    ),
            );
        }
        StreamEvent::Usage { .. } => {}
        StreamEvent::Done { .. } => {
            out.push(Event::default().event("response.completed").data(json!({
                "type": "response.completed",
                "response": {"id": "gateway", "object": "response", "status": "completed", "model": model, "output": []}
            }).to_string()));
        }
        StreamEvent::Error { message } => {
            out.push(
                Event::default().event("error").data(
                    json!({
                        "type": "error",
                        "message": message,
                    })
                    .to_string(),
                ),
            );
        }
    }
    out
}

/// Serialize the `/v1/models` list in the shape the existing 8326 gateway uses.
pub fn models_response(models: &[ModelEntry]) -> Value {
    json!({
        "object": "list",
        "data": models.iter().map(|m| json!({
            "id": m.id,
            "object": m.object,
            "created": m.created,
            "owned_by": m.owned_by,
            "name": m.name,
            "input": m.input,
            "reasoning": m.reasoning,
        })).collect::<Vec<_>>(),
    })
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openai_request_parses_tools_and_images() {
        let body = json!({
            "model": "trae/m1",
            "messages": [
                {"role": "user", "content": [
                    {"type": "text", "text": "look"},
                    {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAA"}}
                ]},
                {"role": "tool", "tool_call_id": "c1", "content": "ok"}
            ],
            "tools": [{"type": "function", "function": {"name": "f", "parameters": {"type": "object"}}}],
            "max_tokens": 10
        });
        let request = parse_openai_chat(&body, None).unwrap();
        assert_eq!(request.model, "trae/m1");
        assert_eq!(request.messages.len(), 2);
        assert_eq!(request.messages[0].content.len(), 2);
        assert_eq!(request.tools[0].name, "f");
        assert_eq!(request.max_tokens, Some(10));
    }

    #[test]
    fn anthropic_request_parses_tool_use_and_result() {
        let body = json!({
            "model": "raccoon/m1",
            "max_tokens": 20,
            "system": "be brief",
            "messages": [
                {"role": "assistant", "content": [{"type": "tool_use", "id": "t1", "name": "tool", "input": {"a": 1}}]},
                {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "done"}, {"type": "text", "text": "next"}]}
            ],
            "tools": [{"name": "tool", "input_schema": {"type": "object"}}]
        });
        let request = parse_anthropic_messages(&body).unwrap();
        assert_eq!(request.messages.len(), 4);
        assert_eq!(request.tools[0].name, "tool");
        assert!(request.messages.iter().any(|m| m.role == Role::Tool));
    }

    #[test]
    fn models_response_has_compat_shape() {
        let entry = ModelEntry::new("trae/m1", "trae", "Model One", vec!["text".into()], true);
        let value = models_response(&[entry]);
        assert_eq!(value["object"], "list");
        let item = &value["data"][0];
        for key in [
            "id",
            "object",
            "created",
            "owned_by",
            "name",
            "input",
            "reasoning",
        ] {
            assert!(item.get(key).is_some(), "missing {key}");
        }
    }

    #[test]
    fn count_tokens_nonzero() {
        let request = ChatRequest {
            model: "m".into(),
            messages: vec![Message {
                role: Role::User,
                content: vec![ContentPart::text("hello world")],
                tool_calls: vec![],
                tool_call_id: None,
                name: None,
            }],
            ..Default::default()
        };
        assert!(count_tokens(&request) > 0);
    }
}
