//! `aa-server backup|restore|backup-verify` helpers around PostgreSQL's
//! `pg_dump` / `pg_restore` with a SHA-256 manifest for integrity checks.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::normalize_database_url;

fn sha256_file(path: &Path) -> Result<(String, u64), String> {
    let mut file =
        fs::File::open(path).map_err(|error| format!("open {}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        size += read as u64;
        hasher.update(&buffer[..read]);
    }
    Ok((format!("{:x}", hasher.finalize()), size))
}

fn timestamp() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs())
        .unwrap_or(0);
    let seconds = now as i64;
    let days = seconds / 86_400;
    let time = seconds % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        time / 3600,
        (time % 3600) / 60,
        time % 60
    )
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m, d)
}

fn manifest_path(dump: &Path) -> PathBuf {
    PathBuf::from(format!("{}.manifest.json", dump.display()))
}

pub fn backup(database_url: &str, output: &Path) -> Result<Value, String> {
    fs::create_dir_all(output).map_err(|error| format!("create output dir: {error}"))?;
    let dump = output.join(format!("aa-backup-{}.dump", timestamp()));
    let url = normalize_database_url(database_url);
    let status = Command::new("pg_dump")
        .args(["--format=custom", "--no-owner", "--no-privileges", "--file"])
        .arg(&dump)
        .arg(&url)
        .status()
        .map_err(|error| format!("run pg_dump (is PostgreSQL client installed?): {error}"))?;
    if !status.success() {
        let _ = fs::remove_file(&dump);
        return Err(format!("pg_dump failed with status {status}"));
    }
    let (sha256, size) = sha256_file(&dump)?;
    let manifest = json!({
        "format": "pg-dump-custom",
        "createdAt": crate::time::utc_now(),
        "file": dump.file_name().and_then(|value| value.to_str()).unwrap_or(""),
        "sha256": sha256,
        "size": size,
        "schemaVersion": "2.64+3.0",
    });
    let manifest_file = manifest_path(&dump);
    fs::write(
        &manifest_file,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?
        ),
    )
    .map_err(|error| format!("write manifest: {error}"))?;
    Ok(json!({
        "backup": dump.display().to_string(),
        "manifest": manifest_file.display().to_string(),
        "sha256": sha256,
        "size": size,
    }))
}

pub fn verify(input: &Path) -> Result<Value, String> {
    if !input.is_file() {
        return Err(format!("backup file not found: {}", input.display()));
    }
    let manifest_file = manifest_path(input);
    let manifest: Value = serde_json::from_str(
        &fs::read_to_string(&manifest_file)
            .map_err(|error| format!("read manifest {}: {error}", manifest_file.display()))?,
    )
    .map_err(|error| format!("parse manifest: {error}"))?;
    let expected = manifest
        .get("sha256")
        .and_then(Value::as_str)
        .ok_or_else(|| "manifest has no sha256".to_string())?;
    let (actual, size) = sha256_file(input)?;
    if actual != expected {
        return Err(format!(
            "checksum mismatch for {}: expected {expected}, found {actual}",
            input.display()
        ));
    }
    Ok(json!({
        "valid": true,
        "file": input.display().to_string(),
        "sha256": actual,
        "size": size,
    }))
}

pub fn restore(database_url: &str, input: &Path) -> Result<Value, String> {
    let verification = verify(input)?;
    let url = normalize_database_url(database_url);
    let status = Command::new("pg_restore")
        .args([
            "--clean",
            "--if-exists",
            "--no-owner",
            "--no-privileges",
            "--dbname",
        ])
        .arg(&url)
        .arg(input)
        .status()
        .map_err(|error| format!("run pg_restore (is PostgreSQL client installed?): {error}"))?;
    if !status.success() {
        return Err(format!(
            "pg_restore exited with status {status}; verify the backup and database state"
        ));
    }
    Ok(json!({
        "restored": true,
        "file": input.display().to_string(),
        "sha256": verification["sha256"],
        "nextStep": "run `aa-server migrate` and `/api/v2/health/ready` to verify the restored schema",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_shape_is_stable() {
        let stamp = timestamp();
        assert_eq!(stamp.len(), 15);
        assert_eq!(&stamp[8..9], "-");
    }
}
