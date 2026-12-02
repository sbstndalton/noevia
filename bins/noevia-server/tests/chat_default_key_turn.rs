//! noevia#2996 R2: a turn on the default row whose deployment has a key, through `POST /api/chat` of
//! a real front with the native prepare on (`NOEVIA_RUST_CHAT_PREPARE=1`), `NOEVIA_RUST_CHAT_PROVIDERS`
//! off and on. Its own test binary: the deployment key is read from the process environment, so it is
//! set here once and no other test sees it. Checked:
//! - switch off: the turn goes to core (`provider-key`, as before); the engine is never asked by the front;
//! - switch on: the front prepares and runs it with no Node hit; every engine request of the turn
//!   carries `Authorization: Bearer <deployment key>` (read through provider_key.rs `chat_row_key`),
//!   and the key never reaches the client;
//! - switch on, an Automatic turn the rules leave to the classifier: the classifier call carries the
//!   bearer too (core auto-router.cjs sends `headers(defaultProvider)`);
//! - switch on, key `local`: no bearer (core providers.cjs `providerHeaders`), still native;
//! - switch on, the deployment's address is not the engine the front sends to: core keeps it.
//!
//! Synthetic key and data only; local ports only.
#![cfg(feature = "rust-storage-reads")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response};
use noevia_server::config::Config;
use noevia_server::serve::{serve, Limits};
use server_store::rusqlite::Connection;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SCHEMA: &str = include_str!("../../../crates/server-store/tests/fixtures/node-schema.sql");
const CODE: &str = "synthetic-r2-code";
const ORIGIN: &str = "http://127.0.0.1:18021";
const STORE_TOKEN: &str = "synthetic-store-token-0123456789abcdef";
const START: &str = "0123456789abcdef0123456789abcdef";
const KEY: &str = "sk-qa-deploy-2996-r2";
const FENCE_TOKEN: &str = "0f0e0d0c0b0a09080706050403020100";

type UpBody = http_body_util::combinators::BoxBody<Bytes, std::io::Error>;

fn res(status: u16, kind: &str, body: String) -> Response<UpBody> {
    Response::builder()
        .status(status)
        .header("content-type", kind)
        .body(Full::new(Bytes::from(body)).map_err(|e| match e {}).boxed())
        .unwrap()
}

/// What a stub saw: `METHOD /path` and the `authorization` header of each request.
#[derive(Default)]
struct Seen(Mutex<Vec<(String, Option<String>)>>);

impl Seen {
    fn take(&self) -> Vec<(String, Option<String>)> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

async fn stub(answer: fn(&str, &str) -> Response<UpBody>) -> (SocketAddr, Arc<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Seen::default());
    let s = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let s = Arc::clone(&s);
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                    let s = Arc::clone(&s);
                    async move {
                        let line = format!("{} {}", req.method(), req.uri().path());
                        let auth = req
                            .headers()
                            .get("authorization")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_owned);
                        let path = req.uri().path().to_owned();
                        let method = req.method().as_str().to_owned();
                        let _ = req.into_body().collect().await;
                        s.0.lock().unwrap().push((line, auth));
                        Ok::<_, std::io::Error>(answer(&method, &path))
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    (addr, seen)
}

/// Core: the turn fence answers; anything else (a relayed turn) is refused with 503 `QA_NODE_OFF`.
fn core_answer(_method: &str, path: &str) -> Response<UpBody> {
    if path == "/internal/chat/native/turn-fence" {
        return res(
            200,
            "application/json",
            format!(r#"{{"token":"{FENCE_TOKEN}"}}"#),
        );
    }
    res(
        503,
        "application/json",
        r#"{"error":"node off","code":"QA_NODE_OFF"}"#.into(),
    )
}

/// A loaded local llama.cpp router serving `good`.
fn engine_answer(method: &str, path: &str) -> Response<UpBody> {
    let json = |b: &str| res(200, "application/json", b.to_owned());
    match (method, path) {
        (_, p) if p.starts_with("/gate/") => res(404, "application/json", "{}".into()),
        (_, "/models" | "/v1/models") => json(
            r#"{"object":"list","data":[{"id":"good","status":{"value":"loaded","args":[]}}]}"#,
        ),
        (_, "/props") => json(
            r#"{"n_ctx":16384,"default_generation_settings":{"n_ctx":16384},"total_slots":2,"build_info":"qa-stub"}"#,
        ),
        ("POST", "/models/load") => json(r#"{"success":true}"#),
        ("POST", "/v1/chat/completions") => res(
            200,
            "text/event-stream",
            "data: {\"id\":\"qa-1\",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":\"good\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Hello from the keyed default.\"},\"finish_reason\":null}]}\n\ndata: {\"id\":\"qa-1\",\"object\":\"chat.completion.chunk\",\"created\":0,\"model\":\"good\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5,\"total_tokens\":15}}\n\ndata: [DONE]\n\n".into(),
        ),
        _ => res(404, "application/json", r#"{"error":"not found"}"#.into()),
    }
}

struct Front {
    _dir: tempfile::TempDir,
    addr: SocketAddr,
    jar: String,
    csrf: String,
    user_dir: std::path::PathBuf,
    _app: Arc<noevia_server::App>,
}

async fn front(
    core: SocketAddr,
    engine: SocketAddr,
    providers: Option<&str>,
    latch: bool,
) -> Front {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let c = Connection::open(server_store::db_path(&data)).unwrap();
    c.execute_batch(SCHEMA).unwrap();
    c.execute(
        "INSERT INTO settings VALUES('setup_code_hash', ?1)",
        [server_auth::js::digest(CODE)],
    )
    .unwrap();
    let ini = data.join("models.ini");
    std::fs::write(
        &ini,
        "[good]\nmodel = /nonexistent/good.gguf\nctx-size = 16384\n",
    )
    .unwrap();
    let mut env: HashMap<&str, String> = HashMap::new();
    env.insert("NOEVIA_LEGACY_UPSTREAM", format!("http://{core}"));
    env.insert("UI_PORT", "1".into());
    env.insert("UI_DATA_DIR", data.display().to_string());
    env.insert("NOEVIA_WEB_DIST", data.join("dist").display().to_string());
    env.insert("PUBLIC_ORIGIN", ORIGIN.into());
    env.insert("NOEVIA_START_ID", START.into());
    env.insert("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into());
    env.insert("MODEL_MANAGER_KIND", "llamacpp".into());
    env.insert("INFERENCE_BASE_URL", format!("http://{engine}"));
    env.insert("NOEVIA_CHAT_EXECUTOR", "native".into());
    env.insert("NOEVIA_RUST_CHAT_PREPARE", "1".into());
    env.insert("NOEVIA_RUST_ADMISSION_LATCH", "rust".into());
    env.insert("LLAMACPP_PRESETS_PATH", ini.display().to_string());
    env.insert("NOEVIA_RUST_LOAD_REFUSAL", "rust".into());
    env.insert("NOEVIA_RUST_INFERENCE_BUDGET", "1".into());
    env.insert("NOEVIA_RUST_CHAT_SAVES", "1".into());
    env.insert("NOEVIA_RUST_USAGE_WRITES", "1".into());
    if let Some(v) = providers {
        env.insert("NOEVIA_RUST_CHAT_PROVIDERS", v.into());
    }
    let app = noevia_server::App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    if latch {
        // Process-wide, first install wins: the first front lives as long as the one test does.
        let _ = noevia_server::model_maint::admission_latch::install(
            &app.config.maint,
            app.config.autotune.as_ref(),
            false,
        );
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve(
        listener,
        Arc::clone(&app),
        Limits::default(),
        std::future::pending(),
    ));
    let setup = format!(
        r#"{{"setupCode":"{CODE}","username":"owner","password":"synthetic r2 password","diaryEnabled":false}}"#
    );
    let mut s = TcpStream::connect(addr).await.unwrap();
    let req = format!("POST /api/setup/complete HTTP/1.1\r\nhost: front.test\r\nconnection: close\r\norigin: {ORIGIN}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{setup}", setup.len());
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("HTTP/1.1 201"), "{text}");
    let cookies: Vec<String> = text
        .lines()
        .filter_map(|l| {
            l.strip_prefix("set-cookie: ")
                .map(|v| v.split(';').next().unwrap().to_string())
        })
        .collect();
    let csrf = cookies[1].split_once('=').unwrap().1.to_string();
    let user: String = c
        .query_row("SELECT id FROM users", [], |r| r.get(0))
        .unwrap();
    let user_dir = server_projects::store::user_dir(&data, &user).unwrap();
    std::fs::create_dir_all(&user_dir).unwrap();
    Front {
        _dir: dir,
        addr,
        jar: cookies.join("; "),
        csrf,
        user_dir,
        _app: app,
    }
}

async fn chat(f: &Front, chat_id: &str) -> (u16, String) {
    chat_says(f, chat_id, "QA synthetic: hi").await
}

async fn chat_says(f: &Front, chat_id: &str, message: &str) -> (u16, String) {
    let body = format!(r#"{{"chatId":"{chat_id}","message":"{message}","history":[]}}"#);
    let mut s = TcpStream::connect(f.addr).await.unwrap();
    let head = format!(
        "POST /api/chat HTTP/1.1\r\nhost: front.test\r\nconnection: close\r\norigin: {ORIGIN}\r\ncontent-type: application/json\r\ncontent-length: {}\r\ncookie: {}\r\nx-csrf-token: {}\r\n\r\n",
        body.len(),
        f.jar,
        f.csrf
    );
    s.write_all(head.as_bytes()).await.unwrap();
    s.write_all(body.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw).into_owned();
    let status = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (
        status,
        text.split_once("\r\n\r\n")
            .map_or("", |(_, b)| b)
            .to_owned(),
    )
}

fn turn_relayed(core: &[(String, Option<String>)]) -> bool {
    core.iter().any(|(l, _)| l == "POST /internal/chat/turn")
}

fn completions(engine: &[(String, Option<String>)]) -> Vec<Option<String>> {
    engine
        .iter()
        .filter(|(l, _)| l == "POST /v1/chat/completions")
        .map(|(_, a)| a.clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_default_row_key_turn_is_core_s_with_the_switch_off_and_runs_here_with_it_on() {
    let (core, core_seen) = stub(core_answer).await;
    let (engine, engine_seen) = stub(engine_answer).await;
    // The deployment as core index.cjs reads it (synthetic key); read per turn by the front.
    std::env::set_var("INFERENCE_BASE_URL", format!("http://{engine}/v1"));
    std::env::set_var("INFERENCE_API_KEY", KEY);
    std::env::remove_var("LEMONADE_API_KEY");
    std::env::remove_var("DEFAULT_PROVIDER_ID");

    // --- Switch unset and `0`: core keeps the turn (`provider-key`), the front asks the engine nothing.
    for (i, switch) in [None, Some("0")].into_iter().enumerate() {
        let off = front(core, engine, switch, i == 0).await;
        core_seen.take();
        engine_seen.take();
        let (status, body) = chat(&off, &format!("qa-r2-off-{i}")).await;
        assert_eq!(status, 503, "{switch:?}: {body}");
        assert!(
            turn_relayed(&core_seen.take()),
            "{switch:?}: core must run it"
        );
        assert!(completions(&engine_seen.take()).is_empty(), "{switch:?}");
    }

    // --- Switch on: prepared and run here, every engine request with the deployment's bearer.
    let on = front(core, engine, Some("1"), false).await;
    core_seen.take();
    engine_seen.take();
    let (status, sse) = chat(&on, "qa-r2-on").await;
    assert_eq!(status, 200, "{sse}");
    assert!(sse.contains("Hello from the keyed default."), "{sse}");
    assert!(!sse.contains("sk-qa"), "the key never reaches the client");
    assert!(!turn_relayed(&core_seen.take()), "no Node turn");
    let sent = completions(&engine_seen.take());
    assert!(!sent.is_empty());
    let bearer = format!("Bearer {KEY}");
    assert!(
        sent.iter().all(|a| a.as_deref() == Some(bearer.as_str())),
        "every round carries the deployment key ({} requests)",
        sent.len()
    );

    // --- An Automatic turn the rules leave to the Fast model's classifier: the classifier call and the
    // round both carry the bearer.
    std::fs::write(
        on.user_dir.join("auto-roles.json"),
        r#"{"fast":"good","smart":"good","code":"good"}"#,
    )
    .unwrap();
    engine_seen.take();
    let (status, sse) = chat_says(&on, "qa-r2-auto", "QA synthetic: hello there").await;
    assert_eq!(status, 200, "{sse}");
    assert!(sse.contains(r#""route":"fast""#), "{sse}");
    assert!(!turn_relayed(&core_seen.take()), "no Node turn");
    let sent = completions(&engine_seen.take());
    assert!(
        sent.len() >= 2,
        "the classifier and the round: {}",
        sent.len()
    );
    assert!(sent.iter().all(|a| a.as_deref() == Some(bearer.as_str())));
    std::fs::remove_file(on.user_dir.join("auto-roles.json")).unwrap();

    // --- Key `local`: no bearer, still this front's (nothing to lift: never deferred).
    std::env::set_var("INFERENCE_API_KEY", "local");
    engine_seen.take();
    let (status, sse) = chat(&on, "qa-r2-local").await;
    assert_eq!(status, 200, "{sse}");
    let sent = completions(&engine_seen.take());
    assert!(!sent.is_empty() && sent.iter().all(Option::is_none));

    // --- The deployment's address is not the engine the front sends to: core keeps it.
    std::env::set_var("INFERENCE_API_KEY", KEY);
    std::env::set_var("INFERENCE_BASE_URL", "http://127.0.0.1:9/v1");
    core_seen.take();
    engine_seen.take();
    let (status, body) = chat(&on, "qa-r2-elsewhere").await;
    assert_eq!(status, 503, "{body}");
    assert!(turn_relayed(&core_seen.take()));
    assert!(completions(&engine_seen.take()).is_empty());

    std::env::remove_var("INFERENCE_API_KEY");
    std::env::remove_var("INFERENCE_BASE_URL");
}
