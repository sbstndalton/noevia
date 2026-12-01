//! Integration and ON/OFF parity tests for `NOEVIA_RUST_MODEL_FACTS=1` (Models slice A, #3247).
//! Synthetic model states only; never starts a real model run.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

#[path = "mcp_support/mod.rs"]
mod support;

use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;
use support::*;

fn sha256_hex(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn router_suffix(base: &str) -> String {
    let trimmed = base.trim_end_matches('/');
    let trimmed = trimmed.strip_suffix("/v1").unwrap_or(trimmed);
    sha256_hex(trimmed)[..16].to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preset_read_native_serves_without_node_and_matches_contract() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let ini = d.path().join("models.ini");
    let text =
        "version = 1\n\n[*]\nparallel = 2\n\n[chat-a]\nmodel = /models/a.gguf\nctx-size = 4096\n";
    fs::write(&ini, text).unwrap();

    let up = upstream().await;
    up.set(|_| {
        reply(
            "500 Internal Server Error",
            r#"{"error":"node must not be called"}"#,
        )
    });

    let f = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", up.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
            ("NOEVIA_RUST_MODEL_FACTS", "1".into()),
            ("MODEL_MANAGER_KIND", "llamacpp".into()),
            ("MODEL_MANAGER_BASE_URL", "http://127.0.0.1:1".into()),
            ("LLAMACPP_PRESET_PATH", ini.to_string_lossy().into_owned()),
        ],
    )
    .await;

    // Auth gates still enforced.
    assert_eq!(
        get(f.addr, "/api/models/preset?model=chat-a", "").await.0,
        401
    );
    assert_eq!(
        get(f.addr, "/api/models/preset?model=chat-a", MEMBER)
            .await
            .0,
        403
    );

    // Existing section.
    let (status, body) = get(f.addr, "/api/models/preset?model=chat-a", ADMIN).await;
    assert_eq!(status, 200, "{body}");
    let v = body;
    assert_eq!(v["model"], "chat-a");
    assert_eq!(v["revision"], sha256_hex(text));
    assert_eq!(v["exists"], true);
    assert_eq!(v["options"], json!({ "ctx-size": "4096" }));
    assert_eq!(v["defaults"], json!({ "parallel": "2" }));
    assert!(v["fields"].as_array().unwrap().contains(&json!("ctx-size")));
    assert!(up.seen().is_empty(), "Node must receive 0 calls when ON");

    // Absent section.
    let (status, body) = get(f.addr, "/api/models/preset?model=missing-m", ADMIN).await;
    assert_eq!(status, 200, "{body}");
    let v = body;
    assert_eq!(v["exists"], false);
    assert_eq!(v["options"], json!({}));
    assert_eq!(v["defaults"], json!({ "parallel": "2" }));

    // Fault cases: duplicate sections (409), oversized (413), missing file (500).
    fs::write(&ini, "[dup]\nctx-size = 4096\n[dup]\nctx-size = 8192\n").unwrap();
    assert_eq!(
        get(f.addr, "/api/models/preset?model=dup", ADMIN).await.0,
        409
    );

    fs::write(&ini, "x".repeat(1024 * 1024 + 1)).unwrap();
    assert_eq!(
        get(f.addr, "/api/models/preset?model=dup", ADMIN).await.0,
        413
    );

    fs::remove_file(&ini).unwrap();
    assert_eq!(
        get(f.addr, "/api/models/preset?model=dup", ADMIN).await.0,
        500
    );
    assert!(up.seen().is_empty(), "Node must still receive 0 calls");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn preset_read_unconfigured_returns_501_without_node() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let up = upstream().await;
    up.set(|_| reply("500 Internal Server Error", "{}"));

    let f = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", up.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
            ("NOEVIA_RUST_MODEL_FACTS", "1".into()),
            ("MODEL_MANAGER_KIND", "llamacpp".into()),
            ("MODEL_MANAGER_BASE_URL", "http://127.0.0.1:1".into()),
        ],
    )
    .await;

    let (status, body) = get(f.addr, "/api/models/preset?model=chat-a", ADMIN).await;
    assert_eq!(status, 501, "{body}");
    assert!(up.seen().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idle_unload_read_native_computes_applied_from_reload_guard_without_node() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());

    let up = upstream().await;
    up.set(|_| reply("500 Internal Server Error", "{}"));

    let loader = upstream().await;
    loader.set(|r| {
        if r.path == "/api/v1/idle-unload" {
            return reply(
                "200 OK",
                &json!({
                    "seconds": 900,
                    "source": "setting",
                    "fallbackSeconds": 1800,
                    "fallbackSource": "default",
                    "defaultSeconds": 1800,
                    "minSeconds": 300,
                    "maxSeconds": 86400
                })
                .to_string(),
            );
        }
        reply("404 Not Found", "{}")
    });

    let router = upstream().await;
    router.set(|r| {
        if r.path == "/models" {
            return reply(
                "200 OK",
                &json!({
                    "data": [
                        { "id": "chat-a", "status": { "value": "unloaded", "preset": "[chat-a]\nmodel = /models/a.gguf\n", "args": ["-m", "/models/a.gguf"] } }
                    ]
                })
                .to_string(),
            );
        }
        reply("404 Not Found", "{}")
    });

    // Seed the reload-guard state file so router_text matches the router's current view.
    let ini_text = "[*]\nsleep-idle-seconds = 900\n\n[chat-a]\nmodel = /models/a.gguf\n";
    let guard_view = noevia_server::model_maint::reload::engine_view(&[json!({
        "id": "chat-a",
        "status": { "value": "unloaded", "preset": "[chat-a]\nmodel = /models/a.gguf\n", "args": ["-m", "/models/a.gguf"] }
    })])
    .unwrap();
    let suffix = router_suffix(&router.base());
    fs::write(
        d.path().join(format!("native-preset-reload-{suffix}.json")),
        json!({ "view": guard_view, "text": ini_text }).to_string(),
    )
    .unwrap();

    let f = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", up.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
            ("NOEVIA_RUST_MODEL_FACTS", "1".into()),
            ("MODEL_LOADER_URL", loader.base()),
            ("MODEL_MANAGER_KIND", "llamacpp".into()),
            ("MODEL_MANAGER_BASE_URL", router.base()),
        ],
    )
    .await;

    let (status, body) = get(f.addr, "/api/models/idle-unload", ADMIN).await;
    assert_eq!(status, 200, "{body}");
    let v = body;
    assert_eq!(v["seconds"], 900);
    assert_eq!(v["source"], "setting");
    assert_eq!(v["applied"], true);
    assert!(up.seen().is_empty(), "Node must receive 0 calls when ON");

    // When router_text has a different sleep-idle-seconds, applied becomes false.
    let stale_text = "[*]\nsleep-idle-seconds = 1800\n\n[chat-a]\nmodel = /models/a.gguf\n";
    fs::write(
        d.path().join(format!("native-preset-reload-{suffix}.json")),
        json!({ "view": guard_view, "text": stale_text }).to_string(),
    )
    .unwrap();
    let (status, body) = get(f.addr, "/api/models/idle-unload", ADMIN).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["applied"], false);
    assert!(up.seen().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn installed_models_native_serves_without_node_and_respects_sidecars_and_scan() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());

    let up = upstream().await;
    up.set(|_| reply("500 Internal Server Error", "{}"));

    let loader = upstream().await;
    loader.set(|r| {
        if r.path == "/api/v1/models" {
            return reply(
                "200 OK",
                &json!({
                    "models": [
                        {
                            "modelId": "chat-a",
                            "sections": ["chat-a"],
                            "bytes": 4_500_000_000u64,
                            "shape": "Q4_K_M"
                        }
                    ]
                })
                .to_string(),
            );
        }
        if r.path == "/api/v1/backends" {
            return reply(
                "200 OK",
                &json!({
                    "backends": [
                        { "status": "running", "loaded_model": "embed-sidecar" }
                    ]
                })
                .to_string(),
            );
        }
        reply("404 Not Found", "{}")
    });

    let router = upstream().await;
    router.set(|r| {
        if r.path == "/models" {
            return reply(
                "200 OK",
                &json!({
                    "data": [
                        {
                            "id": "chat-a",
                            "source": "preset",
                            "status": { "value": "unloaded", "args": ["-m", "/models/chat-a.gguf"] }
                        },
                        {
                            "id": "ghost-model",
                            "source": "preset",
                            "status": { "value": "unloaded", "args": ["-m", "/models/ghost.gguf"] }
                        },
                        {
                            "id": "embed-sidecar",
                            "source": "preset",
                            "status": { "value": "unloaded", "args": ["-m", "/models/embed.gguf", "--embedding"] }
                        }
                    ]
                })
                .to_string(),
            );
        }
        reply("404 Not Found", "{}")
    });

    let f = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", up.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
            ("NOEVIA_RUST_MODEL_FACTS", "1".into()),
            ("MODEL_LOADER_URL", loader.base()),
            ("MODEL_MANAGER_KIND", "llamacpp".into()),
            ("MODEL_MANAGER_BASE_URL", router.base()),
            ("EMBEDDING_MODEL", "embed-sidecar".into()),
        ],
    )
    .await;

    let (status, body) = get(f.addr, "/api/models/installed", ADMIN).await;
    assert_eq!(status, 200, "{body}");
    let list = body.as_array().unwrap().clone();
    assert_eq!(list.len(), 3, "{body}");

    let chat_a = list.iter().find(|m| m["name"] == "chat-a").unwrap();
    assert_eq!(chat_a["sizeGB"], 4.5);
    assert_eq!(chat_a["shape"], "Q4_K_M");
    assert_eq!(chat_a["missingFile"], false);
    assert_eq!(chat_a["status"], "unloaded");
    assert_eq!(
        (chat_a["chatCapable"].clone(), chat_a["servable"].clone()),
        (json!(true), json!(true))
    );

    let ghost = list.iter().find(|m| m["name"] == "ghost-model").unwrap();
    assert_eq!(ghost["missingFile"], true);
    assert_eq!(ghost["status"], "missing");
    assert_eq!(
        (ghost["chatCapable"].clone(), ghost["servable"].clone()),
        (json!(true), json!(false))
    );

    let embed = list.iter().find(|m| m["name"] == "embed-sidecar").unwrap();
    assert_eq!(embed["sidecarProtected"], true);
    assert_eq!(
        (embed["chatCapable"].clone(), embed["servable"].clone()),
        (json!(false), json!(false))
    );
    assert_eq!(embed["loaded"], true);
    assert_eq!(embed["status"], "loaded");
    assert_eq!(embed["missingFile"], false);

    assert!(up.seen().is_empty(), "Node must receive 0 calls when ON");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switch_off_preserves_node_bridge_calls() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());
    let up = upstream().await;
    up.set(|r| {
        if r.path == "/internal/preset-read/facts" {
            return reply(
                "200 OK",
                &json!({
                    "kind": "preset",
                    "revision": "b".repeat(64),
                    "exists": true,
                    "options": { "ctx-size": "2048" },
                    "defaults": {},
                    "fields": ["ctx-size"]
                })
                .to_string(),
            );
        }
        reply("404 Not Found", "{}")
    });

    let f = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", up.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
            // Default OFF (unset).
            ("MODEL_MANAGER_KIND", "llamacpp".into()),
            ("MODEL_MANAGER_BASE_URL", "http://127.0.0.1:1".into()),
        ],
    )
    .await;

    let (status, body) = get(f.addr, "/api/models/preset?model=chat-a", ADMIN).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["revision"], "b".repeat(64));
    assert_eq!(up.seen().len(), 1);
    assert_eq!(up.seen()[0].path, "/internal/preset-read/facts");
}
