//! `aa-gateway`: local OpenAI/Anthropic-compatible model gateway for Agentary.
//!
//! The gateway exposes a single local HTTP surface (`/v1/*`) backed by the
//! `trae`, `raccoon` and `workbuddy` providers. It is a standalone
//! Rust process owned by the desktop host (launched and supervised there), and
//! it reads its shared configuration from `~/.agentary/desktop/gateway.json`.

pub mod checkin;
pub mod config;
pub mod credits;
pub mod error;
pub mod model;
pub mod pool;
pub mod protocol;
pub mod providers;
pub mod server;

pub use config::{GatewayConfig, GatewayPaths};
pub use error::{GatewayError, GatewayResult};
