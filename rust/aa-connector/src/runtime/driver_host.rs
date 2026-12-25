//! Turns [`DriverEvent`]s from any [`AgentDriver`] into the Server's existing
//! notification contract. This is the *only* place that knows how a driver
//! event maps onto `timeline.itemUpsert` / `session.state.updated` /
//! `session.turnEnded` / `notice.upsert`, so Claude, Codex and (later) ACP
//! drivers share one mapping.

use super::driver::{DriverEvent, DriverItem, NoticeKind, UsageSnapshot};
use super::RuntimeFailure;
use crate::ingest::IngestReporter;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// Minimum interval between streaming item upserts of the same item.
const DELTA_COALESCE: Duration = Duration::from_millis(120);

/// Where the host delivers notifications.
pub struct DriverHost {
    reporter: Option<IngestReporter>,
    runtime: String,
    runtime_id: String,
    session_id: String,
    external_id: String,
    reporter_handle: Option<Arc<tokio::sync::RwLock<Option<IngestReporter>>>>,
    /// Streaming text/thinking accumulation per item (flushed on a timer).
    streaming: HashMap<String, StreamState>,
    /// Item bookkeeping: item id → last emitted snapshot.
    items: HashMap<String, HostItem>,
    order_seq: i64,
    /// Run currently active (assigned by the runtime manager).
    current_run_id: Option<String>,
    /// Last observed session status.
    status: String,
    /// Pending notice ids per CLI request id (noticeId → requestId).
    notices: HashMap<String, NoticeRequest>,
    /// Serializes notice deliveries so open → resolved keeps order.
    pub notice_chain: Arc<Mutex<()>>,
}

struct StreamState {
    text: String,
    kind: StreamKind,
    last_flush: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamKind {
    Text,
    Thinking,
}

struct HostItem {
    item: DriverItem,
    revision: i64,
}

struct NoticeRequest {
    request_id: String,
}

impl DriverHost {
    pub fn new(
        reporter: Option<IngestReporter>,
        reporter_handle: Option<Arc<tokio::sync::RwLock<Option<IngestReporter>>>>,
        runtime: impl Into<String>,
        runtime_id: impl Into<String>,
        session_id: impl Into<String>,
        external_id: impl Into<String>,
    ) -> Self {
        Self {
            reporter,
            runtime: runtime.into(),
            runtime_id: runtime_id.into(),
            session_id: session_id.into(),
            external_id: external_id.into(),
            reporter_handle,
            streaming: HashMap::new(),
            items: HashMap::new(),
            order_seq: 0,
            current_run_id: None,
            status: "idle".into(),
            notices: HashMap::new(),
            notice_chain: Arc::new(Mutex::new(())),
        }
    }

    pub fn set_run(&mut self, run_id: Option<String>) {
        self.current_run_id = run_id;
    }

    /// Mark a new run as running and return the `session.state.updated`
    /// notification carrying the runId. Without this the Server only learns
    /// about "running" when the first item lands, and clients that gate the
    /// stop button on `state.status` never see the run.
    pub fn begin_run(&mut self, run_id: Option<String>) -> Option<Value> {
        self.current_run_id = run_id;
        if self.status == "running" {
            return None;
        }
        self.status = "running".into();
        Some(json!({"method": "session.state.updated", "params": self.state_params("running")}))
    }

    pub fn run_id(&self) -> Option<&str> {
        self.current_run_id.as_deref()
    }

    /// Register a CLI `request_id` for a notice (so `interaction.respond` can
    /// route the answer to the driver).
    pub fn register_notice(&mut self, notice_id: &str, request_id: &str) {
        self.notices.insert(
            notice_id.to_string(),
            NoticeRequest {
                request_id: request_id.to_string(),
            },
        );
    }

    pub fn request_id_for_notice(&self, notice_id: &str) -> Option<&str> {
        self.notices
            .get(notice_id)
            .map(|entry| entry.request_id.as_str())
    }

    pub fn notice_id_for_request(&self, request_id: &str) -> Option<String> {
        self.notices
            .iter()
            .find(|(_, entry)| entry.request_id == request_id)
            .map(|(notice_id, _)| notice_id.clone())
    }

    pub fn forget_request(&mut self, request_id: &str) {
        self.notices
            .retain(|_, entry| entry.request_id != request_id);
    }

    pub async fn reporter(&self) -> Option<IngestReporter> {
        if let Some(handle) = &self.reporter_handle {
            return handle.read().await.clone();
        }
        self.reporter.clone()
    }

    fn binding(&self) -> Value {
        let mut binding = json!({
            "sessionId": self.session_id,
            "runtime": self.runtime,
            "runtimeId": self.runtime_id,
            "externalSessionId": self.external_id,
        });
        if let Some(run_id) = &self.current_run_id {
            binding["runId"] = json!(run_id);
        }
        binding
    }

    async fn send(&self, notifications: Vec<Value>) {
        if notifications.is_empty() {
            return;
        }
        let Some(reporter) = self.reporter().await else {
            return;
        };
        if let Err(error) = reporter.notify_many(&notifications).await {
            tracing::warn!(%error, "driver notification failed");
        }
    }

    fn item_params(&mut self, item: DriverItem) -> Value {
        let entry = self.items.get(&item.id);
        let revision = entry.map(|existing| existing.revision + 1).unwrap_or(1);
        // Updating an existing item in place keeps its timeline position: a
        // plan / tool update must not jump to the end of the timeline.
        let existing_order = entry.map(|existing| existing.item.order_seq);
        let mut item = item;
        if let Some(order_seq) = existing_order.filter(|value| *value > 0) {
            item.order_seq = order_seq;
        } else if item.order_seq == 0 {
            self.order_seq += 1;
            item.order_seq = self.order_seq;
        } else if item.order_seq > self.order_seq {
            self.order_seq = item.order_seq;
        }
        item.revision = revision;
        let item_id = item.id.clone();
        let source_item_id = item_id.clone();
        let payload = item.to_json(
            &self.session_id,
            &self.runtime,
            &self.external_id,
            &source_item_id,
        );
        self.items.insert(item_id, HostItem { item, revision });
        json!({
            "sessionId": self.session_id,
            "runtime": self.runtime,
            "runtimeId": self.runtime_id,
            "externalSessionId": self.external_id,
            "item": payload,
        })
    }

    fn state_params(&self, status: &str) -> Value {
        let mut params = self.binding();
        params["status"] = json!(status);
        params
    }

    fn turn_end_params(
        &self,
        outcome: &str,
        client_message_id: Option<&str>,
        error: Option<&RuntimeFailure>,
        usage: Option<&UsageSnapshot>,
        model: Option<&str>,
    ) -> Value {
        let mut params = self.binding();
        params["outcome"] = json!(outcome);
        if let Some(message_id) = client_message_id {
            params["sourceEventId"] = json!(format!("{}:{}:turnEnd", self.session_id, message_id));
        }
        if let Some(error) = error {
            params["error"] = json!({"code": error.code, "message": error.message});
        }
        if let Some(usage) = usage {
            params["usage"] = usage.to_json();
        }
        if let Some(model) = model {
            params["model"] = json!(model);
        }
        params
    }

    /// Apply one driver event and return the notifications to emit.
    ///
    /// Event ordering contract for drivers: a `TurnEnd` arrives only after
    /// every `Message` / `Thinking` frame of the turn. `Message`/`Thinking`
    /// carry the final text (the translator accumulates the full content of
    /// the item); streamed `TextDelta`/`ThinkingDelta` are coalesced into
    /// `status: "running"` previews and share the same item id + revision
    /// chain as the final row, so a client refresh never sees duplicates.
    pub async fn on_event(&mut self, event: DriverEvent) -> Vec<Value> {
        let mut out = Vec::new();
        match event {
            DriverEvent::State { status, run_id } => {
                let has_run = run_id.is_some();
                if let Some(run_id) = run_id {
                    self.current_run_id = Some(run_id);
                }
                if self.status != status || has_run {
                    self.status = status.clone();
                    out.push(json!({"method": "session.state.updated", "params": self.state_params(&status)}));
                }
            }
            DriverEvent::UserMessage {
                item,
                text,
                client_message_id,
            } => {
                let content = json!({
                    "kind": "markdown",
                    "format": "markdown",
                    "text": text,
                    "provider": self.runtime,
                });
                let mut entry = driver_item(item, "message", "done", content);
                entry.role = Some("user".into());
                // Echo the client's send id on the persisted row so mobile
                // clients can retire their optimistic local row.
                entry.client_message_id = client_message_id;
                out.push(json!({
                    "method": "timeline.itemUpsert",
                    "params": self.item_params(entry),
                }));
            }
            DriverEvent::TextDelta { item, text } => {
                self.push_delta(item, text, StreamKind::Text, &mut out);
            }
            DriverEvent::ThinkingDelta { item, text } => {
                self.push_delta(item, text, StreamKind::Thinking, &mut out);
            }
            DriverEvent::Message { item, text } => {
                self.finish_stream(&item, StreamKind::Text, text, &mut out);
            }
            DriverEvent::Thinking { item, text } => {
                self.finish_stream(&item, StreamKind::Thinking, text, &mut out);
            }
            DriverEvent::ToolStart {
                item,
                call_id,
                name,
                kind,
                input,
            } => {
                let mut content = aa_contract::display::tool_content(
                    &name,
                    &kind,
                    None,
                    "running",
                    &input,
                    None,
                    None,
                    None,
                    None,
                    &self.runtime,
                );
                content["callId"] = json!(call_id);
                out.push(json!({
                    "method": "timeline.itemUpsert",
                    "params": self.item_params(driver_item(item, "tool", "running", content)),
                }));
            }
            DriverEvent::ToolUpdate {
                item,
                call_id,
                status,
                output,
                exit_code,
                input,
            } => {
                let existing = self.items.get(&item).map(|entry| entry.item.clone());
                let (name, existing_input, existing_kind) = existing
                    .map(|driver_item| {
                        (
                            driver_item.content["name"]
                                .as_str()
                                .unwrap_or("tool")
                                .to_string(),
                            driver_item.content["input"].clone(),
                            driver_item.content["toolKind"]
                                .as_str()
                                .unwrap_or("tool")
                                .to_string(),
                        )
                    })
                    .unwrap_or_else(|| ("tool".to_string(), json!({}), "tool".to_string()));
                // A streamed input completion replaces the empty placeholder
                // input; an output update keeps the input we already have.
                let input = input.unwrap_or(existing_input);
                let error = if status == "failed" {
                    output.clone()
                } else {
                    None
                };
                let mut content = aa_contract::display::tool_content(
                    &name,
                    &existing_kind,
                    None,
                    &status,
                    &input,
                    output.as_deref(),
                    error.as_deref(),
                    exit_code,
                    None,
                    &self.runtime,
                );
                content["callId"] = json!(call_id);
                // Keep fields that the update path did not carry but an earlier
                // event (or a provider-specific start) put on the same item.
                if let Some(previous) = self.items.get(&item) {
                    for key in ["diff", "changes", "server", "command"] {
                        if content.get(key).is_none() {
                            if let Some(value) = previous.item.content.get(key) {
                                content[key] = value.clone();
                            }
                        }
                    }
                }
                out.push(json!({
                    "method": "timeline.itemUpsert",
                    "params": self.item_params(driver_item(item, "tool", &status, content)),
                }));
            }
            DriverEvent::Plan { plan_id, steps } => {
                // One plan item per session, updated in place: the id only
                // depends on the session and the stable planId, never on the
                // step list, so a status change never inserts a second card.
                let id = aa_contract::display::plan_item_id(&self.external_id, &plan_id);
                let steps: Vec<aa_contract::display::PlanStep> = steps
                    .into_iter()
                    .map(|step| {
                        aa_contract::display::PlanStep::new(step.id, step.title, &step.status)
                    })
                    .collect();
                let content = aa_contract::display::plan_content(&plan_id, &steps);
                let status = if steps.is_empty() {
                    "cancelled"
                } else {
                    "done"
                };
                out.push(json!({
                    "method": "timeline.itemUpsert",
                    "params": self.item_params(driver_item(id, "system", status, content)),
                }));
            }
            DriverEvent::Notice { kind, payload } => {
                if matches!(
                    kind,
                    NoticeKind::Approval | NoticeKind::Question | NoticeKind::Form
                ) {
                    // Approvals carry the agent request id under approvaSource;
                    // ACP questions/forms put it in context.requestId.
                    let request_id = payload["context"]["approvalSource"]["requestId"]
                        .as_str()
                        .or_else(|| payload["context"]["requestId"].as_str())
                        .map(str::to_string);
                    if let Some(request_id) = request_id {
                        let notice_id = payload["noticeId"].as_str().unwrap_or("").to_string();
                        self.register_notice(&notice_id, &request_id);
                    }
                }
                let mut notice = payload;
                notice["sessionId"] = json!(self.session_id);
                notice["runtime"] = json!(self.runtime);
                notice["runtimeId"] = json!(self.runtime_id);
                aa_contract::display::stamp_notice_kind(&mut notice, kind);
                out.push(json!({"method": "notice.upsert", "params": notice}));
            }
            DriverEvent::NoticeUpdate { mut payload } => {
                if payload["status"].as_str() == Some("cancelled") {
                    if let Some(request_id) =
                        payload["context"]["approvalSource"]["requestId"].as_str()
                    {
                        self.forget_request(request_id);
                    }
                }
                payload["sessionId"] = json!(self.session_id);
                payload["runtime"] = json!(self.runtime);
                payload["runtimeId"] = json!(self.runtime_id);
                out.push(json!({"method": "notice.upsert", "params": payload}));
            }
            DriverEvent::TurnEnd {
                outcome,
                usage,
                model,
                error,
                client_message_id,
            } => {
                let mut flushed = Vec::new();
                self.flush_streams(&mut flushed);
                out.extend(flushed);
                if let Some(snapshot) = &usage {
                    out.push(json!({
                        "method": "session.usage.updated",
                        "params": self.usage_params(snapshot, model.as_deref()),
                    }));
                }
                let status = match outcome.as_str() {
                    "completed" | "interrupted" => "idle",
                    _ => "error",
                };
                self.status = status.to_string();
                out.push(
                    json!({"method": "session.state.updated", "params": self.state_params(status)}),
                );
                out.push(json!({
                    "method": "session.turnEnded",
                    "params": self.turn_end_params(
                        &outcome,
                        client_message_id.as_deref(),
                        error.as_ref(),
                        usage.as_ref(),
                        model.as_deref(),
                    ),
                }));
            }
            DriverEvent::Usage { snapshot } => {
                out.push(json!({
                    "method": "session.usage.updated",
                    "params": self.usage_params(&snapshot, snapshot.model.as_deref()),
                }));
            }
            DriverEvent::ChildSession {
                native_id,
                parent,
                state,
            } => {
                out.push(json!({
                    "method": "session.child.updated",
                    "params": {
                        "sessionId": self.session_id,
                        "runtime": self.runtime,
                        "runtimeId": self.runtime_id,
                        "externalSessionId": self.external_id,
                        "nativeId": native_id,
                        "parentToolUseId": parent,
                        "state": state,
                    }
                }));
            }
        }
        out
    }

    /// Close a streaming item with its final text. The final frame carries
    /// the whole text; if it arrives empty, the accumulated stream is used.
    fn finish_stream(&mut self, item: &str, kind: StreamKind, text: String, out: &mut Vec<Value>) {
        let stream = self.streaming.remove(item);
        let final_text = if text.is_empty() {
            stream.map(|state| state.text).unwrap_or_default()
        } else {
            text
        };
        if final_text.is_empty() {
            return;
        }
        let content = match kind {
            StreamKind::Text => json!({
                "kind": "markdown",
                "format": "markdown",
                "text": final_text,
                "provider": self.runtime,
            }),
            StreamKind::Thinking => json!({
                "kind": "thinking",
                "format": "markdown",
                "text": final_text,
                "collapsed": true,
                "provider": self.runtime,
            }),
        };
        out.push(json!({
            "method": "timeline.itemUpsert",
            "params": self.item_params(driver_item(item.to_string(), "message", "done", content)),
        }));
    }

    fn usage_params(&self, snapshot: &UsageSnapshot, model: Option<&str>) -> Value {
        let mut params = json!({
            "sessionId": self.session_id,
            "runtime": self.runtime,
            "runtimeId": self.runtime_id,
            "externalSessionId": self.external_id,
            "usage": snapshot.to_json(),
        });
        if let Some(model) = model {
            params["model"] = json!(model);
        }
        if let Some(run_id) = &self.current_run_id {
            params["runId"] = json!(run_id);
        }
        params
    }

    fn push_delta(&mut self, item: String, text: String, kind: StreamKind, out: &mut Vec<Value>) {
        let state = self
            .streaming
            .entry(item.clone())
            .or_insert_with(|| StreamState {
                text: String::new(),
                kind,
                last_flush: Instant::now(),
            });
        state.text.push_str(&text);
        if state.last_flush.elapsed() < DELTA_COALESCE {
            return;
        }
        state.last_flush = Instant::now();
        let partial = state.text.clone();
        let content = stream_content(kind, &partial, &self.runtime);
        let value = json!({
            "method": "timeline.itemUpsert",
            "params": self.item_params(driver_item(item, "message", "running", content)),
        });
        out.push(value);
    }

    /// Emit any accumulated streaming text as an in-progress item.
    pub fn flush_streams(&mut self, out: &mut Vec<Value>) {
        let entries: Vec<(String, String, StreamKind)> = self
            .streaming
            .iter()
            .map(|(item, state)| (item.clone(), state.text.clone(), state.kind))
            .collect();
        for (item, text, kind) in entries {
            if text.is_empty() {
                continue;
            }
            // Only flush items that changed since the last preview.
            let up_to_date = self
                .items
                .get(&item)
                .is_some_and(|entry| entry.item.content["text"] == json!(text));
            if up_to_date {
                continue;
            }
            let content = stream_content(kind, &text, &self.runtime);
            out.push(json!({
                "method": "timeline.itemUpsert",
                "params": self.item_params(driver_item(item, "message", "running", content)),
            }));
        }
    }

    /// Deliver notifications and keep the notice-order lock so concurrent
    /// `respond` calls from the RPC path cannot reorder open/resolve.
    pub async fn deliver(&self, notifications: Vec<Value>) {
        let _guard = self.notice_chain.lock().await;
        self.send(notifications).await;
    }
}

fn stream_content(kind: StreamKind, text: &str, runtime: &str) -> Value {
    match kind {
        StreamKind::Text => json!({
            "kind": "markdown",
            "format": "markdown",
            "text": text,
            "provider": runtime,
        }),
        StreamKind::Thinking => json!({
            "kind": "thinking",
            "format": "markdown",
            "text": text,
            "collapsed": true,
            "provider": runtime,
        }),
    }
}

fn driver_item(id: String, item_type: &str, status: &str, content: Value) -> DriverItem {
    DriverItem {
        id,
        item_type: item_type.to_string(),
        status: status.to_string(),
        role: Some("assistant".into()),
        content,
        order_seq: 0,
        revision: 1,
        created_at: None,
        updated_at: None,
        client_message_id: None,
    }
}

/// Free function so background loops that only hold the reporter + runtime
/// identity (and not the full host) can still map simple events.
pub fn state_notification(
    runtime: &str,
    runtime_id: &str,
    session_id: &str,
    external_id: &str,
    status: &str,
    run_id: Option<&str>,
) -> Value {
    let mut params = json!({
        "sessionId": session_id,
        "runtime": runtime,
        "runtimeId": runtime_id,
        "externalSessionId": external_id,
        "status": status,
    });
    if let Some(run_id) = run_id {
        params["runId"] = json!(run_id);
    }
    json!({"method": "session.state.updated", "params": params})
}

/// Convenience: build pass through `notice.upsert` params for notices the
/// driver host receives already normalized.
pub fn notice_notification(
    mut notice: Value,
    session_id: &str,
    runtime: &str,
    runtime_id: &str,
) -> Value {
    notice["sessionId"] = json!(session_id);
    notice["runtime"] = json!(runtime);
    notice["runtimeId"] = json!(runtime_id);
    json!({"method": "notice.upsert", "params": notice})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> DriverHost {
        DriverHost::new(None, None, "claude", "claude", "sess_1", "ext_1")
    }

    #[tokio::test]
    async fn user_message_echo_and_turn_end_carry_client_message_id() {
        let mut host = host();
        let upserts = host
            .on_event(DriverEvent::UserMessage {
                item: "user_item".into(),
                text: "你好".into(),
                client_message_id: Some("opt_123".into()),
            })
            .await;
        assert_eq!(upserts.len(), 1);
        assert_eq!(upserts[0]["method"], json!("timeline.itemUpsert"));
        let item = &upserts[0]["params"]["item"];
        assert_eq!(item["role"], json!("user"));
        assert_eq!(item["source"]["clientMessageId"], json!("opt_123"));

        let turn = host
            .on_event(DriverEvent::TurnEnd {
                outcome: "completed".into(),
                usage: None,
                model: None,
                error: None,
                client_message_id: Some("opt_123".into()),
            })
            .await;
        let ended = turn
            .iter()
            .find(|notification| notification["method"] == json!("session.turnEnded"))
            .expect("turn ended");
        assert_eq!(
            ended["params"]["sourceEventId"],
            json!("sess_1:opt_123:turnEnd")
        );
    }

    #[tokio::test]
    async fn text_delta_and_final_message_share_item_id_and_revision_grows() {
        let mut host = host();
        let mut out = Vec::new();
        host.push_delta("item_a".into(), "Hel".into(), StreamKind::Text, &mut out);
        assert!(out.is_empty(), "first delta only buffers");
        host.streaming.get_mut("item_a").unwrap().last_flush =
            Instant::now() - Duration::from_secs(1);
        host.push_delta("item_a".into(), "lo".into(), StreamKind::Text, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["method"], json!("timeline.itemUpsert"));
        assert_eq!(out[0]["params"]["item"]["id"], json!("item_a"));
        assert_eq!(out[0]["params"]["item"]["status"], json!("running"));
        assert_eq!(out[0]["params"]["item"]["revision"], json!(1));
        let mut turn = host
            .on_event(DriverEvent::Message {
                item: "item_a".into(),
                text: "Hello".into(),
            })
            .await;
        turn.extend(
            host.on_event(DriverEvent::TurnEnd {
                outcome: "completed".into(),
                usage: None,
                model: None,
                error: None,
                client_message_id: None,
            })
            .await,
        );
        let upserts: Vec<&Value> = turn
            .iter()
            .filter(|notification| notification["method"] == json!("timeline.itemUpsert"))
            .collect();
        assert_eq!(upserts.len(), 1);
        let item = &upserts[0]["params"]["item"];
        assert_eq!(item["id"], json!("item_a"));
        assert_eq!(item["status"], json!("done"));
        assert_eq!(item["content"]["text"], json!("Hello"));
        assert_eq!(item["content"]["kind"], json!("markdown"));
        assert_eq!(item["revision"], json!(2));
        // Single orderSeq across streaming + final.
        let order = item["orderSeq"].as_i64().unwrap();
        assert!(order >= 1);
        let ended = turn
            .iter()
            .find(|notification| notification["method"] == json!("session.turnEnded"))
            .unwrap();
        assert_eq!(ended["params"]["outcome"], json!("completed"));
    }

    #[tokio::test]
    async fn tool_start_then_update_keeps_input_and_marks_status() {
        let mut host = host();
        let start = host
            .on_event(DriverEvent::ToolStart {
                item: "tool_item".into(),
                call_id: "toolu_1".into(),
                name: "Bash".into(),
                kind: "command".into(),
                input: json!({"command": "echo hi"}),
            })
            .await;
        let item = &start[0]["params"]["item"];
        assert_eq!(item["id"], json!("tool_item"));
        assert_eq!(item["type"], json!("tool"));
        assert_eq!(item["status"], json!("running"));
        assert_eq!(item["content"]["kind"], json!("command"));
        assert_eq!(item["content"]["category"], json!("command"));
        assert_eq!(item["content"]["toolKind"], json!("command"));
        assert_eq!(item["content"]["command"], json!("echo hi"));
        assert_eq!(item["content"]["name"], json!("Bash"));
        assert_eq!(item["content"]["input"]["command"], json!("echo hi"));
        let update = host
            .on_event(DriverEvent::ToolUpdate {
                item: "tool_item".into(),
                call_id: "toolu_1".into(),
                status: "completed".into(),
                output: Some("hi\n".into()),
                exit_code: Some(0),
                input: None,
            })
            .await;
        let item = &update[0]["params"]["item"];
        assert_eq!(item["revision"], json!(2));
        assert_eq!(item["status"], json!("completed"));
        assert_eq!(item["content"]["status"], json!("completed"));
        assert_eq!(item["content"]["output"], json!("hi\n"));
        assert_eq!(item["content"]["name"], json!("Bash"));
        assert_eq!(item["content"]["exitCode"], json!(0));
    }

    #[tokio::test]
    async fn approval_notice_registers_and_resolves_request_mapping() {
        let mut host = host();
        let notice = json!({
            "noticeId": "notice_approval_claude_x",
            "type": "interaction",
            "interactionType": "approval",
            "status": "open",
            "title": "Claude wants to run a command",
            "context": {"approvalSource": {"requestId": "req_9", "toolName": "Bash"}},
            "actions": [{"actionId": "approve"}, {"actionId": "reject"}],
        });
        let out = host
            .on_event(DriverEvent::Notice {
                kind: NoticeKind::Approval,
                payload: notice,
            })
            .await;
        assert_eq!(out[0]["method"], json!("notice.upsert"));
        assert_eq!(out[0]["params"]["sessionId"], json!("sess_1"));
        assert_eq!(
            host.request_id_for_notice("notice_approval_claude_x"),
            Some("req_9")
        );
        let mut resolved = json!({
            "noticeId": "notice_approval_claude_x",
            "type": "interaction",
            "interactionType": "approval",
            "status": "resolved",
            "context": {"approvalSource": {"requestId": "req_9"}},
        });
        resolved["metadata"] = json!({"outcome": "approved"});
        let out = host
            .on_event(DriverEvent::NoticeUpdate { payload: resolved })
            .await;
        assert_eq!(out[0]["params"]["status"], json!("resolved"));
        host.forget_request("req_9");
        assert!(host
            .request_id_for_notice("notice_approval_claude_x")
            .is_none());
    }

    #[tokio::test]
    async fn turn_end_emits_state_and_usage() {
        let mut host = host();
        host.set_run(Some("run-1".into()));
        let out = host
            .on_event(DriverEvent::TurnEnd {
                outcome: "failed".into(),
                usage: Some(UsageSnapshot {
                    input_tokens: 10,
                    cache_creation_input_tokens: 20,
                    cache_read_input_tokens: 30,
                    output_tokens: 5,
                    context_tokens: 60,
                    context_window: Some(200000),
                    model: Some("claude-sonnet-5-6".into()),
                }),
                model: Some("claude-sonnet-5-6".into()),
                error: Some(RuntimeFailure::new("usage_limit", "limit")),
                client_message_id: None,
            })
            .await;
        let methods: Vec<&str> = out
            .iter()
            .filter_map(|notification| notification["method"].as_str())
            .collect();
        assert_eq!(
            methods,
            vec![
                "session.usage.updated",
                "session.state.updated",
                "session.turnEnded"
            ]
        );
        assert_eq!(out[1]["params"]["status"], json!("error"));
        assert_eq!(out[1]["params"]["runId"], json!("run-1"));
        assert_eq!(out[2]["params"]["error"]["code"], json!("usage_limit"));
        assert_eq!(out[2]["params"]["usage"]["contextTokens"], json!(60));
    }

    #[tokio::test]
    async fn plan_updates_in_place_with_stable_id_and_order() {
        let mut host = host();
        let first = host
            .on_event(DriverEvent::Plan {
                plan_id: "plan".into(),
                steps: vec![
                    aa_contract::display::PlanStep::new("s1", "Read", "in_progress"),
                    aa_contract::display::PlanStep::new("s2", "Write", "pending"),
                ],
            })
            .await;
        let second = host
            .on_event(DriverEvent::Plan {
                plan_id: "plan".into(),
                steps: vec![
                    aa_contract::display::PlanStep::new("s1", "Read", "completed"),
                    aa_contract::display::PlanStep::new("s2", "Write", "in_progress"),
                ],
            })
            .await;
        let a = &first[0]["params"]["item"];
        let b = &second[0]["params"]["item"];
        assert_eq!(
            a["id"], b["id"],
            "plan item id must be stable across status changes"
        );
        assert_eq!(a["type"], json!("system"));
        assert_eq!(a["content"]["kind"], json!("plan"));
        assert_eq!(a["content"]["planId"], json!("plan"));
        assert_eq!(a["orderSeq"], b["orderSeq"]);
        assert_eq!(b["revision"], json!(2));
        assert_eq!(b["content"]["steps"][0]["status"], json!("completed"));
        assert_eq!(b["content"]["steps"][1]["status"], json!("in_progress"));
        assert_eq!(host.items.len(), 1, "no duplicate plan rows");
    }

    #[tokio::test]
    async fn tool_update_preserves_derived_fields_and_provider_kind() {
        let mut host = host();
        host.on_event(DriverEvent::ToolStart {
            item: "edit_item".into(),
            call_id: "call_1".into(),
            name: "edit_file".into(),
            kind: "edit".into(),
            input: json!({"file_path": "/tmp/a.rs", "old_string": "a", "new_string": "b"}),
        })
        .await;
        let update = host
            .on_event(DriverEvent::ToolUpdate {
                item: "edit_item".into(),
                call_id: "call_1".into(),
                status: "completed".into(),
                output: Some("ok".into()),
                exit_code: None,
                input: None,
            })
            .await;
        let item = &update[0]["params"]["item"];
        assert_eq!(item["content"]["kind"], json!("file_change"));
        assert_eq!(item["content"]["toolKind"], json!("edit"));
        assert_eq!(item["content"]["changes"][0]["path"], json!("/tmp/a.rs"));
        assert_eq!(item["content"]["output"], json!("ok"));
    }

    #[tokio::test]
    async fn quota_notice_stamps_usage_limit_kind() {
        let mut host = host();
        let out = host
            .on_event(DriverEvent::Notice {
                kind: NoticeKind::Quota,
                payload: json!({
                    "noticeId": "notice_claude_usage_limit_x",
                    "type": "notification",
                    "status": "open",
                    "context": {"kind": "usage_limit", "resetsAt": "2027-01-01T00:00:00.000Z"},
                }),
            })
            .await;
        assert_eq!(out[0]["params"]["kind"], json!("usage_limit"));
        assert_eq!(out[0]["params"]["context"]["kind"], json!("usage_limit"));
    }

    #[test]
    fn three_runtime_tool_content_uses_shared_envelope() {
        // Claude command tool
        let claude = aa_contract::display::tool_content(
            "Bash",
            "command",
            None,
            "done",
            &json!({"command": "ls -la"}),
            Some("total 0"),
            None,
            Some(0),
            Some("ls -la"),
            "claude",
        );
        assert_eq!(claude["kind"], "command");
        assert_eq!(claude["toolKind"], "command");
        assert_eq!(claude["command"], "ls -la");
        assert_eq!(claude["output"], "total 0");
        assert_eq!(claude["exitCode"], 0);
        // Antigravity ACP `execute` tool: provider kind in toolKind, category command
        let agy = aa_contract::display::tool_content(
            "run_command",
            "execute",
            None,
            "running",
            &json!({"command": ["bash", "-lc", "echo hi"], "cwd": "/tmp"}),
            None,
            None,
            None,
            None,
            "antigravity-acp",
        );
        assert_eq!(agy["kind"], "command");
        assert_eq!(agy["category"], "command");
        assert_eq!(agy["toolKind"], "execute");
        assert_eq!(agy["command"], "bash -lc echo hi");
        assert_eq!(agy["target"], "bash -lc echo hi");
        // ACP `edit` tool derives file changes with a unified diff.
        let edit = aa_contract::display::tool_content(
            "Edit",
            "edit",
            None,
            "done",
            &json!({"file_path": "src/a.rs", "old_string": "a", "new_string": "b"}),
            None,
            None,
            None,
            None,
            "antigravity-acp",
        );
        assert_eq!(edit["kind"], "file_change");
        assert_eq!(edit["toolKind"], "edit");
        assert_eq!(edit["changes"][0]["path"], "src/a.rs");
        assert!(edit["changes"][0]["diff"].as_str().unwrap().contains("+b"));
        // ACP `read` stays a generic tool (toolKind=read, category=tool).
        let read = aa_contract::display::tool_content(
            "Read",
            "read",
            None,
            "done",
            &json!({"file_path": "src/a.rs"}),
            None,
            None,
            None,
            None,
            "antigravity-acp",
        );
        assert_eq!(read["kind"], "tool");
        assert_eq!(read["toolKind"], "read");
        assert_eq!(read["target"], "src/a.rs");
    }

    #[test]
    fn usage_params_shape() {
        let host = host();
        let snapshot = UsageSnapshot {
            context_tokens: 42,
            context_window: Some(1000),
            model: Some("m".into()),
            ..Default::default()
        };
        let params = host.usage_params(&snapshot, Some("m"));
        assert_eq!(params["usage"]["contextTokens"], json!(42));
        assert_eq!(params["usage"]["contextWindow"], json!(1000));
        assert_eq!(params["sessionId"], json!("sess_1"));
    }
}
