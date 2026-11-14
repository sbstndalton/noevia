//! Replays `fixtures/node-folder-sync.v1.json` (written by `record.cjs` from core's
//! server/model-folder-sync.cjs, sha256 pinned there) through the crate: every report, the host calls in
//! order, the log lines and the state file after the last scan must be Node's. Without the fixture the
//! test says so and passes, unless `MODEL_FOLDER_SYNC_ORACLE_REQUIRED=1` (CI and the build scripts set it).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod common;

use serde_json::Value;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/node-folder-sync.v1.json"
);
const PINNED: &str = "bc22799ecf808bd92053f1c79afcbf199321618444e4ec55bb9e3bd53c1266d9";

#[test]
fn every_recorded_scan_replays_byte_for_byte() {
    let Ok(text) = std::fs::read_to_string(FIXTURE) else {
        if std::env::var("MODEL_FOLDER_SYNC_ORACLE_REQUIRED").as_deref() == Ok("1") {
            panic!("{FIXTURE} is missing: record it with tests/record.cjs (see README.md)");
        }
        eprintln!("model-folder-sync: no Node fixture recorded yet; replay skipped");
        return;
    };
    let fixture: Value = serde_json::from_str(&text).expect("the fixture parses");
    assert_eq!(fixture["version"], 1);
    assert_eq!(fixture["source"]["sha256"], PINNED, "re-record after a core change");
    let cases = fixture["cases"].as_array().expect("cases");
    assert!(cases.len() >= 300, "{} cases", cases.len());
    let dir = common::temp_dir("replay");
    let mut failed = Vec::new();
    for case in cases {
        let got = common::play(&case["scenario"], &dir).to_value();
        if got != case["out"] {
            failed.push(format!(
                "{}:\n  node {}\n  rust {}",
                case["name"], case["out"], got
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        failed.is_empty(),
        "{} of {} cases differ:\n{}",
        failed.len(),
        cases.len(),
        failed.join("\n")
    );
}
