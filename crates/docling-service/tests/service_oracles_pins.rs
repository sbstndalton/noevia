//! tools/service-oracles.sh provisions the oracle sources on build hosts (noevia#3104); it must
//! fetch exactly the archives the CI workflow fetches, so a pin moved in one place fails here.
#![allow(clippy::panic, clippy::indexing_slicing)]
use std::collections::BTreeSet;

const SCRIPT: &str = include_str!("../../../tools/service-oracles.sh");
const WORKFLOW: &str = include_str!("../../../.github/workflows/ci.yml");
const ARCHIVE: &str = "https://codeload.github.com/sbstndalton/noevia-services/tar.gz/";

/// The CI `rust` job: from its key to the next job key. The other jobs (docling-native) fetch their
/// own archives, which build hosts do not provision (noevia#3137).
fn rust_job(workflow: &str) -> Vec<&str> {
    let is_job = |line: &str| {
        line.strip_prefix("  ")
            .and_then(|rest| rest.strip_suffix(':'))
            .is_some_and(|key| !key.is_empty() && !key.starts_with(' '))
    };
    workflow
        .lines()
        .skip_while(|line| *line != "  rust:")
        .enumerate()
        .take_while(|(at, line)| *at == 0 || !is_job(line))
        .map(|(_, line)| line)
        .collect()
}

/// (commit, archive sha256) for every services archive the CI rust job downloads.
fn workflow_pins(workflow: &str) -> BTreeSet<(String, String)> {
    let lines = rust_job(workflow);
    assert!(!lines.is_empty(), "rust job missing from the workflow");
    let mut pins = BTreeSet::new();
    for (at, line) in lines.iter().enumerate() {
        let Some((_, rest)) = line.split_once(ARCHIVE) else {
            continue;
        };
        let commit: String = rest.chars().take_while(char::is_ascii_hexdigit).collect();
        let check = lines.get(at + 1).copied().unwrap_or("");
        let sha = check
            .trim_start()
            .strip_prefix("echo '")
            .map(|s| {
                s.chars()
                    .take_while(char::is_ascii_hexdigit)
                    .collect::<String>()
            })
            .unwrap_or_else(|| panic!("no sha256 check after the {commit} download"));
        pins.insert((commit, sha));
    }
    pins
}

/// (commit, archive sha256) for every entry of the script's ORACLES list.
fn script_pins(script: &str) -> BTreeSet<(String, String)> {
    let (_, list) = script
        .split_once("ORACLES=(\n")
        .unwrap_or_else(|| panic!("ORACLES list missing"));
    let (list, _) = list
        .split_once("\n)")
        .unwrap_or_else(|| panic!("ORACLES list unterminated"));
    list.lines()
        .map(|line| {
            let fields: Vec<&str> = line.trim().trim_matches('"').split_whitespace().collect();
            assert_eq!(fields.len(), 5, "bad ORACLES entry: {line}");
            (fields[1].to_owned(), fields[2].to_owned())
        })
        .collect()
}

#[test]
fn host_provisioning_fetches_exactly_the_ci_pins() {
    let workflow = workflow_pins(WORKFLOW);
    assert_eq!(
        workflow.len(),
        2,
        "expected the docling and laya archives: {workflow:?}"
    );
    for (commit, sha) in &workflow {
        assert_eq!(commit.len(), 40, "{commit}");
        assert_eq!(sha.len(), 64, "{sha}");
    }
    assert_eq!(script_pins(SCRIPT), workflow);
}

#[test]
fn a_moved_pin_is_caught() {
    let moved = WORKFLOW.replacen(
        "bbed9b8a5af9f66ea3133fd8ee5495013d11d6c7",
        "0000000000000000000000000000000000000000",
        1,
    );
    assert_ne!(script_pins(SCRIPT), workflow_pins(&moved));
}
