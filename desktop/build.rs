use std::path::PathBuf;

use sha2::{Digest, Sha256};

fn main() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let default_bin = manifest.join("../rust/target/release/aa-connector");
    let bin = std::env::var("AA_CONNECTOR_BIN")
        .map(PathBuf::from)
        .unwrap_or(default_bin);
    println!("cargo:rerun-if-env-changed=AA_CONNECTOR_BIN");
    println!("cargo:rerun-if-changed={}", bin.display());
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=tauri.conf.json");
    println!("cargo:rerun-if-changed=icons");
    let resolved = std::fs::canonicalize(&bin).unwrap_or_else(|error| {
        panic!(
            "aa-connector binary not found at {} ({error}); build rust/aa-connector release or set AA_CONNECTOR_BIN",
            bin.display()
        )
    });
    let bytes = std::fs::read(&resolved)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", resolved.display()));
    let digest = Sha256::digest(&bytes);
    let sha256: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    println!(
        "cargo:rustc-env=AA_CONNECTOR_BIN_EMBED_PATH={}",
        resolved.display()
    );
    println!("cargo:rustc-env=AA_CONNECTOR_BIN_SHA256={sha256}");
    tauri_build::build();
}
