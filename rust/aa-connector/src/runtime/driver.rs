//! Unified agent-session driver abstraction (design doc
//! `docs/design/adapters-and-orchestration.md` §2.1).
//!
//! Every native runtime adapter (Claude stream-json, Codex app-server, and in
//! later phases `agy acp`) is reached through one `AgentDriver` surface. The
//! driver normalizes provider events into [`DriverEvent`] and emits them on a
//! broadcast channel; [`super::driver_host::DriverHost`] is the single place
//! that turns them into the Server's existing notification contract
//! (`timeline.itemUpsert`, `session.state.updated`, `session.turnEnded`,
//! `notice.upsert`). The Server contract itself is unchanged.
//!
//! `runtime/mod.rs` selects the driver by `runtime_type` through
//! [`driver_kind`] and never branches on provider names for session
//! operations.

use super::RuntimeFailure;
use serde_json::{json, Value};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;

/// Stable driver selection by wire `runtime_type`. P2 adds
/// `antigravity-acp`; P5-P6 orchestration builds on the same surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverKind {
    Claude,
    Codex,
    Dsh,
    AntigravityDesktop,
}

impl DriverKind {
    pub fn parse(runtime_type: &str) -> Option<Self> {
        match runtime_type {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "dsh" => Some(Self::Dsh),
            "antigravity-desktop" => Some(Self::AntigravityDesktop),
            _ => None,
        }
    }
}

/// A driver event carries the session it belongs to so one broadcast channel
/// per runtime can serve every driver of that runtime.
pub type DriverEventRx = broadcast::Receiver<DriverEvent>;

/// Capabilities negotiated when a driver connection opens.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DriverCapabilities {
    /// `can_use_tool` / ACP `session/request_permission` style approvals.
    /// `None` = not probed yet.
    pub approval: Option<ApprovalSupport>,
    /// Streaming text/thinking deltas are emitted before the final frame.
    pub streaming: bool,
    /// Mid-turn model / permission changes apply without restarting.
    pub mid_turn_options: bool,
    /// Provider process can be interrupted without killing the conversation.
    pub interrupt: bool,
    /// Provider can report context window usage.
    pub context_usage: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalSupport {
    /// The CLI emits `control_request can_use_tool` (or equivalent).
    Native,
    /// Approval arrives through a settings hook.
    Hook,
    /// No interactive approval; the static `--permission-mode` applies.
    Unsupported,
}

impl ApprovalSupport {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Hook => "hook",
            Self::Unsupported => "unsupported",
        }
    }
}

/// Options for opening (or resuming) a driver session.
#[derive(Debug, Clone)]
pub struct OpenOptions {
    /// Native session id to resume; `None` starts a fresh session.
    pub native_id: Option<String>,
    /// Project working directory.
    pub cwd: std::path::PathBuf,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
    /// Extra environment from the runtime config.
    pub environment: std::collections::HashMap<String, String>,
    /// Extra CLI args (already conflict-filtered by the driver).
    pub extra_args: Vec<String>,
}

/// Result of [`AgentDriver::open`].
#[derive(Debug, Clone)]
pub struct OpenOutcome {
    pub native_id: String,
    pub capabilities: DriverCapabilities,
    /// Model actually negotiated (may differ from the requested alias).
    pub model: Option<String>,
}

/// Mid-turn option change. `None` fields are left unchanged.
#[derive(Debug, Clone, Default)]
pub struct SelectionPatch {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
}

/// One user turn. `content` is a list of provider-native content blocks
/// (text, image, resource_link) so attachments flow through the same path.
#[derive(Debug, Clone)]
pub struct TurnInput {
    pub content: Vec<Value>,
    /// Platform `clientMessageId` echoed on the turn-end notice.
    pub client_message_id: Option<String>,
}

/// Answer to a pending approval / question / form notice.
#[derive(Debug, Clone)]
pub enum Answer {
    /// Approval decision. `action_id` is the notice action (`approve`,
    /// `approve_for_session`, `reject`, `cancel`), `input` the form values.
    Approval {
        action_id: String,
        input: Option<Value>,
    },
    /// Free-form / structured question answer.
    Question(Value),
}

/// Timeline item as stored in the platform. Same JSON shape as the Server's
/// `timeline.itemUpsert` item.
#[derive(Debug, Clone)]
pub struct DriverItem {
    pub id: String,
    pub item_type: String,
    pub status: String,
    pub role: Option<String>,
    pub content: Value,
    pub order_seq: i64,
    pub revision: i64,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

impl DriverItem {
    pub fn content_hash(&self) -> String {
        super::dsh::content_hash(
            &self.item_type,
            &self.status,
            self.role.as_deref(),
            &self.content,
        )
    }

    pub fn to_json(
        &self,
        session_id: &str,
        runtime: &str,
        external: &str,
        source_item_id: &str,
    ) -> Value {
        let now = utc_now();
        json!({
            "id": self.id,
            "sessionId": session_id,
            "type": self.item_type,
            "status": self.status,
            "role": self.role,
            "content": self.content,
            "source": {
                "runtime": runtime,
                "sessionId": external,
                "itemId": source_item_id,
            },
            "orderSeq": self.order_seq,
            "revision": self.revision,
            "contentHash": self.content_hash(),
            "createdAt": self.created_at.clone().unwrap_or_else(|| now.clone()),
            "updatedAt": self.updated_at.clone().unwrap_or(now),
        })
    }
}

/// One page of history, oldest first.
#[derive(Debug, Clone, Default)]
pub struct HistoryPage {
    pub items: Vec<DriverItem>,
    pub next_cursor: Option<String>,
}

/// Live usage snapshot. Field names mirror the provider usage keys plus the
/// normalized context fields the status bar needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UsageSnapshot {
    pub input_tokens: u64,
    pub cache_creation_input_tokens: u64,
    pub cache_read_input_tokens: u64,
    pub output_tokens: u64,
    /// Tokens currently occupying the context window (input side of the last
    /// call: input + cache read + cache creation).
    pub context_tokens: u64,
    /// Context window size when known.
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

/// Notice categories emitted as `notice.upsert`. Serialized as kebab/lower
/// strings in `payload.kind` while the notice itself keeps the existing
/// `type` / `interactionType` shape the clients already render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    Approval,
    Question,
    Form,
    Quota,
    AuthError,
    Retry,
    Compact,
}

impl NoticeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approval => "approval",
            Self::Question => "question",
            Self::Form => "form",
            Self::Quota => "quota",
            Self::AuthError => "auth_error",
            Self::Retry => "retry",
            Self::Compact => "compact",
        }
    }
}

/// One plan step (`TodoWrite` / ExitPlanMode / Codex plan).
#[derive(Debug, Clone)]
pub struct PlanStep {
    pub id: String,
    pub title: String,
    pub status: String,
}

/// Provider-agnostic driver events. The item ids and `call_id`s are stable
/// across live events and history replay so a refresh never duplicates rows.
#[derive(Debug, Clone)]
pub enum DriverEvent {
    /// Session state transition (`running`, `waiting_approval`, `idle`,
    /// `error`). `notice_open` marks the waiting state entered for a pending
    /// approval and is cleared once the notice resolves.
    State {
        status: String,
        run_id: Option<String>,
    },
    /// Streamed text for one assistant message item.
    TextDelta { item: String, text: String },
    /// Streamed reasoning for one thinking item (collapsed by default).
    ThinkingDelta { item: String, text: String },
    /// Final text of an assistant message item (reconciles a streamed item).
    Message { item: String, text: String },
    /// Final reasoning of a thinking item.
    Thinking { item: String, text: String },
    /// A tool call started.
    ToolStart {
        item: String,
        call_id: String,
        name: String,
        kind: String,
        input: Value,
    },
    /// Tool call status / output update (paired from `tool_result`), or a
    /// streamed-input completion carrying the parsed `input`.
    ToolUpdate {
        item: String,
        call_id: String,
        status: String,
        output: Option<String>,
        exit_code: Option<i32>,
        input: Option<Value>,
    },
    /// Plan steps updated.
    Plan { steps: Vec<PlanStep> },
    /// Notice upserted to the Server (`notice.upsert`). `payload` is the full
    /// notice JSON (noticeId, status, type, actions, context …).
    Notice { kind: NoticeKind, payload: Value },
    /// Notice lifecycle change (`resolved` / `failed` / `cancelled`).
    NoticeUpdate { payload: Value },
    /// Turn finished.
    TurnEnd {
        outcome: String,
        usage: Option<UsageSnapshot>,
        model: Option<String>,
        error: Option<RuntimeFailure>,
    },
    /// Live usage / context snapshot (no notice, no timeline item).
    Usage { snapshot: UsageSnapshot },
    /// Sub-agent (Task tool) child session.
    ChildSession {
        native_id: String,
        parent: String,
        state: String,
    },
}

/// A resident agent-session connection. Methods return boxed futures so the
/// trait stays dyn-compatible (one `Arc<dyn AgentDriver>` per session) without
/// an extra proc-macro dependency.
pub trait AgentDriver: Send + Sync {
    /// Open (or resume) the session connection. Returns the native session id
    /// and negotiated capabilities.
    fn open<'a>(
        &'a self,
        cwd: &'a Path,
        opts: OpenOptions,
    ) -> BoxFuture<'a, Result<OpenOutcome, RuntimeFailure>>;
    /// Send one user turn.
    fn send_turn<'a>(&'a self, prompt: TurnInput) -> BoxFuture<'a, Result<(), RuntimeFailure>>;
    /// Change model / effort / permission mode while the connection is live.
    fn set_options<'a>(&'a self, sel: SelectionPatch) -> BoxFuture<'a, Result<(), RuntimeFailure>>;
    /// Interrupt the running turn. With `expected_run_id` the check and the
    /// cancel happen in the caller's instance mutex scope.
    fn interrupt<'a>(
        &'a self,
        expected_run_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), RuntimeFailure>>;
    /// Answer a pending approval / question / form notice.
    fn respond<'a>(
        &'a self,
        request_id: &'a str,
        answer: Answer,
    ) -> BoxFuture<'a, Result<(), RuntimeFailure>>;
    /// Read native history as timeline items, oldest first.
    fn history<'a>(
        &'a self,
        cursor: Option<&'a str>,
    ) -> BoxFuture<'a, Result<HistoryPage, RuntimeFailure>>;
    /// Latest usage snapshot for this connection.
    fn usage_snapshot(&self) -> Option<UsageSnapshot>;
    /// Subscribe to driver events for this session.
    fn subscribe(&self) -> DriverEventRx;
    /// Release the connection (kill child process, drop pending notices).
    fn close<'a>(&'a self) -> BoxFuture<'a, ()>;
}

pub type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// Canonical item id shared by live events and history replay. `key` is the
/// provider-stable identity (message id, tool call id, thinking block id).
pub fn item_id(external_session_id: &str, kind: &str, key: &str) -> String {
    format!(
        "claude_{}",
        super::dsh::sha256_hex(&format!("{external_session_id}\0{kind}\0{key}"))
    )
}

pub fn utc_now() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0);
    super::dsh::millis_iso(now).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_snapshot_from_provider_usage_ignores_zero() {
        assert!(UsageSnapshot::from_provider_usage(&json!({"input_tokens": 0}), None).is_none());
        let snapshot = UsageSnapshot::from_provider_usage(
            &json!({
                "input_tokens": 10,
                "cache_creation_input_tokens": 20,
                "cache_read_input_tokens": 30,
                "output_tokens": 5
            }),
            Some("claude-sonnet-5-6"),
        )
        .unwrap();
        assert_eq!(snapshot.context_tokens, 60);
        assert_eq!(snapshot.output_tokens, 5);
        assert_eq!(snapshot.total(), 65);
        assert_eq!(snapshot.to_json()["contextTokens"], json!(60));
    }

    #[test]
    fn item_ids_are_stable_and_distinct() {
        let a = item_id("ext", "tool", "toolu_1");
        assert_eq!(a, item_id("ext", "tool", "toolu_1"));
        assert_ne!(a, item_id("ext", "message", "toolu_1"));
        assert_ne!(a, item_id("ext2", "tool", "toolu_1"));
        assert!(a.starts_with("claude_"));
    }

    #[test]
    fn driver_kind_parses_known_runtimes() {
        assert_eq!(DriverKind::parse("claude"), Some(DriverKind::Claude));
        assert_eq!(DriverKind::parse("codex"), Some(DriverKind::Codex));
        assert_eq!(DriverKind::parse("dsh"), Some(DriverKind::Dsh));
        assert_eq!(
            DriverKind::parse("antigravity-desktop"),
            Some(DriverKind::AntigravityDesktop)
        );
        assert_eq!(DriverKind::parse("antigravity-acp"), None);
    }
}
