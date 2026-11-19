//! tools/service-oracles.sh provisions the oracle sources on build hosts (noevia#3104); it must
//! fetch exactly the archives the CI workflow fetches, so a pin moved in one place fails here.
#![allow(clippy::panic, clippy::indexing_slicing)]
use std::collections::BTreeSet;

const SCRIPT: &str = include_str!("../../../tools/service-oracles.sh");
const WORKFLOW: &str = include_str!("../../../.github/workflows/ci.yml");
const ARCHIVE: &str = "https://codeload.github.com/sbstndalton/noevia-services/tar.gz/";

/// (commit, archive sha256) for every services archive the workflow downloads.
fn workflow_pins(workflow: &str) -> BTreeSet<(String, String)> {
    let lines: Vec<&str> = workflow.lines().collect();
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

/// Archives only the CI docling job reads (the retired extraction policy and the engine half,
/// DOCLING_EXTRACT_ORACLE / DOCLING_ENGINE_DIR); build hosts do not provision them.
const CI_ONLY: [(&str, &str); 2] = [
    (
        "53b30a6a30a81690f3508b4b8dbe02ed616e4f34",
        "9e128f2204b1b1e9d3a1ad06916c6bd93b8e2a83b64104b0b42b0e4c5ebe9f06",
    ),
    (
        "35b90f04b4964d550c21dd4fab80c06c50513fcf",
        "39e63210788c75f5fdc5e8630000215f94fc56124b8065e127bc59ed54f6bce4",
    ),
];

#[test]
fn host_provisioning_fetches_exactly_the_ci_pins() {
    let workflow = workflow_pins(WORKFLOW);
    assert_eq!(
        workflow.len(),
        4,
        "expected the docling, laya, retired policy and engine archives: {workflow:?}"
    );
    for (commit, sha) in &workflow {
        assert_eq!(commit.len(), 40, "{commit}");
        assert_eq!(sha.len(), 64, "{sha}");
    }
    let mut expected = script_pins(SCRIPT);
    assert_eq!(expected.len(), 2, "the script provisions docling and laya");
    for (commit, sha) in CI_ONLY {
        assert!(
            expected.insert((commit.to_owned(), sha.to_owned())),
            "{commit} is both CI-only and provisioned"
        );
    }
    assert_eq!(expected, workflow);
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
