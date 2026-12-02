//! PR A integration tests for `/api/specialists/{id}/runs*`:
//! - POST /api/specialists/{id}/runs -> 201 {run}, executes through native chat executor
//! - GET /api/specialists/{id}/runs -> {runs (newest first), activeRunId}
//! - GET /api/specialists/{id}/runs/{runId} -> {run}
//! - GET /api/specialists/{id}/runs/{runId}/events -> SSE with monotonic id: <runId>:<seq>,
//!   Last-Event-ID / ?after= resume without gaps or duplicates, unknown after -> 400 invalid_after
//! - POST /api/specialists/{id}/runs/{runId}/cancel -> stops in-flight run, emits RUN_ERROR
//!   code "cancelled", 200 {ok, runId, status:"cancelled"}; terminal run -> 409
//! - Auth/CSRF/ownership: 401 without session, 403 bad CSRF/foreign origin, 404 other account
//!
//! Synthetic data only; local ports only; no model runs.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use bytes::Bytes;
use futures_util::{stream, StreamExt};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response};
use noevia_server::config::Config;
use noevia_server::serve::{serve, Limits};
use noevia_server::App;
use serde_json::{json, Value};
use server_store::rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

const SCHEMA: &str = include_str!("../../../crates/server-store/tests/fixtures/node-schema.sql");
const USER_A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const USER_B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const COOKIE_A: &str = "cowork_session=session-a; cowork_csrf=csrf";
const COOKIE_B: &str = "cowork_session=session-b; cowork_csrf=csrf";
const MISSING_UUID: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const STORE_TOKEN: &str = "synthetic-store-token-0123456789abcdef";
const START: &str = "0123456789abcdef0123456789abcdef";

type UpBody = http_body_util::combinators::BoxBody<Bytes, std::io::Error>;

fn hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn json_res(status: u16, body: String) -> Response<UpBody> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(body)).map_err(|e| match e {}).boxed())
        .unwrap()
}

struct MockEngine {
    addr: SocketAddr,
    hold_stream: AtomicBool,
    release: Notify,
    first_chunk_sent: Notify,
    hold_models: AtomicBool,
    models_entered: Notify,
    models_release: Notify,
}

async fn mock_engine() -> Arc<MockEngine> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let eng = Arc::new(MockEngine {
        addr: listener.local_addr().unwrap(),
        hold_stream: AtomicBool::new(false),
        release: Notify::new(),
        first_chunk_sent: Notify::new(),
        hold_models: AtomicBool::new(false),
        models_entered: Notify::new(),
        models_release: Notify::new(),
    });
    let e = Arc::clone(&eng);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let e = Arc::clone(&e);
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                    let e = Arc::clone(&e);
                    async move {
                        let method = req.method().as_str().to_owned();
                        let path = req.uri().path().to_owned();
                        let raw = req.collect().await.unwrap().to_bytes();
                        if path == "/models" || path == "/v1/models" {
                            if e.hold_models.load(Ordering::SeqCst) {
                                e.models_entered.notify_waiters();
                                e.models_release.notified().await;
                            }
                            return Ok::<_, std::io::Error>(json_res(
                                200,
                                json!({
                                    "data": [{
                                        "id": "good",
                                        "status": { "value": "loaded", "args": [] }
                                    }]
                                })
                                .to_string(),
                            ));
                        }
                        if path == "/props" {
                            return Ok(json_res(
                                200,
                                r#"{"n_ctx":16384,"default_generation_settings":{"n_ctx":16384},"total_slots":2,"build_info":"qa-stub"}"#.to_owned(),
                            ));
                        }
                        if method == "POST" && path == "/models/load" {
                            return Ok(json_res(200, r#"{"success":true}"#.to_owned()));
                        }
                        if method == "POST" && path == "/v1/chat/completions" {
                            let v: Value = serde_json::from_slice(&raw).unwrap_or_default();
                            let model = v
                                .get("model")
                                .and_then(Value::as_str)
                                .unwrap_or("good")
                                .to_owned();
                            let stream_mode =
                                v.get("stream").and_then(Value::as_bool).unwrap_or(false);
                            if !stream_mode {
                                return Ok(json_res(
                                    200,
                                    json!({
                                        "id": "qa-title",
                                        "object": "chat.completion",
                                        "created": 0,
                                        "model": model,
                                        "choices": [{
                                            "index": 0,
                                            "message": { "role": "assistant", "content": "QA Title" },
                                            "finish_reason": "stop"
                                        }],
                                        "usage": { "prompt_tokens": 5, "completion_tokens": 3, "total_tokens": 8 }
                                    })
                                    .to_string(),
                                ));
                            }
                            let chunk1 = format!(
                                "data: {{\"id\":\"qa-1\",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":\"{model}\",\"choices\":[{{\"index\":0,\"delta\":{{\"role\":\"assistant\",\"content\":\"Hello \"}},\"finish_reason\":null}}]}}\n\n"
                            );
                            let chunk2 = format!(
                                "data: {{\"id\":\"qa-1\",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":\"{model}\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"from specialist.\"}},\"finish_reason\":null}}]}}\n\ndata: {{\"id\":\"qa-1\",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":\"{model}\",\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}],\"usage\":{{\"prompt_tokens\":10,\"completion_tokens\":5,\"total_tokens\":15}}}}\n\ndata: [DONE]\n\n"
                            );
                            let hold = e.hold_stream.load(Ordering::SeqCst);
                            let e_clone = Arc::clone(&e);
                            let s = stream::once(async move {
                                Ok::<_, std::io::Error>(hyper::body::Frame::data(Bytes::from(
                                    chunk1,
                                )))
                            })
                            .chain(stream::once(async move {
                                e_clone.first_chunk_sent.notify_waiters();
                                if hold {
                                    e_clone.release.notified().await;
                                }
                                Ok::<_, std::io::Error>(hyper::body::Frame::data(Bytes::from(
                                    chunk2,
                                )))
                            }));
                            let body = BodyExt::boxed(http_body_util::StreamBody::new(s));
                            return Ok(Response::builder()
                                .status(200)
                                .header("content-type", "text/event-stream")
                                .body(body)
                                .unwrap());
                        }
                        Ok(json_res(404, r#"{"error":"not found"}"#.to_owned()))
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    eng
}

async fn dead_node() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: Request<Incoming>| async move {
                    if req.uri().path() == "/internal/chat/native/turn-fence" {
                        return Ok::<_, std::io::Error>(json_res(
                            200,
                            r#"{"token":"0f0e0d0c0b0a09080706050403020100"}"#.to_owned(),
                        ));
                    }
                    Ok::<_, std::io::Error>(json_res(
                        503,
                        r#"{"error":"node off","code":"QA_NODE_OFF"}"#.to_owned(),
                    ))
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    addr
}

fn seed(dir: &Path) {
    let db = Connection::open(server_store::db_path(dir)).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    let now = noevia_server::identity::now_ms();
    for (uid, name, token) in [(USER_A, "ada", "session-a"), (USER_B, "bob", "session-b")] {
        db.execute(
            "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) VALUES(?1,?2,?2,'Synthetic','member','x',?1,1,1)",
            (uid, name),
        )
        .unwrap();
        db.execute(
            "INSERT INTO sessions VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1')",
            (hex(token), uid, hex("csrf"), now, now + 86_400_000),
        )
        .unwrap();
        std::fs::create_dir_all(dir.join("users").join(uid)).unwrap();
    }
}

struct Rig {
    _guard: tokio::sync::OwnedMutexGuard<()>,
    _dir: tempfile::TempDir,
    addr: SocketAddr,
    engine: Arc<MockEngine>,
}

fn engine_lock() -> Arc<tokio::sync::Mutex<()>> {
    static LOCK: std::sync::OnceLock<Arc<tokio::sync::Mutex<()>>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

fn shared_engine() -> Arc<MockEngine> {
    static ENGINE: std::sync::OnceLock<Arc<MockEngine>> = std::sync::OnceLock::new();
    ENGINE
        .get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::Builder::new()
                .name("specialist-runs-mock-engine".into())
                .spawn(move || {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap();
                    rt.block_on(async move {
                        let eng = mock_engine().await;
                        tx.send(Arc::clone(&eng)).unwrap();
                        let _keep = eng;
                        std::future::pending::<()>().await;
                    });
                })
                .unwrap();
            rx.recv().unwrap()
        })
        .clone()
}

async fn rig() -> Rig {
    let guard = engine_lock().lock_owned().await;
    let engine = shared_engine();
    engine.hold_stream.store(false, Ordering::SeqCst);
    engine.hold_models.store(false, Ordering::SeqCst);
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let node_addr = dead_node().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let ini_path = dir.path().join("models.ini");
    std::fs::write(
        &ini_path,
        "[good]\nmodel = /nonexistent/good.gguf\nctx-size = 16384\n",
    )
    .unwrap();
    let env = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM", format!("http://{node_addr}")),
        ("UI_DATA_DIR", dir.path().display().to_string()),
        ("PUBLIC_ORIGIN", format!("http://{addr}")),
        ("NOEVIA_START_ID", START.to_string()),
        ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.to_string()),
        ("MODEL_MANAGER_KIND", "llamacpp".to_string()),
        ("INFERENCE_BASE_URL", format!("http://{}", engine.addr)),
        ("NOEVIA_CHAT_EXECUTOR", "native".to_string()),
        ("NOEVIA_RUST_CHAT_PREPARE", "1".to_string()),
        ("NOEVIA_RUST_ADMISSION_LATCH", "rust".to_string()),
        ("NOEVIA_RUST_LOAD_REFUSAL", "rust".to_string()),
        ("NOEVIA_RUST_INFERENCE_BUDGET", "1".to_string()),
        ("NOEVIA_RUST_USAGE_WRITES", "1".to_string()),
        ("LLAMACPP_PRESETS_PATH", ini_path.display().to_string()),
        ("NOEVIA_RUST_CHAT_SAVES", "1".to_string()),
    ]);
    let app = App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    static LATCH: std::sync::Once = std::sync::Once::new();
    let maint = app.config.maint.clone();
    let autotune = app.config.autotune.clone();
    LATCH.call_once(|| {
        let _ =
            noevia_server::model_maint::admission_latch::install(&maint, autotune.as_ref(), false);
    });
    tokio::spawn(serve(
        listener,
        app,
        Limits::default(),
        std::future::pending(),
    ));
    Rig {
        _guard: guard,
        _dir: dir,
        addr,
        engine,
    }
}

struct Answer {
    status: u16,
    headers: HashMap<String, String>,
    body: String,
    json: Value,
}

#[derive(Clone, Copy)]
enum Csrf {
    Valid,
    ForeignOrigin,
    WrongToken,
}

async fn send(
    addr: SocketAddr,
    method: &str,
    path: &str,
    cookie: &str,
    body: Option<&Value>,
    csrf: Csrf,
    extra_headers: &[(&str, &str)],
) -> Answer {
    let text = body.map(Value::to_string).unwrap_or_default();
    let guard = if method == "GET" {
        String::new()
    } else {
        match csrf {
            Csrf::Valid => format!("Origin: http://{addr}\r\nX-CSRF-Token: csrf\r\n"),
            Csrf::ForeignOrigin => {
                "Origin: http://evil.example\r\nX-CSRF-Token: csrf\r\n".to_owned()
            }
            Csrf::WrongToken => format!("Origin: http://{addr}\r\nX-CSRF-Token: wrong\r\n"),
        }
    };
    let cookie_hdr = if cookie.is_empty() {
        String::new()
    } else {
        format!("Cookie: {cookie}\r\n")
    };
    let mut extras = String::new();
    for (k, v) in extra_headers {
        extras.push_str(&format!("{k}: {v}\r\n"));
    }
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(
        format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n{cookie_hdr}Content-Type: application/json\r\nContent-Length: {}\r\n{guard}{extras}\r\n{text}",
            text.len()
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut bytes = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut bytes)).await;
    let raw = String::from_utf8(bytes).unwrap();
    let (h, b) = raw.split_once("\r\n\r\n").unwrap();
    let mut lines = h.lines();
    let status = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    let body = if headers.get("transfer-encoding").map(String::as_str) == Some("chunked") {
        unchunk(b)
    } else {
        b.to_owned()
    };
    let json = serde_json::from_str(&body).unwrap_or(Value::Null);
    Answer {
        status,
        headers,
        body,
        json,
    }
}

fn unchunk(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some((len_hex, after)) = rest.split_once("\r\n") {
        let Ok(len) = usize::from_str_radix(len_hex.trim(), 16) else {
            break;
        };
        if len == 0 {
            break;
        }
        if after.len() < len {
            out.push_str(after);
            break;
        }
        out.push_str(&after[..len]);
        rest = after[len..].strip_prefix("\r\n").unwrap_or(&after[len..]);
    }
    out
}

fn parse_sse(body: &str) -> Vec<(String, Value)> {
    let mut frames = Vec::new();
    for block in body.split("\n\n") {
        let block = block.trim();
        if block.is_empty() || block.starts_with(':') {
            continue;
        }
        let mut id = String::new();
        let mut data = String::new();
        for line in block.lines() {
            if let Some(v) = line.strip_prefix("id: ") {
                id = v.to_owned();
            } else if let Some(v) = line.strip_prefix("data: ") {
                data = v.to_owned();
            }
        }
        if !data.is_empty() {
            frames.push((id, serde_json::from_str(&data).unwrap()));
        }
    }
    frames
}

async fn create_specialist(addr: SocketAddr, cookie: &str) -> String {
    let res = send(
        addr,
        "POST",
        "/api/specialists",
        cookie,
        Some(&json!({ "name": "QA Specialist", "brief": "Be concise." })),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(res.status, 201, "create specialist: {}", res.body);
    res.json["specialist"]["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn run_lifecycle_sse_and_reconnect_without_gaps_or_dups() {
    let r = rig().await;
    let spec_id = create_specialist(r.addr, COOKIE_A).await;

    // Start run
    let start = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs"),
        COOKIE_A,
        Some(&json!({ "message": "Say hello" })),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(start.status, 201, "start run: {}", start.body);
    let run_id = start.json["run"]["runId"].as_str().unwrap().to_owned();
    assert_eq!(start.json["run"]["specialistId"], spec_id);

    // Tail SSE stream to completion
    let sse = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec_id}/runs/{run_id}/events"),
        COOKIE_A,
        None,
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(sse.status, 200);
    assert_eq!(
        sse.headers.get("content-type").map(String::as_str),
        Some("text/event-stream")
    );
    assert_eq!(
        sse.headers.get("cache-control").map(String::as_str),
        Some("no-cache, no-transform")
    );
    assert_eq!(
        sse.headers.get("x-accel-buffering").map(String::as_str),
        Some("no")
    );
    assert_eq!(
        sse.headers
            .get("x-content-type-options")
            .map(String::as_str),
        Some("nosniff")
    );

    let frames = parse_sse(&sse.body);
    assert!(frames.len() >= 5, "expected >=5 frames, got {frames:?}");
    for (idx, (id, _)) in frames.iter().enumerate() {
        assert_eq!(id, &format!("{run_id}:{idx}"), "monotonic id");
    }
    assert_eq!(frames.first().unwrap().1["type"], "RUN_STARTED");
    assert!(frames
        .iter()
        .any(|(_, ev)| ev["type"] == "TEXT_MESSAGE_START"));
    assert!(frames
        .iter()
        .any(|(_, ev)| ev["type"] == "TEXT_MESSAGE_CONTENT"));
    assert!(frames
        .iter()
        .any(|(_, ev)| ev["type"] == "TEXT_MESSAGE_END"));
    assert_eq!(frames.last().unwrap().1["type"], "RUN_FINISHED");

    // Reconnect with Last-Event-ID at frame 1 -> should receive frames 2..end with no gap/dup
    let resume_id = &frames[1].0;
    let resumed = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec_id}/runs/{run_id}/events"),
        COOKIE_A,
        None,
        Csrf::Valid,
        &[("Last-Event-ID", resume_id)],
    )
    .await;
    assert_eq!(resumed.status, 200);
    let resumed_frames = parse_sse(&resumed.body);
    assert_eq!(resumed_frames, frames[2..]);

    // Unknown after -> 400 invalid_after
    let bad_after = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec_id}/runs/{run_id}/events?after={run_id}:9999"),
        COOKIE_A,
        None,
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(bad_after.status, 400);
    assert_eq!(bad_after.json["code"], "invalid_after");

    // List and get reflect finished status
    let list = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec_id}/runs"),
        COOKIE_A,
        None,
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(list.status, 200);
    assert_eq!(list.json["activeRunId"], Value::Null);
    assert_eq!(list.json["runs"][0]["runId"], run_id);
    assert_eq!(list.json["runs"][0]["status"], "finished");

    let get = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec_id}/runs/{run_id}"),
        COOKIE_A,
        None,
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(get.status, 200);
    assert_eq!(get.json["run"]["status"], "finished");

    // Duplicate runId -> 409 run_conflict
    let dup = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs"),
        COOKIE_A,
        Some(&json!({ "message": "Again", "runId": run_id })),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(dup.status, 409);
    assert_eq!(dup.json["code"], "run_conflict");
}

#[tokio::test]
async fn concurrent_run_conflict_and_cancel_mid_run() {
    let r = rig().await;
    let spec_id = create_specialist(r.addr, COOKIE_A).await;
    r.engine.hold_stream.store(true, Ordering::SeqCst);

    let start = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs"),
        COOKIE_A,
        Some(&json!({ "message": "Long task" })),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(start.status, 201);
    let run_id = start.json["run"]["runId"].as_str().unwrap().to_owned();
    assert_eq!(start.json["run"]["status"], "running");

    // Wait until the mock engine has sent the first chunk so the turn is actively streaming
    tokio::time::timeout(Duration::from_secs(5), r.engine.first_chunk_sent.notified())
        .await
        .expect("engine did not reach first chunk");

    // Second concurrent run -> 409 run_conflict
    let second = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs"),
        COOKIE_A,
        Some(&json!({ "message": "Concurrent" })),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(second.status, 409);
    assert_eq!(second.json["code"], "run_conflict");

    // List shows activeRunId
    let list = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec_id}/runs"),
        COOKIE_A,
        None,
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(list.status, 200);
    assert_eq!(list.json["activeRunId"], run_id);

    // Cancel mid-run -> 200 {ok, runId, status:"cancelled"}
    let cancel = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs/{run_id}/cancel"),
        COOKIE_A,
        Some(&json!({})),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(cancel.status, 200, "cancel: {}", cancel.body);
    assert_eq!(cancel.json["ok"], true);
    assert_eq!(cancel.json["runId"], run_id);
    assert_eq!(cancel.json["status"], "cancelled");

    // SSE stream closes with terminal RUN_ERROR code "cancelled"
    let sse = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec_id}/runs/{run_id}/events"),
        COOKIE_A,
        None,
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(sse.status, 200);
    let frames = parse_sse(&sse.body);
    let last = &frames.last().unwrap().1;
    assert_eq!(last["type"], "RUN_ERROR");
    assert_eq!(last["code"], "cancelled");

    // Cancel again -> 409 run_conflict
    let cancel_again = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs/{run_id}/cancel"),
        COOKIE_A,
        Some(&json!({})),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(cancel_again.status, 409);
    assert_eq!(cancel_again.json["code"], "run_conflict");

    r.engine.release.notify_waiters();
}

#[tokio::test]
async fn auth_csrf_and_cross_account_ownership() {
    let r = rig().await;
    let spec_id = create_specialist(r.addr, COOKIE_A).await;

    // 401 without session
    let unauth_get = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec_id}/runs"),
        "",
        None,
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(unauth_get.status, 401);

    let unauth_post = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs"),
        "",
        Some(&json!({ "message": "hi" })),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(unauth_post.status, 401);

    // 403 bad CSRF token & foreign origin on POST
    let bad_csrf = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs"),
        COOKIE_A,
        Some(&json!({ "message": "hi" })),
        Csrf::WrongToken,
        &[],
    )
    .await;
    assert_eq!(bad_csrf.status, 403);

    let foreign = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs"),
        COOKIE_A,
        Some(&json!({ "message": "hi" })),
        Csrf::ForeignOrigin,
        &[],
    )
    .await;
    assert_eq!(foreign.status, 403);

    // 404 other account's specialist
    let other_get = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec_id}/runs"),
        COOKIE_B,
        None,
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(other_get.status, 404);

    let other_post = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs"),
        COOKIE_B,
        Some(&json!({ "message": "hi" })),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(other_post.status, 404);

    // 404 nonexistent specialist / bad UUID
    let missing = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{MISSING_UUID}/runs"),
        COOKIE_A,
        None,
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(missing.status, 404);
}

#[tokio::test]
async fn pre_commit_cancel_race_returns_409_and_no_run_started_after_terminal() {
    let r = rig().await;
    let engine = Arc::clone(&r.engine);
    engine.hold_models.store(true, Ordering::SeqCst);
    let spec_id = create_specialist(r.addr, COOKIE_A).await;
    let run_id = "00000000-0000-4000-8000-000000000777";

    let addr = r.addr;
    let spec_clone = spec_id.clone();
    let mut post_fut = tokio::spawn(async move {
        send(
            addr,
            "POST",
            &format!("/api/specialists/{spec_clone}/runs"),
            COOKIE_A,
            Some(&json!({ "message": "hello", "runId": run_id, "model": "good" })),
            Csrf::Valid,
            &[],
        )
        .await
    });

    // Wait deterministically until try_serve is inside MockEngine (/models),
    // which is strictly between reserve() and commit(). If POST /runs returns
    // early (e.g. 404 on fail-before), fail immediately instead of hanging.
    tokio::select! {
        _ = engine.models_entered.notified() => {}
        res = &mut post_fut => {
            let ans = res.unwrap();
            panic!("POST /runs exited before reaching MockEngine: status={} body={}", ans.status, ans.body);
        }
        _ = tokio::time::sleep(std::time::Duration::from_secs(10)) => {
            panic!("timed out waiting for POST /runs to reach MockEngine");
        }
    }

    let cancel_res = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs/{run_id}/cancel"),
        COOKIE_A,
        Some(&json!({})),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(cancel_res.status, 200);
    assert_eq!(cancel_res.json["status"], "cancelled");

    // Release try_serve so commit() executes.
    engine.hold_models.store(false, Ordering::SeqCst);
    engine.models_release.notify_waiters();

    let post_res = post_fut.await.unwrap();
    assert_eq!(post_res.status, 409);
    assert_eq!(post_res.json["code"], "run_conflict");

    // Event log must only contain RUN_ERROR(cancelled) at seq 0, never RUN_STARTED.
    let sse = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec_id}/runs/{run_id}/events"),
        COOKIE_A,
        None,
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(sse.status, 200);
    let events = parse_sse(&sse.body);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].0, format!("{run_id}:0"));
    assert_eq!(events[0].1["type"], "RUN_ERROR");
    assert_eq!(events[0].1["code"], "cancelled");
}

#[tokio::test]
async fn rejects_mismatched_chat_id_and_escalated_space_ids() {
    let r = rig().await;
    let spec_id = create_specialist(r.addr, COOKIE_A).await;

    let bad_chat = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs"),
        COOKIE_A,
        Some(&json!({ "message": "hello", "chatId": "some-other-chat", "model": "good" })),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(bad_chat.status, 400);
    assert_eq!(bad_chat.json["code"], "invalid_request");

    let bad_space = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs"),
        COOKIE_A,
        Some(&json!({
            "message": "hello",
            "spaceIds": ["00000000-0000-4000-8000-000000000099"],
            "model": "good"
        })),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(bad_space.status, 400);
    assert_eq!(bad_space.json["code"], "invalid_request");
}

#[tokio::test]
async fn late_no_cursor_connect_replays_from_seq_0_and_last_event_id_wins() {
    let r = rig().await;
    let spec_id = create_specialist(r.addr, COOKIE_A).await;

    let start = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec_id}/runs"),
        COOKIE_A,
        Some(&json!({ "message": "hello", "model": "good" })),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(start.status, 201);
    let run_id = start.json["run"]["runId"].as_str().unwrap().to_owned();

    // Poll GET /runs/{runId} until finished before connecting to /events.
    for _ in 0..100 {
        let g = send(
            r.addr,
            "GET",
            &format!("/api/specialists/{spec_id}/runs/{run_id}"),
            COOKIE_A,
            None,
            Csrf::Valid,
            &[],
        )
        .await;
        assert_eq!(g.status, 200);
        if g.json["run"]["status"] == "finished" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }

    // Late connect with no cursor must replay from seq 0 through RUN_FINISHED.
    let sse = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec_id}/runs/{run_id}/events"),
        COOKIE_A,
        None,
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(sse.status, 200);
    let events = parse_sse(&sse.body);
    assert!(
        events.len() >= 4,
        "expected >=4 events, got {}",
        events.len()
    );
    assert_eq!(events[0].0, format!("{run_id}:0"));
    assert_eq!(events[0].1["type"], "RUN_STARTED");
    assert_eq!(events.last().unwrap().1["type"], "RUN_FINISHED");

    // Last-Event-ID must take precedence over ?after query parameter.
    let sse_resume = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec_id}/runs/{run_id}/events?after={run_id}:0"),
        COOKIE_A,
        None,
        Csrf::Valid,
        &[("Last-Event-ID", &format!("{run_id}:2"))],
    )
    .await;
    assert_eq!(sse_resume.status, 200);
    let resumed = parse_sse(&sse_resume.body);
    assert!(!resumed.is_empty());
    assert_eq!(resumed[0].0, format!("{run_id}:3"));
}

#[tokio::test]
async fn post_cancel_without_csrf_returns_403_and_cross_specialist_isolated() {
    let r = rig().await;
    let spec1 = create_specialist(r.addr, COOKIE_A).await;
    let spec2 = create_specialist(r.addr, COOKIE_A).await;

    let start = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec1}/runs"),
        COOKIE_A,
        Some(&json!({ "message": "hello", "model": "good" })),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(start.status, 201);
    let run_id = start.json["run"]["runId"].as_str().unwrap().to_owned();

    // POST /cancel without valid CSRF -> 403
    let bad_csrf = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec1}/runs/{run_id}/cancel"),
        COOKIE_A,
        Some(&json!({})),
        Csrf::WrongToken,
        &[],
    )
    .await;
    assert_eq!(bad_csrf.status, 403);

    // Cross-specialist access on same account -> 404
    let cross_get = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec2}/runs/{run_id}"),
        COOKIE_A,
        None,
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(cross_get.status, 404);

    let cross_events = send(
        r.addr,
        "GET",
        &format!("/api/specialists/{spec2}/runs/{run_id}/events"),
        COOKIE_A,
        None,
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(cross_events.status, 404);

    let cross_cancel = send(
        r.addr,
        "POST",
        &format!("/api/specialists/{spec2}/runs/{run_id}/cancel"),
        COOKIE_A,
        Some(&json!({})),
        Csrf::Valid,
        &[],
    )
    .await;
    assert_eq!(cross_cancel.status, 404);
}
