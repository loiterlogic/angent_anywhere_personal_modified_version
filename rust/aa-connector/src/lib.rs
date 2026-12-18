//! `aa-connector`: Rust implementation of the connector's local data plane.
//!
//! Implemented here:
//! - SQLite WAL state store + transactional checkpoints
//! - legacy JSON credential/state migration with backups
//! - persistent outbox with byte-budget backpressure and lease recovery
//! - streaming DSH/Raccoon usage scanner with file fingerprints and cursors
//! - native runtime adapters (native Codex app-server/IPC, ACP for raccoon,
//!   Antigravity desktop bridge, local MeshCall bridge for DSH) with restart
//!   backoff
//! - local MeshCall Router plus the `aa.local.v2.Logs` and `aa.dsh.v2.Sync`
//!   services the DSH plugin calls
//!
//! There is no Python worker: the connector is a self-contained Rust binary.

pub mod cli;
pub mod config;
pub mod control;
pub mod error;
pub mod ingest;
pub mod legacy_migration;
pub mod local;
pub mod mesh;
pub mod queue;
pub mod runtime;
pub mod state;
pub mod supervisor;
pub mod time;
pub mod transport;
pub mod usage;

/// Local control contract implemented by this binary; the plugin manifest must match.
pub const CONNECTOR_CONTRACT_VERSION: u32 = 1;
