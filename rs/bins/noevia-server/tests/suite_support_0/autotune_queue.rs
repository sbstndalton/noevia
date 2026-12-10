//! The auto-tune queue and the safe-defaults budget, over real HTTP: the front, a scripted model
//! management service, a fake planner script and a fake router. No model is read or loaded.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
use super::calibration_support;
use super::mcp_support as support;
use calibration_support as cal;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::{Duration, Instant};
use support::*;

const QUEUE: &str = "/api/models/autotune/queue";
const PLAN: &str =
    include_str!("../../../../crates/autoengine-link/tests/fixtures/dense-mtp-1gpu.json");

fn core(r: &Seen) -> (Duration, String) {
    match r.path.as_str() {
        "/internal/model-maintenance/load-refusal" => reply("200 OK", r#"{"refusal":null}"#),
        // A write through the model manager proxy first clears the folder scan.
        "/internal/model-manager-scan/clear" => reply("200 OK", r#"{"cleared":true}"#),
        "/internal/models/facts" => {
            reply("200 OK", r#"{"budget":{"budgetGib":64},"sidecarNames":[]}"#)
        }
        _ => reply("404 Not Found", r#"{"error":"Not found"}"#),
    }
}

/// The model management service: one setup record, in `mode`, and its card.
fn loader(mode: &'static str) -> impl Fn(&Seen) -> (Duration, String) + Send + Sync + 'static {
    move |r: &Seen| match r.path.as_str() {
        "/api/v1/setups" => reply(
            "200 OK",
            &json!({"items":[
                {"section": cal::MODEL, "repo": "qa-org/synthetic-GGUF", "file": "s.gguf",
                 "mode": mode, "createdAt": 2, "applied": {"fits": true, "problem": null},
                 "card": {"kind": "chat", "sampling": {"temperature": 0.6}}},
                {"section": "not-listed", "repo": "qa-org/other", "file": "o.gguf",
                 "mode": mode, "createdAt": 1},
            ]})
            .to_string(),
        ),
        p if p == format!("/api/v1/setups/{}/card", cal::MODEL) => reply(
            "200 OK",
            &json!({"revision": "0123456789abcdef0123456789abcdef01234567", "files": {
                "generation_config.json": r#"{"temperature": 0.6, "top_p": 0.95, "top_k": 20}"#,
                "../escape": "no",
            }})
            .to_string(),
        ),
        "/api/v1/sections/synthetic/safe-defaults" => reply("200 OK", r#"{"ok":true}"#),
        _ => reply("404 Not Found", r#"{"detail":"Not Found"}"#),
    }
}

struct Rig {
    dir: tempfile::TempDir,
    front: Front,
    loader: Upstream,
    core: Upstream,
    _engine: Arc<cal::Engine>,
}

async fn rig(mode: &'static str) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let core_up = upstream().await;
    core_up.set(core);
    let loader_up = upstream().await;
    loader_up.set(loader(mode));
    let (engine, mut env) = cal::native(dir.path(), true).await;
    let plan = dir.path().join("plan.json");
    std::fs::write(&plan, PLAN).unwrap();
    let bin = dir.path().join("ae-plan");
    std::fs::write(&bin, format!("#!/bin/sh\ncat '{}'\n", plan.display())).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    env.push(("NOEVIA_RUST_AUTOENGINE_PLAN", bin.display().to_string()));
    for (k, f) in [
        ("NOEVIA_RUST_AUTOENGINE_HW", "hw.json"),
        ("NOEVIA_RUST_AUTOENGINE_RULES", "rules.json"),
    ] {
        std::fs::write(dir.path().join(f), "{}").unwrap();
        env.push((k, dir.path().join(f).display().to_string()));
    }
    env.push((
        "NOEVIA_RUST_AUTOENGINE_CARDS_DIR",
        dir.path().join("cards").display().to_string(),
    ));
    env.push(("NOEVIA_RUST_AUTOENGINE_MODELS_PREFIX", "/models".into()));
    env.push(("NOEVIA_LEGACY_UPSTREAM", core_up.base()));
    env.push(("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into()));
    env.push(("MODEL_LOADER_URL", loader_up.base()));
    env.push(("MODEL_LOADER_TOKEN", "qa-loader-token".into()));
    let front = front_env(dir.path(), true, &env).await;
    Rig {
        dir,
        front,
        loader: loader_up,
        core: core_up,
        _engine: engine,
    }
}

async fn queue(rig: &Rig) -> Vec<Value> {
    let (s, v) = get(rig.front.addr, QUEUE, ADMIN).await;
    assert_eq!(s, 200, "{v}");
    v["items"].as_array().unwrap().clone()
}

async fn start(rig: &Rig, id: &str, cookie: &str, body: &str) -> (u16, Value) {
    let path = format!("{QUEUE}/{id}/start");
    write(rig.front.addr, "POST", &path, cookie, body).await
}

async fn settled(rig: &Rig) -> Value {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let items = queue(rig).await;
        if items[0]["state"] != "running" {
            return items[0].clone();
        }
        assert!(Instant::now() < deadline, "still running: {items:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

const YES: &str = r#"{"confirmPause":true}"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_download_waits_for_an_ok_then_tunes_with_its_card() {
    let rig = rig("all-gpus").await;
    let before = cal::ini(rig.dir.path());
    let items = queue(&rig).await;
    assert_eq!(
        items.len(),
        1,
        "a model the router lacks is not shown: {items:?}"
    );
    assert_eq!(items[0]["id"], cal::MODEL);
    assert_eq!(items[0]["state"], "waiting");
    assert_eq!(items[0]["card"]["kind"], "chat");
    // Nothing starts without the OK, from a member, or for a model that is not queued.
    assert_eq!(start(&rig, cal::MODEL, ADMIN, "{}").await.0, 400);
    assert_eq!(start(&rig, cal::MODEL, MEMBER, YES).await.0, 403);
    assert_eq!(start(&rig, "not-queued", ADMIN, YES).await.0, 404);
    assert_eq!(get(rig.front.addr, QUEUE, MEMBER).await.0, 403);
    assert_eq!(cal::ini(rig.dir.path()), before);

    let (s, v) = start(&rig, cal::MODEL, ADMIN, YES).await;
    assert_eq!(s, 202, "{v}");
    let item = settled(&rig).await;
    assert_eq!(item["state"], "done", "{item}");
    let ini = cal::ini(rig.dir.path());
    assert!(ini.contains("top-k = 20"), "{ini}");
    // The plan was made for one card: it does not narrow an all-GPU model.
    assert!(!ini.contains("split-mode"), "{ini}");
    assert!(!ini.contains("main-gpu"), "{ini}");
    let kept = rig.dir.path().join("cards").join(cal::MODEL);
    assert!(kept.join("generation_config.json").is_file());
    assert!(!rig.dir.path().join("cards/escape").exists());
    assert!(rig
        .loader
        .seen()
        .iter()
        .all(|r| r.headers.contains("qa-loader-token")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_one_gpu_download_is_tuned_onto_one_card() {
    let rig = rig("single-gpu").await;
    let (s, v) = start(&rig, cal::MODEL, ADMIN, YES).await;
    assert_eq!(s, 202, "{v}");
    assert_eq!(settled(&rig).await["state"], "done");
    let ini = cal::ini(rig.dir.path());
    assert!(ini.contains("split-mode = none"), "{ini}");
    assert!(ini.contains("main-gpu = 0"), "{ini}");
}

/// A safe-defaults write may place a model: the service gets this front's budget, never the
/// browser's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_safe_defaults_write_carries_this_fronts_budget() {
    let rig = rig("all-gpus").await;
    let path = "/api/model-manager/sections/synthetic/safe-defaults";
    let sent = r#"{"budgetGib": 999, "other": 1}"#;
    let (s, v) = write(rig.front.addr, "POST", path, ADMIN, sent).await;
    let asked: Vec<String> = rig
        .loader
        .seen()
        .iter()
        .map(|r| format!("{} {}", r.method, r.path))
        .collect();
    assert_eq!(s, 200, "{v} {asked:?}");
    let got = rig
        .loader
        .seen()
        .into_iter()
        .find(|r| r.path == "/api/v1/sections/synthetic/safe-defaults")
        .unwrap();
    let got: Value = serde_json::from_str(&got.body).unwrap();
    assert_eq!(got, json!({"budgetGib": 64.0}));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unsupported_queue_methods_match_the_model_load_refusal() {
    let rig = rig("all-gpus").await;
    let addr = rig.front.addr;
    let start_path = format!("{QUEUE}/{}/start", cal::MODEL);
    let csrf = format!("Origin: http://{addr}\r\nX-CSRF-Token: csrf\r\n");
    let legacy = json!({
        "error": "Residual route responses are owned by the Rust front.",
        "code": "RUST_RESIDUAL_FALLBACKS_OWNED"
    })
    .to_string();
    rig.core
        .set(move |_| reply("503 Service Unavailable", &legacy));

    let mut mismatches = Vec::new();
    for (path, supported) in [
        (QUEUE, &["GET", "HEAD"][..]),
        (start_path.as_str(), &["POST"][..]),
    ] {
        for method in [
            "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "TRACE",
        ] {
            if supported.contains(&method) {
                continue;
            }
            let member_status = if matches!(method, "GET" | "HEAD") {
                404
            } else {
                403
            };
            // POST is the load operation. Compare the queue's unsupported POST with
            // a refused write on the load path, which has the same sign-in and role checks.
            let refusal_method = if method == "POST" { "PUT" } else { method };
            for (cookie, status) in [(ADMIN, 404), (MEMBER, member_status), ("", 401)] {
                let (expected, _, expected_body) =
                    raw_text(addr, refusal_method, "/api/models/load", cookie, &csrf, b"").await;
                assert_eq!(
                    expected, status,
                    "{refusal_method} /api/models/load: {expected_body}"
                );
                let (s, headers, body) = raw_text(addr, method, path, cookie, &csrf, b"").await;
                if (s, &body) != (status, &expected_body) {
                    mismatches.push(format!(
                        "{method} {path}: expected {status} {expected_body}, got {s} {body}"
                    ));
                } else if status == 404 {
                    assert!(headers.contains("cache-control: no-store"));
                    if method == "HEAD" {
                        assert!(body.is_empty());
                    } else {
                        assert_eq!(j(&body), json!({"error": "not found"}));
                    }
                }
            }
        }
    }

    assert_eq!(queue(&rig).await[0]["id"], cal::MODEL);
    let (s, _, b) = raw_text(addr, "HEAD", QUEUE, ADMIN, &csrf, b"").await;
    assert_eq!((s, b.as_str()), (200, ""));
    assert_eq!(start(&rig, cal::MODEL, ADMIN, "{}").await.0, 400);

    for (path, status) in [
        (format!("{QUEUE}/"), 404),
        (format!("{start_path}/"), 503),
        (format!("{QUEUE}/{}/extra/start", cal::MODEL), 404),
        (format!("{start_path}/extra"), 404),
    ] {
        let (s, _, body) = raw_text(addr, "GET", &path, ADMIN, &csrf, b"").await;
        assert_eq!(s, status, "GET {path}: {body}");
        if status == 503 {
            assert_eq!(j(&body)["code"], "RUST_RESIDUAL_FALLBACKS_OWNED");
        }
    }

    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    let forwarded: Vec<_> = rig.core.seen().into_iter().map(|r| r.path).collect();
    assert_eq!(forwarded, [format!("{start_path}/")]);
}
