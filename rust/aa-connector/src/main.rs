#[tokio::main]
async fn main() {
    init_tracing();
    if let Err(error) = aa_connector::cli::run().await {
        eprintln!("error: {error}");
        std::process::exit(2);
    }
}

/// Send tracing diagnostics to a per-process log file when `AA_CONNECTOR_TRACE_LOG`
/// is set (the connector has no console of its own when the plugin starts it).
fn init_tracing() {
    let Some(path) = std::env::var_os("AA_CONNECTOR_TRACE_LOG").map(std::path::PathBuf::from)
    else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    else {
        return;
    };
    let filter = std::env::var("AA_CONNECTOR_TRACE_FILTER").unwrap_or_else(|_| "info".to_string());
    let _ = tracing_subscriber::fmt()
        .with_writer(std::sync::Mutex::new(file))
        .with_ansi(false)
        .with_env_filter(tracing_subscriber::EnvFilter::new(filter))
        .try_init();
}
