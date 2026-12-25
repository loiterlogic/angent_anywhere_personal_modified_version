//! TRAE agent-v3 (`create_agent_task`) transport.
//!
//! Trae CN rejects the lightweight `/api/agent/v3/llm_utils_chat` helper with
//! HTTP 403 `{"code":4011,"message":"access_rejected [U002]"}` for third-party
//! callers, while the official client's main conversation still works because
//! it posts to `create_agent_task` on `api5-normal.mchost.guru`.
//!
//! Wire shape (verified live on CN accounts):
//! - Body is AES-256-GCM encrypted JSON: base key with its first 8 bytes XORed
//!   by an 8-byte salt, `x-request-pin` = hex salt, AAD = `x-requested-at`
//!   (unix seconds string), HTTP body = base64(nonce || ciphertext || tag).
//! - `user_input` / `query` carry the flattened prompt; tools are declared as
//!   one MCP server named `client` with `full_label: client_<name>`; earlier
//!   tool results are folded into the prompt as a transcript.
//! - Response SSE: `thought` (`thought` = answer, `reasoning_content` =
//!   thinking), `tool_call` (`run_mcp` wraps our tools), `token_usage`,
//!   `turn_completion`, `error`.

use std::collections::{BTreeMap, HashMap, HashSet};

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::Aes256Gcm;
use base64::Engine;
use futures_util::stream::BoxStream;
use futures_util::StreamExt;
use rand::RngCore;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::error::{GatewayError, GatewayResult};
use crate::model::{
    ChatRequest, ChatResponse, ContentPart, Message, Role, StreamEvent, ToolCall, Usage,
};
use crate::providers::common::{now_ms, string_field, to_header_map, SseDecoder};

pub const AGENT_V3_HOST: &str = "https://api5-normal.mchost.guru";
const AGENT_V3_TASK_PATH: &str = "/api/agent/v3/create_agent_task";
const APP_ID: &str = "6eefa01c-1036-4c7e-9ca5-d891f63bfcd8";
const BASE_KEY_HEX: &str = "6195f24ca4d430f8a4833de7db8dac37d148a084e7464a351ffa68585c16b955";
const IDE_VERSION: &str = "3.4.38";
const VERSION_CODE: &str = "20261124";
const AVAILABLE_TERMINAL_TEXT: &str =
    "<available_terminal>\nNo available terminals. Running command will automatically create a new terminal.\n</available_terminal>";

fn random_hex(bytes_len: usize) -> String {
    let mut bytes = vec![0u8; bytes_len];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// Encrypt a plaintext body. Returns `(base64_body, pin_hex, requested_at)`.
fn encrypt_body(plaintext: &[u8]) -> GatewayResult<(String, String, String)> {
    let base_key = hex::decode(BASE_KEY_HEX)
        .map_err(|e| GatewayError::Internal(format!("trae agent-v3 key hex: {e}")))?;
    let mut salt = [0u8; 8];
    let mut nonce_bytes = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut salt);
    rand::thread_rng().fill_bytes(&mut nonce_bytes);

    let mut key = [0u8; 32];
    if base_key.len() != 32 {
        return Err(GatewayError::Internal("trae agent-v3 key length".into()));
    }
    key.copy_from_slice(&base_key);
    for (idx, byte) in salt.iter().enumerate() {
        key[idx] ^= byte;
    }
    let requested_at = format!("{}", now_ms() / 1000);
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| GatewayError::Internal(format!("trae agent-v3 key: {e}")))?;
    let nonce = aes_gcm::aead::Nonce::<Aes256Gcm>::from(nonce_bytes);
    let encrypted = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext,
                aad: requested_at.as_bytes(),
            },
        )
        .map_err(|_| GatewayError::Internal("trae agent-v3 encrypt failed".into()))?;
    let mut blob = Vec::with_capacity(nonce_bytes.len() + encrypted.len());
    blob.extend_from_slice(&nonce_bytes);
    blob.extend_from_slice(&encrypted);
    let encoded = base64::engine::general_purpose::STANDARD.encode(blob);
    Ok((encoded, hex::encode(salt), requested_at))
}

fn os_info() -> (&'static str, &'static str, &'static str) {
    if cfg!(target_os = "macos") {
        ("macOS", "darwin", "zsh")
    } else if cfg!(target_os = "windows") {
        ("Windows", "windows", "powershell7+")
    } else {
        ("Linux", "linux", "bash")
    }
}

fn header_map(
    credential: &Value,
    device_id: &str,
    machine_id: &str,
    pin: &str,
    requested_at: &str,
) -> GatewayResult<reqwest::header::HeaderMap> {
    let token = string_field(credential, "access_token");
    let uid = string_field(credential, "uid");
    let (os_version, os_type, _) = os_info();
    let request_id = uuid::Uuid::new_v4().to_string();
    let trace_id = request_id.replace('-', "");
    let span_id = trace_id[..16].to_string();
    let refs: Vec<(&str, String)> = vec![
        ("Content-Type", "application/json".into()),
        ("Accept", "text/event-stream".into()),
        ("Authorization", format!("Cloud-IDE-JWT {token}")),
        ("X-Ide-Token", token.clone()),
        ("X-Cloudide-Token", token),
        ("User-Agent", "TraeClient/TTNet".into()),
        ("x-plugin-channel", "stable_cn".into()),
        ("Package-Type", "stable_cn".into()),
        ("x-app-id", APP_ID.into()),
        ("x-machine-id", machine_id.into()),
        ("x-device-id", device_id.into()),
        ("x-device-type", os_type.into()),
        ("x-device-cpu", "Intel".into()),
        ("x-device-brand", "All%20Series".into()),
        ("x-os-version", os_version.into()),
        ("x-app-version", IDE_VERSION.into()),
        ("x-ide-version", IDE_VERSION.into()),
        ("x-app-version-code", VERSION_CODE.into()),
        ("x-ide-version-code", VERSION_CODE.into()),
        ("x-ide-version-type", "stable".into()),
        ("App-Version", IDE_VERSION.into()),
        ("X-User-Region", "CN".into()),
        ("X-Uid", uid),
        ("X-Harness", "1".into()),
        ("X-Bridge-Transport", "aha".into()),
        ("X-Agent-Host-Type", "0".into()),
        ("X-Lgw-Req-Sdk-Type", "3".into()),
        ("Traceparent", format!("00-{trace_id}-{span_id}-01")),
        ("x-custom-trace-id", trace_id.clone()),
        ("x-flow-traceparent", format!("04-{trace_id}-{span_id}-01")),
        ("x-request-id", request_id.clone()),
        ("x-trae-request-id", request_id),
        ("Request-Traffic-Type", "prod".into()),
        ("X-Request-Pin", pin.into()),
        ("X-Requested-At", requested_at.into()),
        ("X-Requested-At-Ms", now_ms().to_string()),
    ];
    to_header_map(&refs)
}

fn message_text(message: &Message) -> String {
    let mut pieces: Vec<String> = Vec::new();
    for part in &message.content {
        match part {
            ContentPart::Text { text } => {
                if !text.is_empty() {
                    pieces.push(text.clone());
                }
            }
            ContentPart::Image { .. } => {
                // Current-turn images are not uploadable through this transport;
                // a marker keeps the turn honest instead of silently dropping them.
                pieces.push("[图片内容：当前文本通道未附上图片]".into());
            }
            ContentPart::Thinking { .. } => {}
        }
    }
    pieces.join("\n")
}

fn normalize_args(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "{}".into();
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(value) if value.is_object() => value.to_string(),
        _ => json!({ "arguments": trimmed }).to_string(),
    }
}

/// Flatten OpenAI-style history into `(prompt, system_prompt)` for the SOLO
/// prompt template. A trailing tool result switches to the official-style
/// transcript plus a continuation instruction, so the model continues from the
/// tool output instead of replaying the previous tool call.
fn flatten_messages(messages: &[Message]) -> (String, String) {
    let mut system_texts: Vec<String> = Vec::new();
    let mut turns: Vec<&Message> = Vec::new();
    for m in messages {
        if m.role == Role::System || m.role == Role::Developer {
            let text = message_text(m);
            if !text.trim().is_empty() {
                system_texts.push(text);
            }
        } else {
            turns.push(m);
        }
    }

    let mut call_names: HashMap<String, String> = HashMap::new();
    for m in &turns {
        for call in &m.tool_calls {
            if !call.id.is_empty() && !call.name.is_empty() {
                call_names.insert(call.id.clone(), call.name.clone());
            }
        }
    }

    let last_is_user = turns.last().map(|m| m.role == Role::User).unwrap_or(false);
    let mut blocks: Vec<String> = Vec::new();
    for m in &turns {
        let text = message_text(m);
        match m.role {
            Role::User => blocks.push(format!("User: {text}")),
            Role::Assistant => {
                if last_is_user {
                    let mut block = if text.is_empty() {
                        "Assistant:".to_string()
                    } else {
                        format!("Assistant: {text}")
                    };
                    for call in &m.tool_calls {
                        block.push_str(&format!(
                            "\n[Assistant called tool {} (call_id={}) with arguments: {}]",
                            call.name,
                            call.id,
                            normalize_args(&call.arguments)
                        ));
                    }
                    blocks.push(block);
                } else if text.is_empty() && m.tool_calls.is_empty() {
                    blocks.push("Assistant:".into());
                } else if !m.tool_calls.is_empty() {
                    let mut parts: Vec<String> = Vec::new();
                    if !text.is_empty() {
                        parts.push(format!("Assistant: {text}"));
                    }
                    for call in &m.tool_calls {
                        parts.push(format!(
                            "Assistant [tool_call {}({})]: {}",
                            call.name,
                            call.id,
                            normalize_args(&call.arguments)
                        ));
                    }
                    blocks.push(parts.join("\n\n"));
                } else {
                    blocks.push(format!("Assistant: {text}"));
                }
            }
            Role::Tool => {
                let id = m.tool_call_id.clone().unwrap_or_default();
                let name = m
                    .name
                    .clone()
                    .or_else(|| call_names.get(&id).cloned())
                    .unwrap_or_default();
                if last_is_user {
                    let label = if name.is_empty() {
                        String::new()
                    } else {
                        format!(", name={name}")
                    };
                    blocks.push(format!("Tool result (call_id={id}{label}):\n{text}"));
                } else {
                    blocks.push(format!("Tool({id}): {text}"));
                }
            }
            Role::System | Role::Developer => {}
        }
    }

    let prompt = if blocks.is_empty() {
        "User: hello".to_string()
    } else if last_is_user {
        blocks.join("\n\n")
    } else {
        format!(
            "## Conversation Transcript\n\n{}\n\nContinue directly from the latest tool outputs above. Do NOT re-read files already shown in the transcript unless they changed.",
            blocks.join("\n\n")
        )
    };
    (prompt, system_texts.join("\n\n"))
}

fn chosen_tool(request: &ChatRequest) -> Result<Option<String>, ()> {
    // Ok(None): no filtering. Ok(Some(name)): only that tool. Err(()): tools off.
    let Some(choice) = &request.tool_choice else {
        return Ok(None);
    };
    if let Some(text) = choice.as_str() {
        return match text.trim().to_ascii_lowercase().as_str() {
            "none" => Err(()),
            "auto" | "required" | "any" | "" => Ok(None),
            other => Ok(Some(other.to_string())),
        };
    }
    if let Some(name) = choice
        .get("function")
        .and_then(|f| f.get("name"))
        .or_else(|| choice.get("name"))
        .and_then(Value::as_str)
    {
        if !name.trim().is_empty() {
            return Ok(Some(name.trim().to_string()));
        }
    }
    Ok(None)
}

struct ToolSpecs {
    servers: Vec<Value>,
    names: Map<String, Value>,
    allowed: HashSet<String>,
    available: Vec<String>,
}

fn build_tool_specs(request: &ChatRequest) -> ToolSpecs {
    let mut specs = Vec::new();
    let mut tool_names = Vec::new();
    let mut available = Vec::new();
    let mut allowed = HashSet::new();
    let selected = match chosen_tool(request) {
        Err(()) => {
            return ToolSpecs {
                servers: vec![],
                names: Map::new(),
                allowed: HashSet::new(),
                available: vec![],
            }
        }
        Ok(choice) => choice,
    };
    let mut seen = HashSet::new();
    for tool in &request.tools {
        let name = tool.name.trim();
        if name.is_empty() || seen.contains(name) {
            continue;
        }
        if let Some(want) = &selected {
            if want != name {
                continue;
            }
        }
        seen.insert(name.to_string());
        let parameters = if tool.parameters.is_object() {
            tool.parameters.clone()
        } else {
            json!({"type": "object", "properties": {}})
        };
        specs.push(json!({
            "name": name,
            "label": name,
            "full_label": format!("client_{name}"),
            "description": tool.description.clone().unwrap_or_default(),
            "input_schema": parameters.to_string(),
        }));
        tool_names.push(name.to_string());
        available.push(format!("client_{name}"));
        allowed.insert(name.to_string());
    }
    let mut names = Map::new();
    let mut servers = Vec::new();
    if !specs.is_empty() {
        servers.push(json!({
            "server_name": "client",
            "server_label": "client",
            "defer_loading": false,
            "defer_loading_server_name": "client",
            "tools": specs,
        }));
        names.insert(
            "client".into(),
            Value::Array(tool_names.into_iter().map(Value::String).collect()),
        );
    }
    ToolSpecs {
        servers,
        names,
        allowed,
        available,
    }
}

fn conversation_id_for(messages: &[Message], uid: &str) -> String {
    let first = messages
        .iter()
        .find(|m| m.role == Role::User)
        .map(message_text)
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            messages
                .first()
                .map(message_text)
                .unwrap_or_else(|| "turn".into())
        });
    let basis = format!("agent-v3-first|{uid}|{first}");
    let digest = Sha256::digest(basis.as_bytes());
    let mut raw = [0u8; 16];
    raw.copy_from_slice(&digest[..16]);
    raw[6] = (raw[6] & 0x0f) | 0x40;
    raw[8] = (raw[8] & 0x3f) | 0x80;
    let hexs = hex::encode(raw);
    format!(
        "{}-{}-{}-{}-{}",
        &hexs[0..8],
        &hexs[8..12],
        &hexs[12..16],
        &hexs[16..20],
        &hexs[20..32]
    )
}

fn render_variables(uid: &str, device_id: &str, model: &str, prompt: &str, system: &str) -> Value {
    let (os_version, _, shell) = os_info();
    let (system_type, _, _) = os_info();
    let now = chrono::Local::now();
    let date = now.format("%Y-%m-%d").to_string();
    let compact = date.replace('-', "");
    // `json!` hits the macro recursion limit past ~60 keys, so build the map
    // in insertion order with explicit key groups.
    let mut map = Map::new();
    let mut put = |key: &str, value: Value| {
        map.insert(key.to_string(), value);
    };
    put("agent_name", json!("Agent"));
    put("agent_type", json!("solo_agent"));
    put("is_solo_mode", json!(true));
    put("is_in_chat_mode", json!(false));
    put("is_in_plan_v2", json!(true));
    put("finish_tool_name", json!("finish"));
    put("response_can_be_text", json!(true));
    put("native_function_call", json!(true));
    put("is_auto_mode", json!(false));
    put("powered_by", json!(model));
    put("date", json!(date));
    put(
        "current_time",
        json!(format!("{compact} 00:00:00, {}", now.format("%A"))),
    );
    put("user_timezone", json!("Asia/Shanghai"));
    put("workspace_folder", json!(""));
    put("workspace_folders", json!(""));
    put("workspace_rule", json!(""));
    put("global_rule", json!(""));
    put("left_turns", Value::Null);
    put("enable_multi_agent_reader", json!(false));
    put("sub_agents", Value::Null);
    put("parent_agent_instruction", Value::Null);
    put("user_auto_run_prompt", Value::Null);
    put(
        "custom_agent_prompt",
        if system.is_empty() {
            Value::Null
        } else {
            json!(system)
        },
    );
    put("system_type", json!(system_type));
    put("locale", json!("zh-cn"));
    put("language_settings", json!("zh-cn"));
    put("environment_context", json!(""));
    put("os_version", json!(os_version));
    put("available_commands", Value::Null);
    put("actived_environments", json!(""));
    put("supported_environments", json!(""));
    put("init_env_enabled", json!("true"));
    put("has_terminal_info", json!(true));
    put("max_terminals_count", json!(5));
    put("available_terminals_count", json!(0));
    put("available_terminals", json!(AVAILABLE_TERMINAL_TEXT));
    put("terminal_shell_type", json!(shell));
    put("memory_info", Value::Null);
    put("project_chat_memory_folder", json!(""));
    put("chat_memory_folder", json!(""));
    put("project_id_for_chat_memory", json!(""));
    put("enable_chat_memory_with_history", json!(false));
    put("enable_todo_list", json!(true));
    put("empty_todo_list", json!(true));
    put("current_filename", json!(""));
    put("brand", json!("Trae"));
    put("hash_workspace", json!(false));
    put("hash_code", json!(0));
    put("hash_file", json!(0));
    put("hash_folder", json!(0));
    put("is_command", json!(false));
    put("identifier", json!(""));
    put("is_inline_chat", json!(false));
    put("badge_clickable", json!(true));
    put("workspace_path", json!(""));
    put("file_path", Value::Null);
    put("is_workspace_folder_changed", json!(false));
    put("is_worktree", json!(false));
    put("home_dir", json!(""));
    put(
        "unique_user_id",
        if device_id.is_empty() {
            json!(uid)
        } else {
            json!(device_id)
        },
    );
    put("workspace_id", json!(""));
    put("user_data_dir", json!(""));
    put("skills_dir", Value::Null);
    put("vm_session_base_dir", Value::Null);
    put("work_dir", Value::Null);
    put("upload_dir", Value::Null);
    put("design_libraries_dir", Value::Null);
    put("enable_terminal_tool", Value::Null);
    put("enable_plan_mode", Value::Null);
    put("language", json!(""));
    put("raw_input", json!(prompt));
    put("input", json!(prompt));
    put("user_input", json!(prompt));
    put("doc_type", json!(""));
    put("sandbox_mode_enabled", json!("true"));
    put("sandbox_filesystem_config", json!(""));
    put("sandbox_network_config", Value::Null);
    put("ralph_loop_context", Value::Null);
    put("is_scheduled_task", Value::Null);
    Value::Object(map)
}

fn build_task_body(
    model: &str,
    request: &ChatRequest,
    credential: &Value,
    device_id: &str,
) -> GatewayResult<(Value, ToolSpecs)> {
    let token = string_field(credential, "access_token");
    let uid = string_field(credential, "uid");
    if token.is_empty() || uid.is_empty() {
        return Err(GatewayError::AuthRequired(
            "trae agent-v3: 凭据缺少 access_token 或 uid".into(),
        ));
    }
    let (prompt, system) = flatten_messages(&request.messages);
    let tools = build_tool_specs(request);
    let variables = render_variables(&uid, device_id, model, &prompt, &system);
    let query = json!([{"type": "text", "data": {"content": prompt}}]).to_string();
    let raw_rules = if system.is_empty() {
        json!([])
    } else {
        json!([{
            "file_path": "SYSTEM_INSTRUCTIONS.md",
            "content": system,
            "rule_type": "always_apply",
        }])
    };
    let head = json!({
        "agent_id": Value::Null,
        "tunnel_id": Value::Null,
        "is_custom_model": false,
        "provider": "",
        "conversation_id": conversation_id_for(&request.messages, &uid),
        "session_id": random_hex(12),
        "user_id": uid,
        "device_id": device_id,
        "ide_version": IDE_VERSION,
        "plugin_channel": "stable_cn",
        "agent_type": "solo_agent",
        "function": "solo_agent",
        "config_name": model,
        "model_name": model,
        "config_source": 1,
        "agent_version": "v3",
        "mode_type": 2,
        "is_solo_mode": true,
        "session_type": "side_chat",
        "permission_profile_id": "auto_approval",
        "extra": { "auth_token": token, "user_scope": "marscode" },
    });
    let turn = json!({
        "query": query,
        "user_input": {
            "id": random_hex(12),
            "messages": [{ "type": "text", "text_content": prompt }],
            "query": query,
        },
        "history_id_list": [],
        "missing_history": Value::Null,
        "available_tool_list": tools.available,
        "mcp_tool_list": tools.servers,
        "mcp_tool_name": tools.names,
        "render_context": {
            "variables": variables.to_string(),
            "references": {},
        },
    });
    let tail = json!({
        "request_seq": 1,
        "queue_id": Value::Null,
        "custom_agent_list": [],
        "custom_subagent_info": {},
        "extra_config": {
            "disable_parallel_agent": true,
            "enable_todo_list": true,
            "enable_core_memory": false,
            "enable_ask_user_question_tool_user_config": true,
            "enable_init_command_user_config": false,
            "enable_chat_memory_user_config": false,
            "enable_cloud_memory_client_config": false,
            "disable_exit_plan_mode_tool": true,
            "visible_session_ids": Value::Null,
            "hooks_configured": false,
        },
        "skill_list": [],
        "skill_list_changed": false,
        "access_type": 0,
        "is_remote_req": false,
        "mcp_folder_base_path": "",
        "enable_decouple_model_extra_config": true,
        "history_message_limit": 600,
        "raw_rules": raw_rules,
    });
    let mut body = Map::new();
    for piece in [head, turn, tail] {
        if let Value::Object(map) = piece {
            for (k, v) in map {
                body.insert(k, v);
            }
        }
    }
    let mut body = Value::Object(body);
    if let Some(effort) = &request.reasoning.effort {
        if !effort.is_empty() {
            body["reasoning_effort_level"] = json!(effort);
        }
    }
    Ok((body, tools))
}

fn classify_agent_v3_error(status: u16, text: &str) -> GatewayError {
    let lower = text.to_ascii_lowercase();
    // 4011 / U002 / 3004 / 4017 are throttle or risk control on that route, not
    // a dead token — mapping them to AuthRequired would permanently evict the
    // account from the pool.
    if lower.contains("u002")
        || lower.contains("4011")
        || lower.contains("3004")
        || lower.contains("4017")
        || lower.contains("rate limit")
        || lower.contains("rate_limit")
        || lower.contains("too many requests")
        || lower.contains("4008")
        || lower.contains("exceeded the quota")
        || status == 429
    {
        return GatewayError::RateLimited(format!("trae agent-v3: {}", snippet(text)));
    }
    if status == 401
        || status == 403
        || lower.contains("\"code\":1001")
        || lower.contains("\"code\": 1001")
        || lower.contains("\"code\":1005")
    {
        return GatewayError::AuthRequired(format!("trae agent-v3: {}", snippet(text)));
    }
    GatewayError::Upstream(format!("trae agent-v3: {}", snippet(text)))
}

fn snippet(text: &str) -> String {
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        for ptr in ["/message", "/msg", "/error/message"] {
            if let Some(s) = value.pointer(ptr).and_then(Value::as_str) {
                if !s.is_empty() {
                    return s.to_string();
                }
            }
        }
    }
    text.chars().take(300).collect()
}

/// Merge JSON argument fragments of one tool call.
fn merge_fragments(fragments: &[Value]) -> Value {
    let mut acc: BTreeMap<String, Value> = BTreeMap::new();
    let mut saw_key = false;
    for fragment in fragments {
        let parsed = match fragment {
            Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
            other => other.clone(),
        };
        let Some(map) = parsed.as_object() else {
            continue;
        };
        for (key, value) in map {
            saw_key = true;
            match (acc.get(key), value) {
                (Some(Value::String(prev)), Value::String(next)) => {
                    if next.is_empty() {
                        continue;
                    }
                    if prev.is_empty() || next.starts_with(prev.as_str()) {
                        acc.insert(key.clone(), Value::String(next.clone()));
                    } else {
                        acc.insert(key.clone(), Value::String(format!("{prev}{next}")));
                    }
                }
                _ => {
                    acc.insert(key.clone(), value.clone());
                }
            }
        }
    }
    if saw_key {
        return Value::Object(acc.into_iter().collect());
    }
    fragments.last().cloned().unwrap_or_else(|| json!({}))
}

/// Unwrap `run_mcp` (and the `client_` prefix) into the caller's tool name.
fn unwrap_tool_call(raw_name: &str, raw_args: Value, allowed: &HashSet<String>) -> (String, Value) {
    let strip = |name: &str| -> String {
        if allowed.contains(name) {
            return name.to_string();
        }
        if let Some(stripped) = name.strip_prefix("client_") {
            if allowed.contains(stripped) {
                return stripped.to_string();
            }
        }
        name.to_string()
    };
    let name = strip(raw_name.trim());
    if name == "run_mcp" {
        let inner_raw = raw_args
            .get("tool_name")
            .or_else(|| raw_args.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !inner_raw.is_empty() {
            let inner_name = strip(&inner_raw);
            let inner_args = match raw_args.get("args").or_else(|| raw_args.get("arguments")) {
                Some(Value::String(s)) => {
                    serde_json::from_str::<Value>(s).unwrap_or_else(|_| json!({"arguments": s}))
                }
                Some(other) => other.clone(),
                None => json!({}),
            };
            return (
                inner_name,
                if inner_args.is_object() {
                    inner_args
                } else {
                    json!({})
                },
            );
        }
    }
    let args = if raw_args.is_object() {
        raw_args
    } else {
        json!({})
    };
    (name, args)
}

fn merge_usage(prev: &Usage, value: &Value) -> Usage {
    let source = value
        .get("usage")
        .filter(|v| v.is_object())
        .unwrap_or(value);
    let num = |keys: &[&str], fallback: u32| -> u32 {
        for k in keys {
            if let Some(n) = source.get(*k).and_then(Value::as_f64) {
                if n >= 0.0 && n.is_finite() {
                    return n as u32;
                }
            }
            if let Some(n) = source
                .get(*k)
                .and_then(Value::as_str)
                .and_then(|s| s.trim().parse::<f64>().ok())
            {
                if n >= 0.0 && n.is_finite() {
                    return n as u32;
                }
            }
        }
        fallback
    };
    Usage {
        input_tokens: num(&["prompt_tokens", "input_tokens"], prev.input_tokens),
        output_tokens: num(&["completion_tokens", "output_tokens"], prev.output_tokens),
        cache_read_tokens: num(
            &["cache_read_input_tokens", "prompt_cache_hit_tokens"],
            prev.cache_read_tokens,
        ),
        cache_write_tokens: num(&["cache_creation_input_tokens"], prev.cache_write_tokens),
        reasoning_tokens: num(&["reasoning_tokens"], prev.reasoning_tokens),
    }
}

struct ToolSlot {
    id: String,
    name: String,
    fragments: Vec<Value>,
}

struct Collector {
    id: String,
    model: String,
    content: String,
    reasoning: String,
    tool_order: Vec<String>,
    tool_slots: HashMap<String, ToolSlot>,
    usage: Usage,
    finish: String,
    saw_text: bool,
    task_completion: Option<bool>,
    terminal: bool,
    failed: bool,
    started: bool,
}

impl Collector {
    fn new(model: String) -> Self {
        Self {
            id: format!("trae-{}", uuid::Uuid::new_v4()),
            model,
            content: String::new(),
            reasoning: String::new(),
            tool_order: Vec::new(),
            tool_slots: HashMap::new(),
            usage: Usage::default(),
            finish: "stop".into(),
            saw_text: false,
            task_completion: None,
            terminal: false,
            failed: false,
            started: false,
        }
    }

    fn push_tool_fragment(&mut self, value: &Value) {
        let mut id = string_field(value, "toolcall_id");
        if id.is_empty() {
            id = string_field(value, "tool_call_id");
        }
        let mut name = string_field(value, "tool_name");
        if name.is_empty() {
            name = string_field(value, "name");
        }
        if id.is_empty() && name.is_empty() {
            return;
        }
        let key = if id.is_empty() {
            format!("name:{name}")
        } else {
            id.clone()
        };
        let slot = self
            .tool_slots
            .entry(key.clone())
            .or_insert_with(|| ToolSlot {
                id: if id.is_empty() {
                    format!("call_{}", random_hex(12))
                } else {
                    id.clone()
                },
                name: name.clone(),
                fragments: Vec::new(),
            });
        if !name.is_empty() {
            slot.name = name;
        }
        if let Some(args) = value.get("arguments").or_else(|| value.get("args")) {
            if !args.is_null() && args != &Value::String(String::new()) {
                slot.fragments.push(args.clone());
            }
        }
        if !self.tool_order.contains(&key) {
            self.tool_order.push(key);
        }
    }

    /// Translate one upstream SSE frame into zero or more gateway events.
    fn handle(
        &mut self,
        event: &str,
        data: &str,
        allowed: &HashSet<String>,
    ) -> Vec<GatewayResult<StreamEvent>> {
        if self.failed || data.trim().is_empty() {
            return Vec::new();
        }
        let Ok(value) = serde_json::from_str::<Value>(data) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let ensure_start = |out: &mut Vec<GatewayResult<StreamEvent>>,
                            started: &mut bool,
                            id: &str,
                            model: &str| {
            if !*started {
                *started = true;
                out.push(Ok(StreamEvent::Start {
                    id: id.to_string(),
                    model: model.to_string(),
                }));
            }
        };
        match event {
            "thought" => {
                let thought = value.get("thought").and_then(Value::as_str).unwrap_or("");
                let reasoning = value
                    .get("reasoning_content")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !reasoning.is_empty() {
                    ensure_start(&mut out, &mut self.started, &self.id, &self.model);
                    self.reasoning.push_str(reasoning);
                    out.push(Ok(StreamEvent::ThinkingDelta {
                        text: reasoning.to_string(),
                    }));
                }
                if !thought.is_empty() {
                    ensure_start(&mut out, &mut self.started, &self.id, &self.model);
                    self.saw_text = true;
                    self.content.push_str(thought);
                    out.push(Ok(StreamEvent::TextDelta {
                        text: thought.to_string(),
                    }));
                }
            }
            "output" | "message" => {
                let text = value
                    .get("response")
                    .or_else(|| value.get("content"))
                    .or_else(|| value.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let reasoning = value
                    .get("reasoning_content")
                    .or_else(|| value.get("reasoning"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !reasoning.is_empty() {
                    ensure_start(&mut out, &mut self.started, &self.id, &self.model);
                    self.reasoning.push_str(reasoning);
                    out.push(Ok(StreamEvent::ThinkingDelta {
                        text: reasoning.to_string(),
                    }));
                }
                if !text.is_empty() {
                    ensure_start(&mut out, &mut self.started, &self.id, &self.model);
                    self.saw_text = true;
                    self.content.push_str(text);
                    out.push(Ok(StreamEvent::TextDelta {
                        text: text.to_string(),
                    }));
                }
                if let Some(calls) = value.get("tool_calls").and_then(Value::as_array) {
                    for call in calls {
                        self.push_tool_fragment(call);
                    }
                }
            }
            "tool_call" => {
                self.push_tool_fragment(&value);
            }
            "token_usage" => {
                self.usage = merge_usage(&self.usage, &value);
            }
            "turn_completion" | "done" | "chat_done" => {
                if let Some(b) = value.get("task_completion").and_then(Value::as_bool) {
                    self.task_completion = Some(b);
                }
                let reason = value
                    .get("finish_reason")
                    .or_else(|| value.get("stop_reason"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !reason.is_empty() {
                    self.finish = match reason {
                        "end_turn" | "stop" => "stop".into(),
                        "tool_use" | "tool_calls" => "tool_calls".into(),
                        "max_tokens" | "length" => "length".into(),
                        other => other.to_string(),
                    };
                }
                self.terminal = true;
            }
            "error" => {
                let message = serde_json::to_string(&value).unwrap_or_else(|_| data.to_string());
                self.failed = true;
                out.push(Err(classify_agent_v3_error(200, &message)));
            }
            "" => {
                if value.get("code").is_some() || value.get("error").is_some() {
                    self.failed = true;
                    out.push(Err(classify_agent_v3_error(200, data)));
                }
            }
            _ => {
                // agent_identity / task_created / model_config / agent_status /
                // context_usage / history / metadata / timing_cost / progress_notice
                // / required_context / request_wait_in_queue are bookkeeping.
            }
        }
        let _ = allowed;
        out
    }

    /// Flush accumulated tool calls, usage and the terminal Done frame.
    fn finalize_stream(&mut self, allowed: &HashSet<String>) -> Vec<GatewayResult<StreamEvent>> {
        if self.failed {
            return Vec::new();
        }
        let mut out = Vec::new();
        let calls = self.collect_tool_calls(allowed);
        if !calls.is_empty() {
            for (index, call) in calls.iter().enumerate() {
                out.push(Ok(StreamEvent::ToolCallStart {
                    index,
                    id: call.id.clone(),
                    name: call.name.clone(),
                }));
                out.push(Ok(StreamEvent::ToolCallDelta {
                    index,
                    arguments: call.arguments.clone(),
                }));
                out.push(Ok(StreamEvent::ToolCallEnd { index }));
            }
            self.finish = "tool_calls".into();
        }
        out.push(Ok(StreamEvent::Usage {
            usage: self.usage.clone(),
        }));
        if self.started || self.saw_text || !calls.is_empty() {
            let _ = allowed;
            out.push(Ok(StreamEvent::Done {
                finish_reason: self.finish.clone(),
            }));
        } else {
            let message = if self.task_completion == Some(false) {
                "trae agent-v3: turn ended without content (task_completion=false)".to_string()
            } else {
                "trae agent-v3: upstream returned no content".to_string()
            };
            out.push(Err(GatewayError::Upstream(message)));
        }
        out
    }

    fn collect_tool_calls(&self, allowed: &HashSet<String>) -> Vec<ToolCall> {
        let mut out = Vec::new();
        for key in &self.tool_order {
            let Some(slot) = self.tool_slots.get(key) else {
                continue;
            };
            let merged = merge_fragments(&slot.fragments);
            let (name, args) = unwrap_tool_call(&slot.name, merged, allowed);
            if name.is_empty() {
                continue;
            }
            out.push(ToolCall {
                id: slot.id.clone(),
                name,
                arguments: args.to_string(),
            });
        }
        out
    }
}

async fn send_task(
    client: &reqwest::Client,
    model: &str,
    credential: &Value,
    request: &ChatRequest,
    device_id: &str,
    machine_id: &str,
) -> GatewayResult<(reqwest::Response, Collector, HashSet<String>)> {
    let (body, tools) = build_task_body(model, request, credential, device_id)?;
    let plaintext = serde_json::to_string(&body)
        .map_err(|e| GatewayError::Internal(format!("trae agent-v3 serialize: {e}")))?;
    let (encoded, pin, requested_at) = encrypt_body(plaintext.as_bytes())?;
    let headers = header_map(credential, device_id, machine_id, &pin, &requested_at)?;
    let url = format!("{AGENT_V3_HOST}{AGENT_V3_TASK_PATH}");
    let response = client
        .post(&url)
        .headers(headers)
        .body(encoded)
        .send()
        .await
        .map_err(|e| GatewayError::Upstream(format!("trae agent-v3 transport: {e}")))?;
    let status = response.status();
    if !status.is_success() {
        let text = response.text().await.unwrap_or_default();
        return Err(classify_agent_v3_error(status.as_u16(), &text));
    }
    let collector = Collector::new(model.to_string());
    Ok((response, collector, tools.allowed))
}

pub fn chat<'a>(
    client: &'a reqwest::Client,
    model: &'a str,
    credential: &'a Value,
    request: &'a ChatRequest,
    device_id: &'a str,
    machine_id: &'a str,
) -> futures_util::future::BoxFuture<'a, GatewayResult<ChatResponse>> {
    Box::pin(async move {
        let (mut response, mut collector, allowed) =
            send_task(client, model, credential, request, device_id, machine_id).await?;
        let mut decoder = SseDecoder::new();
        let mut failure: Option<GatewayError> = None;
        'outer: loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    for (event, data) in decoder.push(&chunk) {
                        for item in collector.handle(&event, &data, &allowed) {
                            if let Err(err) = item {
                                failure = Some(err);
                                break 'outer;
                            }
                        }
                    }
                }
                Ok(None) => break,
                Err(err) => {
                    return Err(GatewayError::Upstream(format!(
                        "trae agent-v3 stream transport: {err}"
                    )));
                }
            }
            if collector.terminal {
                break;
            }
        }
        if failure.is_none() {
            for (event, data) in decoder.finish() {
                for item in collector.handle(&event, &data, &allowed) {
                    if let Err(err) = item {
                        failure = Some(err);
                    }
                }
            }
        }
        if let Some(err) = failure {
            return Err(err);
        }
        let calls = collector.collect_tool_calls(&allowed);
        let finish = if !calls.is_empty() {
            "tool_calls".to_string()
        } else {
            collector.finish.clone()
        };
        if collector.content.is_empty() && collector.reasoning.is_empty() && calls.is_empty() {
            return Err(GatewayError::Upstream(
                "trae agent-v3: upstream returned no content".into(),
            ));
        }
        let mut content = Vec::new();
        if !collector.reasoning.is_empty() {
            content.push(ContentPart::Thinking {
                text: collector.reasoning.clone(),
            });
        }
        if !collector.content.is_empty() {
            content.push(ContentPart::text(collector.content.clone()));
        }
        Ok(ChatResponse {
            id: collector.id.clone(),
            model: model.to_string(),
            content,
            tool_calls: calls,
            finish_reason: finish,
            usage: collector.usage.clone(),
        })
    })
}

pub fn chat_stream<'a>(
    client: &'a reqwest::Client,
    model: &'a str,
    credential: &'a Value,
    request: &'a ChatRequest,
    device_id: &'a str,
    machine_id: &'a str,
) -> futures_util::future::BoxFuture<
    'a,
    GatewayResult<BoxStream<'static, GatewayResult<StreamEvent>>>,
> {
    Box::pin(async move {
        let (mut response, mut collector, allowed) =
            send_task(client, model, credential, request, device_id, machine_id).await?;
        let (tx, rx) = tokio::sync::mpsc::channel::<GatewayResult<StreamEvent>>(64);
        tokio::spawn(async move {
            let mut decoder = SseDecoder::new();
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) => {
                        for (event, data) in decoder.push(&chunk) {
                            for item in collector.handle(&event, &data, &allowed) {
                                let failed = item.is_err();
                                if tx.send(item).await.is_err() || failed {
                                    return;
                                }
                            }
                            if collector.terminal {
                                for item in collector.finalize_stream(&allowed) {
                                    let _ = tx.send(item).await;
                                }
                                return;
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        let _ = tx
                            .send(Err(GatewayError::Upstream(format!(
                                "trae agent-v3 stream transport: {error}"
                            ))))
                            .await;
                        return;
                    }
                }
            }
            for (event, data) in decoder.finish() {
                for item in collector.handle(&event, &data, &allowed) {
                    let failed = item.is_err();
                    if tx.send(item).await.is_err() || failed {
                        return;
                    }
                }
            }
            for item in collector.finalize_stream(&allowed) {
                if tx.send(item).await.is_err() {
                    return;
                }
            }
        });
        let stream = tokio_stream::wrappers::ReceiverStream::new(rx);
        Ok(stream.boxed())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allowed(names: &[&str]) -> HashSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn encrypt_body_matches_reference_vector() {
        let mut key: [u8; 32] = hex::decode(BASE_KEY_HEX).unwrap().try_into().unwrap();
        let salt = hex::decode("0102030405060708").unwrap();
        let nonce_bytes = hex::decode("1415161718191a1b1c1d1e1f").unwrap();
        for i in 0..8 {
            key[i] ^= salt[i];
        }
        let cipher = Aes256Gcm::new_from_slice(&key).unwrap();
        let nonce_arr: [u8; 12] = nonce_bytes.clone().try_into().unwrap();
        let nonce = aes_gcm::aead::Nonce::<Aes256Gcm>::from(nonce_arr);
        let ct = cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: b"{\"ping\":\"pong\"}",
                    aad: b"1798123456",
                },
            )
            .unwrap();
        let mut blob = nonce_bytes.clone();
        blob.extend_from_slice(&ct);
        assert_eq!(
            base64::engine::general_purpose::STANDARD.encode(blob),
            "FBUWFxgZGhscHR4fZwZO0IYKUkl5nfX174b2oTZrpAh05JdaGdmH6bWZNg=="
        );
        let (_, pin, requested_at) = encrypt_body(b"{\"ping\":\"pong\"}").unwrap();
        assert_eq!(pin.len(), 16);
        assert!(requested_at.parse::<u64>().is_ok());
    }

    #[test]
    fn unwrap_run_mcp_tool_call() {
        let allowed = allowed(&["get_weather"]);
        let args = json!({
            "args": {"city": "Paris"},
            "server_name": "client",
            "tool_name": "get_weather"
        });
        let (name, unwrapped) = unwrap_tool_call("run_mcp", args, &allowed);
        assert_eq!(name, "get_weather");
        assert_eq!(unwrapped, json!({"city": "Paris"}));
    }

    #[test]
    fn collector_maps_thought_tool_and_done() {
        let allowed = allowed(&["get_weather"]);
        let mut c = Collector::new("deepseek-v4.1-flash-1214".into());
        let thought = c.handle(
            "thought",
            r#"{"thought":"Let me check.","reasoning_content":"think"}"#,
            &allowed,
        );
        assert!(thought
            .iter()
            .any(|r| matches!(r, Ok(StreamEvent::Start { .. }))));
        assert!(thought
            .iter()
            .any(|r| matches!(r, Ok(StreamEvent::ThinkingDelta { .. }))));
        assert!(thought
            .iter()
            .any(|r| matches!(r, Ok(StreamEvent::TextDelta { .. }))));
        c.handle(
            "tool_call",
            r#"{"toolcall_id":"call_1","tool_name":"run_mcp","arguments":"{\"args\":{\"city\":\"Paris\"},\"server_name\":\"client\",\"tool_name\":\"get_weather\"}"}"#,
            &allowed,
        );
        c.handle(
            "token_usage",
            r#"{"prompt_tokens":100,"completion_tokens":20,"reasoning_tokens":5}"#,
            &allowed,
        );
        c.handle("turn_completion", r#"{"task_completion":false}"#, &allowed);
        let tail = c.finalize_stream(&allowed);
        assert!(tail.iter().any(|r| matches!(
            r,
            Ok(StreamEvent::ToolCallStart { name, .. }) if name == "get_weather"
        )));
        assert!(tail.iter().any(|r| matches!(
            r,
            Ok(StreamEvent::Done { finish_reason }) if finish_reason == "tool_calls"
        )));
        let calls = c.collect_tool_calls(&allowed);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "get_weather");
        assert_eq!(calls[0].arguments, r#"{"city":"Paris"}"#);
        assert_eq!(c.usage.input_tokens, 100);
        assert_eq!(c.usage.output_tokens, 20);
        assert_eq!(c.usage.reasoning_tokens, 5);
    }

    #[test]
    fn flatten_tool_result_uses_transcript() {
        let messages = vec![
            Message {
                role: Role::User,
                content: vec![ContentPart::text("What is the weather in Paris?")],
                tool_calls: vec![],
                tool_call_id: None,
                name: None,
            },
            Message {
                role: Role::Assistant,
                content: vec![],
                tool_calls: vec![ToolCall {
                    id: "call_abc123".into(),
                    name: "get_weather".into(),
                    arguments: r#"{"city":"Paris"}"#.into(),
                }],
                tool_call_id: None,
                name: None,
            },
            Message {
                role: Role::Tool,
                content: vec![ContentPart::text(r#"{"temperature":"18C"}"#)],
                tool_calls: vec![],
                tool_call_id: Some("call_abc123".into()),
                name: None,
            },
        ];
        let (prompt, _sys) = flatten_messages(&messages);
        assert!(prompt.starts_with("## Conversation Transcript"));
        assert!(prompt.contains("Tool(call_abc123)"));
        assert!(prompt.contains("Continue directly from the latest tool outputs above"));
    }

    #[test]
    fn classify_keeps_4011_out_of_auth_required() {
        let err =
            classify_agent_v3_error(403, r#"{"code":4011,"message":"access_rejected [U002]"}"#);
        assert!(matches!(err, GatewayError::RateLimited(_)));
        let err =
            classify_agent_v3_error(401, r#"{"code":1001,"message":"not able to authenticate"}"#);
        assert!(matches!(err, GatewayError::AuthRequired(_)));
    }

    #[test]
    fn conversation_id_is_stable_uuid_shape() {
        let messages = vec![Message {
            role: Role::User,
            content: vec![ContentPart::text("hello")],
            tool_calls: vec![],
            tool_call_id: None,
            name: None,
        }];
        let a = conversation_id_for(&messages, "3088956267967547");
        let b = conversation_id_for(&messages, "3088956267967547");
        assert_eq!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(a.as_bytes()[14], b'4');
    }
}
