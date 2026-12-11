//! `GET /gate/v1/agent-status`: the always-online agent's status for the web server. Admin only,
//! read-only, rebuilt down to counts and codes (never the file as it is). Synthetic data only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use serde_json::{json, Value};
use std::path::PathBuf;
use support::*;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gate-agent-status-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn status_doc() -> Value {
    json!({
        "schemaVersion": 1,
        "service": "synthetic-leak-service",
        "state": "idle",
        "lastTickUtc": "2026-12-11T23:45:11Z",
        "lastTickOutcome": "slot_busy",
        "tickCount": 21,
        "queue": {"source": "synthetic-leak", "waiting": 1, "userWaiting": 0, "running": 1, "swapping": false, "etaS": 4},
        "counts": {"activeItems": 2, "shortTermMemories": 0, "longTermMemories": 5, "verifiedMethods": 5,
                   "toolsBuilt": 7, "diaryLaneEnabled": false, "diaryProfileEntries": 0, "secretNote": "synthetic-leak"},
        "recentActions": [
            {"tsUtcMs": 1_797_031_691_125u64, "kind": "wake_skipped", "reasonCode": "slot_busy", "ok": true,
             "text": "synthetic-leak free text"},
            {"tsUtcMs": 1_797_031_751_146u64, "kind": "wake_skipped", "reasonCode": "Free text reason!", "ok": true},
        ],
    })
}

async fn gate_with(file: Option<PathBuf>, admin: Option<&str>) -> (FakeRouter, GateHandle) {
    let router =
        FakeRouter::start(&[("route-code", St::Loaded, false)], FakeConfig::default()).await;
    let mut cfg = test_config(router.url());
    cfg.agent_status_file = file;
    cfg.admin_token = admin.map(str::to_owned);
    let gate = start_gate(cfg).await;
    (router, gate)
}

async fn get(gate: &GateHandle, admin: Option<&str>) -> (u16, String, Option<String>) {
    let mut req = client().get(gate.url("/gate/v1/agent-status"));
    if let Some(token) = admin {
        req = req.header("x-noevia-gate-admin", token);
    }
    let res = req.send().await.unwrap();
    let status = res.status().as_u16();
    let cache = res
        .headers()
        .get("cache-control")
        .map(|v| v.to_str().unwrap().to_owned());
    (status, res.text().await.unwrap(), cache)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_configured_file_the_route_does_not_exist() {
    let (_router, gate) = gate_with(None, Some(ADMIN)).await;
    let (status, body, _) = get(&gate, Some(ADMIN)).await;
    assert_eq!(status, 404);
    assert!(body.contains("not_found"), "{body}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_admin_token_reads_it() {
    let dir = scratch("admin");
    let file = dir.join("status.json");
    std::fs::write(&file, status_doc().to_string()).unwrap();
    let (_router, gate) = gate_with(Some(file.clone()), Some(ADMIN)).await;
    for token in [None, Some("wrong-admin-token-000")] {
        let (status, body, _) = get(&gate, token).await;
        assert_eq!(status, 403, "{token:?}");
        assert!(body.contains("admin_required"), "{body}");
        assert!(!body.contains("slot_busy"), "{body}");
    }
    assert_eq!(get(&gate, Some(ADMIN)).await.0, 200);
    // A gate with no admin token configured never serves it.
    let (_router2, open) = gate_with(Some(file), None).await;
    assert_eq!(get(&open, Some(ADMIN)).await.0, 403);
    assert_eq!(get(&open, None).await.0, 403);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_serves_the_documented_fields_and_nothing_else() {
    let dir = scratch("rebuilt");
    let file = dir.join("status.json");
    std::fs::write(&file, status_doc().to_string()).unwrap();
    let (_router, gate) = gate_with(Some(file.clone()), Some(ADMIN)).await;
    let (status, body, cache) = get(&gate, Some(ADMIN)).await;
    assert_eq!(status, 200);
    assert_eq!(cache.as_deref(), Some("no-store"));
    assert!(!body.contains("leak"), "{body}");
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        json,
        json!({
            "schemaVersion": 1, "state": "idle", "lastTickUtc": "2026-12-11T23:45:11Z",
            "lastTickOutcome": "slot_busy", "tickCount": 21,
            "queue": {"waiting": 1, "userWaiting": 0, "running": 1, "swapping": false, "etaS": 4},
            "counts": {"activeItems": 2, "shortTermMemories": 0, "longTermMemories": 5, "verifiedMethods": 5,
                       "toolsBuilt": 7, "diaryLaneEnabled": false, "diaryProfileEntries": 0},
            "recentActions": [
                {"tsUtcMs": 1_797_031_691_125u64, "kind": "wake_skipped", "reasonCode": "slot_busy", "ok": true},
                {"tsUtcMs": 1_797_031_751_146u64, "kind": "wake_skipped", "reasonCode": null, "ok": true},
            ],
        })
    );
    // The file is read at every request: a new tick shows at once.
    let mut next = status_doc();
    next["tickCount"] = json!(22);
    std::fs::write(&file, next.to_string()).unwrap();
    let (_, body, _) = get(&gate, Some(ADMIN)).await;
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["tickCount"],
        22
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_odd_or_oversized_file_is_unavailable_never_passed_on() {
    let dir = scratch("bad");
    let file = dir.join("status.json");
    let (_router, gate) = gate_with(Some(file.clone()), Some(ADMIN)).await;
    // No file yet.
    assert_eq!(get(&gate, Some(ADMIN)).await.0, 503);
    let big = {
        let mut doc = status_doc();
        doc["padding"] = json!("x".repeat(agent_status::MAX_DOCUMENT_BYTES));
        doc.to_string()
    };
    for bad in [
        "not json".to_owned(),
        String::new(),
        json!({"schemaVersion": 2, "state": "idle"}).to_string(),
        json!({"schemaVersion": 1, "state": "free text with spaces"}).to_string(),
        json!(["synthetic-leak"]).to_string(),
        big,
    ] {
        std::fs::write(&file, &bad).unwrap();
        let (status, body, _) = get(&gate, Some(ADMIN)).await;
        assert_eq!(status, 503, "{}", &bad[..bad.len().min(40)]);
        assert!(body.contains("agent_status_unavailable"), "{body}");
        assert!(!body.contains("leak"), "{body}");
    }
    // A directory is not a status file.
    let (_router2, dir_gate) = gate_with(Some(dir), Some(ADMIN)).await;
    assert_eq!(get(&dir_gate, Some(ADMIN)).await.0, 503);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_get_is_a_route() {
    let dir = scratch("methods");
    let file = dir.join("status.json");
    std::fs::write(&file, status_doc().to_string()).unwrap();
    let (_router, gate) = gate_with(Some(file), Some(ADMIN)).await;
    let res = client()
        .post(gate.url("/gate/v1/agent-status"))
        .header("x-noevia-gate-admin", ADMIN)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 404);
}
