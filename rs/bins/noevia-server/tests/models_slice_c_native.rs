//! Integration tests for Models slice C (`NOEVIA_RUST_DOWNLOAD_TRACKER=1`,
//! `NOEVIA_RUST_MODEL_STATE_FORGET=1`, `#3261` `last_loaded` retention, `#3280` embedding
//! in-flight mutation staleness).
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

#[path = "mcp_support/mod.rs"]
mod support;

use noevia_server::{self as srv, config::Config, App};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use support::*;

#[test]
fn strict_switches_refuse_invalid_values_without_echoing() {
    let dir = tempfile::tempdir().unwrap();
    for switch in [
        srv::model_downloads_native::SWITCH,
        srv::model_maint::model_state::FORGET_SWITCH,
    ] {
        let secret = "super-secret-bad-token-42";
        let env: HashMap<String, String> = [
            ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9"),
            ("UI_DATA_DIR", dir.path().to_str().unwrap()),
            (switch, secret),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let err = Config::from_lookup(|k| env.get(k).cloned()).unwrap_err();
        assert!(err.contains(switch), "missing switch name: {err}");
        assert!(!err.contains(secret), "must never echo bad value: {err}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_download_tracker_handles_pull_status_sse_and_zero_node_calls() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    engine_admission::authority::global()
        .node_session("models-slice-c-test", 1)
        .unwrap();

    let node = upstream().await;
    node.set(|r| {
        if r.method == "PUT" && r.path.starts_with("/internal/inference-admission/lease/") {
            let id = r.path.rsplit('/').next().unwrap_or("lease-1");
            return reply(
                "201 Created",
                &format!(
                    r#"{{"lease":"{id}","ttlMs":60000,"headers":{{"x-noevia-lease":"qaLease1"}}}}"#
                ),
            );
        }
        if r.path.starts_with("/internal/inference-admission/lease/") && r.method == "DELETE" {
            return reply("204 No Content", "");
        }
        reply("200 OK", r#"{"ok":true}"#)
    });

    let router = upstream().await;
    router.set(|r| match (r.method.as_str(), r.path.as_str()) {
        ("GET", "/models") => reply(
            "200 OK",
            &json!({
                "data": [{
                    "id": "org/active-dl:Q4",
                    "source": "cache",
                    "status": {
                        "value": "downloading",
                        "progress": { "w": { "total": 100, "done": 25 } }
                    }
                }]
            })
            .to_string(),
        ),
        ("POST", "/models") => {
            if r.body.contains("reject") {
                reply("400 Bad Request", r#"{"error":"refused by router"}"#)
            } else {
                reply("200 OK", r#"{"status":"downloading"}"#)
            }
        }
        ("GET", "/models/sse") => {
            let body = "data: {\"event\":\"download_finished\",\"model\":\"org/sse-done:Q4\"}\n\n";
            (
                std::time::Duration::ZERO,
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                ),
            )
        }
        _ => reply("404 Not Found", "{}"),
    });

    let f = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", node.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
            ("MODEL_MANAGER_KIND", "llamacpp".into()),
            ("MODEL_MANAGER_BASE_URL", router.base()),
            ("NOEVIA_RUST_MODEL_WRITES", "rust".into()),
            ("NOEVIA_RUST_AUTO_ROLES_NATIVE", "1".into()),
            ("NOEVIA_RUST_MODEL_MANAGER_SCAN", "1".into()),
            ("NOEVIA_RUST_DOWNLOAD_TRACKER", "1".into()),
        ],
    )
    .await;

    // Auth gates: 401 anon on GET downloads, 403 member on POST pull.
    let (st, _) = get(f.addr, "/api/models/downloads", "").await;
    assert_eq!(st, 401);
    let post_extra = format!("Origin: http://{}\r\nX-CSRF-Token: csrf\r\n", f.addr);
    let (st, _) = raw(
        f.addr,
        "POST",
        "/api/models/pull",
        MEMBER,
        &post_extra,
        br#"{"checkpoint":"org/sse-done:Q4"}"#,
    )
    .await;
    assert_eq!(st, 403);

    // Admin pull accepted -> tracked and completed via SSE.
    let (st, body) = raw(
        f.addr,
        "POST",
        "/api/models/pull",
        ADMIN,
        &post_extra,
        br#"{"checkpoint":"org/sse-done:Q4"}"#,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["jobId"], "org/sse-done:Q4");
    assert_eq!(body["modelName"], "org/sse-done:Q4");

    // Admin pull rejected by router -> 502 and tracked as rejected.
    let (st, _) = raw(
        f.addr,
        "POST",
        "/api/models/pull",
        ADMIN,
        &post_extra,
        br#"{"checkpoint":"org/reject-me:Q4"}"#,
    )
    .await;
    assert_eq!(st, 502);

    tokio::time::sleep(std::time::Duration::from_millis(120)).await;

    let (st, list) = get(f.addr, "/api/models/downloads", ADMIN).await;
    assert_eq!(st, 200, "{list}");
    let rows = list.as_array().unwrap();
    let find = |m: &str| rows.iter().find(|r| r["model"] == m).unwrap();
    assert_eq!(find("org/active-dl:Q4")["status"], "downloading");
    assert_eq!(find("org/active-dl:Q4")["progress"], 0.25);
    assert_eq!(find("org/sse-done:Q4")["status"], "completed");
    assert_eq!(find("org/sse-done:Q4")["progress"], 1);
    assert_eq!(find("org/reject-me:Q4")["status"], "rejected");

    // Zero Node calls to download bridges when ON!
    let dl_hits: Vec<_> = node
        .seen()
        .into_iter()
        .filter(|s| s.path.contains("download"))
        .collect();
    assert!(
        dl_hits.is_empty(),
        "expected 0 Node download bridge calls when ON, saw: {:?}",
        dl_hits.iter().map(|s| &s.path).collect::<Vec<_>>()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn model_state_forget_switch_skips_node_bridge_when_on_and_calls_when_off() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());

    let forget_hits = Arc::new(AtomicUsize::new(0));
    let fh = Arc::clone(&forget_hits);
    let node = upstream().await;
    node.set(move |r| {
        if r.path == "/internal/model-state/forget" {
            fh.fetch_add(1, Ordering::SeqCst);
            return reply("200 OK", r#"{"ok":true}"#);
        }
        reply("404 Not Found", "{}")
    });

    let store_hdrs = format!("X-Noevia-Store-Token: {STORE_TOKEN}\r\n");

    // OFF: calls Node's /internal/model-state/forget.
    let f_off = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", node.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
        ],
    )
    .await;
    let (st, body) = raw(
        f_off.store,
        "POST",
        "/v1/model-state/forget",
        "",
        &store_hdrs,
        br#"{"name":"qa-chat"}"#,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["nodeCleared"], true);
    assert_eq!(forget_hits.load(Ordering::SeqCst), 1);

    // ON: clears front local state with 0 Node calls.
    let f_on = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", node.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
            ("NOEVIA_RUST_MODEL_STATE_FORGET", "1".into()),
        ],
    )
    .await;
    let (st, body) = raw(
        f_on.store,
        "POST",
        "/v1/model-state/forget",
        "",
        &store_hdrs,
        br#"{"name":"qa-chat"}"#,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["nodeCleared"], false);
    assert_eq!(
        forget_hits.load(Ordering::SeqCst),
        1,
        "must not call Node /internal/model-state/forget when ON"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn issue_3261_code_facts_keeps_front_last_loaded_when_model_facts_native() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let env: HashMap<String, String> = [
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9"),
        ("UI_DATA_DIR", dir.path().to_str().unwrap()),
        ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN),
        ("MODEL_MANAGER_KIND", "llamacpp"),
        ("MODEL_MANAGER_BASE_URL", "http://127.0.0.1:9"),
        ("NOEVIA_RUST_MODEL_FACTS", "1"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    let cfg = Config::from_lookup(|k| env.get(k).cloned()).unwrap();
    let app = App::new(cfg);
    app.config.maint.adopt_last_loaded("qa-loaded-default");
    let record = js_json::JValue::obj([
        ("id", js_json::JValue::from("p1")),
        ("name", js_json::JValue::from("QA")),
    ]);
    // Core returns engine.model = null because MODEL_FACTS=1 never sent firstLoaded to Node.
    let res = srv::code_facts::native(&app, A, &record, || async {
        Some(js_json::JValue::obj([
            ("paused", js_json::JValue::Bool(false)),
            (
                "engine",
                js_json::JValue::obj([("model", js_json::JValue::Null)]),
            ),
        ]))
    })
    .await
    .unwrap();
    assert_eq!(
        res.get("engine").get("model").as_str(),
        Some("qa-loaded-default")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn issue_3280_embedding_intent_pending_marks_embedding_card_stale() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let now_ms = srv::identity::now_ms();
    let start_id = "0123456789abcdef0123456789abcdef";

    fs::write(
        d.path().join("embedding-worker-status.json"),
        serde_json::to_vec(&json!({
            "protocol": "rust-embedding-worker-v1",
            "start": start_id,
            "at": now_ms,
            "serviceAt": now_ms,
            "service": {
                "managed": true,
                "enabled": true,
                "stale": false,
                "running": { "loaded": ["embed-gemma"] }
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let router = upstream().await;
    router.set(|r| {
        if r.path == "/models" {
            return reply(
                "200 OK",
                &json!({
                    "data": [{
                        "id": "embed-gemma",
                        "source": "preset",
                        "status": { "value": "unloaded", "args": ["--embeddings"] }
                    }]
                })
                .to_string(),
            );
        }
        reply("404 Not Found", "{}")
    });

    let node = upstream().await;
    let f = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", node.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
            ("MODEL_MANAGER_KIND", "llamacpp".into()),
            ("MODEL_MANAGER_BASE_URL", router.base()),
            ("NOEVIA_RUST_MODEL_FACTS", "1".into()),
            ("EMBEDDING_MODEL", "embed-gemma".into()),
            ("NOEVIA_START_ID", start_id.into()),
        ],
    )
    .await;

    // 1. Without in-flight intent -> loaded: true
    let (st, rows) = get(f.addr, "/api/models/installed", ADMIN).await;
    assert_eq!(st, 200, "{rows}");
    assert_eq!(rows[0]["name"], "embed-gemma");
    assert_eq!(rows[0]["loaded"], true);

    // 2. With in-flight intent (`done: false`) -> stale -> loaded: false
    fs::write(
        d.path().join(srv::embedding_admin_routes::INTENT_FILE),
        serde_json::to_vec(&json!({
            "protocol": srv::embedding_admin_routes::INTENT_PROTOCOL,
            "start": start_id,
            "at": now_ms,
            "models": [{ "model": "embed-gemma" }],
            "done": false
        }))
        .unwrap(),
    )
    .unwrap();
    let (st, rows) = get(f.addr, "/api/models/installed", ADMIN).await;
    assert_eq!(st, 200, "{rows}");
    assert_eq!(
        rows[0]["loaded"], false,
        "in-flight settings change must mark card stale/unloaded"
    );

    // 3. Intent done (`done: true`) -> loaded: true again
    fs::write(
        d.path().join(srv::embedding_admin_routes::INTENT_FILE),
        serde_json::to_vec(&json!({
            "protocol": srv::embedding_admin_routes::INTENT_PROTOCOL,
            "start": start_id,
            "at": now_ms,
            "models": [{ "model": "embed-gemma" }],
            "done": true
        }))
        .unwrap(),
    )
    .unwrap();
    let (st, rows) = get(f.addr, "/api/models/installed", ADMIN).await;
    assert_eq!(st, 200, "{rows}");
    assert_eq!(rows[0]["loaded"], true);
}
