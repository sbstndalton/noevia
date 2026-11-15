//! The guard manifest against the script this binary replaces: on tests/parity/web-supervisor.sh
//! (the copy of noevia build/web-supervisor.sh) the assembler's rules earn exactly the guards this
//! binary lists, and the assembler's own mutation fixtures (deploy/tools/test-assemble-release.sh,
//! test-dav-listener-pairing.sh) drop exactly the guard they target. Then the CLI end to end.

use std::path::Path;
use std::process::Command;
use web_supervisor::guards::{self, ENFORCED, MANIFEST_HEADER};

fn script() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/parity/web-supervisor.sh");
    std::fs::read(path).unwrap_or_else(|e| unreachable!("{e}"))
}

fn without(ids: &[&str]) -> Vec<&'static str> {
    ENFORCED
        .iter()
        .copied()
        .filter(|id| !ids.contains(id))
        .collect()
}

fn earned(text: &str) -> Vec<&'static str> {
    guards::shell_guards(Some(text.as_bytes()))
}

#[test]
fn the_replaced_script_earns_exactly_what_this_binary_enforces() {
    let text = script();
    assert_eq!(guards::shell_guards(Some(&text)), ENFORCED);
    assert_eq!(guards::shell_manifest(Some(&text)), guards::manifest());
}

#[test]
fn every_guard_refusal_is_the_assemblers_wording() {
    for g in guards::GUARDS {
        assert!(!g.refusal.is_empty(), "{}", g.id);
        assert!(g.refusal.contains("supervisor"), "{}", g.id);
    }
}

#[test]
fn the_assemblers_calibration_mutations_drop_only_that_guard() {
    let text = String::from_utf8(script()).unwrap_or_else(|e| unreachable!("{e}"));
    // sed 's#rust-calibration-worker-v2#rust-calibration-worker#g; s#noevia-calibration-worker-rust/2#…/1#g'
    let v1 = text
        .replace("rust-calibration-worker-v2", "rust-calibration-worker")
        .replace(
            "noevia-calibration-worker-rust/2",
            "noevia-calibration-worker-rust/1",
        );
    assert_eq!(earned(&v1), without(&["calibration-worker-v2"]));
    // grep -v 'CALIBRATION_WORKER_OWNER\|rust-calibration-worker'
    let dropped: String = text
        .split_inclusive('\n')
        .filter(|l| {
            !l.contains("CALIBRATION_WORKER_OWNER") && !l.contains("rust-calibration-worker")
        })
        .collect();
    assert_eq!(earned(&dropped), without(&["calibration-worker-v2"]));
}

#[test]
fn removing_each_guards_lines_drops_that_guard_alone() {
    let text = String::from_utf8(script()).unwrap_or_else(|e| unreachable!("{e}"));
    let cases: &[(&str, &[&str])] = &[
        ("diary-backup-worker", &["rust-diary-backup-worker"]),
        ("budget-watch", &["BUDGET_WATCH_OWNER"]),
        ("web-address-write", &["rust-web-address-write"]),
        ("web-address-read", &["WEB_ADDRESS_READ_OWNER"]),
        ("start-id-both", &["NOEVIA_START_ID=\"$start_id\""]),
        ("dav-listener-v1", &["rust-dav-listener-v1"]),
        (
            "feature-producer",
            &["makes the front the feature producer"],
        ),
    ];
    // Seven guards here; the calibration worker's is dropped the same way in the test above
    // (noevia#2843 item 3).
    for (id, needles) in cases {
        let cut: String = text
            .split_inclusive('\n')
            .filter(|l| !needles.iter().any(|n| l.contains(n)))
            .collect();
        assert_eq!(earned(&cut), without(&[*id]), "{id}");
    }
    // The DAV comparison turned into comments alone no longer counts.
    let commented: String = text
        .split_inclusive('\n')
        .map(|l| {
            if l.contains("rust-dav-listener-v1") {
                format!("# {l}")
            } else {
                l.to_owned()
            }
        })
        .collect();
    assert_eq!(earned(&commented), without(&["dav-listener-v1"]));
}

#[test]
fn the_assemblers_start_id_fixtures_count_lines() {
    let node = "NOEVIA_START_ID=\"$start_id\" node server/index.cjs &\n";
    assert!(!earned(node).contains(&"start-id-both"));
    let both = format!("{node}NOEVIA_START_ID=\"$start_id\" \"$bin\" &\n");
    assert_eq!(earned(&both), vec!["start-id-both"]);
}

fn bin() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_noevia-web-supervisor"));
    // Nothing in the environment matters for the manifest: a refused start would print otherwise.
    cmd.env_clear();
    cmd
}

#[test]
fn the_cli_prints_both_manifests_and_starts_nothing() {
    let out = bin()
        .arg("--guards")
        .output()
        .unwrap_or_else(|e| unreachable!("{e}"));
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), guards::manifest());
    assert!(out.stderr.is_empty());

    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/parity/web-supervisor.sh");
    let out = bin()
        .arg("--guards-of")
        .arg(path)
        .output()
        .unwrap_or_else(|e| unreachable!("{e}"));
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), guards::manifest());

    let out = bin()
        .args(["--guards-of", "/nonexistent/web-supervisor.sh"])
        .output()
        .unwrap_or_else(|e| unreachable!("{e}"));
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("{MANIFEST_HEADER}\n")
    );

    let bad_args: [&[&str]; 3] = [
        &["--guards-of"],
        &["--guards-of", "a", "b"],
        &["--guards", "x"],
    ];
    for bad in bad_args {
        let out = bin()
            .args(bad)
            .output()
            .unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(out.status.code(), Some(2), "{bad:?}");
        assert!(out.stdout.is_empty(), "{bad:?}");
    }
}

#[test]
fn the_replaced_script_passes_a_release_that_moves_everything_and_a_cut_one_does_not() {
    use guards::{verdict, ReleaseFacts, WebAddress};
    let all = ReleaseFacts {
        diary_backup_worker: true,
        budget_watch: true,
        calibration_worker: true,
        web_address: WebAddress::ReadsAndWrites,
        front_reads_start_id: true,
        dav_listener_v1: true,
        feature_producer: true,
    };
    let text = String::from_utf8(script()).unwrap_or_else(|e| unreachable!("{e}"));
    assert_eq!(verdict(&all, &earned(&text)), Ok(()));
    let cut: String = text
        .split_inclusive('\n')
        .filter(|l| !l.contains("rust-calibration-worker"))
        .collect();
    let refused = verdict(&all, &earned(&cut)).err().map(|g| g.refusal);
    assert_eq!(
        refused,
        Some("calibration worker pairing: web supervisor lacks a prelaunch capability comparison")
    );
    // The Rust supervisor's own list passes the same release.
    assert_eq!(verdict(&all, ENFORCED), Ok(()));
}

#[test]
fn the_start_id_refusal_names_the_release_rs_ref_as_the_assembler_does() {
    // assemble-release.sh: die "noevia-rs at $rs_ref needs NOEVIA_START_ID, but this release's ..."
    for guard in guards::GUARDS {
        let msg = guard.message("abc1234");
        if guard.id == "start-id-both" {
            assert!(
                msg.starts_with("noevia-rs at abc1234 needs NOEVIA_START_ID, but this release's"),
                "{msg}"
            );
        } else {
            assert_eq!(msg, guard.refusal, "{}", guard.id);
        }
    }
}
