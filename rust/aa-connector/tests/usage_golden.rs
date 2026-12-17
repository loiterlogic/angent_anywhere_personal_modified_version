use aa_connector::state::StateStore;
use aa_connector::usage::scan;
use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("contracts")
        .join("v3")
        .join("fixtures")
}

#[test]
fn dsh_and_raccoon_projection_matches_python_golden_records() {
    let dir = fixture_dir();
    let golden: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("usage-golden.json")).unwrap())
            .unwrap();
    for (tool, fixture, key) in [
        ("dsh", "usage-dsh-golden.jsonl", "dsh"),
        ("raccoon", "usage-raccoon-golden.jsonl", "raccoon"),
        ("codex", "usage-codex-golden.jsonl", "codex"),
    ] {
        let records = scan::parse_file_records(tool, &dir.join(fixture)).unwrap();
        let actual = serde_json::to_value(&records).unwrap();
        assert_eq!(
            actual, golden[key],
            "tool={tool} records differ from Python"
        );
    }
    let antigravity = dir.join("usage-antigravity-golden.jsonl");
    let records = scan::parse_file_records_with_context(
        "antigravity",
        &antigravity,
        Some("session-uuid"),
        Some("/work/a"),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(&records).unwrap(),
        golden["antigravity"],
        "tool=antigravity records differ from Python"
    );
}

#[test]
#[ignore = "run explicitly with --ignored to measure the 65,500-line scan"]
fn scans_65500_line_log() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.jsonl");
    let mut file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
    writeln!(
        file,
        "{}",
        serde_json::json!({"type": "session", "id": "sess-big", "cwd": "/work/big"})
    )
    .unwrap();
    for seq in 0..65_500i64 {
        let row = serde_json::json!({
            "type": "assistant/message",
            "seq": seq,
            "time": "2026-01-01T00:00:00Z",
            "data": {
                "turn": seq,
                "usage": {"inputTokens": 10, "outputTokens": 5},
                "message": {"content": [{"type": "text", "text": "ok"}]}
            }
        });
        writeln!(file, "{row}").unwrap();
    }
    drop(file);
    let store = StateStore::open(&dir.path().join("state.db")).unwrap();
    let started = std::time::Instant::now();
    let outcome = scan::scan_file(&store, "dsh", &path, None).unwrap();
    let elapsed = started.elapsed();
    assert_eq!(outcome.records_seen, 65_500);
    assert_eq!(outcome.records_inserted, 65_500);
    assert_eq!(scan::pending_count(&store).unwrap(), 65_500);
    println!(
        "65500-line scan: seen={} inserted={} elapsed_ms={}",
        outcome.records_seen,
        outcome.records_inserted,
        elapsed.as_millis()
    );
    // A second pass uses the stored fingerprint and reads no rows.
    let second = scan::scan_file(&store, "dsh", &path, None).unwrap();
    assert!(second.skipped);
}
