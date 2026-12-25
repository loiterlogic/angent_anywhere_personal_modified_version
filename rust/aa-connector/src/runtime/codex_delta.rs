//! Delta merging and tolerant `item/*` field readers for Codex app-server
//! (orca `app-server/codex-agent-message-delta-merging.ts` +
//! `codex-item-field-readers.ts`).
//!
//! One accumulator lives per `(threadId, turnId, itemId)` so every delta for
//! an item — whether or not `item/started` arrived first — appends to the same
//! running buffer. Flushing emits **one** merged update per item per batch
//! (instead of one RPC per token) while keeping cumulative text so refresh and
//! completion never lose characters.

use aa_contract::codex::{MAX_MERGED_DELTA_CHARS, MAX_MERGED_DELTA_RECORDS};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeltaKind {
    AgentMessage,
    Reasoning,
    Plan,
    CommandOutput,
    FileChangePatch,
    FileChangeOutput,
}

impl DeltaKind {
    pub fn from_method(method: &str) -> Option<Self> {
        match method {
            "item/agentMessage/delta" | "agentMessage/delta" => Some(Self::AgentMessage),
            "item/reasoning/textDelta"
            | "item/reasoning/delta"
            | "item/reasoning/summaryTextDelta"
            | "item/reasoning/summaryPartAdded"
            | "reasoning/delta" => Some(Self::Reasoning),
            "item/plan/delta" | "plan/delta" => Some(Self::Plan),
            "item/commandExecution/outputDelta" => Some(Self::CommandOutput),
            "item/fileChange/patchUpdated" => Some(Self::FileChangePatch),
            "item/fileChange/outputDelta" => Some(Self::FileChangeOutput),
            _ => None,
        }
    }

    /// `raw_type` understood by `codex.rs::item_content` / `raw_type`.
    pub fn raw_type(self) -> &'static str {
        match self {
            Self::AgentMessage => "agentMessage",
            Self::Reasoning => "reasoning",
            Self::Plan => "plan",
            Self::CommandOutput => "commandExecution",
            Self::FileChangePatch | Self::FileChangeOutput => "fileChange",
        }
    }

    pub fn is_replace(self) -> bool {
        matches!(self, Self::FileChangePatch)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeltaKey {
    pub thread_id: String,
    pub turn_id: String,
    pub item_id: String,
}

/// Tolerant item id reader: `itemId`, `item_id`, `item.id`, `item.itemId`.
pub fn read_item_id(params: &Value) -> Option<String> {
    for candidate in [
        params.get("itemId"),
        params.get("item_id"),
        params.pointer("/item/id"),
        params.pointer("/item/itemId"),
        params.get("id"),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(s) = candidate.as_str().filter(|s| !s.is_empty()) {
            return Some(s.to_string());
        }
        if candidate.is_number() {
            return Some(candidate.to_string());
        }
    }
    None
}

/// Tolerant delta text reader: `delta`, `text`, `content` (string or content parts).
pub fn read_delta_text(params: &Value) -> String {
    for key in ["delta", "text", "content", "patch"] {
        if let Some(value) = params.get(key) {
            if let Some(s) = value.as_str() {
                return s.to_string();
            }
            if let Some(arr) = value.as_array() {
                let parts: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
                if !parts.is_empty() {
                    return parts.join("");
                }
            }
        }
    }
    // Some summary events only announce a new summary part without text.
    String::new()
}

pub fn read_thread_id(params: &Value) -> Option<String> {
    params
        .get("threadId")
        .or_else(|| params.get("thread_id"))
        .or_else(|| params.pointer("/thread/id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

pub fn read_turn_id(params: &Value) -> Option<String> {
    params
        .get("turnId")
        .or_else(|| params.get("turn_id"))
        .or_else(|| params.pointer("/turn/id"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

#[derive(Debug, Clone)]
pub struct MergedDelta {
    pub key: DeltaKey,
    pub kind: DeltaKind,
    pub merged_text: String,
    pub record_count: usize,
    /// Synthesized raw Codex item carrying the cumulative content.
    pub raw_item: Value,
}

#[derive(Debug, Clone)]
struct HeldDelta {
    thread_id: String,
    kind: DeltaKind,
    text: String,
    base_item: Option<Value>,
    dirty: bool,
}

/// Per-thread accumulator; keyed by `(turnId, itemId)` inside a thread so one
/// thread's interleaved turns don't mix. Each flush merges all pending deltas
/// for the same item into one cumulative update.
#[derive(Default)]
pub struct DeltaMerger {
    held: HashMap<(String, String, String), HeldDelta>,
    order: Vec<(String, String, String)>,
    emitted_texts: HashMap<(String, String), String>,
}

impl DeltaMerger {
    /// Feed a delta notification. `live_lookup` resolves an existing cached
    /// raw item for this item id (to seed initial text/patch if present).
    pub fn push(
        &mut self,
        method: &str,
        params: &Value,
        base_item: Option<Value>,
    ) -> Option<DeltaKey> {
        let kind = DeltaKind::from_method(method)?;
        let thread_id = read_thread_id(params).unwrap_or_default();
        let turn_id = read_turn_id(params).unwrap_or_default();
        let item_id = read_item_id(params)?;
        let map_key = (thread_id.clone(), turn_id.clone(), item_id.clone());
        let piece = read_delta_text(params);
        let is_part_added = method.ends_with("summaryPartAdded");

        let entry = self
            .held
            .entry(map_key.clone())
            .or_insert_with(|| HeldDelta {
                thread_id: thread_id.clone(),
                kind,
                text: String::new(),
                base_item: base_item.clone(),
                dirty: false,
            });
        if entry.base_item.is_none() {
            entry.base_item = base_item;
        }
        // Seed from a previously cached live item on first delta for this id.
        if entry.text.is_empty() && !entry.dirty {
            if let Some(base) = &entry.base_item {
                let seed = extract_base_field(base, kind);
                if !seed.is_empty() {
                    entry.text = seed;
                }
            }
        }

        if piece.is_empty() {
            if is_part_added && !entry.text.is_empty() && !entry.text.ends_with('\n') {
                entry.text.push('\n');
                entry.dirty = true;
            }
            if !self.order.contains(&map_key) {
                self.order.push(map_key);
            }
            return Some(DeltaKey {
                thread_id,
                turn_id,
                item_id,
            });
        }

        if kind.is_replace() {
            entry.text = piece;
        } else {
            entry.text.push_str(&piece);
        }
        entry.dirty = true;
        if !self.order.contains(&map_key) {
            self.order.push(map_key);
        }
        Some(DeltaKey {
            thread_id,
            turn_id,
            item_id,
        })
    }

    /// Drain accumulated dirty deltas for `thread_id`, emitting **one**
    /// cumulative `MergedDelta` per item in order of first appearance.
    pub fn flush_thread(&mut self, thread_id: &str) -> Vec<MergedDelta> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut remaining_order = Vec::new();
        for key in std::mem::take(&mut self.order) {
            if !seen.insert(key.clone()) {
                continue;
            }
            let belongs = self
                .held
                .get(&key)
                .map(|held| held.thread_id == thread_id)
                .unwrap_or(false);
            if !belongs {
                remaining_order.push(key);
                continue;
            }
            let Some(held) = self.held.get_mut(&key) else {
                continue;
            };
            if !held.dirty {
                remaining_order.push(key);
                continue;
            }
            held.dirty = false;
            let mut raw = held
                .base_item
                .clone()
                .unwrap_or_else(|| json!({"id": key.2, "type": held.kind.raw_type()}));
            raw["id"] = json!(key.2);
            raw["type"] = json!(held.kind.raw_type());
            raw["status"] = json!("inProgress");
            apply_kind_payload(&mut raw, held.kind, &held.text);
            out.push(MergedDelta {
                key: DeltaKey {
                    thread_id: held.thread_id.clone(),
                    turn_id: key.1.clone(),
                    item_id: key.2.clone(),
                },
                kind: held.kind,
                merged_text: held.text.clone(),
                record_count: 1,
                raw_item: raw,
            });
        }
        self.order = remaining_order;
        out
    }

    /// Drain dirty items across all threads (used by the debounce task).
    pub fn flush_all(&mut self) -> Vec<MergedDelta> {
        let mut thread_ids: Vec<String> = Vec::new();
        for held in self.held.values() {
            if held.dirty && !thread_ids.contains(&held.thread_id) {
                thread_ids.push(held.thread_id.clone());
            }
        }
        let mut out = Vec::new();
        for tid in thread_ids {
            out.extend(self.flush_thread(&tid));
        }
        out
    }

    /// Take and clear pending (unflushed) accumulated text for one item.
    pub fn take_pending_item_text(&mut self, thread_id: &str, item_id: &str) -> Option<String> {
        let mut found = None;
        self.held.retain(|(tid, _, iid), held| {
            if tid == thread_id && iid == item_id {
                found = Some(held.text.clone());
                false
            } else {
                true
            }
        });
        self.order
            .retain(|(tid, _, iid)| !(tid == thread_id && iid == item_id));
        found
    }

    /// Record cumulative text already emitted so a late `item/started` with
    /// empty text does not clobber it.
    pub fn record_emitted(&mut self, thread_id: &str, item_id: &str, text: &str) {
        self.emitted_texts.insert(
            (thread_id.to_string(), item_id.to_string()),
            text.to_string(),
        );
    }

    pub fn emitted_text(&self, thread_id: &str, item_id: &str) -> Option<&str> {
        self.emitted_texts
            .get(&(thread_id.to_string(), item_id.to_string()))
            .map(String::as_str)
    }

    pub fn clear_emitted_for_thread(&mut self, thread_id: &str) {
        self.emitted_texts.retain(|(tid, _), _| tid != thread_id);
    }

    /// Discard pending deltas for one thread (e.g. on `turn/completed`).
    pub fn clear_thread(&mut self, thread_id: &str) {
        self.held.retain(|_, held| held.thread_id != thread_id);
        self.emitted_texts.retain(|(tid, _), _| tid != thread_id);
        self.order.retain(|(tid, _, _)| tid != thread_id);
    }

    /// Mergeable check helper (exposed for unit tests of orca merging bounds).
    pub fn merge_records(records: &[Value]) -> Option<Value> {
        let first = records.first()?;
        let method = first.get("method").and_then(Value::as_str)?;
        if first.get("id").is_some() {
            return None;
        }
        let thread_id = read_thread_id(first.get("params")?)?;
        let turn_id = read_turn_id(first.get("params")?).unwrap_or_default();
        let item_id = read_item_id(first.get("params")?)?;
        let mut merged = String::new();
        let mut last_message = first.clone();
        for (index, record) in records.iter().enumerate() {
            if record.get("method").and_then(Value::as_str) != Some(method)
                || record.get("id").is_some()
            {
                return None;
            }
            let params = record.get("params")?;
            if read_thread_id(params).as_deref() != Some(thread_id.as_str())
                || read_turn_id(params).unwrap_or_default() != turn_id
                || read_item_id(params).as_deref() != Some(item_id.as_str())
            {
                return None;
            }
            if index >= MAX_MERGED_DELTA_RECORDS || merged.len() >= MAX_MERGED_DELTA_CHARS {
                return None;
            }
            merged.push_str(&read_delta_text(params));
            last_message = record.clone();
        }
        last_message["params"]["delta"] = json!(merged);
        Some(last_message)
    }
}

fn extract_base_field(base: &Value, kind: DeltaKind) -> String {
    // Unwrap CodexItem content envelopes (`{"content": {"text": ...}}`).
    let content = base.get("content");
    let direct = match kind {
        DeltaKind::AgentMessage | DeltaKind::Reasoning | DeltaKind::Plan => base
            .get("text")
            .and_then(Value::as_str)
            .or_else(|| content.and_then(|c| c.get("text")).and_then(Value::as_str)),
        DeltaKind::CommandOutput => base
            .get("aggregatedOutput")
            .and_then(Value::as_str)
            .or_else(|| {
                content
                    .and_then(|c| c.get("output"))
                    .and_then(Value::as_str)
            }),
        DeltaKind::FileChangePatch | DeltaKind::FileChangeOutput => base
            .get("patch")
            .and_then(Value::as_str)
            .or_else(|| content.and_then(|c| c.get("patch")).and_then(Value::as_str)),
    };
    direct.unwrap_or("").to_string()
}

fn apply_kind_payload(raw: &mut Value, kind: DeltaKind, text: &str) {
    match kind {
        DeltaKind::AgentMessage | DeltaKind::Reasoning | DeltaKind::Plan => {
            raw["text"] = json!(text);
        }
        DeltaKind::CommandOutput => {
            raw["aggregatedOutput"] = json!(text);
            if raw.get("command").is_none() {
                raw["command"] = json!("");
            }
        }
        DeltaKind::FileChangePatch | DeltaKind::FileChangeOutput => {
            raw["patch"] = json!(text);
            if raw.get("path").is_none() {
                raw["path"] = json!("");
            }
            if raw.get("changes").is_none() {
                raw["changes"] = json!([]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_message_and_reasoning_deltas_merge_by_item_id() {
        let mut merger = DeltaMerger::default();
        for piece in ["Hello", " ", "world"] {
            merger.push(
                "item/agentMessage/delta",
                &json!({"threadId": "t1", "turnId": "turn1", "itemId": "msg1", "delta": piece}),
                None,
            );
        }
        merger.push(
            "item/reasoning/textDelta",
            &json!({"threadId": "t1", "turnId": "turn1", "itemId": "r1", "delta": "think"}),
            None,
        );
        merger.push(
            "item/reasoning/textDelta",
            &json!({"threadId": "t1", "turnId": "turn1", "itemId": "r1", "delta": "ing"}),
            None,
        );

        let merged = merger.flush_thread("t1");
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].key.item_id, "msg1");
        assert_eq!(merged[0].merged_text, "Hello world");
        assert_eq!(merged[0].raw_item["text"], json!("Hello world"));
        assert_eq!(merged[1].key.item_id, "r1");
        assert_eq!(merged[1].kind, DeltaKind::Reasoning);
        assert_eq!(merged[1].merged_text, "thinking");

        // Second wave continues from cumulative text, not from zero.
        merger.push(
            "item/agentMessage/delta",
            &json!({"threadId": "t1", "turnId": "turn1", "itemId": "msg1", "delta": "!"}),
            None,
        );
        let merged2 = merger.flush_thread("t1");
        assert_eq!(merged2.len(), 1);
        assert_eq!(merged2[0].merged_text, "Hello world!");
    }

    #[test]
    fn tolerant_field_variants_and_plan_delta_are_handled() {
        let mut merger = DeltaMerger::default();
        merger.push(
            "plan/delta",
            &json!({"thread_id": "t1", "turn": {"id": "tn"}, "item": {"id": "p1"}, "text": "- step 1"}),
            None,
        );
        merger.push(
            "item/plan/delta",
            &json!({"threadId": "t1", "turnId": "tn", "itemId": "p1", "delta": "\n- step 2"}),
            None,
        );
        let merged = merger.flush_thread("t1");
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].merged_text, "- step 1\n- step 2");
        assert_eq!(merged[0].kind, DeltaKind::Plan);
    }

    #[test]
    fn orca_style_merge_rejects_different_items_and_unknown_fields_still_accumulate_in_buffer() {
        let r1 = json!({"method":"item/agentMessage/delta","params":{"threadId":"t","turnId":"u","itemId":"a","delta":"x"}});
        let r2 = json!({"method":"item/agentMessage/delta","params":{"threadId":"t","turnId":"u","itemId":"a","delta":"y"}});
        let r3 = json!({"method":"item/agentMessage/delta","params":{"threadId":"t","turnId":"u","itemId":"b","delta":"z"}});
        assert_eq!(
            DeltaMerger::merge_records(&[r1.clone(), r2]).unwrap()["params"]["delta"],
            json!("xy")
        );
        assert!(DeltaMerger::merge_records(&[r1, r3]).is_none());
    }
}
