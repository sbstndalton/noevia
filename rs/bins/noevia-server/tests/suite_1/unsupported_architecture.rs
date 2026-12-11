//! noevia#3575: a model type the engine cannot run is refused BEFORE the router is touched.
//!
//! A stub router holds a working model (`qwen`, loaded) and lists a model whose GGUF header names an
//! architecture the engine does not know (`ink`, `inkling2_loop`). Like the real router, loading a model
//! evicts the one that is loaded; loading `ink` then fails. The operator's list or the failure taught to
//! the front (a log line through a stub model manager, the build id through `/props`) makes
//! `POST /api/models/load` answer 409 with no call that changes the router at all, and the working model
//! stays loaded.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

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
        atomic::{AtomicUsize, Ordering},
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
const CONTAINER: &str = "engine-1";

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

/// A GGUF header (version 3, no tensors) whose only KV pair is the architecture.
fn gguf(arch: &str) -> Vec<u8> {
    let key = b"general.architecture";
    let mut out = b"GGUF".to_vec();
    out.extend(3u32.to_le_bytes());
    out.extend(0u64.to_le_bytes());
    out.extend(1u64.to_le_bytes());
    out.extend((key.len() as u64).to_le_bytes());
    out.extend_from_slice(key);
    out.extend(8u32.to_le_bytes());
    out.extend((arch.len() as u64).to_le_bytes());
    out.extend_from_slice(arch.as_bytes());
    out
}

fn lay(dir: &Path) {
    let models = dir.join("models");
    std::fs::create_dir_all(&models).unwrap();
    std::fs::write(models.join("qwen.gguf"), gguf("qwen3")).unwrap();
    std::fs::write(models.join("ink.gguf"), gguf("inkling2_loop")).unwrap();
    std::fs::write(models.join("junk.gguf"), b"this is not a gguf file").unwrap();
    std::fs::write(
        dir.join("models.ini"),
        "version = 1\n[qwen]\nmodel = /models/qwen.gguf\nctx-size = 8192\n[ink]\nmodel = /models/ink.gguf\nctx-size = 8192\n[junk]\nmodel = /models/junk.gguf\nctx-size = 8192\n",
    )
    .unwrap();
}

/// The stub engine: the router (`/models`, `/props`) and the model manager's backend log.
#[derive(Default)]
struct Engine {
    /// Model -> `loaded`, `unloaded` or `failed`.
    states: Mutex<HashMap<String, &'static str>>,
    /// Every request that is not a read of the router (loads, unloads): `METHOD path model`.
    changes: Mutex<Vec<String>>,
    /// Every request the router saw.
    router_hits: AtomicUsize,
    /// The engine build `/props` reports.
    build: Mutex<String>,
    /// The log says the engine does not know this architecture (once a load of it has failed).
    log_line: Mutex<Option<String>>,
}

impl Engine {
    fn state(&self, model: &str) -> &'static str {
        self.states
            .lock()
            .unwrap()
            .get(model)
            .copied()
            .unwrap_or("unloaded")
    }
    fn changes(&self) -> Vec<String> {
        self.changes.lock().unwrap().clone()
    }
}

fn row(model: &str, state: &str) -> Value {
    json!({
        "id": model, "source": "preset", "can_remove": true,
        "status": {
            "value": if state == "loaded" { "loaded" } else { "unloaded" },
            "failed": state == "failed",
            "args": ["--model", format!("/models/{model}.gguf")]
        },
        "meta": {"n_ctx_train": 8192},
        "architecture": {"input_modalities": ["text"]}
    })
}

struct Rig {
    addr: SocketAddr,
    engine: Arc<Engine>,
    data: std::path::PathBuf,
    stop: Vec<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
    _dir: tempfile::TempDir,
}

async fn rig(operator_list: Option<&str>) -> Rig {
    rig_with(operator_list, Some(CONTAINER), 200).await
}

async fn rig_with(
    operator_list: Option<&str>,
    engine_container: Option<&str>,
    loader_status: u16,
) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    lay(dir.path());
    let _db = seed(dir.path());
    let engine = Arc::new(Engine::default());
    *engine.build.lock().unwrap() = "b-1".to_owned();
    engine
        .states
        .lock()
        .unwrap()
        .insert("qwen".to_owned(), "loaded");
    let e = Arc::clone(&engine);
    let (router_port, _, _, stop_router) = spawn_stub(move |req| {
        e.router_hits.fetch_add(1, Ordering::SeqCst);
        let first = req.lines().next().unwrap_or_default();
        if first.starts_with("GET /props ") {
            return (200, json!({"build_info": e.build.lock().unwrap().clone()}).to_string());
        }
        if first.starts_with("GET /models ") {
            let rows: Vec<Value> = ["qwen", "ink", "junk"]
                .iter()
                .map(|m| row(m, e.state(m)))
                .collect();
            return (200, json!({"data": rows}).to_string());
        }
        if first.starts_with("POST /models/load ") || first.starts_with("POST /models/unload ") {
            let body = req.split_once("\r\n\r\n").map_or("", |(_, b)| b);
            let model = serde_json::from_str::<Value>(body)
                .ok()
                .and_then(|v| v["model"].as_str().map(str::to_owned))
                .unwrap_or_default();
            e.changes.lock().unwrap().push(format!("{first} {model}"));
            let mut states = e.states.lock().unwrap();
            if first.starts_with("POST /models/load ") {
                // The router makes room first: what was loaded goes, then the load may fail.
                for s in states.values_mut() {
                    if *s == "loaded" {
                        *s = "unloaded";
                    }
                }
                if model == "ink" {
                    states.insert(model, "failed");
                    *e.log_line.lock().unwrap() = Some(
                        "E llama_model_load: error loading model: unknown model architecture: 'inkling2_loop'"
                            .to_owned(),
                    );
                } else {
                    states.insert(model, "loaded");
                }
            } else {
                states.insert(model, "unloaded");
            }
            return (200, "{}".to_owned());
        }
        (404, "{}".to_owned())
    })
    .await;
    let e = Arc::clone(&engine);
    let (loader_port, _, _, stop_loader) = spawn_stub(move |req| {
        let token = req
            .to_ascii_lowercase()
            .contains(&format!("x-model-loader-token: {LOADER_TOKEN}"));
        if !token {
            return (401, "{}".to_owned());
        }
        if req.starts_with("GET /api/v1/backends ") {
            return (
                200,
                json!({
                    "backends": [
                        {"name": "cowork-embed-1"},
                        {"name": "cowork-rerank-1"},
                        {"name": "cowork-llama-1"}
                    ]
                })
                .to_string(),
            );
        }
        if req.starts_with(&format!("GET /api/v1/backends/{CONTAINER}/logs"))
            || req.starts_with("GET /api/v1/backends/cowork-llama-1/logs")
        {
            let lines: Vec<String> = e.log_line.lock().unwrap().iter().cloned().collect();
            return (
                loader_status,
                json!({"ok": loader_status < 400, "lines": lines}).to_string(),
            );
        }
        (404, "{}".to_owned())
    })
    .await;
    let (node_port, _, _, stop_node) = spawn_node_off().await;
    let mut extra = vec![
        ("NOEVIA_RUST_INFERENCE_BUDGET", "1".to_owned()),
        ("NOEVIA_RUST_LOAD_REFUSAL", "rust".to_owned()),
        ("NOEVIA_RUST_MODEL_FACTS", "1".to_owned()),
        ("EMBEDDING_MODEL", "syn-embed".to_owned()),
        ("INFERENCE_MEMORY_BUDGET_GIB", "100000".to_owned()),
        ("INFERENCE_RAM_CHECK", "off".to_owned()),
        (
            "INFERENCE_ENGINE_CONTAINER",
            engine_container.unwrap_or_default().to_owned(),
        ),
        // The engine build is looked at again at every ask (a minute in production).
        ("INFERENCE_ARCH_BUILD_CHECK_SECONDS", "0".to_owned()),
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
    ];
    if let Some(list) = operator_list {
        extra.push(("INFERENCE_UNSUPPORTED_ARCHITECTURES", list.to_owned()));
    }
    let (addr, stop_front, task) = spawn_front(dir.path(), node_port, &extra).await;
    Rig {
        addr,
        engine,
        data: dir.path().to_owned(),
        stop: vec![stop_router, stop_loader, stop_node, stop_front],
        task,
        _dir: dir,
    }
}

impl Rig {
    async fn load(&self, model: &str) -> (u16, Value) {
        let (st, _, body) = http_call(
            self.addr,
            "POST",
            "/api/models/load",
            ADMIN,
            true,
            &json!({"name": model}).to_string(),
        )
        .await;
        (st, serde_json::from_str(&body).unwrap_or(Value::Null))
    }
    async fn installed(&self) -> Vec<Value> {
        let (st, _, body) =
            http_call(self.addr, "GET", "/api/models/installed", ADMIN, false, "").await;
        assert_eq!(st, 200, "{body}");
        serde_json::from_str::<Value>(&body).unwrap()["models"]
            .as_array()
            .cloned()
            .or_else(|| {
                serde_json::from_str::<Value>(&body)
                    .unwrap()
                    .as_array()
                    .cloned()
            })
            .unwrap()
    }
    async fn row(&self, model: &str) -> Value {
        self.installed()
            .await
            .into_iter()
            .find(|r| r["name"] == model)
            .unwrap_or_else(|| panic!("no row for {model}"))
    }
    /// Polls until `check` holds (a background look needs a moment).
    async fn until<F: Fn(&Value) -> bool>(&self, model: &str, check: F) -> Value {
        for _ in 0..600 {
            let r = self.row(model).await;
            if check(&r) {
                return r;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("{model}: {}", self.row(model).await);
    }
    async fn stop(self) {
        for tx in self.stop {
            let _ = tx.send(());
        }
        let _ = self.task.await;
    }
}

/// The verdict file once it holds what `check` wants. The verdict is visible in memory a moment
/// before `persist()` writes it, so reading the file at once raced the write (test purge 2026-12-06).
async fn persisted<F: Fn(&str) -> bool>(data: &std::path::Path, check: F) -> String {
    let path = data.join("engine-architectures.json");
    for _ in 0..600 {
        if let Ok(file) = std::fs::read_to_string(&path) {
            if check(&file) {
                return file;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{}", std::fs::read_to_string(&path).unwrap_or_default());
}

fn is_unsupported(body: &Value) -> bool {
    body["code"] == "unsupported_architecture"
}

/// The operator's list: the load is refused with the words and the type, nothing that changes the
/// router is called, the working model stays loaded, and the list greys the row out with the reason.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_operators_list_refuses_the_load_before_the_router_and_keeps_the_resident_model() {
    let r = rig(Some("inkling2_loop")).await;
    assert_eq!(r.engine.state("qwen"), "loaded");
    let (st, body) = r.load("ink").await;
    assert_eq!(st, 409, "{body}");
    assert_eq!(body["code"], "unsupported_architecture");
    assert_eq!(body["reason"], "engineUnsupported");
    assert_eq!(body["architecture"], "inkling2_loop");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("not supported by the current engine yet"),
        "{body}"
    );
    // The router was only read: no load, no unload, and the working model is still loaded.
    assert_eq!(r.engine.changes(), Vec::<String>::new());
    assert_eq!(r.engine.state("qwen"), "loaded");
    // The picker: not servable, with the problem and the reason.
    let ink = r.row("ink").await;
    assert_eq!(ink["servable"], false, "{ink}");
    assert_eq!(ink["loadProblem"], "engine_unsupported");
    assert_eq!(ink["architecture"], "inkling2_loop");
    assert!(ink["loadProblemReason"]
        .as_str()
        .unwrap()
        .contains("inkling2_loop"));
    let qwen = r.row("qwen").await;
    assert!(
        qwen["loadProblem"].is_null() && qwen["servable"] == true,
        "{qwen}"
    );
    // A model whose header cannot be read is never refused for its type: it goes to the router.
    let (st, body) = r.load("junk").await;
    assert!(!is_unsupported(&body), "{st} {body}");
    assert!(
        r.engine.changes().iter().any(|c| c.contains("junk")),
        "{:?}",
        r.engine.changes()
    );
    r.stop().await;
}

/// No list: the first load fails in the engine (and evicts the working model, as the real router
/// does); the engine's log names the type, so the front keeps the verdict with the build id and the
/// NEXT load is refused with no call that changes the router. A new engine build clears it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_load_teaches_the_verdict_and_an_engine_update_clears_it() {
    let r = rig(None).await;
    // Nothing is known yet: the load goes to the router and fails there.
    let (st, body) = r.load("ink").await;
    assert_eq!(st, 502, "{body}");
    assert_eq!(r.engine.changes().len(), 1, "{:?}", r.engine.changes());
    // The front learns it (in the background): the row is not offered any more.
    let ink = r
        .until("ink", |row| row["loadProblem"] == "engine_unsupported")
        .await;
    assert_eq!(ink["servable"], false);
    assert_eq!(ink["architecture"], "inkling2_loop");
    // Persisted with the engine build (written just after the verdict is visible: wait for it).
    persisted(&r.data, |file| {
        file.contains("\"engineBuild\":\"b-1\"") && file.contains("inkling2_loop")
    })
    .await;
    // The next attempts are refused at once: the router sees no further change.
    for _ in 0..2 {
        let (st, body) = r.load("ink").await;
        assert_eq!(st, 409, "{body}");
        assert!(is_unsupported(&body), "{body}");
    }
    assert_eq!(r.engine.changes().len(), 1, "no further load or unload");
    // The engine was updated: the verdict clears and the load goes to the router again.
    *r.engine.build.lock().unwrap() = "b-2".to_owned();
    let mut reached_router = false;
    for _ in 0..40 {
        let (_, body) = r.load("ink").await;
        if !is_unsupported(&body) {
            reached_router = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(reached_router, "the verdict never cleared");
    persisted(&r.data, |file| {
        file.contains("\"engineBuild\":\"b-2\"") && !file.contains("inkling2_loop")
    })
    .await;
    r.stop().await;
}

/// A failed load whose log does NOT name an unknown architecture teaches nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failure_for_another_reason_is_not_a_verdict() {
    let r = rig(None).await;
    // The log has no such line: make the stub fail `ink` without writing one.
    *r.engine.log_line.lock().unwrap() = None;
    r.engine
        .states
        .lock()
        .unwrap()
        .insert("ink".to_owned(), "failed");
    for _ in 0..3 {
        let _ = r.installed().await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let ink = r.row("ink").await;
    assert!(ink["loadProblem"].is_null(), "{ink}");
    assert!(!r.data.join("engine-architectures.json").exists());
    r.stop().await;
}

/// R1: when `INFERENCE_ENGINE_CONTAINER` is empty (compose default), auto-discover the llama
/// backend via `/api/v1/backends` so self-learning still works.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn empty_engine_container_auto_discovers_llama_backend_and_learns() {
    let r = rig_with(None, None, 200).await;
    let (st, body) = r.load("ink").await;
    assert_eq!(st, 502, "{body}");
    assert_eq!(r.engine.changes().len(), 1, "{:?}", r.engine.changes());
    let ink = r
        .until("ink", |row| row["loadProblem"] == "engine_unsupported")
        .await;
    assert_eq!(ink["servable"], false);
    assert_eq!(ink["architecture"], "inkling2_loop");
    let (st, body) = r.load("ink").await;
    assert_eq!(st, 409, "{body}");
    assert!(is_unsupported(&body), "{body}");
    assert_eq!(r.engine.changes().len(), 1, "no further load or unload");
    r.stop().await;
}

/// R2: a non-2xx loader log reply must not teach a verdict even if its JSON body carries `lines`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn non_ok_loader_log_reply_does_not_teach_verdict() {
    let r = rig_with(None, Some(CONTAINER), 500).await;
    let (st, body) = r.load("ink").await;
    assert_eq!(st, 502, "{body}");
    for _ in 0..5 {
        let _ = r.installed().await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let ink = r.row("ink").await;
    assert!(ink["loadProblem"].is_null(), "{ink}");
    assert!(!r.data.join("engine-architectures.json").exists());
    r.stop().await;
}

/// R3: `log_names` rejects an empty architecture name.
#[test]
fn log_names_rejects_empty_architecture() {
    use noevia_server::engine_architectures::log_names;
    assert!(!log_names("unknown model architecture", ""));
    assert!(!log_names("unknown model architecture: ''", ""));
    assert!(!log_names(
        "unknown model architecture: 'inkling2_loop'",
        ""
    ));
    assert!(!log_names("unknown model architecture: ''", "   "));
}

/// B1: concurrent persists from many threads lose no verdicts and leave no temp files behind.
#[test]
fn concurrent_persist_keeps_every_verdict_and_leaves_no_temps() {
    use noevia_server::engine_architectures::Verdicts;
    use std::sync::Barrier;

    let threads = 32usize;
    let pad = "x".repeat(384);
    for _ in 0..12 {
        let d = tempfile::tempdir().unwrap();
        let v = Arc::new(Verdicts::from_lookup(
            &|_| None,
            Some(d.path().to_owned()),
            None,
        ));
        let barrier = Arc::new(Barrier::new(threads));
        let mut handles = Vec::with_capacity(threads);
        for t in 0..threads {
            let v = Arc::clone(&v);
            let barrier = Arc::clone(&barrier);
            let name = format!("arch_{t:02}_{pad}");
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                v.learn(&name, Some("b1".to_owned()));
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let reloaded = Verdicts::from_lookup(&|_| None, Some(d.path().to_owned()), None);
        for t in 0..threads {
            let name = format!("arch_{t:02}_{pad}");
            assert!(reloaded.unsupported(&name), "lost verdict arch_{t:02}");
        }
        let entries: Vec<String> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["engine-architectures.json".to_owned()]);
    }
}

/// B1: persisted verdicts file has mode 0o600 on Unix.
#[cfg(unix)]
#[test]
fn persisted_verdicts_file_has_mode_0600() {
    use noevia_server::engine_architectures::Verdicts;
    use std::os::unix::fs::PermissionsExt as _;

    let d = tempfile::tempdir().unwrap();
    let v = Verdicts::from_lookup(&|_| None, Some(d.path().to_owned()), None);
    v.learn("inkling2_loop", Some("b1".to_owned()));
    let mode = std::fs::metadata(d.path().join("engine-architectures.json"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "expected 0o600, got {mode:#o}");
}

/// B1: `read_file` refuses symlinks.
#[cfg(unix)]
#[test]
fn read_file_refuses_symlink_verdicts_file() {
    use noevia_server::engine_architectures::Verdicts;

    let d = tempfile::tempdir().unwrap();
    let target = d.path().join("real.json");
    std::fs::write(
        &target,
        "{\"engineBuild\":\"b1\",\"architectures\":{\"inkling2_loop\":{\"at\":1}}}\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(&target, d.path().join("engine-architectures.json")).unwrap();
    let v = Verdicts::from_lookup(&|_| None, Some(d.path().to_owned()), None);
    assert!(!v.unsupported("inkling2_loop"));
    assert!(!v.has_learned());
}

/// B1: `read_file` caps reads at 64 KiB and treats oversize files as empty.
#[test]
fn read_file_refuses_oversize_verdicts_file() {
    use noevia_server::engine_architectures::Verdicts;

    let d = tempfile::tempdir().unwrap();
    let prefix = "{\"engineBuild\":\"b1\",\"architectures\":{\"inkling2_loop\":{\"at\":1}}}";
    let mut oversize = String::from(prefix);
    oversize.push_str(&" ".repeat(64 * 1024 + 1 - prefix.len()));
    std::fs::write(d.path().join("engine-architectures.json"), &oversize).unwrap();
    let v = Verdicts::from_lookup(&|_| None, Some(d.path().to_owned()), None);
    assert!(!v.unsupported("inkling2_loop"));
    assert!(!v.has_learned());
}
