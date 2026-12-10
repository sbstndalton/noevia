//! The real-free-RAM check through the real decision path (`NOEVIA_RUST_LOAD_REFUSAL=rust`,
//! `POST /api/models/load`): a stub model manager reports the engine machine's VRAM and free RAM;
//! a stub router lists the models. With `INFERENCE_RAM_CHECK=on` a model past the cards that does
//! not fit the free RAM is refused with `reason: machineRam` whatever the budget says (this test
//! FAILS if the machine reading is not handed to the decision); at `shadow` (the default) and
//! `off` nothing is refused; a model the engine already holds, a stale free-memory sample and a
//! model that fits the cards are never refused.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use base64::Engine as _;
use noevia_server::{
    config::Config,
    serve::{serve, Limits},
    App,
};
use serde_json::{json, Value};
use server_store::rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};

const A: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const B: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
const ADMIN: &str = "Cookie: cowork_session=admin-token; cowork_csrf=csrf\r\n";
const SECRET: &str = "synthetic-store-token-0123456789abcdef";
const LOADER_TOKEN: &str = "synthetic-loader-token-0123456789";
const SIZING_CASES: &str = include_str!("../fixtures/model-sizing/cases.json");

fn hex(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}

fn seed(dir: &Path) -> Connection {
    let db = Connection::open(dir.join("cowork.db")).unwrap();
    db.execute_batch(include_str!(
        "../../../../crates/server-store/tests/fixtures/node-schema.sql"
    ))
    .unwrap();
    let now = noevia_server::identity::now_ms();
    for (uid, role, token) in [(A, "admin", "admin-token"), (B, "member", "member-token")] {
        db.execute(
            "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) VALUES(?1,?1,?1,'QA',?2,'x',?1,?3,?3)",
            (uid, role, now),
        )
        .unwrap();
        db.execute(
            "INSERT INTO sessions VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1')",
            (hex(token), uid, hex("csrf"), now, now + 86_400_000),
        )
        .unwrap();
    }
    db
}

fn lay_models(dir: &Path) {
    let cases: Value = serde_json::from_str(SIZING_CASES).unwrap();
    let f = cases["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "models/good.gguf")
        .unwrap();
    let file = dir.join("models/good.gguf");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        base64::engine::general_purpose::STANDARD
            .decode(f["b64"].as_str().unwrap())
            .unwrap(),
    )
    .unwrap();
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_len(f["size"].as_u64().unwrap())
        .unwrap();
    std::fs::write(
        dir.join("models.ini"),
        "version = 1\n[good]\nmodel = /models/good.gguf\nctx-size = 16384\n[gone]\nmodel = /models/gone.gguf\n",
    )
    .unwrap();
}

async fn http_call(
    addr: SocketAddr,
    method: &str,
    path: &str,
    cookie_hdr: &str,
    with_csrf: bool,
    body: &str,
) -> (u16, String, String) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let csrf = if with_csrf {
        format!("Origin: http://{addr}\r\nX-CSRF-Token: csrf\r\n")
    } else {
        String::new()
    };
    let ct = if body.is_empty() {
        String::new()
    } else {
        "Content-Type: application/json\r\n".to_owned()
    };
    let raw = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{cookie_hdr}{csrf}{ct}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(raw.as_bytes()).await.unwrap();
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    let text = String::from_utf8(bytes).unwrap();
    let (h, b) = text.split_once("\r\n\r\n").unwrap();
    (
        h.split_whitespace().nth(1).unwrap().parse().unwrap(),
        h.to_ascii_lowercase(),
        b.to_owned(),
    )
}

async fn spawn_stub(
    route: impl Fn(&str) -> (u16, String) + Send + Sync + 'static,
) -> (
    u16,
    Arc<AtomicUsize>,
    Arc<Mutex<Vec<String>>>,
    oneshot::Sender<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (hits_c, seen_c, route) = (Arc::clone(&hits), Arc::clone(&seen), Arc::new(route));
    let (tx, mut rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut rx => break,
                accepted = listener.accept() => {
                    let Ok((mut c, _)) = accepted else { break };
                    let (hits_c, seen_c, route) = (Arc::clone(&hits_c), Arc::clone(&seen_c), Arc::clone(&route));
                    tokio::spawn(async move {
                        let mut buf = Vec::new();
                        let mut chunk = [0u8; 8192];
                        let request = loop {
                            let Ok(n) = c.read(&mut chunk).await else { return };
                            if n == 0 { return; }
                            buf.extend_from_slice(&chunk[..n]);
                            let t = String::from_utf8_lossy(&buf).into_owned();
                            if let Some((h, b)) = t.split_once("\r\n\r\n") {
                                let want = h
                                    .lines()
                                    .find_map(|l| {
                                        l.to_ascii_lowercase()
                                            .strip_prefix("content-length: ")
                                            .map(|v| v.parse::<usize>().unwrap_or(0))
                                    })
                                    .unwrap_or(0);
                                if b.len() >= want {
                                    break t;
                                }
                            }
                        };
                        hits_c.fetch_add(1, Ordering::SeqCst);
                        let first_line = request.lines().next().unwrap_or("").to_owned();
                        seen_c.lock().unwrap().push(first_line);
                        let (code, body) = route(&request);
                        let out = format!(
                            "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = c.write_all(out.as_bytes()).await;
                    });
                }
            }
        }
    });
    (port, hits, seen, tx)
}

async fn spawn_node_off() -> (
    u16,
    Arc<AtomicUsize>,
    Arc<Mutex<Vec<String>>>,
    oneshot::Sender<()>,
) {
    spawn_stub(|_| {
        (
            503,
            r#"{"error":"QA rehearsal: Node is off","code":"QA_NODE_OFF"}"#.to_owned(),
        )
    })
    .await
}

async fn spawn_front(
    dir: &Path,
    node_port: u16,
    extra: &[(&str, String)],
) -> (SocketAddr, oneshot::Sender<()>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mut env: HashMap<String, String> = [
        (
            "NOEVIA_LEGACY_UPSTREAM",
            format!("http://127.0.0.1:{node_port}"),
        ),
        ("UI_DATA_DIR", dir.display().to_string()),
        ("PUBLIC_ORIGIN", format!("http://{addr}")),
        ("NOEVIA_PROJECT_STORE_TOKEN", SECRET.to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    for (k, v) in extra {
        env.insert((*k).to_owned(), v.clone());
    }
    let app = App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    let (tx, rx) = oneshot::channel();
    let task = tokio::spawn(serve(listener, app, Limits::default(), async {
        let _ = rx.await;
    }));
    (addr, tx, task)
}

/// What the stub model manager says of the engine machine.
struct Machine {
    vram_mib: u64,
    free_gib: f64,
    sampled_ago_s: Option<f64>,
}

fn host_body(m: &Machine) -> String {
    let mut body = json!({
        "current": {"ts": 1.0, "mem_total_gb": 61.5, "mem_available_gb": m.free_gib},
        "history": [],
        "gpus": [{"id": "card0", "vram_total_mib": m.vram_mib, "source": "env"}],
        "docker_read": true,
        "engine_mem_limit_gb": 40.0,
        "other_services_gb": 10.5
    });
    if let Some(age) = m.sampled_ago_s {
        body["sampled_ago_s"] = json!(age);
    }
    body.to_string()
}

struct Rig {
    addr: SocketAddr,
    router_loads: Arc<AtomicUsize>,
    host_reads: Arc<AtomicUsize>,
    stop: Vec<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
    _dir: tempfile::TempDir,
}

/// One front, `INFERENCE_MEMORY_BUDGET_GIB=100000` (the budget refuses nothing), the load decision
/// the front's own, over a stub router and a stub model manager. `held`: the router already
/// has `good` loaded.
async fn rig(check: Option<&str>, machine: Machine, held: bool) -> Rig {
    rig_kv(check, machine, held, false).await
}

/// [`rig`], the preset `good` optionally keeping its KV cache in RAM (`no-kv-offload = true`).
async fn rig_kv(check: Option<&str>, machine: Machine, held: bool, no_kv_offload: bool) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    lay_models(dir.path());
    if no_kv_offload {
        let ini = dir.path().join("models.ini");
        let text = std::fs::read_to_string(&ini).unwrap();
        assert!(text.contains("ctx-size = 16384\n"));
        std::fs::write(
            &ini,
            text.replacen(
                "ctx-size = 16384\n",
                "ctx-size = 16384\nno-kv-offload = true\n",
                1,
            ),
        )
        .unwrap();
    }
    let _db = seed(dir.path());
    let loaded = Arc::new(AtomicBool::new(held));
    let loaded_for_router = Arc::clone(&loaded);
    let (router_port, loads, _, stop_router) = {
        let loads = Arc::new(AtomicUsize::new(0));
        let loads_for_stub = Arc::clone(&loads);
        let (port, _hits, seen, stop) = spawn_stub(move |req| {
            if req.starts_with("POST /models/load ") {
                loads_for_stub.fetch_add(1, Ordering::SeqCst);
                loaded_for_router.store(true, Ordering::SeqCst);
                return (200, "{}".to_owned());
            }
            if req.starts_with("GET /models ") {
                let state = if loaded_for_router.load(Ordering::SeqCst) {
                    "loaded"
                } else {
                    "unloaded"
                };
                return (
                    200,
                    json!({"data": [{
                        "id": "good", "source": "preset", "can_remove": true,
                        "status": {"value": state, "args": ["--model", "/models/good.gguf"]},
                        "meta": {"n_ctx_train": 32768},
                        "architecture": {"input_modalities": ["text"]}
                    }]})
                    .to_string(),
                );
            }
            (404, "{}".to_owned())
        })
        .await;
        let _ = seen;
        (port, loads, (), stop)
    };
    let body = host_body(&machine);
    // Only the reads of the machine count (the front asks this stub other things too).
    let host_reads = Arc::new(AtomicUsize::new(0));
    let reads_for_stub = Arc::clone(&host_reads);
    let (loader_port, _, _, stop_loader) = spawn_stub(move |req| {
        if !req.starts_with("GET /api/v1/host ") {
            return (404, "{}".to_owned());
        }
        reads_for_stub.fetch_add(1, Ordering::SeqCst);
        let token = req
            .to_ascii_lowercase()
            .contains(&format!("x-model-loader-token: {LOADER_TOKEN}"));
        if token {
            (200, body.clone())
        } else {
            (401, "{}".to_owned())
        }
    })
    .await;
    let (node_port, _, _, stop_node) = spawn_node_off().await;
    let mut extra = vec![
        ("NOEVIA_RUST_INFERENCE_BUDGET", "1".to_owned()),
        ("NOEVIA_RUST_LOAD_REFUSAL", "rust".to_owned()),
        ("INFERENCE_MEMORY_BUDGET_GIB", "100000".to_owned()),
        ("MODEL_MANAGER_KIND", "llamacpp".to_owned()),
        (
            "MODEL_MANAGER_BASE_URL",
            format!("http://127.0.0.1:{router_port}"),
        ),
        (
            "LLAMACPP_PRESET_PATH",
            dir.path().join("models.ini").display().to_string(),
        ),
        (
            "LLAMACPP_MODELS_PATH",
            dir.path().join("models").display().to_string(),
        ),
        (
            "MODEL_LOADER_URL",
            format!("http://127.0.0.1:{loader_port}"),
        ),
        ("MODEL_LOADER_TOKEN", LOADER_TOKEN.to_owned()),
        // The sidecar names the route checks first are then the front's own (Core is off here).
        ("NOEVIA_RUST_MODEL_FACTS", "1".to_owned()),
        ("EMBEDDING_MODEL", "syn-embed".to_owned()),
    ];
    if let Some(v) = check {
        extra.push(("INFERENCE_RAM_CHECK", v.to_owned()));
    }
    let (addr, stop_front, task) = spawn_front(dir.path(), node_port, &extra).await;
    Rig {
        addr,
        router_loads: loads,
        host_reads,
        stop: vec![stop_router, stop_loader, stop_node, stop_front],
        task,
        _dir: dir,
    }
}

impl Rig {
    async fn load(&self) -> (u16, Value) {
        let (st, _, body) = http_call(
            self.addr,
            "POST",
            "/api/models/load",
            ADMIN,
            true,
            r#"{"name":"good"}"#,
        )
        .await;
        (st, serde_json::from_str(&body).unwrap_or(Value::Null))
    }
    async fn stop(self) {
        for tx in self.stop {
            let _ = tx.send(());
        }
        let _ = self.task.await;
    }
}

/// The request got to the load decision: the route's own earlier refusals (system model, sidecar,
/// a missing file) did not answer it, and the machine was read.
fn reached_decision(r: &Rig, st: u16, body: &Value) {
    let text = body.to_string();
    assert!(
        !text.contains("sidecar") && !text.contains("not in the models folder"),
        "{st} {text}"
    );
    assert!(
        r.host_reads.load(Ordering::SeqCst) > 0,
        "the machine was never read: {st} {text}"
    );
}

fn refused_for_memory(body: &Value) -> bool {
    body["reason"] == "machineRam"
}

/// 1 GiB of VRAM and 2 GiB free: `good` (about 4.7 GiB) is 3.7 GiB past the cards, and 2 - 4 < 0.
fn tight() -> Machine {
    Machine {
        vram_mib: 1024,
        free_gib: 2.0,
        sampled_ago_s: None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn on_refuses_a_load_past_the_real_free_memory_whatever_the_budget() {
    let r = rig(Some("on"), tight(), false).await;
    let (st, body) = r.load().await;
    assert_eq!(st, 409, "{body}");
    assert_eq!(body["code"], "inference_budget");
    assert!(refused_for_memory(&body), "{body}");
    // The words and numbers reach the owner (not "load failed: 409").
    assert!(body["error"]
        .as_str()
        .unwrap()
        .starts_with("good was not loaded: it needs about"));
    assert_eq!(body["machine"]["freeGib"].as_f64(), Some(2.0));
    assert_eq!(body["machine"]["floorGib"].as_f64(), Some(4.0));
    assert!(body["machine"]["neededGib"].as_f64().unwrap() > 2.0);
    // Nothing was switched: the router saw no load.
    assert_eq!(r.router_loads.load(Ordering::SeqCst), 0);
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shadow_the_default_and_off_refuse_nothing() {
    for (check, reads) in [(None, true), (Some("shadow"), true), (Some("off"), false)] {
        let r = rig(check, tight(), false).await;
        let (st, body) = r.load().await;
        // Whatever comes after the decision (the gate's lease, the router), it is not a memory refusal.
        assert!(!refused_for_memory(&body), "{check:?}: {st} {body}");
        // Off never reads the machine for a load; shadow does (and refuses nothing).
        assert_eq!(r.host_reads.load(Ordering::SeqCst) > 0, reads, "{check:?}");
        let text = body.to_string();
        assert!(!text.contains("sidecar"), "{check:?}: {st} {text}");
        r.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_model_the_engine_already_holds_is_not_refused_for_its_own_memory() {
    let r = rig(Some("on"), tight(), true).await;
    let (st, body) = r.load().await;
    assert!(!refused_for_memory(&body), "{st} {body}");
    reached_decision(&r, st, &body);
    // C3: every chat step asks for this decision. The machine was read once; the model that is
    // already held then costs no read at all (no fresh read, no second one) for a few seconds.
    let reads = r.host_reads.load(Ordering::SeqCst);
    assert_eq!(reads, 1, "one read of the machine for the first decision");
    for _ in 0..3 {
        let (st, body) = r.load().await;
        assert!(!refused_for_memory(&body), "{st} {body}");
    }
    assert_eq!(
        r.host_reads.load(Ordering::SeqCst),
        reads,
        "no further read of the machine"
    );
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stale_sample_and_a_model_that_fits_the_cards_are_not_refused() {
    // The manager's sampler stalled 45 s ago: its free-memory figure is unknown, not 2 GiB.
    let stale = Machine {
        sampled_ago_s: Some(45.0),
        ..tight()
    };
    let r = rig(Some("on"), stale, false).await;
    let (st, body) = r.load().await;
    assert!(!refused_for_memory(&body), "{st} {body}");
    reached_decision(&r, st, &body);
    r.stop().await;
    // 64 GiB of VRAM: `good` fits the cards and needs no RAM, however little is free.
    let roomy = Machine {
        vram_mib: 65536,
        ..tight()
    };
    let r = rig(Some("on"), roomy, false).await;
    let (st, body) = r.load().await;
    assert!(!refused_for_memory(&body), "{st} {body}");
    reached_decision(&r, st, &body);
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bad_ram_check_value_refuses_startup_without_echoing_it() {
    let dir = tempfile::tempdir().unwrap();
    let env: HashMap<String, String> = [
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".to_owned()),
        ("UI_DATA_DIR", dir.path().display().to_string()),
        ("NOEVIA_RUST_INFERENCE_BUDGET", "1".to_owned()),
        ("INFERENCE_RAM_CHECK", "secret-val".to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let err = Config::from_lookup(|k| env.get(k).cloned()).err().unwrap();
    assert!(err.contains("INFERENCE_RAM_CHECK"), "{err}");
    assert!(!err.contains("secret-val"), "{err}");
}

/// F1: with the cards known after the first read, a `no-kv-offload` preset that FITS them is still
/// refused for the RAM its KV cache needs (the "fits the cards, no read" shortcut does not apply).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_no_kv_offload_preset_that_fits_the_cards_is_still_checked_on_every_decision() {
    // 64 GiB of VRAM and 2 GiB free: `good` (about 16 GiB) fits the cards, its KV is the RAM it needs.
    let roomy_tight = || Machine {
        vram_mib: 65536,
        ..tight()
    };
    let r = rig_kv(Some("on"), roomy_tight(), false, true).await;
    for decision in 1..=3 {
        let (st, body) = r.load().await;
        assert_eq!(st, 409, "decision {decision}: {body}");
        assert!(refused_for_memory(&body), "decision {decision}: {body}");
        assert!(
            body["machine"]["neededGib"].as_f64().unwrap() > 0.0,
            "{body}"
        );
    }
    r.stop().await;
    // The same preset with its KV on the cards fits and is never refused.
    let r = rig_kv(Some("on"), roomy_tight(), false, false).await;
    for _ in 0..3 {
        let (st, body) = r.load().await;
        assert!(!refused_for_memory(&body), "{st} {body}");
    }
    r.stop().await;
}
