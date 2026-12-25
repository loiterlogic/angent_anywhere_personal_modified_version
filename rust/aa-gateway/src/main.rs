//! `aa-gateway` entry point: run the local `/v1/*` gateway, refresh model
//! catalogs, or print status.

use std::path::PathBuf;
use std::sync::Arc;

use clap::{Parser, Subcommand};

use aa_gateway::config::{CredentialStore, GatewayConfig, GatewayPaths};
use aa_gateway::pool::AccountPool;
use aa_gateway::server::{build_router, refresh_channel, AppState};

#[derive(Debug, Parser)]
#[command(name = "aa-gateway", about = "Agentary local model gateway")]
struct Cli {
    /// Directory holding gateway.json / gateway-credentials.json.
    #[arg(long, env = "AGENTARY_GATEWAY_DIR")]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Run the local OpenAI/Anthropic-compatible gateway on 127.0.0.1.
    Serve,
    /// Fetch the upstream model catalog for a channel and save it.
    RefreshModels { channel: String },
    /// Print the current gateway configuration summary.
    Status,
}

fn paths(data_dir: Option<PathBuf>) -> GatewayPaths {
    match data_dir {
        Some(dir) => GatewayPaths {
            config: dir.join("gateway.json"),
            credentials: dir.join("gateway-credentials.json"),
            runtime: dir.join("gateway-runtime.json"),
            dir,
        },
        None => GatewayPaths::default_paths(),
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aa_gateway=info".into()),
        )
        .with_target(false)
        .init();
    let cli = Cli::parse();
    let paths = paths(cli.data_dir);
    let result = match cli.command {
        Commands::Serve => serve(paths).await,
        Commands::RefreshModels { channel } => refresh_models(&paths, &channel).await,
        Commands::Status => status(&paths).await,
    };
    if let Err(error) = result {
        eprintln!("aa-gateway: {error}");
        std::process::exit(1);
    }
}

async fn serve(paths: GatewayPaths) -> Result<(), String> {
    paths.ensure_dir().map_err(|e| e.to_string())?;
    let mut config = GatewayConfig::load(&paths).map_err(|e| e.to_string())?;
    config.normalize();
    // Persist a generated API key on first run so the desktop and DSH can
    // read it from the shared config.
    if !paths.config.exists() {
        config.save(&paths).map_err(|e| e.to_string())?;
    }
    let credentials = CredentialStore::load(&paths).map_err(|e| e.to_string())?;
    let pool = Arc::new(AccountPool::new(config.clone(), credentials));
    let state = AppState {
        pool,
        paths: paths.clone(),
        logins: Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::new())),
    };
    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", config.port))
        .await
        .map_err(|e| format!("bind 127.0.0.1:{}: {e}", config.port))?;
    tracing::info!("aa-gateway listening on http://127.0.0.1:{}", config.port);
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .map_err(|e| e.to_string())
}

async fn refresh_models(paths: &GatewayPaths, channel: &str) -> Result<(), String> {
    let config = GatewayConfig::load(paths).map_err(|e| e.to_string())?;
    let credentials = CredentialStore::load(paths).map_err(|e| e.to_string())?;
    let pool = Arc::new(AccountPool::new(config, credentials));
    let state = AppState {
        pool,
        paths: paths.clone(),
        logins: Arc::new(std::sync::Mutex::new(std::collections::BTreeMap::new())),
    };
    let count = refresh_channel(&state, channel)
        .await
        .map_err(|e| e.to_string())?;
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"ok": true, "channel": channel, "models": count})
        )
        .unwrap()
    );
    Ok(())
}

async fn status(paths: &GatewayPaths) -> Result<(), String> {
    let config = GatewayConfig::load(paths).map_err(|e| e.to_string())?;
    let credentials = CredentialStore::load(paths).map_err(|e| e.to_string())?;
    let mut providers = serde_json::Map::new();
    for channel in aa_gateway::config::CHANNELS {
        let provider = config.providers.get(channel).cloned().unwrap_or_default();
        providers.insert(
            channel.to_string(),
            serde_json::json!({
                "enabledModels": provider.enabled_models,
                "accounts": provider.accounts.iter().map(|a| serde_json::json!({
                    "id": a.id,
                    "nickname": a.nickname,
                    "disabled": a.disabled,
                    "coolUntil": a.cool_until,
                })).collect::<Vec<_>>(),
                "catalogModels": provider.catalog.models.len(),
                "catalogFetchedAt": provider.catalog.fetched_at,
            }),
        );
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "configPath": paths.config,
            "credentialsPath": paths.credentials,
            "port": config.port,
            "apiKeyConfigured": !config.api_key.is_empty(),
            "credentialAccounts": credentials.accounts.len(),
            "providers": providers,
        }))
        .unwrap()
    );
    Ok(())
}
