use aa_contract::canonical_json;
use aa_contract::TimelineItemIn;
use aa_core::{derive_session_title, timeline_content_hash_legacy};
use serde_json::Value;
use std::fs;

fn fixture() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../contracts/v3/fixtures/timeline-golden.json");
    serde_json::from_str(&fs::read_to_string(path).expect("golden fixture"))
        .expect("valid golden fixture")
}

#[test]
fn canonical_json_matches_checked_in_golden_vectors() {
    let fixture = fixture();
    for case in fixture["canonicalJson"].as_array().expect("cases") {
        let actual = canonical_json(&case["input"]).expect("canonical");
        assert_eq!(
            actual,
            case["expected"].as_str().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn legacy_content_hash_matches_checked_in_golden_vectors() {
    let fixture = fixture();
    for case in fixture["timelineContentHash"].as_array().expect("cases") {
        let actual = timeline_content_hash_legacy(
            case["type"].as_str().unwrap(),
            case["status"].as_str().unwrap(),
            case["role"].as_str(),
            &case["content"],
        )
        .expect("hash");
        assert_eq!(
            actual,
            case["expected"].as_str().unwrap(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn title_projection_matches_checked_in_golden_vectors() {
    let fixture = fixture();
    for case in fixture["titleProjection"].as_array().expect("cases") {
        let items: Vec<TimelineItemIn> = case["items"]
            .as_array()
            .expect("items")
            .iter()
            .cloned()
            .map(|value| serde_json::from_value(value).expect("timeline item"))
            .collect();
        assert_eq!(
            derive_session_title(&items).as_deref(),
            case["expected"].as_str(),
            "{}",
            case["name"]
        );
    }
}
