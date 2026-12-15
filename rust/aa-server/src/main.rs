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
                    println!("v3 expand migrations are already applied");
                } else {
                    println!("applied v3 migrations: {}", applied.join(", "));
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
                    "alembic={} schema={} v3={:?} current={}",
                    status.alembic_revision.as_deref().unwrap_or("none"),
                    status.schema_version,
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
        Some(command) if !command.is_empty() && !command.starts_with('-') => {
            eprintln!(
                "unknown command: {command} (expected migrate, schema-status, or no arguments)"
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
                    "database schema is not ready (alembic={}, v3={:?}); run `aa-server migrate`",
                    status.alembic_revision.as_deref().unwrap_or("none"),
                    status.applied_v3_migrations
                );
                return ExitCode::from(1);
            }
            let state = AppState::new(pool, config.clone());
            let _dispatcher = aa_server::queue_dispatcher::spawn(state.clone());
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
