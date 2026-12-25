//! Codex adapter P3 contract: project trust preflight, configured model,
//! delta merging, frame-size protection and approval notice fields.
//!
//! Error codes reuse `contracts/runtime-errors/1.0/messages.json`
//! (`project_untrusted`, `frame_too_large`, `question_required`) — no new
//! codes are minted here. Notices reuse the established wire shapes so
//! Server persistence and Android/desktop cards need no new `type` tag:
//! - trust question: `type = "interaction"`, `kind = "question"`,
//!   `interactionType = "input_request"` (clients render the single-choice
//!   `inputRequest` v1 form and its Submit / Reject actions), with the
//!   structured trust context under `context.trust`.
//! - oversized frame notice: `type = "notification"`, `kind = "frame_too_large"`,
//!   `context.kind = "frame_too_large"`, non-interactive (`responseRequired = false`).
//! - approval notices: `interactionType = "approval"`, sharing `context.command`,
//!   `context.args`, `context.cwd`, `context.reason` with Claude (`context.command`)
//!   and Antigravity (`context.securityWarning` / `context.toolInput`), plus
//!   `context.diffSummary` and `context.changes` for file changes.

use serde::{Deserialize, Serialize};

/// Error code emitted when an untrusted directory cannot be confirmed
/// interactively (non-interactive caller, or the user declined/cancelled).
pub const PROJECT_UNTRUSTED_CODE: &str = "project_untrusted";

/// Error code / notice kind for frames exceeding the app-server line limit.
pub const FRAME_TOO_LARGE_CODE: &str = "frame_too_large";

/// Default maximum accepted bytes of a single `codex app-server` NDJSON line
/// (excluding the newline). Matches orca's `NDJSON_MAX_LINE_BYTES` (16 MiB).
pub const DEFAULT_MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Per-frame preview retained for an oversized frame notice (chars).
pub const OVERSIZED_FRAME_PREVIEW_CHARS: usize = 4 * 1024;

/// Same-batch delta merging limits (orca `codex-agent-message-delta-merging.ts`).
pub const MAX_MERGED_DELTA_CHARS: usize = 64 * 1024;
pub const MAX_MERGED_DELTA_RECORDS: usize = 256;

/// Bounded wait for a user to answer a trust question before the pending
/// `session.create` / `session.send_message` RPC gives up with
/// `project_untrusted` (stays inside Server's 60s create RPC budget).
pub const TRUST_QUESTION_TIMEOUT_SECS: u64 = 40;

/// Maximum diff text carried inline in `approval_notice.context.diff`.
pub const APPROVAL_DIFF_MAX_CHARS: usize = 64 * 1024;

/// Option ids of the trust question's single-choice form.
pub const TRUST_OPTION_ALLOW: &str = "trust";
pub const TRUST_OPTION_REJECT: &str = "reject";

/// Project trust state of a cwd with respect to `$CODEX_HOME/config.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProjectTrustState {
    Trusted,
    Untrusted,
    Unset,
}

/// Outcome of a trust question answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustDecision {
    Trust,
    Reject,
    Cancel,
}

/// Request kind shared by Connector-issued and Server-issued trust questions.
pub const TRUST_REQUEST_KIND: &str = "project_trust";

/// Marker inside `context.trust` for a Server-owned one-shot trust question
/// (created from a `project_untrusted` rejection; resolved by Server on respond).
pub const SERVER_OWNED_TRUST_SOURCE: &str = "server.project_untrusted";
