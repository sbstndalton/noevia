//! Integration and ON/OFF contract tests for Models slice B (sbstndalton/noevia#3247):
//! 1. Native managed embedding service status reader (fixes #3262; used by `NOEVIA_RUST_MODEL_FACTS=1`
//!    and `NOEVIA_RUST_MODEL_ASSIGNMENTS_FACTS=1`).
//! 2. Native `GET /api/models/assignments` facts (`NOEVIA_RUST_MODEL_ASSIGNMENTS_FACTS=1`, default OFF).
//! 3. Native `/internal/inference-machines/{ready,probes}` (`NOEVIA_RUST_MACHINE_PROBES=1`, default OFF).
//!
//! Synthetic fixtures only; never starts a real model run.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

#[path = "mcp_support/mod.rs"]
mod support;

use serde_json::json;
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use support::*;

fn seed_machines_row(dir: &std::path::Path, raw_json: &str) {
    let conn = server_store::rusqlite::Connection::open(dir.join("cowork.db")).unwrap();
    conn.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES ('inference:machines', ?1)",
        [raw_json],
    )
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn seeded_models_sidecar_and_embedding_service_running_vs_stopped() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());

    // Seed embedding-config.json pointing at our managed embedding model.
    let emb_cfg = json!({
        "version": 1,
        "active": {
            "model": "embed-gemma",
            "profile": "embeddinggemma-2",
            "baseUrl": "http://127.0.0.1:1"
        },
        "next": null,
        "coverage": {}
    });
    fs::write(
        d.path().join("embedding-config.json"),
        serde_json::to_string(&emb_cfg).unwrap(),
    )
    .unwrap();

    // Seed models.ini with chat, sidecar reranker, and embedding models.
    let ini = d.path().join("models.ini");
    fs::write(
        &ini,
        "version = 1\n\n[chat-main]\nmodel = /models/chat-main.gguf\n\n[rerank-bge]\nmodel = /models/rerank-bge.gguf\n\n[embed-gemma]\nmodel = /models/embed-gemma.gguf\n",
    )
    .unwrap();

    // Mock llama.cpp router: chat-main loaded, rerank-bge + embed-gemma unloaded on router
    // (because sidecar + managed embedding service serve them!).
    let router = upstream().await;
    router.set(|r| {
        if r.path == "/models" {
            return reply(
                "200 OK",
                &json!({
                    "data": [
                        {
                            "id": "chat-main",
                            "status": { "value": "loaded", "args": ["-m", "/models/chat-main.gguf"] },
                            "source": "preset"
                        },
                        {
                            "id": "rerank-bge",
                            "status": { "value": "unloaded", "args": ["-m", "/models/rerank-bge.gguf", "--reranking"] },
                            "source": "preset"
                        },
                        {
                            "id": "embed-gemma",
                            "status": { "value": "unloaded", "args": ["-m", "/models/embed-gemma.gguf", "--embeddings"] },
                            "source": "preset"
                        }
                    ]
                })
                .to_string(),
            );
        }
        reply("404 Not Found", "{}")
    });

    // Toggleable managed embedding service state on mock model-loader.
    let embed_running = Arc::new(AtomicBool::new(true));
    let embed_running_flag = Arc::clone(&embed_running);
    let loader = upstream().await;
    loader.set(move |r| match r.path.as_str() {
        "/api/v1/models" => reply(
            "200 OK",
            &json!({
                "models": [
                    { "modelId": "chat-main", "sections": ["chat-main"], "bytes": 4_000_000_000u64, "shape": "single" },
                    { "modelId": "rerank-bge", "sections": ["rerank-bge"], "bytes": 600_000_000u64, "shape": "single" },
                    { "modelId": "embed-gemma", "sections": ["embed-gemma"], "bytes": 300_000_000u64, "shape": "single" }
                ]
            })
            .to_string(),
        ),
        "/api/v1/backends" => reply(
            "200 OK",
            &json!({
                "backends": [
                    { "name": "rerank-sidecar", "status": "running", "loaded_model": "rerank-bge" }
                ]
            })
            .to_string(),
        ),
        "/api/v1/embedding-service" => {
            if embed_running_flag.load(Ordering::SeqCst) {
                reply(
                    "200 OK",
                    &json!({
                        "managed": true,
                        "enabled": true,
                        "models": [{ "model": "embed-gemma", "file": "embed-gemma.gguf" }],
                        "running": { "loaded": ["embed-gemma"] }
                    })
                    .to_string(),
                )
            } else {
                reply(
                    "200 OK",
                    &json!({
                        "managed": true,
                        "enabled": false,
                        "models": [],
                        "running": { "loaded": [] }
                    })
                    .to_string(),
                )
            }
        }
        _ => reply("404 Not Found", "{}"),
    });

    // Legacy Node upstream MUST NOT receive /internal/models/facts {want:'installed'} or
    // /internal/model-assignments/facts when switches are ON.
    let node = upstream().await;
    node.set(|_| {
        reply(
            "500 Internal Server Error",
            r#"{"error":"node must not be called when switches are ON"}"#,
        )
    });

    let f = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", node.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
            ("NOEVIA_RUST_MODEL_FACTS", "1".into()),
            ("NOEVIA_RUST_MODEL_ASSIGNMENTS_FACTS", "1".into()),
            ("MODEL_MANAGER_KIND", "llamacpp".into()),
            ("MODEL_MANAGER_BASE_URL", router.base()),
            ("MODEL_LOADER_URL", loader.base()),
            ("LLAMACPP_PRESET_PATH", ini.to_string_lossy().into_owned()),
            ("RERANK_MODEL", "rerank-bge".into()),
            ("NOEVIA_FEATURE_RAG_RERANK", "1".into()),
        ],
    )
    .await;

    // 1. Embedding service RUNNING: embed-gemma MUST report loaded: true (#3262 fix)
    let (status, installed) = get(f.addr, "/api/models/installed", ADMIN).await;
    assert_eq!(status, 200, "{installed}");
    let rows = installed.as_array().unwrap();
    let find = |name: &str| rows.iter().find(|r| r["name"] == name).unwrap();
    assert_eq!(find("chat-main")["loaded"], true);
    assert_eq!(find("rerank-bge")["loaded"], true);
    assert_eq!(
        find("embed-gemma")["loaded"],
        true,
        "managed embedding service running must mark embed-gemma loaded: {installed}"
    );

    // Assignments (admin + member) while embedding service is RUNNING
    let (status, admin_assign) = get(f.addr, "/api/models/assignments", ADMIN).await;
    assert_eq!(status, 200, "{admin_assign}");
    assert_eq!(admin_assign["admin"], true);
    assert_eq!(admin_assign["available"], true);
    let services = admin_assign["services"].as_array().unwrap();
    let emb_row = services.iter().find(|s| s["id"] == "embedding").unwrap();
    assert_eq!(emb_row["model"], "embed-gemma");
    assert_eq!(emb_row["state"], "active");
    assert!(emb_row.get("baseUrl").is_some());
    assert!(emb_row.get("options").is_some());
    let rerank_row = services.iter().find(|s| s["id"] == "reranker").unwrap();
    assert_eq!(rerank_row["model"], "rerank-bge");
    assert_eq!(rerank_row["state"], "active");

    let (status, member_assign) = get(f.addr, "/api/models/assignments", MEMBER).await;
    assert_eq!(status, 200, "{member_assign}");
    assert_eq!(member_assign["admin"], false);
    let m_emb = member_assign["services"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "embedding")
        .unwrap();
    assert!(
        m_emb.get("baseUrl").is_none(),
        "non-admin must not see baseUrl"
    );
    assert!(
        m_emb.get("options").is_none(),
        "non-admin must not see options"
    );

    // 2. Embedding service STOPPED: embed-gemma MUST report loaded: false, assignments state: off
    embed_running.store(false, Ordering::SeqCst);
    // Use fresh=1 or a second front instance? installed_cached has a short TTL; test via fresh front
    // sharing the same mock servers so cache doesn't mask the transition.
    let f_stopped = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", node.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
            ("NOEVIA_RUST_MODEL_FACTS", "1".into()),
            ("NOEVIA_RUST_MODEL_ASSIGNMENTS_FACTS", "1".into()),
            ("MODEL_MANAGER_KIND", "llamacpp".into()),
            ("MODEL_MANAGER_BASE_URL", router.base()),
            ("MODEL_LOADER_URL", loader.base()),
            ("LLAMACPP_PRESET_PATH", ini.to_string_lossy().into_owned()),
            ("RERANK_MODEL", "rerank-bge".into()),
            ("NOEVIA_FEATURE_RAG_RERANK", "1".into()),
        ],
    )
    .await;

    let (status, installed_stopped) = get(f_stopped.addr, "/api/models/installed", ADMIN).await;
    assert_eq!(status, 200, "{installed_stopped}");
    let rows_s = installed_stopped.as_array().unwrap();
    let emb_s = rows_s.iter().find(|r| r["name"] == "embed-gemma").unwrap();
    assert_eq!(
        emb_s["loaded"], false,
        "stopped embedding service must mark embed-gemma unloaded"
    );

    let (status, assign_stopped) = get(f_stopped.addr, "/api/models/assignments", ADMIN).await;
    assert_eq!(status, 200, "{assign_stopped}");
    let emb_row_s = assign_stopped["services"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "embedding")
        .unwrap();
    assert_eq!(emb_row_s["state"], "off");

    // Verify Node received 0 calls for installed facts and model-assignments facts!
    let node_reqs = node.seen();
    let installed_calls = node_reqs
        .iter()
        .filter(|r| r.path == "/internal/models/facts" && r.body.contains("\"installed\""))
        .count();
    let assign_calls = node_reqs
        .iter()
        .filter(|r| r.path == "/internal/model-assignments/facts")
        .count();
    assert_eq!(installed_calls, 0, "expected 0 Node installed facts calls");
    assert_eq!(
        assign_calls, 0,
        "expected 0 Node model-assignments facts calls"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn machine_probes_and_ready_native_reachable_unreachable_wrong_model_and_timeout() {
    let d = tempfile::tempdir().unwrap();
    seed(d.path());

    // Reachable QA machine (answers /health 200, /v1/models, /props)
    let qa_up = upstream().await;
    let serve_wrong = Arc::new(AtomicBool::new(false));
    let serve_wrong_flag = Arc::clone(&serve_wrong);
    qa_up.set(move |r| {
        if r.path == "/health" {
            return reply("200 OK", r#"{"status":"ok"}"#);
        }
        if r.path == "/v1/models" {
            let model_id = if serve_wrong_flag.load(Ordering::SeqCst) {
                "other-model"
            } else {
                "qwen-fast"
            };
            return reply(
                "200 OK",
                &json!({ "data": [{ "id": model_id }] }).to_string(),
            );
        }
        if r.path.starts_with("/props") {
            return reply(
                "200 OK",
                &json!({
                    "default_generation_settings": { "n_ctx": 32768 },
                    "chat_template": "{% if enable_thinking %}<think>{% endif %}",
                    "modalities": { "vision": true }
                })
                .to_string(),
            );
        }
        reply("404 Not Found", "{}")
    });

    // Unreachable QA machine: a port nothing listens on, so connect is refused.
    let closed_port = closed_port();

    // Slow/timeout QA machine: sleeps > 2.5s (3.2s) so health probe times out.
    let qa_slow = upstream().await;
    qa_slow.set(|_| {
        (
            std::time::Duration::from_millis(3200),
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}".into(),
        )
    });

    let qa_up_port = qa_up.addr.port();
    let qa_slow_port = qa_slow.addr.port();

    let machines_json = json!({
        "version": 1,
        "machines": [
            { "id": "m_up", "name": "QA Up", "address": "http://127.0.0.1" },
            { "id": "m_down", "name": "QA Down", "address": "http://127.0.0.1" },
            { "id": "m_slow", "name": "QA Slow", "address": "http://127.0.0.1" }
        ],
        "assignments": {
            "chatFast": { "machine": "m_up", "port": qa_up_port, "model": "qwen-fast" },
            "ocr": { "machine": "m_down", "port": closed_port },
            "documents": { "machine": "m_slow", "port": qa_slow_port }
        }
    });
    seed_machines_row(d.path(), &machines_json.to_string());

    // Node must receive 0 calls to /internal/inference-machines/{probes,ready} when ON.
    let node = upstream().await;
    node.set(|_| {
        reply(
            "500 Internal Server Error",
            r#"{"error":"node must not be called when NOEVIA_RUST_MACHINE_PROBES=1"}"#,
        )
    });

    let f = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", node.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
            ("NOEVIA_RUST_MACHINE_PROBES", "1".into()),
        ],
    )
    .await;

    // Non-admin rejected with 403, 0 probes.
    assert_eq!(
        get(f.addr, "/api/models/machines?health=1", MEMBER).await.0,
        403
    );
    assert_eq!(
        get(f.addr, "/api/models/machines?health=1", "").await.0,
        401
    );

    // Admin GET /api/models/machines?health=1
    let (status, view) = get(f.addr, "/api/models/machines?health=1", ADMIN).await;
    assert_eq!(status, 200, "{view}");
    assert!(view["machines"].is_array());
    assert!(view["services"].is_array());

    let health = &view["health"];
    assert_eq!(health["services"]["chatFast"]["state"], "up");
    assert_eq!(health["services"]["ocr"]["state"], "unreachable");
    assert_eq!(health["services"]["ocr"]["reason"], "refused");
    assert_eq!(health["services"]["documents"]["state"], "unreachable");
    assert_eq!(health["services"]["documents"]["reason"], "timeout");

    assert_eq!(health["machines"]["m_up"], "up");
    assert_eq!(health["machines"]["m_down"], "unreachable");
    assert_eq!(health["reasons"]["m_down"], "refused");
    assert_eq!(health["failing"]["m_down"], "ocr");
    assert_eq!(health["machines"]["m_slow"], "unreachable");
    assert_eq!(health["reasons"]["m_slow"], "timeout");
    assert_eq!(health["failing"]["m_slow"], "documents");

    // Measured /props for up chatFast machine
    let measured = &health["measured"]["chatFast"];
    assert_eq!(measured["contextTokens"], 32768);
    assert_eq!(measured["thinking"], true);
    assert_eq!(measured["vision"], true);
    assert!(measured["notMeasured"]
        .as_array()
        .unwrap()
        .contains(&json!("autotune")));

    // Ready check via POST /api/models/machines { action: "tune", service: "chatFast", confirm: true }
    // Flip qa_up to serve wrong model and use a fresh front (clean probe cache) to verify machineWrongModel (503).
    serve_wrong.store(true, Ordering::SeqCst);
    let f2 = front_env(
        d.path(),
        true,
        &[
            ("NOEVIA_LEGACY_UPSTREAM", node.base()),
            ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()),
            ("NOEVIA_RUST_MACHINE_PROBES", "1".into()),
        ],
    )
    .await;
    // Init machine turn-tracking session epoch on the internal store server so tune start proceeds to ready().
    let (boot_status, _) = raw(
        f2.store,
        "POST",
        "/v1/inference-machines",
        "",
        &format!("X-Noevia-Store-Token: {STORE_TOKEN}\r\n"),
        br#"{"op":"session"}"#,
    )
    .await;
    assert_eq!(boot_status, 200);
    let (status, body) = write(
        f2.addr,
        "POST",
        "/api/models/machines",
        ADMIN,
        r#"{"action":"tune","service":"chatFast","confirm":true}"#,
    )
    .await;
    assert_eq!(status, 503, "{body}");
    assert_eq!(body["code"], "machineWrongModel");

    assert_eq!(node.count("/internal/inference-machines/probes"), 0);
    assert_eq!(node.count("/internal/inference-machines/ready"), 0);
}

/// A loopback port nothing listens on, taken from BELOW the kernel's ephemeral range: a port from
/// `bind(0)` that is dropped goes straight back into that range, and the next `bind(0)` (this test
/// binds stubs right after) could get it, so "refused" became another stub's answer ("down", flake
/// in the merge-pb48 gate; test purge 2026-12-06).
fn closed_port() -> u16 {
    use std::sync::atomic::{AtomicU32, Ordering};
    const SPAN: u32 = 8_000;
    static NEXT: AtomicU32 = AtomicU32::new(u32::MAX);
    let ephemeral_low = std::fs::read_to_string("/proc/sys/net/ipv4/ip_local_port_range")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse::<u32>().ok())
        .unwrap_or(32_768);
    let low = ephemeral_low.saturating_sub(SPAN).max(1_024);
    let start = std::process::id().wrapping_mul(2_654_435_761) % SPAN;
    let _ = NEXT.compare_exchange(u32::MAX, start, Ordering::SeqCst, Ordering::SeqCst);
    // Every port of the span is tried once; none free means the host is out of ports (unwrap).
    (0..SPAN)
        .find_map(|_| {
            let port = u16::try_from(low + NEXT.fetch_add(1, Ordering::SeqCst) % SPAN).unwrap();
            std::net::TcpListener::bind(("127.0.0.1", port))
                .is_ok()
                .then_some(port)
        })
        .unwrap()
}
