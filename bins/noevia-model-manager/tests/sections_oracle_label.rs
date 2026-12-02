//! noevia-rs#282: the services commit the sections oracle is recorded against has one source of truth,
//! the fixture's `"services"` field. CI checks out that commit (read from the fixture) and the generator
//! labels its output with the checked-out HEAD, so neither carries a copy of the commit to go stale.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
use std::path::Path;

fn read(relative: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn the_services_commit_is_written_only_in_the_fixture() {
    let fixture: serde_json::Value =
        serde_json::from_str(&read("tests/fixtures/sections.json")).unwrap();
    let label = fixture["services"]
        .as_str()
        .expect("fixture services field");
    assert!(
        label.len() == 40 && label.bytes().all(|b| b.is_ascii_hexdigit()),
        "fixture services field is a full commit: {label}"
    );
    let ci = read("../../.github/workflows/ci.yml");
    assert!(
        !ci.contains(label),
        "ci.yml repeats the fixture's services commit; check out the commit read from the fixture"
    );
    assert!(
        ci.contains("ref: ${{ steps.sections-ref.outputs.services }}"),
        "ci.yml checks out the sections services at the fixture's commit"
    );
    let generator = read("src/bin/generate-sections-oracle.rs");
    assert!(
        !generator.contains(label),
        "the generator repeats the services commit; it labels the oracle with the source's HEAD"
    );
}
