use std::path::PathBuf;

use sha2::{Digest, Sha256};

fn embed_binary(env_name: &str, default_path: PathBuf, label: &str, hash_env: &str, path_env: &str) {
    let bin = std::env::var(env_name)
        .map(PathBuf::from)
        .unwrap_or(default_path);
    println!("cargo:rerun-if-env-changed={env_name}");
    println!("cargo:rerun-if-changed={}", bin.display());
    let resolved = std::fs::canonicalize(&bin).unwrap_or_else(|error| {
        panic!(
            "{label} binary not found at {} ({error}); build it first or set {env_name}",
            bin.display()
        )
    });
    let bytes = std::fs::read(&resolved)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", resolved.display()));
    let digest = Sha256::digest(&bytes);
    let sha256: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    println!("cargo:rustc-env={path_env}={}", resolved.display());
    println!("cargo:rustc-env={hash_env}={sha256}");
}

fn main() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    embed_binary(
        "AA_CONNECTOR_BIN",
        manifest.join("../rust/target/release/aa-connector"),
        "aa-connector",
        "AA_CONNECTOR_BIN_SHA256",
        "AA_CONNECTOR_BIN_EMBED_PATH",
    );
    embed_binary(
        "AA_GATEWAY_BIN",
        manifest.join("../rust/target/release/aa-gateway"),
        "aa-gateway",
        "AA_GATEWAY_BIN_SHA256",
        "AA_GATEWAY_BIN_EMBED_PATH",
    );
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=tauri.conf.json");
    println!("cargo:rerun-if-changed=icons");
    tauri_build::build();
}
