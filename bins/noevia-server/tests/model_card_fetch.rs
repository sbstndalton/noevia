//! noevia#3068 part 4: a finished download's card settings, through the real front.
//!
//! Node's download tracker queues an `import` entry in the evidence inbox when a pull completes;
//! the front takes it (`model_maint/evidence_live.rs`) and, only with `NOEVIA_RUST_MODEL_CARD=1`,
//! fetches the card files at the pinned commit from the card source (`model_maint/card_fetch.rs`),
//! stores the parsed settings and shows them as `cardSettings` in `GET /api/models/evidence`.
//!
//! The card source is a scripted loopback hub (`NOEVIA_QA_MODEL_CARD_SOURCE`); nothing reaches
//! the Internet, no model is downloaded or loaded, and all names and files are synthetic.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

mod maint_support;
use maint_support::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MODEL: &str = "qa/synthetic-GGUF";
const BASE: &str = "qa/synthetic";
const REV: &str = "1111111111111111111111111111111111111111";
const BASE_REV: &str = "2222222222222222222222222222222222222222";
const CARD: &str = "---\nlicense: apache-2.0\n---\n# Synthetic card\n\nRecommended sampling: temperature=0.7, top_p=0.8, top_k=20, min_p=0.05, repetition_penalty=1.05\n";

struct Stack {
    addr: std::net::SocketAddr,
    stop: tokio::sync::oneshot::Sender<()>,
    hub: Arc<Mutex<Vec<Req>>>,
    inbox: PathBuf,
    store: PathBuf,
    _dir: tempfile::TempDir,
    _db: server_store::rusqlite::Connection,
}

fn resolve(repo: &str, rev: &str, file: &str) -> String {
    format!("/api/resolve-cache/models/{repo}/{rev}/{file}")
}

/// The scripted hub: the downloaded (quant) repository and its base, both public.
fn hub_answer(target: &str, quant_sha: &str) -> Answer {
    let ok = |body: String| Answer::Reply(200, body);
    if target == format!("/api/models/{MODEL}") {
        return ok(json!({"id": MODEL, "sha": quant_sha, "private": false,
            "cardData": {"license": "apache-2.0", "base_model": [BASE]}})
        .to_string());
    }
    if target == format!("/api/models/{BASE}") {
        return ok(json!({"id": BASE, "sha": BASE_REV, "private": false}).to_string());
    }
    if target == resolve(MODEL, quant_sha, "README.md") {
        return ok("# Quant notes\n\nStart the server with `--jinja`.\n".into());
    }
    if target == resolve(BASE, BASE_REV, "README.md") {
        return ok(CARD.into());
    }
    if target == resolve(BASE, BASE_REV, "generation_config.json") {
        return ok(
            json!({"do_sample": true, "temperature": 0.6, "top_p": 0.95, "top_k": 20}).to_string(),
        );
    }
    if target == resolve(BASE, BASE_REV, "config.json") {
        return ok(json!({"max_position_embeddings": 32768}).to_string());
    }
    Answer::Reply(404, r#"{"error":"not found"}"#.into())
}

async fn stack(switch: Option<&str>, quant_sha: &'static str) -> Stack {
    let d = tempfile::tempdir().unwrap();
    let db = seed_database(d.path());
    let models = d.path().join("models/fx");
    std::fs::create_dir_all(&models).unwrap();
    // A tiny synthetic file stands for the downloaded model.
    std::fs::write(models.join("fx.gguf"), vec![7u8; 2048]).unwrap();
    let ini = d.path().join("models.ini");
    std::fs::write(
        &ini,
        format!("version = 1\n\n[{MODEL}]\nmodel = /models/fx/fx.gguf\nctx-size = 8192\n"),
    )
    .unwrap();
    let row = json!({"data": [{"id": MODEL, "status": {"value": "unloaded", "preset": "p",
        "args": ["--model", "/models/fx/fx.gguf"]}}]})
    .to_string();
    let router: Handler = Arc::new(move |req: &Req| match req.target.as_str() {
        "/models" => Answer::Reply(200, row.clone()),
        "/props" => Answer::Reply(200, r#"{"build_info":"b-synthetic"}"#.into()),
        _ => Answer::Reply(404, "{}".into()),
    });
    let (rport, _) = engine(router).await;
    let hub_handler: Handler = Arc::new(move |req: &Req| hub_answer(&req.target, quant_sha));
    let (hport, hub) = engine(hub_handler).await;
    let base = format!("http://127.0.0.1:{rport}/v1");
    let sfx = suffix(&base);
    let mut env: Vec<(String, String)> = vec![
        ("MODEL_MANAGER_KIND".into(), "llamacpp".into()),
        ("MODEL_MANAGER_BASE_URL".into(), base),
        ("LLAMACPP_PRESET_PATH".into(), ini.display().to_string()),
        (
            "LLAMACPP_MODELS_PATH".into(),
            d.path().join("models").display().to_string(),
        ),
        (
            "NOEVIA_QA_MODEL_CARD_SOURCE".into(),
            format!("http://127.0.0.1:{hport}"),
        ),
    ];
    if let Some(v) = switch {
        env.push(("NOEVIA_RUST_MODEL_CARD".into(), v.into()));
    }
    let (addr, stop) = start(d.path(), &env).await;
    Stack {
        addr,
        stop,
        hub,
        inbox: d.path().join(format!("evidence-inbox-{sfx}")),
        store: d.path().join(format!("card-settings-{sfx}")),
        _dir: d,
        _db: db,
    }
}

/// What Node's download tracker leaves when a pull completes; waits until the front has taken it.
async fn download_finished(inbox: &Path, name: &str) {
    std::fs::create_dir_all(inbox).unwrap();
    let tmp = inbox.join(format!("{name}.tmp"));
    std::fs::write(&tmp, json!({"kind": "import", "model": MODEL}).to_string()).unwrap();
    std::fs::rename(&tmp, inbox.join(format!("{name}.json"))).unwrap();
    let started = std::time::Instant::now();
    while std::fs::read_dir(inbox).unwrap().flatten().count() > 0 {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the import entry was not taken"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn evidence(addr: std::net::SocketAddr) -> (u16, String) {
    let (s, _, b) = call(
        addr,
        "GET",
        "/api/models/evidence?model=qa%2Fsynthetic-GGUF",
        Some(MEMBER),
        b"",
    )
    .await;
    (s, b)
}

fn targets(hub: &Arc<Mutex<Vec<Req>>>) -> Vec<String> {
    hub.lock()
        .unwrap()
        .iter()
        .map(|r| r.target.clone())
        .collect()
}

#[tokio::test]
async fn switched_on_a_finished_download_stores_and_shows_the_card_settings() {
    let s = stack(Some("1"), REV).await;
    // Before any download the block is there and empty.
    let (code, body) = evidence(s.addr).await;
    assert_eq!(code, 200);
    let before: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(before["cardSettings"], Value::Null);
    assert!(body.ends_with(",\"cardSettings\":null}"), "{body}");

    download_finished(&s.inbox, "001-import").await;

    let (_, body) = evidence(s.addr).await;
    let after: Value = serde_json::from_str(&body).unwrap();
    let card = &after["cardSettings"];
    assert_eq!(card["status"], "ok", "{card}");
    assert_eq!(card["model"], MODEL);
    assert_eq!(card["repo"], MODEL);
    assert_eq!(card["revision"], REV);
    assert_eq!(card["baseRepo"], BASE);
    assert_eq!(card["baseRevision"], BASE_REV);
    // The engine's own request keys: an OpenAI-style client would drop top_k, min_p and the
    // repeat penalty, so they are stored under the names the engine reads and as server flags.
    let native = &card["recommended"]["nativeRequestFields"];
    assert_eq!(native["temperature"], 0.6);
    assert_eq!(native["top_p"], 0.95);
    assert_eq!(native["top_k"], 20.0);
    assert_eq!(native["min_p"], 0.05);
    assert_eq!(native["repeat_penalty"], 1.05);
    let flags = card["recommended"]["serverFlags"].to_string();
    assert!(
        flags.contains("--top-k") && flags.contains("--min-p"),
        "{flags}"
    );
    assert_eq!(card["settings"]["native_context"]["value"], 32768);
    let states: Vec<(&str, &str)> = card["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["source"].as_str().unwrap(), f["state"].as_str().unwrap()))
        .collect();
    assert_eq!(
        states,
        [
            ("quant-readme", "ok"),
            ("readme", "ok"),
            ("generation-config", "ok"),
            ("config", "ok"),
            ("tokenizer-config", "missing"),
            ("chat-template", "missing"),
        ]
    );
    assert!(!body.contains("Synthetic card") && !body.contains("Quant notes"));
    // The rest of the answer is what it was.
    let mut rest = after.clone();
    rest.as_object_mut().unwrap().remove("cardSettings");
    assert_eq!(rest["model"], before["model"]);
    assert_eq!(rest["categories"], before["categories"]);

    // The hub saw the two model-info reads, the existing sampling read and the six pinned files;
    // every address is under the two fixed prefixes, and no request carried a credential.
    let seen = targets(&s.hub);
    let files: Vec<&String> = seen
        .iter()
        .filter(|t| t.starts_with("/api/resolve-cache/models/"))
        .collect();
    assert_eq!(files.len(), 7, "{seen:?}");
    assert!(seen.iter().all(
        |t| t.starts_with("/api/resolve-cache/models/qa/") || t.starts_with("/api/models/qa/")
    ));
    for r in s.hub.lock().unwrap().iter() {
        for forbidden in ["authorization", "cookie", "proxy-authorization"] {
            assert!(
                !r.headers.contains_key(forbidden),
                "{forbidden}: {}",
                r.target
            );
        }
    }
    // One private record file, named by a hash.
    let names: Vec<String> = std::fs::read_dir(&s.store)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(names[0].len() == 69 && names[0].ends_with(".json"));

    // A second download at the same revision fetches no card file again.
    let count = seen.len();
    download_finished(&s.inbox, "002-import").await;
    let again = targets(&s.hub);
    let new: Vec<&String> = again.iter().skip(count).collect();
    assert!(
        new.iter().all(|t| !t.ends_with("/README.md")
            && !t.ends_with("/config.json")
            && **t != format!("/api/models/{BASE}")),
        "{new:?}"
    );
    let (_, body2) = evidence(s.addr).await;
    assert_eq!(body2, body, "the stored record is unchanged");
    let _ = s.stop.send(());
}

#[tokio::test]
async fn switched_off_nothing_is_fetched_stored_or_shown() {
    for switch in [None, Some("0"), Some("true")] {
        let s = stack(switch, REV).await;
        let (code, before) = evidence(s.addr).await;
        assert_eq!(code, 200);
        assert!(!before.contains("cardSettings"), "{before}");
        download_finished(&s.inbox, "001-import").await;
        let (_, after) = evidence(s.addr).await;
        assert!(!after.contains("cardSettings"), "{after}");
        // Only what the import always read: the model info and generation_config.json.
        let mut seen = targets(&s.hub);
        seen.sort();
        assert_eq!(
            seen,
            [
                format!("/api/models/{MODEL}"),
                resolve(MODEL, REV, "generation_config.json"),
            ],
            "{switch:?}"
        );
        assert!(!s.store.exists(), "{switch:?}");
        let _ = s.stop.send(());
    }
}

#[tokio::test]
async fn an_unpinned_revision_is_stored_as_unavailable_and_the_import_still_succeeds() {
    // The model info gives a short commit: no card file is requested.
    let s = stack(Some("1"), "abc1234").await;
    download_finished(&s.inbox, "001-import").await;
    let (code, body) = evidence(s.addr).await;
    assert_eq!(code, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["cardSettings"]["status"], "unavailable");
    assert_eq!(v["cardSettings"]["reason"], "bad-revision");
    assert_eq!(v["cardSettings"]["settings"], Value::Null);
    // The card evidence itself was imported as before.
    assert_eq!(v["external"]["state"], "reported", "{body}");
    assert_eq!(targets(&s.hub), [format!("/api/models/{MODEL}")]);
    let _ = s.stop.send(());
}

#[tokio::test]
async fn the_route_is_as_guarded_as_before_with_the_switch_on() {
    let s = stack(Some("1"), REV).await;
    let (code, ..) = call(s.addr, "GET", "/api/models/evidence?model=fx", None, b"").await;
    assert_eq!(code, 401);
    let (code, ..) = call(s.addr, "POST", "/api/models/evidence/import", None, b"{}").await;
    assert_eq!(code, 401);
    // A member may read; only an admin may ask for an import.
    let (code, ..) = call(
        s.addr,
        "POST",
        "/api/models/evidence/import",
        Some(MEMBER),
        json!({"model": MODEL}).to_string().as_bytes(),
    )
    .await;
    assert_eq!(code, 403);
    assert!(
        targets(&s.hub).is_empty(),
        "a refused request fetched nothing"
    );
    let _ = s.stop.send(());
}
