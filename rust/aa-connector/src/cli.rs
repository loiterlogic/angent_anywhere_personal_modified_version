//! `aa-connector` local commands.

use crate::control;
use crate::error::ConnectorError;
use crate::queue;
use crate::state::StateStore;
use crate::usage::scan;
use clap::{Parser, Subcommand};
use serde_json::json;
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "aa-connector",
    about = "Agentary connector core (Phase 4 local data plane)"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Show state database, queue and usage backlog status.
    Status {
        #[arg(long, env = "AGENT_CONNECTOR_DATA_DIR")]
        data_dir: Option<PathBuf>,
        #[arg(long)]
        state: Option<PathBuf>,
    },
    /// Print the binary version, state schema and local control contract.
    Version,
    /// Run the connector backend against the server until interrupted.
    Start {
        #[arg(long, env = "AGENT_CONNECTOR_CONFIG")]
        config: Option<PathBuf>,
    },
    /// Serve the local control protocol over stdin/stdout.
    Rpc {
        #[arg(long, env = "AGENT_CONNECTOR_CONFIG")]
        config: Option<PathBuf>,
    },
}

fn resolve_state_path(
    state: Option<PathBuf>,
    data_dir: Option<PathBuf>,
) -> Result<PathBuf, ConnectorError> {
    if let Some(path) = state {
        return Ok(path);
    }
    let dir = match data_dir {
        Some(dir) => dir,
        None => default_data_dir()?,
    };
    Ok(dir.join("state.db"))
}

fn default_data_dir() -> Result<PathBuf, ConnectorError> {
    if let Some(value) = std::env::var_os("HOME") {
        return Ok(PathBuf::from(value).join(".agentary"));
    }
    Err(ConnectorError::Invalid(
        "pass --data-dir or set AGENT_CONNECTOR_DATA_DIR".to_string(),
    ))
}

pub async fn run() -> Result<(), ConnectorError> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Status { data_dir, state } => {
            let path = resolve_state_path(state, data_dir)?;
            let store = StateStore::open(&path)?;
            let queue_stats = queue::stats(&store)?;
            let pending_usage = scan::pending_count(&store)?;
            let config = store.connector_config_row()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "statePath": path,
                    "schemaVersion": crate::state::SCHEMA_VERSION,
                    "checkpoints": store.checkpoint_count()?,
                    "queue": {
                        "pending": queue_stats.pending_count,
                        "inflight": queue_stats.inflight_count,
                        "pendingBytes": queue_stats.pending_bytes,
                        "total": queue_stats.total_count,
                    },
                    "usagePending": pending_usage,
                    "connectorConfigured": config.is_some(),
                }))?
            );
        }
        Commands::Version => {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "version": env!("CARGO_PKG_VERSION"),
                    "schemaVersion": crate::state::SCHEMA_VERSION,
                    "contractVersion": crate::CONNECTOR_CONTRACT_VERSION,
                }))?
            );
        }
        Commands::Start { config } => {
            control::run_start(config).await?;
        }
        Commands::Rpc { config } => {
            control::serve_stdio(config).await?;
        }
    }
    Ok(())
}
