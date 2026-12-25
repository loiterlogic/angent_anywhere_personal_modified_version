//! `aa-connector`: Rust implementation of the connector's local data plane.
//!
//! Implemented here:
//! - SQLite WAL state store + transactional checkpoints
//! - persistent outbox with byte-budget backpressure and lease recovery
//! - streaming DSH/Codex/Claude usage scanner with file fingerprints and cursors
//! - native runtime adapters (native Codex app-server/IPC, ACP for DSH, Claude
//!   Code CLI, Antigravity desktop bridge) with restart backoff
//!
//! There is no Python worker: the connector is a self-contained Rust binary.

pub mod cli;
pub mod config;
pub mod control;
pub mod delivery;
pub mod error;
pub mod http;
pub mod ingest;
pub mod local;
pub mod queue;
pub mod runtime;
pub mod state;
pub mod time;
pub mod transport;
pub mod usage;

/// Local control contract implemented by this binary; the plugin manifest must match.
pub const CONNECTOR_CONTRACT_VERSION: u32 = 1;
