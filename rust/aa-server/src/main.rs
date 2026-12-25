use aa_server::config::ServerConfig;
use aa_server::state::AppState;
use aa_server::{db, migrations};
use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .json()
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let config = match ServerConfig::from_env() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("config error: {error}");
            return ExitCode::from(2);
        }
    };
    let pool = match db::connect(&config.database_url, config.max_db_connections).await {
        Ok(pool) => pool,
        Err(error) => {
            eprintln!("database connection failed: {error}");
            return ExitCode::from(2);
        }
    };

    match args.first().map(String::as_str) {
        Some("migrate") => match migrations::run_migrations(&pool).await {
            Ok(applied) => {
                if applied.is_empty() {
                    println!("embedded schema migrations are already applied");
                } else {
                    println!("applied migrations: {}", applied.join(", "));
                }
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("migration failed: {error}");
                ExitCode::from(1)
            }
        },
        Some("schema-status") => match migrations::read_schema_status(&pool).await {
            Ok(status) => {
                println!(
                    "schema={} migration={} applied={:?} current={}",
                    status.schema_version,
                    status.alembic_revision.as_deref().unwrap_or("none"),
                    status.applied_v3_migrations,
                    status.current
                );
                if status.current {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(1)
                }
            }
            Err(error) => {
                eprintln!("schema status failed: {error}");
                ExitCode::from(1)
            }
        },
        Some("backup") => {
            let output = flag_value(&args, "--output")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::PathBuf::from("backups"));
            match aa_server::backup::backup(&config.database_url, &output) {
                Ok(value) => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&value).unwrap_or_default()
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("backup failed: {error}");
                    ExitCode::from(1)
                }
            }
        }
        Some("backup-verify") => {
            let Some(input) = flag_value(&args, "--input") else {
                eprintln!("usage: aa-server backup-verify --input <file>");
                return ExitCode::from(2);
            };
            match aa_server::backup::verify(std::path::Path::new(&input)) {
                Ok(value) => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&value).unwrap_or_default()
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("backup verify failed: {error}");
                    ExitCode::from(1)
                }
            }
        }
        Some("restore") => {
            let Some(input) = flag_value(&args, "--input") else {
                eprintln!("usage: aa-server restore --input <file>");
                return ExitCode::from(2);
            };
            match aa_server::backup::restore(&config.database_url, std::path::Path::new(&input)) {
                Ok(value) => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&value).unwrap_or_default()
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("restore failed: {error}");
                    ExitCode::from(1)
                }
            }
        }
        Some(command) if !command.is_empty() && !command.starts_with('-') => {
            eprintln!(
                "unknown command: {command} (expected migrate, schema-status, backup, backup-verify, restore, or no arguments)"
            );
            ExitCode::from(2)
        }
        _ => {
            let status = match migrations::read_schema_status(&pool).await {
                Ok(status) => status,
                Err(error) => {
                    eprintln!("schema status failed: {error}");
                    return ExitCode::from(2);
                }
            };
            if !status.current {
                eprintln!(
                    "database schema is not ready (schema={}, applied={:?}); run `aa-server migrate`",
                    status.schema_version,
                    status.applied_v3_migrations
                );
                return ExitCode::from(1);
            }
            let state = AppState::new(pool, config.clone());
            let _dispatcher = aa_server::queue_dispatcher::spawn(state.clone());
            let _maintenance = aa_server::maintenance::spawn(state.clone());
            let app = aa_server::build_router(state);
            let listener =
                match tokio::net::TcpListener::bind(format!("{}:{}", config.host, config.port))
                    .await
                {
                    Ok(listener) => listener,
                    Err(error) => {
                        eprintln!("bind failed: {error}");
                        return ExitCode::from(2);
                    }
                };
            tracing::info!(host = %config.host, port = config.port, "aa-server listening");
            match axum::serve(listener, app)
                .with_graceful_shutdown(shutdown_signal())
                .await
            {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("server error: {error}");
                    ExitCode::from(1)
                }
            }
        }
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2)
        .find(|pair| pair.first().map(String::as_str) == Some(flag))
        .and_then(|pair| pair.get(1).cloned())
        .filter(|value| !value.is_empty())
}
