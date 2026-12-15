//! `aa-connector`: Rust implementation of the connector's local data plane.
//!
//! Implemented in this slice (Phase 4):
//! - SQLite WAL state store + transactional checkpoints
//! - legacy JSON credential/state migration with backups
//! - persistent outbox with byte-budget backpressure and lease recovery
//! - streaming DSH/Raccoon usage scanner with file fingerprints and cursors
//! - runtime adapter subprocess supervisor with restart backoff
//!
//! Still on the Python connector: the authenticated WebSocket transport,
//! Runtime RPC/command dispatch, file/terminal/metrics/power local actions and
//! the Codex/Claude/Antigravity usage parsers.

pub mod cli;
pub mod config;
pub mod control;
pub mod error;
pub mod legacy_migration;
pub mod queue;
pub mod state;
pub mod supervisor;
pub mod time;
pub mod transport;
pub mod usage;

/// Local control contract implemented by this binary; the plugin manifest must match.
pub const CONNECTOR_CONTRACT_VERSION: u32 = 1;
