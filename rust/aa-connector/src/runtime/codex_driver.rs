//! Thin `AgentDriver` adapter over the native Codex app-server runtime
//! (`codex.rs`). P1 only puts Codex behind the trait shape; the behavior is
//! the existing one, delegated method by method. P3 replaces the pass-through
//! method bodies with delta merging, trust preflight and approval fields.
//!
//! Pass-through methods (P1):
//! * `open` → `CodexRuntime::start` (app-server spawn + initialize);
//! * `send_turn` → `CodexRuntime::session_send_message` (with `turn.start`);
//! * `set_options` → `CodexRuntime::session_selections_update`;
//! * `interrupt` → `CodexRuntime::session_interrupt`;
//! * `respond` → `CodexRuntime::interaction_respond`;
//! * `history` → `Empty` (Codex history is served by app-server snapshots
//!   through the existing session.sync path);
//! * `subscribe` → driver events are not yet emitted here; the existing codex
//!   event loop keeps producing Server notifications unchanged.

use super::codex::CodexRuntime;
use super::driver::{
    BoxFuture, DriverCapabilities, DriverEvent, DriverEventRx, HistoryPage, OpenOptions,
    OpenOutcome, SelectionPatch, TurnInput, UsageSnapshot,
};
use super::RuntimeFailure;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::broadcast;

pub struct CodexDriver {
    runtime: Arc<CodexRuntime>,
    runtime_id: String,
    events: broadcast::Sender<DriverEvent>,
    session_id: String,
    external_id: String,
}

impl CodexDriver {
    pub fn new(runtime: Arc<CodexRuntime>, runtime_id: impl Into<String>) -> Arc<Self> {
        let (events, _) = broadcast::channel(128);
        Arc::new(Self {
            runtime,
            runtime_id: runtime_id.into(),
            events,
            session_id: String::new(),
            external_id: String::new(),
        })
    }

    /// Bind the driver to one platform session (Codex sessions are created
    /// through `session.create` before a driver is bound to them).
    pub fn with_session(self: &Arc<Self>, session_id: &str, external_id: &str) -> Arc<Self> {
        Arc::new(Self {
            runtime: self.runtime.clone(),
            runtime_id: self.runtime_id.clone(),
            events: self.events.clone(),
            session_id: session_id.to_string(),
            external_id: external_id.to_string(),
        })
    }

    fn params(&self, extra: Value) -> Value {
        let mut params = json!({
            "runtime": "codex",
            "runtimeId": self.runtime_id,
            "sessionId": self.session_id,
            "externalSessionId": self.external_id,
        });
        if let (Some(target), Value::Object(map)) = (params.as_object_mut(), extra) {
            for (key, value) in map {
                target.insert(key, value);
            }
        }
        params
    }
}

impl super::driver::AgentDriver for CodexDriver {
    fn open<'a>(
        &'a self,
        _cwd: &'a Path,
        _opts: OpenOptions,
    ) -> BoxFuture<'a, Result<OpenOutcome, RuntimeFailure>> {
        Box::pin(async move {
            // CodexRuntime is started by `runtime.start`; `open` only reports
            // the negotiated capability shape.
            Ok(OpenOutcome {
                native_id: self.external_id.clone(),
                capabilities: DriverCapabilities {
                    approval: Some(super::driver::ApprovalSupport::Native),
                    streaming: true,
                    mid_turn_options: true,
                    interrupt: true,
                    context_usage: true,
                },
                model: None,
            })
        })
    }

    fn send_turn<'a>(&'a self, prompt: TurnInput) -> BoxFuture<'a, Result<(), RuntimeFailure>> {
        Box::pin(async move {
            let content = prompt
                .content
                .iter()
                .filter_map(|block| block.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n");
            let mut extra = json!({"content": content});
            if let Some(message_id) = &prompt.client_message_id {
                extra["clientMessageId"] = json!(message_id);
            }
            self.runtime
                .session_send_message(&self.params(extra))
                .await
                .map(|_| ())
        })
    }

    fn set_options<'a>(&'a self, sel: SelectionPatch) -> BoxFuture<'a, Result<(), RuntimeFailure>> {
        Box::pin(async move {
            let mut selections = serde_json::Map::new();
            if let Some(model) = &sel.model {
                selections.insert("model".into(), json!(model));
            }
            if let Some(effort) = &sel.effort {
                selections.insert("reasoning".into(), json!(effort));
            }
            if let Some(mode) = &sel.permission_mode {
                selections.insert("permission".into(), json!(mode));
            }
            self.runtime
                .session_selections_update(&self.params(json!({"selections": selections})))
                .await
                .map(|_| ())
        })
    }

    fn interrupt<'a>(
        &'a self,
        expected_run_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), RuntimeFailure>> {
        Box::pin(async move {
            let mut extra = json!({});
            if let Some(run_id) = expected_run_id {
                extra["expectedRunId"] = json!(run_id);
            }
            self.runtime
                .session_interrupt(&self.params(extra))
                .await
                .map(|_| ())
        })
    }

    fn respond<'a>(
        &'a self,
        request_id: &'a str,
        answer: super::driver::Answer,
    ) -> BoxFuture<'a, Result<(), RuntimeFailure>> {
        Box::pin(async move {
            let (action_id, input_data) = match answer {
                super::driver::Answer::Approval { action_id, input } => {
                    (action_id, input.unwrap_or_else(|| json!({})))
                }
                super::driver::Answer::Question(value) => ("submit".to_string(), value),
            };
            let result = self
                .runtime
                .interaction_respond(&self.params(json!({
                    "noticeId": request_id,
                    "actionId": action_id,
                    "inputData": input_data,
                })))
                .await?;
            if result.get("ok").and_then(Value::as_bool) == Some(false) {
                return Err(RuntimeFailure::new(
                    result
                        .get("code")
                        .and_then(Value::as_str)
                        .unwrap_or("notice_not_found"),
                    result
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("respond failed"),
                ));
            }
            Ok(())
        })
    }

    fn history<'a>(
        &'a self,
        _cursor: Option<&'a str>,
    ) -> BoxFuture<'a, Result<HistoryPage, RuntimeFailure>> {
        Box::pin(async move { Ok(HistoryPage::default()) })
    }

    fn usage_snapshot(&self) -> Option<UsageSnapshot> {
        self.runtime.usage_snapshot_sync(&self.session_id)
    }

    fn subscribe(&self) -> DriverEventRx {
        self.events.subscribe()
    }

    fn close<'a>(&'a self) -> BoxFuture<'a, ()> {
        Box::pin(async move {})
    }
}
