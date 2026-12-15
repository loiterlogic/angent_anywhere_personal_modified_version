//! `aa-connector` / `anywhere-cli` Phase 4 local commands.

use crate::config::ConnectorConfig;
use crate::control;
use crate::error::ConnectorError;
use crate::legacy_migration::{migrate_legacy, LegacySources};
use crate::queue;
use crate::state::StateStore;
use crate::supervisor::{supervise_until_signal, AdapterSpec, Supervisor, SupervisorConfig};
use crate::usage::scan;
use clap::{Parser, Subcommand};
use serde_json::json;
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "aa-connector",
    about = "Agents Anywhere connector core (Phase 4 local data plane)"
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
    /// Import the four legacy JSON credential/state files into state.db.
    MigrateState {
        /// Directory with settings.json, account.json, bindings/ and connector/connector.json.
        #[arg(long)]
        legacy_root: PathBuf,
        /// Directory with connector-state.json and connector-kv.json.
        #[arg(long)]
        connector_dir: PathBuf,
        /// Destination directory for state.db and the migration backup.
        #[arg(long, env = "AGENT_CONNECTOR_DATA_DIR")]
        data_dir: Option<PathBuf>,
        #[arg(long)]
        state: Option<PathBuf>,
    },
    /// Scan one DSH or Raccoon JSONL usage log into the state store.
    ScanUsage {
        #[arg(long, env = "AGENT_CONNECTOR_DATA_DIR")]
        data_dir: Option<PathBuf>,
        #[arg(long)]
        state: Option<PathBuf>,
        #[arg(long)]
        tool: String,
        #[arg(long)]
        file: PathBuf,
    },
    /// Run a runtime adapter process under the restart supervisor until Ctrl-C.
    Supervise {
        #[arg(long)]
        runtime: String,
        #[arg(last = true, required = true)]
        adapter: Vec<String>,
    },
    /// Read the connector configuration stored in state.db.
    Config {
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
        return Ok(PathBuf::from(value).join(".agents-anywhere"));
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
            let migrated = store.meta_get("legacy_migration_version")?;
            let config = store.connector_config_row()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "statePath": path,
                    "schemaVersion": crate::state::SCHEMA_VERSION,
                    "legacyMigrationVersion": migrated,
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
        Commands::MigrateState {
            legacy_root,
            connector_dir,
            data_dir,
            state,
        } => {
            let path = resolve_state_path(state, data_dir.clone())?;
            let store = StateStore::open(&path)?;
            let backup_root = path
                .parent()
                .map(|parent| parent.join("backup"))
                .unwrap_or_else(|| PathBuf::from("backup"));
            let report = migrate_legacy(
                &store,
                &LegacySources {
                    plugin_root: legacy_root,
                    connector_dir,
                },
                &backup_root,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "applied": report.applied,
                    "backupDir": report.backup_dir,
                    "settings": report.settings,
                    "accounts": report.accounts,
                    "bindings": report.bindings,
                    "checkpoints": report.checkpoints,
                    "kv": report.kv,
                    "connectorConfig": report.connector_config,
                    "note": report.note,
                }))?
            );
        }
        Commands::ScanUsage {
            data_dir,
            state,
            tool,
            file,
        } => {
            let path = resolve_state_path(state, data_dir)?;
            let store = StateStore::open(&path)?;
            let outcome = scan::scan_file(&store, &tool, &file, None)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "source": outcome.source,
                    "skipped": outcome.skipped,
                    "recordsSeen": outcome.records_seen,
                    "recordsInserted": outcome.records_inserted,
                    "pending": scan::pending_count(&store)?,
                }))?
            );
        }
        Commands::Supervise { runtime, adapter } => {
            let (program, args) = adapter.split_first().ok_or_else(|| {
                ConnectorError::Invalid("adapter command is required".to_string())
            })?;
            let spec = AdapterSpec::new(runtime, program.trim()).with_args(args.iter().cloned());
            supervise_until_signal(spec).await?;
        }
        Commands::Config { data_dir, state } => {
            let path = resolve_state_path(state, data_dir)?;
            let store = StateStore::open(&path)?;
            match store.connector_config_row()? {
                Some(config) => {
                    let redacted = ConnectorConfig {
                        connector_token: "***".to_string(),
                        ..config
                    };
                    println!("{}", serde_json::to_string_pretty(&redacted)?);
                }
                None => {
                    eprintln!("no connector configuration in {}", path.display());
                    return Err(ConnectorError::Invalid("connector config missing".into()));
                }
            }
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

/// Kept so integration tests can construct a supervisor without duplicating
/// the default config. The network transport will attach here in Phase 4.
pub fn new_supervisor() -> Supervisor {
    Supervisor::new(SupervisorConfig::default())
}
