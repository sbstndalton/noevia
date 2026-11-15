//! core server/model-folder-sync.test.cjs, case by case, over the scripted host, plus the paths that file
//! does not reach (the held batch's lost lease, the re-entrant scan, the state file's 500 cap).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
mod common;

use common::{play, temp_dir};
use model_folder_sync::FolderSync;
use serde_json::json;

#[test]
fn new_files_are_registered_once_and_the_engine_is_reloaded_once() {
    let dir = temp_dir("once");
    let out = play(
        &json!({ "list": [{ "ok": ["new-a", "new-b"] }, { "ok": [] }], "runs": 2 }),
        &dir,
    );
    assert_eq!(
        out.calls,
        [
            "busy",
            "list",
            "busy",
            "register:new-a",
            "busy",
            "register:new-b",
            "reload",
            "busy",
            "list"
        ]
    );
    assert_eq!(
        out.logs,
        ["[models] set up 2 new models from the models folder: new-a, new-b."]
    );
    assert_eq!(
        out.reports,
        [
            r#"{"added":["new-a","new-b"],"skipped":[],"failed":[],"at":1000}"#,
            r#"{"added":[],"skipped":[],"failed":[],"at":1001}"#
        ]
    );
    assert_eq!(out.state_after, None, "nothing refused, no file");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_file_the_manager_refuses_is_never_retried_across_restarts() {
    let dir = temp_dir("refused");
    let refuse = json!({ "status": 400, "message": "draft heads are not registered on their own" });
    let first = play(
        &json!({
            "list": [{ "ok": ["mtp-head"] }, { "ok": ["mtp-head"] }],
            "register": { "mtp-head": [refuse.clone(), refuse] },
            "runs": 2,
        }),
        &dir,
    );
    assert_eq!(
        first.calls.iter().filter(|c| c.starts_with("register:")).count(),
        1
    );
    assert_eq!(first.state_after.as_deref(), Some(r#"{"skip":["mtp-head"]}"#));
    assert_eq!(
        first.reports[1],
        r#"{"added":[],"skipped":["mtp-head"],"failed":[],"at":1001}"#
    );
    // A restart reads the file: no attempt.
    let file = dir.join(model_folder_sync::STATE_FILE);
    let again = FolderSync::new(Some(file));
    assert_eq!(again.skipped(), ["mtp-head"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_transient_failure_is_retried_and_a_failed_reload_says_so() {
    let dir = temp_dir("transient");
    let out = play(
        &json!({
            "list": [{ "ok": ["later"] }, { "ok": ["later"] }],
            "register": { "later": [{ "status": 502, "message": "model manager unreachable" }] },
            "reload": [false],
            "runs": 2,
        }),
        &dir,
    );
    assert_eq!(
        out.logs,
        [
            "[models] could not set up: later (model manager unreachable)",
            "[models] set up 1 new model from the models folder: later. The engine will offer them after its next reload."
        ]
    );
    assert_eq!(
        out.reports[0],
        r#"{"added":[],"skipped":[],"failed":["later (model manager unreachable)"],"at":1000}"#
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_failure_without_a_status_or_message_reads_error() {
    let dir = temp_dir("nomessage");
    let out = play(
        &json!({ "list": [{ "ok": ["x"] }], "register": { "x": [{ "status": null, "message": "" }] } }),
        &dir,
    );
    assert_eq!(out.logs, ["[models] could not set up: x (error)"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_failing_scan_is_logged_and_never_throws() {
    let dir = temp_dir("offline");
    let out = play(&json!({ "list": [{ "fail": { "message": "offline" } }] }), &dir);
    assert_eq!(out.reports, [r#"{"added":[],"error":"offline"}"#]);
    assert_eq!(out.logs, ["[models] folder scan failed: offline"]);
    let blank = play(&json!({ "list": [{ "fail": { "message": "" } }] }), &dir);
    assert_eq!(blank.reports, [r#"{"added":[],"error":"Error"}"#]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn issue_872_no_write_while_tuning_and_the_next_tick_registers() {
    let dir = temp_dir("872");
    // Run 1: busy up front. Run 2: free up front, busy again after the first registration. Run 3: free.
    let out = play(
        &json!({
            "busy": [true, false, false, true, false, false, false],
            "list": [{ "ok": ["new-a", "new-b"] }, { "ok": ["new-a", "new-b"] }],
            "runs": 3,
        }),
        &dir,
    );
    assert_eq!(out.reports[0], r#"{"added":[],"deferred":true,"at":1000}"#);
    assert_eq!(
        out.reports[1],
        r#"{"added":["new-a"],"skipped":[],"failed":[],"deferred":true,"at":1001}"#
    );
    assert_eq!(
        out.reports[2],
        r#"{"added":["new-a","new-b"],"skipped":[],"failed":[],"at":1002}"#
    );
    assert_eq!(
        out.calls,
        [
            "busy",
            "busy",
            "list",
            "busy",
            "register:new-a",
            "busy",
            "reload",
            "busy",
            "list",
            "busy",
            "register:new-a",
            "busy",
            "register:new-b",
            "reload"
        ]
    );
    // A busy check that throws counts as busy.
    let failing = play(&json!({ "busy": ["throw"], "list": [{ "ok": ["x"] }] }), &dir);
    assert_eq!(failing.reports, [r#"{"added":[],"deferred":true,"at":1000}"#]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn issue_2276_a_refused_hold_defers_without_skipping() {
    let dir = temp_dir("2276a");
    let out = play(
        &json!({ "held": true, "list": [{ "ok": ["later"] }], "hold": ["refused"] }),
        &dir,
    );
    assert_eq!(
        out.reports,
        [r#"{"added":[],"skipped":[],"deferred":true,"at":1000}"#]
    );
    assert_eq!(out.calls, ["busy", "list", "write:begin", "write:refused"]);
    assert_eq!(out.state_after, None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn issue_2276_the_batch_and_its_single_reload_keep_the_hold() {
    let dir = temp_dir("2276b");
    let out = play(
        &json!({
            "held": true,
            "list": [{ "ok": ["one", "two"] }, { "ok": ["one", "two"] }],
            "hold": ["refused", "ok"],
            "runs": 2,
        }),
        &dir,
    );
    assert_eq!(
        out.reports[1],
        r#"{"added":["one","two"],"skipped":[],"failed":[],"at":1001}"#
    );
    // No per-file busy check inside a held batch; one reload inside the hold.
    assert_eq!(
        out.calls,
        [
            "busy",
            "list",
            "write:begin",
            "write:refused",
            "busy",
            "list",
            "write:begin",
            "register:one",
            "register:two",
            "write:end:true",
            "reload"
        ]
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_held_batch_with_nothing_set_up_asks_no_reload() {
    let dir = temp_dir("noreload");
    let out = play(
        &json!({
            "held": true,
            "list": [{ "ok": ["bad"] }],
            "register": { "bad": [{ "status": 409, "message": "taken" }] },
        }),
        &dir,
    );
    assert_eq!(
        out.calls,
        ["busy", "list", "write:begin", "register:bad", "write:end:false"]
    );
    assert_eq!(
        out.reports,
        [r#"{"added":[],"skipped":["bad"],"failed":[],"at":1000}"#]
    );
    assert!(out.logs.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_hold_that_fails_or_a_lease_lost_after_the_write_fails_the_scan() {
    let dir = temp_dir("lost");
    let failed = play(
        &json!({ "held": true, "list": [{ "ok": ["a"] }], "hold": [{ "fail": "engine unavailable" }] }),
        &dir,
    );
    assert_eq!(failed.reports, [r#"{"added":[],"error":"engine unavailable"}"#]);
    assert_eq!(failed.logs, ["[models] folder scan failed: engine unavailable"]);
    // The registrations ran; the report still says none (Node's rethrow drops them), and the refused one
    // is remembered.
    let lost = play(
        &json!({
            "held": true,
            "list": [{ "ok": ["a", "b"] }],
            "register": { "b": [{ "status": 404, "message": "gone" }] },
            "hold": [{ "lost": "The maintenance lease was lost, so this change stopped." }],
        }),
        &dir,
    );
    assert_eq!(
        lost.reports,
        [r#"{"added":[],"error":"The maintenance lease was lost, so this change stopped."}"#]
    );
    assert_eq!(
        lost.calls,
        ["busy", "list", "write:begin", "register:a", "register:b", "write:lost"]
    );
    assert_eq!(lost.state_after.as_deref(), Some(r#"{"skip":["b"]}"#));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_scan_during_a_scan_returns_at_once() {
    let dir = temp_dir("reenter");
    let out = play(
        &json!({ "list": [{ "ok": ["a"] }], "reenterAt": "a" }),
        &dir,
    );
    assert_eq!(out.reentry.as_deref(), Some(r#"{"added":[],"skipped":[]}"#));
    assert_eq!(out.calls, ["busy", "list", "busy", "register:a", "reload"]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn the_state_file_keeps_its_last_500_and_unreadable_files_start_empty() {
    let dir = temp_dir("cap");
    let seed: Vec<String> = (0..500).map(|i| format!("old-{i}")).collect();
    let out = play(
        &json!({
            "state": json!({ "skip": seed }).to_string(),
            "list": [{ "ok": ["new"] }],
            "register": { "new": [{ "status": 400, "message": "no" }] },
        }),
        &dir,
    );
    let after: serde_json::Value =
        serde_json::from_str(out.state_after.as_deref().unwrap()).unwrap();
    let skip = after["skip"].as_array().unwrap();
    assert_eq!(skip.len(), 500);
    assert_eq!(skip[0], "old-1");
    assert_eq!(skip[499], "new");
    // The in-process list keeps all 501.
    assert!(out.reports[0].contains(r#""old-0""#));
    for text in ["", "{", "null", r#"{"skip":7}"#] {
        let sync = play(&json!({ "state": text, "list": [{ "ok": ["x"] }] }), &dir);
        assert_eq!(
            sync.reports,
            [r#"{"added":["x"],"skipped":[],"failed":[],"at":1000}"#],
            "state {text:?}"
        );
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn the_state_file_is_private_when_created() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("mode");
    let _ = play(
        &json!({ "list": [{ "ok": ["x"] }], "register": { "x": [{ "status": 409, "message": "taken" }] } }),
        &dir,
    );
    let meta = std::fs::metadata(dir.join(model_folder_sync::STATE_FILE)).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn stop_is_for_good() {
    let sync = FolderSync::new(None);
    assert!(!sync.stopped());
    sync.stop();
    assert!(sync.stopped());
}

#[test]
fn a_stem_listed_twice_is_registered_once_and_never_remembered() {
    // noevia#2841 item 2: Node registered it twice, and the second answer (409, the name is taken by the
    // first) put a model it had just set up on the never-retry list. The port registers each stem of one
    // listing once, so the scripted 409 is never asked for.
    let dir = temp_dir("twice");
    let out = play(
        &json!({
            "list": [{ "ok": ["qa-a", "qa-b", "qa-a"] }],
            "register": { "qa-a": ["ok", { "status": 409, "message": "taken" }] },
        }),
        &dir,
    );
    assert_eq!(
        out.calls,
        [
            "busy",
            "list",
            "busy",
            "register:qa-a",
            "busy",
            "register:qa-b",
            "reload"
        ]
    );
    assert_eq!(out.state_after, None, "nothing remembered");
    assert_eq!(
        out.reports,
        [r#"{"added":["qa-a","qa-b"],"skipped":[],"failed":[],"at":1000}"#]
    );
    assert_eq!(
        out.logs,
        ["[models] set up 2 new models from the models folder: qa-a, qa-b."]
    );
    // A stem already on the never-retry list is still skipped however often it is listed.
    let seeded = temp_dir("twice-seeded");
    let out = play(
        &json!({ "state": r#"{"skip":["qa-a"]}"#, "list": [{ "ok": ["qa-a", "qa-a", "qa-c", "qa-c"] }] }),
        &seeded,
    );
    assert_eq!(
        out.calls,
        ["busy", "list", "busy", "register:qa-c", "reload"]
    );
    let _ = std::fs::remove_dir_all(dir);
    let _ = std::fs::remove_dir_all(seeded);
}
