//! Zero hard-coded model names in the slot code (plan §1.8). Scans the slot paths that exist and
//! fails on a case-insensitive match of the family patterns kept as test data in
//! `tests/model-family-denylist.txt` (one regex alternative per line). Model names live only in
//! data: `provider-slots.json`, the engine's preset files, `LLAMA_PIN.json` and the decider table.
//!
//! Paths the later PRs add to the scan (not failures while they do not exist or are not theirs):
//! - TODO(PR2): `crates/slot-router` (new crate).
//! - TODO(PR2): `crates/model-router/src` and `crates/inference-admission/src`, once PR2's lane
//!   work owns them (today `model-router` names a production container in its protection tests).
//! - TODO(PR3): `web/src/v2/surfaces/SlotEditor.tsx` (lives in noevia-web).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

/// Scanned, relative to the workspace root.
const SCANNED: &[&str] = &[
    "crates/provider-slots/src",
    "crates/provider-slots/tests",
    "crates/provider-slots/Cargo.toml",
    "bins/noevia-server/src/slot_routes.rs",
    "bins/noevia-server/tests/provider_slots.rs",
    "contracts/http/provider-slots.v1.json",
];

/// The denylist itself is the one file allowed to hold the patterns.
const DENYLIST: &str = "model-family-denylist.txt";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn pattern() -> regex::Regex {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join(DENYLIST),
    )
    .unwrap();
    let alternatives: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    assert!(!alternatives.is_empty(), "the denylist is empty");
    regex::Regex::new(&format!("(?i)(?:{})", alternatives.join("|"))).unwrap()
}

fn files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(path)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for e in entries {
            files(&e, out);
        }
    } else if path.file_name().and_then(|n| n.to_str()) != Some(DENYLIST) {
        out.push(path.to_path_buf());
    }
}

#[test]
fn slot_code_names_no_model_family() {
    let re = pattern();
    let root = root();
    let mut scanned = Vec::new();
    for rel in SCANNED {
        let p = root.join(rel);
        assert!(
            p.exists(),
            "{rel} is listed for the scan but does not exist"
        );
        files(&p, &mut scanned);
    }
    assert!(scanned.len() >= 6, "too few files scanned: {scanned:?}");
    let mut hits = Vec::new();
    for file in &scanned {
        let text = std::fs::read_to_string(file).unwrap();
        for (n, line) in text.lines().enumerate() {
            if let Some(m) = re.find(line) {
                hits.push(format!(
                    "{}:{}: {}",
                    file.strip_prefix(&root).unwrap_or(file).display(),
                    n + 1,
                    m.as_str()
                ));
            }
        }
    }
    assert!(
        hits.is_empty(),
        "model family names in slot code:\n{}",
        hits.join("\n")
    );
}

#[test]
fn the_denylist_catches_what_it_is_meant_to() {
    let re = pattern();
    // Built from parts so this file never holds a whole name itself.
    let samples = [
        ["qw", "en"],
        ["gem", "ma"],
        ["bon", "sai"],
        ["LF", "M"],
        ["llama", "-3"],
        ["llama", "3"],
        ["mis", "tral"],
        ["phi", "-4"],
        ["flash", "-next"],
        ["ink", "ling"],
        ["deepseek", "-r1"],
        ["deepseek", "v3"],
        ["gpt", "-5"],
        ["claude", "-x"],
        ["gemini", "-2"],
    ];
    for [a, b] in samples {
        let name = format!("{a}{b}");
        assert!(re.is_match(&name), "{name} is not caught");
    }
    for clean in [
        "model-a",
        "model-b",
        "fast_worker",
        "noevia-engine",
        "llama-server",
        "chatgpt",
    ] {
        assert!(!re.is_match(clean), "{clean} is a false positive");
    }
}
