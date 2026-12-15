#[tokio::main]
async fn main() {
    if let Err(error) = aa_connector::cli::run().await {
        eprintln!("error: {error}");
        std::process::exit(2);
    }
}
