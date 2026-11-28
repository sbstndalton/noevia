//! tools/service-oracles.sh provisions the oracle sources on build hosts (noevia#3104). Since the
//! monorepo consolidation it exports them from this repo's own history (the former noevia-services
//! commits are ancestors of main), so it must pin exactly these commits and subdirectory trees, and
//! never fetch them: a pin moved in one place fails here. tools/test-service-oracles.sh checks the
//! trees against the history itself (a checkout synced without .git cannot).
#![allow(clippy::panic, clippy::indexing_slicing)]
use std::collections::BTreeSet;

const SCRIPT: &str = include_str!("../../../tools/service-oracles.sh");

/// (name, commit, subdirectory tree, subdirectory, variable): the docling and laya oracles.
const PINS: [(&str, &str, &str, &str, &str); 2] = [
    (
        "docling",
        "bbed9b8a5af9f66ea3133fd8ee5495013d11d6c7",
        "2d8248aeed521bab5b607ebbe0b8f187dcd6d12a",
        "docling",
        "NOEVIA_DOCLING_REFERENCE",
    ),
    (
        "laya",
        "920d57d82d8f4c817760255cff602e15ccc64448",
        "db6f860df278e7d1eb2e45dd1a98872a756794fd",
        "laya",
        "NOEVIA_LAYA_REFERENCE",
    ),
];

type Pin = (String, String, String, String, String);

/// Every entry of the script's ORACLES list.
fn script_pins(script: &str) -> BTreeSet<Pin> {
    let (_, list) = script
        .split_once("ORACLES=(\n")
        .unwrap_or_else(|| panic!("ORACLES list missing"));
    let (list, _) = list
        .split_once("\n)")
        .unwrap_or_else(|| panic!("ORACLES list unterminated"));
    list.lines()
        .map(|line| {
            let f: Vec<&str> = line.trim().trim_matches('"').split_whitespace().collect();
            assert_eq!(f.len(), 5, "bad ORACLES entry: {line}");
            (
                f[0].to_owned(),
                f[1].to_owned(),
                f[2].to_owned(),
                f[3].to_owned(),
                f[4].to_owned(),
            )
        })
        .collect()
}

fn expected() -> BTreeSet<Pin> {
    PINS.iter()
        .map(|&(n, c, t, d, v)| {
            (
                n.to_owned(),
                c.to_owned(),
                t.to_owned(),
                d.to_owned(),
                v.to_owned(),
            )
        })
        .collect()
}

#[test]
fn host_provisioning_pins_exactly_these_commits_and_trees() {
    for (_, commit, tree, _, _) in PINS {
        for id in [commit, tree] {
            assert!(
                id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()),
                "{id}"
            );
        }
    }
    assert_eq!(script_pins(SCRIPT), expected());
}

#[test]
fn the_sources_come_from_local_history_not_the_network() {
    for word in [
        "codeload",
        "noevia-services",
        "curl",
        "wget",
        "NOEVIA_READ_TOKEN",
        "Authorization",
    ] {
        assert!(!SCRIPT.contains(word), "service-oracles.sh mentions {word}");
    }
    for needle in [
        "merge-base --is-ancestor \"$commit\" HEAD",
        "rev-parse --verify --quiet \"$commit:$dir\"",
        "[ \"$got\" = \"$tree\" ]",
        "git -C \"$repo\" archive --format=tar --prefix=\"$dir/\" \"$tree\"",
    ] {
        assert!(SCRIPT.contains(needle), "service-oracles.sh lost: {needle}");
    }
}

#[test]
fn a_moved_pin_is_caught() {
    for (_, commit, tree, _, _) in PINS {
        for id in [commit, tree] {
            let moved = SCRIPT.replacen(id, "0000000000000000000000000000000000000000", 1);
            assert_ne!(script_pins(&moved), expected(), "{id}");
        }
    }
}
