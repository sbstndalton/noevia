//! `GET /api/health` of a front that runs without Node (`NOEVIA_FRONT_ONLY=1`, sbstndalton/noevia#2988):
//! `ragAvailable` and `retrieval` come from the front's own checks, not from a `rag-status.json` that
//! only Node writes. Synthetic loopback stand-ins (an embedding sidecar, a provider); the legacy
//! upstream is dead. No model, no production service.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    dead_code
)]
use http_body_util::Full;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use noevia_server::{
    config::Config,
    serve::{serve, Limits},
    App,
};
use server_store::rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SCHEMA: &str = include_str!("../../../crates/server-store/tests/fixtures/node-schema.sql");
const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const COOKIE_B: &str = "cowork_session=session-b; cowork_csrf=csrf";
const START: &str = "0123456789abcdef0123456789abcdef";

/// The probes read the process environment: one test at a time.
static ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

type Reply = Arc<Mutex<Box<dyn Fn(&str) -> (u16, String) + Send>>>;

struct Stand {
    base: String,
    seen: Arc<Mutex<Vec<String>>>,
    reply: Reply,
}

impl Stand {
    fn count(&self, path: &str) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|p| *p == path)
            .count()
    }
    fn set(&self, f: impl Fn(&str) -> (u16, String) + Send + 'static) {
        *self.reply.lock().unwrap() = Box::new(f);
    }
}

async fn stand(f: impl Fn(&str) -> (u16, String) + Send + 'static) -> Stand {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let reply: Reply = Arc::new(Mutex::new(Box::new(f)));
    let (log, answer) = (Arc::clone(&seen), Arc::clone(&reply));
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let (log, answer) = (Arc::clone(&log), Arc::clone(&answer));
            tokio::spawn(async move {
                let service = service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
                    let (log, answer) = (Arc::clone(&log), Arc::clone(&answer));
                    async move {
                        let path = req.uri().path().to_owned();
                        log.lock().unwrap().push(path.clone());
                        let (status, body) = (answer.lock().unwrap())(&path);
                        Ok::<_, Infallible>(
                            hyper::Response::builder()
                                .status(status)
                                .header("content-type", "application/json")
                                .body(Full::new(bytes::Bytes::from(body)))
                                .unwrap(),
                        )
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    Stand { base, seen, reply }
}

/// An embedding sidecar and a model listing that both answer.
fn healthy(model: &'static str) -> impl Fn(&str) -> (u16, String) + Send + 'static {
    move |path| match path {
        "/v1/embeddings" => (
            200,
            r#"{"data":[{"index":0,"embedding":[0.5,0.25]}]}"#.into(),
        ),
        "/v1/models" => (200, format!(r#"{{"data":[{{"id":"{model}"}}]}}"#)),
        _ => (404, "{}".into()),
    }
}

fn seed(dir: &std::path::Path) {
    let db = Connection::open(server_store::db_path(dir)).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    let now = noevia_server::identity::now_ms();
    db.execute("INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) VALUES(?1,'bob','bob','Synthetic','member','x',?1,1,1)", [B]).unwrap();
    db.execute(
        "INSERT INTO sessions VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1')",
        (hex("session-b"), B, hex("csrf"), now, now + 86_400_000),
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("users").join(B)).unwrap();
}

async fn front(dir: &std::path::Path, alone: bool) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mut env = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".to_string()),
        ("UI_DATA_DIR", dir.display().to_string()),
        ("PUBLIC_ORIGIN", format!("http://{addr}")),
        ("NOEVIA_START_ID", START.to_string()),
    ]);
    if alone {
        env.insert("NOEVIA_FRONT_ONLY", "1".to_string());
    }
    let app = App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    tokio::spawn(serve(
        listener,
        app,
        Limits::default(),
        std::future::pending(),
    ));
    addr
}

async fn health(addr: std::net::SocketAddr) -> (bool, String) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(
        format!("GET /api/health HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nCookie: {COOKIE_B}\r\n\r\n")
            .as_bytes(),
    )
    .await
    .unwrap();
    let mut bytes = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut bytes)).await;
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    let body = text.split_once("\r\n\r\n").unwrap().1;
    let v: serde_json::Value = serde_json::from_str(body).unwrap();
    (
        v["ragAvailable"].as_bool().unwrap(),
        v["retrieval"].as_str().unwrap().to_owned(),
    )
}

fn env_set(provider: &str, sidecar: Option<&str>, ttl_ms: &str) {
    std::env::set_var("INFERENCE_BASE_URL", provider);
    std::env::remove_var("INFERENCE_API_KEY");
    std::env::remove_var("LEMONADE_BASE_URL");
    std::env::remove_var("LEMONADE_API_KEY");
    std::env::set_var("RETRIEVAL_PROBE_TTL_MS", ttl_ms);
    std::env::set_var("RETRIEVAL_PROBE_TIMEOUT_MS", "1500");
    std::env::remove_var("EMBEDDING_SERVICE_URL");
    std::env::remove_var("EMBEDDING_MODEL");
    std::env::remove_var("EMBED_MODEL");
    std::env::remove_var("EMBEDDING_PROFILE");
    match sidecar {
        Some(b) => std::env::set_var("EMBEDDING_BASE_URL", b),
        None => std::env::remove_var("EMBEDDING_BASE_URL"),
    }
}

fn data() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    dir
}

#[tokio::test]
async fn without_node_a_dedicated_embedder_that_answers_is_available_and_the_finding_is_cached() {
    let _env = ENV.lock().await;
    let dir = data();
    let provider = stand(|_| (200, r#"{"data":[]}"#.into())).await;
    let sidecar = stand(healthy("default")).await;
    env_set(&provider.base, Some(&sidecar.base), "60000");
    // A rag-status.json that Node left behind says unavailable; the front-only front ignores it.
    std::fs::write(
        dir.path().join("rag-status.json"),
        r#"{"version":1,"kind":"rag-status","writtenAt":1,"everyMs":10000,"ragAvailable":false,"retrieval":"unavailable"}"#,
    )
    .unwrap();
    let addr = front(dir.path(), true).await;
    assert_eq!(health(addr).await, (true, "available".to_owned()));
    // The next ask within the cache window sends no second probe, and a finding of one is shared.
    assert_eq!(health(addr).await, (true, "available".to_owned()));
    assert_eq!(sidecar.count("/v1/embeddings"), 1);
    // The probe text is fixed, never project or chat content (checked by what the stand got: a POST).
    assert_eq!(sidecar.count("/v1/models"), 0);
}

#[tokio::test]
async fn without_node_an_embedder_that_fails_is_degraded_and_recovers_after_the_window() {
    let _env = ENV.lock().await;
    let dir = data();
    let provider = stand(|_| (200, r#"{"data":[]}"#.into())).await;
    let sidecar = stand(|_| (500, "{}".into())).await;
    env_set(&provider.base, Some(&sidecar.base), "200");
    let addr = front(dir.path(), true).await;
    assert_eq!(health(addr).await, (true, "degraded".to_owned()));
    sidecar.set(healthy("default"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(health(addr).await, (true, "available".to_owned()));
    // A reply with no vector is not an answer.
    sidecar.set(|_| (200, r#"{"data":[]}"#.into()));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(health(addr).await, (true, "degraded".to_owned()));
}

#[tokio::test]
async fn without_node_the_shared_engine_must_list_the_model() {
    let _env = ENV.lock().await;
    let dir = data();
    // The provider is also the shared engine: the default model is "default".
    let provider = stand(healthy("default")).await;
    env_set(&provider.base, None, "200");
    let addr = front(dir.path(), true).await;
    assert_eq!(health(addr).await, (true, "available".to_owned()));
    provider.set(healthy("something-else"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(health(addr).await, (true, "degraded".to_owned()));
    // No embedding request was ever sent to the shared engine (a health poll must not load a model).
    assert_eq!(provider.count("/v1/embeddings"), 0);
}

#[tokio::test]
async fn without_node_a_stopped_embedding_service_is_off_and_nothing_is_probed() {
    let _env = ENV.lock().await;
    let dir = data();
    let provider = stand(|_| (200, r#"{"data":[]}"#.into())).await;
    let sidecar = stand(healthy("default")).await;
    env_set(&provider.base, Some(&sidecar.base), "200");
    std::env::set_var("EMBEDDING_SERVICE_URL", &sidecar.base);
    let now = noevia_server::identity::now_ms();
    std::fs::write(
        dir.path().join("embedding-worker-status.json"),
        format!(
            r#"{{"protocol":"rust-embedding-worker-v1","start":"{START}","at":{now},"service":{{"managed":true,"enabled":false}},"serviceAt":{}}}"#,
            now - 1000
        ),
    )
    .unwrap();
    let addr = front(dir.path(), true).await;
    assert_eq!(health(addr).await, (true, "off".to_owned()));
    assert_eq!(sidecar.count("/v1/embeddings"), 0);
    std::env::remove_var("EMBEDDING_SERVICE_URL");
}

#[tokio::test]
async fn an_unknown_profile_is_degraded_and_with_node_the_published_file_still_decides() {
    let _env = ENV.lock().await;
    let dir = data();
    let provider = stand(|_| (200, r#"{"data":[]}"#.into())).await;
    let sidecar = stand(healthy("default")).await;
    env_set(&provider.base, Some(&sidecar.base), "200");
    // Beside Node (no NOEVIA_FRONT_ONLY) nothing here runs: no file, so unavailable, as before.
    let beside = front(dir.path(), false).await;
    assert_eq!(health(beside).await, (false, "unavailable".to_owned()));
    assert_eq!(sidecar.count("/v1/embeddings"), 0);
    // A saved configuration with a profile no framing knows cannot embed correctly.
    std::fs::write(
        dir.path().join("embedding-config.json"),
        r#"{"version":1,"active":{"model":"m","profile":"no-such-profile","baseUrl":null}}"#,
    )
    .unwrap();
    let alone = front(dir.path(), true).await;
    assert_eq!(health(alone).await, (true, "degraded".to_owned()));
}
