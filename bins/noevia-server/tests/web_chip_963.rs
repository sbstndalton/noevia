//! noevia-rs#963 (privacy): with the composer's Web chip OFF, a chat turn the native preparation defers to core
//! sends nothing to the web. Live (PB45), an account with a routing mode had its turns deferred
//! (`chat_prepare: deferred reason=routing-modes`); core, which reads no chip, added the web search box for the
//! message and its tool gate prefetched `tavily_search`, which went out.
//!
//! The real front and its real internal store listener; a stand-in core that, given a turn, makes the call core
//! made live (the gate's `tavily_search` prefetch, through the front's `POST /v1/mcp/call`, as
//! `NOEVIA_RUST_MCP_CALLS=1` has it) and answers what it got; a synthetic web search MCP server that counts
//! every `tools/call`. Chip OFF: the call is refused and the server is never called. Chip ON: it runs, as before.
//! Synthetic data only; no model runs.
#![cfg(feature = "rust-storage-reads")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
mod mcp_support;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response};
use mcp_support::*;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// The live repro's message (PB45 r3).
const MESSAGE: &str = "QA pb45 r3 repro: search the web for the latest news about the Go programming language and name the source site.";
const ADMISSION: &str = "/internal/inference-admission/lease";
const ANSWER: &str = "qa web answer";
/// What the front answers a web call it refuses (web_chip_turns.rs `refused`).
const REFUSED: &str = "ERROR: tavily_search was not run: Web search is off for this message (the Web chip), so nothing was sent to the web.";

type UpBody = http_body_util::combinators::BoxBody<Bytes, std::io::Error>;

/// The front's turn marks are per account and process-wide: these tests share accounts, so they run one at a time.
static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The stand-in core: every turn it was sent, and what the front answered the web call it made for it.
struct Core {
    addr: SocketAddr,
    /// The front's internal store listener (set once the front is up).
    store: OnceLock<SocketAddr>,
    /// The account core makes the call for (core `authn.user.id`).
    user: &'static str,
    turns: Mutex<Vec<serde_json::Value>>,
    calls: Mutex<Vec<(u16, serde_json::Value)>>,
}

fn json(status: u16, body: String) -> Response<UpBody> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .header("x-noevia-api", "1")
        .body(Full::new(Bytes::from(body)).map_err(|e| match e {}).boxed())
        .unwrap()
}

async fn core_service(
    core: Arc<Core>,
    req: Request<Incoming>,
) -> Result<Response<UpBody>, std::io::Error> {
    let path = req.uri().path().to_owned();
    let method = req.method().to_string();
    let body = req.into_body().collect().await.unwrap().to_bytes();
    if let Some(rest) = path.strip_prefix(&format!("{ADMISSION}/")) {
        let ticket = rest.split('/').next().unwrap_or("").to_owned();
        return Ok(match method.as_str() {
            "PUT" if !path.ends_with("/renew") => {
                json(201, format!(r#"{{"lease":"{ticket}","ttlMs":60000}}"#))
            }
            "DELETE" => json(204, String::new()),
            _ => json(200, "{}".into()),
        });
    }
    if path != "/internal/chat/turn" {
        return Ok(json(404, r#"{"error":"Not found"}"#.into()));
    }
    core.turns
        .lock()
        .unwrap()
        .push(serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null));
    // Core's tool gate prefetch (`rule: search`) of the turn, through the front.
    let call = serde_json::json!({
        "server": "tavily",
        "name": "tavily_search",
        "arguments": { "query": "latest news Go programming language" },
        "user": core.user,
        "write": false,
    })
    .to_string();
    let store = *core.store.get().expect("the front is up");
    let (status, answer) = store_call(store, &call).await;
    core.calls.lock().unwrap().push((status, answer.clone()));
    Ok(json(
        200,
        serde_json::json!({ "toolResult": answer }).to_string(),
    ))
}

/// [`mcp_support::store`]'s `call`, from the stand-in core's own task.
async fn store_call(addr: SocketAddr, body: &str) -> (u16, serde_json::Value) {
    store(addr, "call", STORE_TOKEN, body).await
}

async fn core(user: &'static str) -> Arc<Core> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let core = Arc::new(Core {
        addr: listener.local_addr().unwrap(),
        store: OnceLock::new(),
        user,
        turns: Mutex::new(Vec::new()),
        calls: Mutex::new(Vec::new()),
    });
    let c = Arc::clone(&core);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let c = Arc::clone(&c);
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req| core_service(Arc::clone(&c), req));
                let _ = hyper::server::conn::http1::Builder::new()
                    .keep_alive(false)
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    core
}

/// The synthetic web search server: the MCP handshake, and every `tools/call` answered with [`ANSWER`].
fn web_search(up: &Upstream) {
    up.set(|r: &Seen| {
        let body: serde_json::Value = serde_json::from_str(&r.body).unwrap_or_default();
        if r.method == "POST" && body["method"] == "tools/call" {
            let id = body["id"].clone();
            return reply(
                "200 OK",
                &format!(r#"{{"jsonrpc":"2.0","id":{id},"result":{{"content":[{{"type":"text","text":"{ANSWER}"}}]}}}}"#),
            );
        }
        mcp_reply(r, None).unwrap_or_else(|| reply("404 Not Found", ""))
    });
}

fn tool_calls(up: &Upstream) -> usize {
    up.seen()
        .iter()
        .filter(|s| {
            serde_json::from_str::<serde_json::Value>(&s.body).unwrap_or_default()["method"]
                == "tools/call"
        })
        .count()
}

struct Setup {
    _dir: tempfile::TempDir,
    front: Front,
    core: Arc<Core>,
    up: Upstream,
    cookie: &'static str,
}

/// A front whose account `user` (signed in with `cookie`) has Automatic roles and the routing mode
/// `local`, its native executor and preparation on (as live), core's tool calls through the front.
async fn setup(user: &'static str, cookie: &'static str, executor: &str) -> Setup {
    // A Node start is registered with this process's admission authority before any lease is issued.
    engine_admission::authority::global()
        .node_session("web-chip-963-test", 1)
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path());
    let home = dir.path().join("users").join(user);
    std::fs::write(
        home.join("auto-roles.json"),
        r#"{"fast":"good","smart":"good"}"#,
    )
    .unwrap();
    std::fs::write(home.join("routing-mode.json"), r#"{"mode":"local"}"#).unwrap();
    let up = upstream().await;
    web_search(&up);
    let core = core(user).await;
    let env = [
        ("NOEVIA_LEGACY_UPSTREAM", format!("http://{}", core.addr)),
        ("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.to_owned()),
        (
            "NOEVIA_START_ID",
            "0123456789abcdef0123456789abcdef".to_owned(),
        ),
        ("NOEVIA_CHAT_EXECUTOR", executor.to_owned()),
        ("NOEVIA_RUST_CHAT_PREPARE", "1".to_owned()),
        ("NOEVIA_FEATURE_ROUTING_MODES", "1".to_owned()),
        ("MCP_SERVERS", format!("tavily|{}/mcp|none", up.base())),
        ("NOEVIA_RUST_MCP_CALLS", "1".to_owned()),
    ];
    let front = front_env(dir.path(), true, &env).await;
    core.store.set(front.store).unwrap();
    Setup {
        _dir: dir,
        front,
        core,
        up,
        cookie,
    }
}

/// One `POST /api/chat` from the signed-in browser; the status and the answer's text.
async fn chat(s: &Setup, body: &serde_json::Value) -> (u16, String) {
    let addr = s.front.addr;
    let body = body.to_string();
    let mut t = TcpStream::connect(addr).await.unwrap();
    t.write_all(format!("POST /api/chat HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nOrigin: http://{addr}\r\nX-CSRF-Token: csrf\r\nCookie: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", s.cookie, body.len()).as_bytes()).await.unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(60), t.read_to_end(&mut out)).await;
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text.get(9..12).and_then(|s| s.parse().ok()).unwrap_or(0);
    (status, text)
}

/// Posts `body`, which core must be sent; returns what core's web call was answered.
async fn deferred(s: &Setup, body: serde_json::Value) -> (u16, serde_json::Value) {
    s.core.turns.lock().unwrap().clear();
    s.core.calls.lock().unwrap().clear();
    let (status, text) = chat(s, &body).await;
    assert_eq!(status, 200, "{body} -> {text}");
    let turns = s.core.turns.lock().unwrap().clone();
    assert_eq!(turns.len(), 1, "the turn went to core: {body} -> {text}");
    assert_eq!(turns[0]["webChip"], body["webChip"], "relayed unchanged");
    let calls = s.core.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "{text}");
    calls[0].clone()
}

/// The live shape: a home chat (no project) of an account with routing mode `local`.
fn home_turn(chip: Option<bool>) -> serde_json::Value {
    let mut b = serde_json::json!({ "message": MESSAGE, "history": [] });
    if let Some(on) = chip {
        b["webChip"] = serde_json::Value::Bool(on);
    }
    b
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chip_off_routing_modes_turn_sends_nothing_to_the_web() {
    let _serial = SERIAL.lock().await;
    let s = setup(A, ADMIN, "native").await;
    let (status, answer) = deferred(&s, home_turn(Some(false))).await;
    assert_eq!(
        (status, answer),
        (
            200,
            j(&format!(
                r#"{{"text":{},"reduce":false}}"#,
                serde_json::json!(REFUSED)
            ))
        )
    );
    assert_eq!(
        tool_calls(&s.up),
        0,
        "no web search reached the web: {:?}",
        s.up.seen()
    );
    // The turn is over: the account's calls run again (another turn, a research run).
    let call = serde_json::json!({"server":"tavily","name":"tavily_search","arguments":{"query":"qa"},"user":A,"write":false}).to_string();
    let mut answer = serde_json::Value::Null;
    for _ in 0..40 {
        answer = store_call(s.front.store, &call).await.1;
        if answer["text"] == ANSWER {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(answer["text"], ANSWER);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chip_on_routing_modes_turn_still_searches_the_web() {
    let _serial = SERIAL.lock().await;
    let s = setup(B, MEMBER, "native").await;
    let (status, answer) = deferred(&s, home_turn(Some(true))).await;
    assert_eq!((status, answer["text"].as_str()), (200, Some(ANSWER)));
    assert_eq!(tool_calls(&s.up), 1);
}

/// Every other way a chip-OFF turn reaches core: each defer reason the native preparation answers before its
/// tools, and an account the native executor does not run. The front's mark is on the relay they all share.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chip_off_is_held_on_every_path_to_core() {
    let others: &[(&str, serde_json::Value)] = &[
        ("skills", serde_json::json!({ "skillId": "qa-skill" })),
        (
            "compact-shape",
            serde_json::json!({ "compactOnly": 1, "chatId": "qa-963" }),
        ),
        ("project-id", serde_json::json!({ "projectId": 7 })),
        // An older client: no `webChip`, and the web search box not picked (rs#943's chip_on default).
        ("missing-chip", serde_json::json!({ "turnToolboxes": [] })),
    ];
    let _serial = SERIAL.lock().await;
    let native = setup(A, ADMIN, "native").await;
    let not_executor = setup(B, MEMBER, "native:qa-someone-else").await;
    for (s, reason, extra) in others
        .iter()
        .map(|(r, e)| (&native, *r, e.clone()))
        .chain([(&not_executor, "not-executor-account", serde_json::json!({}))])
    {
        let mut on = home_turn(Some(true));
        let mut off = home_turn(Some(false));
        if reason == "missing-chip" {
            off = home_turn(None);
            on = home_turn(None);
            on["turnToolboxes"] = serde_json::json!(["web-search"]);
        }
        for (k, v) in extra.as_object().unwrap() {
            off[k] = v.clone();
            if reason != "missing-chip" {
                on[k] = v.clone();
            }
        }
        let before = tool_calls(&s.up);
        let (status, answer) = deferred(s, off).await;
        assert_eq!(
            (status, answer["text"].as_str()),
            (200, Some(REFUSED)),
            "{reason}"
        );
        assert_eq!(
            tool_calls(&s.up),
            before,
            "{reason}: nothing reached the web"
        );
        // The chip-OFF turn's mark goes with its answer (web_chip_turns.rs `hold`).
        tokio::time::sleep(Duration::from_millis(200)).await;
        let (status, answer) = deferred(s, on).await;
        assert_eq!(
            (status, answer["text"].as_str()),
            (200, Some(ANSWER)),
            "{reason}: chip ON"
        );
        assert_eq!(tool_calls(&s.up), before + 1, "{reason}");
    }
}
