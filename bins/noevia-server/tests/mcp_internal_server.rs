//! noevia#2987 (in-app tool server move, PR2): the front's own loopback MCP listener
//! (src/mcp_internal_server.rs) answers what core's server/mcp-internal.cjs answers.
//!
//! - The catalogue: tests/fixtures/mcp-internal-catalogue.v1.json (tools/gen-mcp-internal-catalogue.cjs over core)
//!   holds core's tools/list in its four constructions; the front's filter of its contract copy must equal each.
//! - The protocol (auth, methods, errors, replay, the per-tool owner split, the relay) against stub ports.
//! - Node oracle parity over all 16 tools: with NOEVIA_MCP_INTERNAL_ORACLE_CORE=<core checkout> the test starts
//!   core's REAL listener and relay route (tests/mcp-internal-oracle.cjs) and sends every scripted request to core's
//!   listener and to the front's listener (relaying to core's route); status and body must be byte-identical.
//!   Unset, that comparison is skipped (a named checkout that is missing fails).
#![cfg(feature = "rust-storage-reads")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]
use axum::body::Bytes;
use axum::http::Method;
use base64::Engine;
use js_json::JValue;
use noevia_server::mcp_internal_server::{
    catalogue, full_catalogue, router, HttpRelay, Ports, Relayed, ReplayGuard, Reply, Server,
    RELAY_PATH,
};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader};
use std::sync::{Arc, Mutex};

const FIXTURE: &str = include_str!("fixtures/mcp-internal-catalogue.v1.json");
const KEY: &[u8] = b"qa-mcp-internal-key-0123456789abcdef";

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut block = [0u8; 64];
    block[..key.len()].copy_from_slice(key);
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(data);
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().to_vec()
}

fn b64(b: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[derive(Clone, Default)]
struct Tok {
    uid: Option<&'static str>,
    pid: Option<&'static str>,
    w: bool,
    d: bool,
    t: Option<String>,
    ttl_ms: i64,
    v: i64,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

/// core `mintToken`.
fn mint(t: &Tok) -> String {
    let q = |v: Option<&str>| v.map_or("null".to_owned(), |s| format!("\"{s}\""));
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let ttl = if t.ttl_ms == 0 { 30_000 } else { t.ttl_ms };
    let v = if t.v == 0 { 1 } else { t.v };
    let payload = format!(
        r#"{{"v":{v},"uid":{},"pid":{},"cid":null,"jti":"qa-jti-{n}-{}","exp":{},"w":{},"d":{}{}}}"#,
        q(t.uid),
        q(t.pid),
        now_ms(),
        now_ms() + ttl,
        u8::from(t.w),
        u8::from(t.d),
        t.t.as_ref()
            .map_or(String::new(), |x| format!(r#","t":"{x}""#)),
    );
    let body = b64(payload.as_bytes());
    format!("{body}.{}", b64(&hmac(KEY, body.as_bytes())))
}

fn user(pid: Option<&'static str>) -> Tok {
    Tok {
        uid: Some("qa-u1"),
        pid,
        ..Tok::default()
    }
}

// ── Catalogue ────────────────────────────────────────────────────────────────────────────────────

#[test]
fn the_catalogue_is_cores_in_each_construction() {
    let fixture = js_json::parse(FIXTURE).unwrap();
    for (label, d, s) in [
        ("diaryWrite+storage", true, true),
        ("diaryWrite", true, false),
        ("storage", false, true),
        ("plain", false, false),
    ] {
        let want = js_json::stringify(fixture.get("lists").get(label)).unwrap();
        let got = js_json::stringify(&JValue::Arr(catalogue(d, s))).unwrap();
        assert_eq!(got, want, "{label}");
    }
    assert_eq!(full_catalogue().len(), 16);
}

/// Re-record the catalogue from a core checkout and compare (NOEVIA_MCP_INTERNAL_ORACLE_CORE).
#[test]
fn the_catalogue_rerecorded_from_core_is_the_contract() {
    let Some(core) = std::env::var_os("NOEVIA_MCP_INTERNAL_ORACLE_CORE") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let (src, fix) = (dir.path().join("src.json"), dir.path().join("fix.json"));
    let gen = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/gen-mcp-internal-catalogue.cjs"
    );
    let pin = js_json::parse(FIXTURE).unwrap();
    let out = std::process::Command::new("node")
        .arg(gen)
        .arg(&core)
        .arg(&src)
        .arg(&fix)
        .arg(pin.get("coreRef").as_str().unwrap())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let contract = include_str!("../src/mcp_internal_tools.v1.json");
    assert_eq!(std::fs::read_to_string(&src).unwrap(), contract);
    assert_eq!(std::fs::read_to_string(&fix).unwrap(), FIXTURE);
}

// ── Protocol against stub ports ──────────────────────────────────────────────────────────────────

#[derive(Default)]
struct Stub {
    diary_write: bool,
    storage: bool,
    inapp: Option<JValue>,
    relayed: Mutex<Vec<(String, Option<String>)>>,
    answer: Mutex<Option<(u16, Vec<u8>)>>,
    unknown: bool,
    http: Option<HttpRelay>,
}

impl Ports for Stub {
    async fn diary_write(&self) -> bool {
        self.diary_write
    }
    fn storage_tools(&self) -> bool {
        self.storage
    }
    async fn inapp_read(
        &self,
        uid: &str,
        pid: Option<&str>,
        name: &str,
        _a: &JValue,
    ) -> Option<JValue> {
        assert_eq!(uid, "qa-u1", "identity comes from the token");
        let _ = (pid, name);
        self.inapp.clone()
    }
    async fn relay(&self, raw: Bytes, authorization: Option<String>) -> Relayed {
        if let Some(h) = &self.http {
            return h.send(raw, authorization).await;
        }
        self.relayed
            .lock()
            .unwrap()
            .push((String::from_utf8_lossy(&raw).into_owned(), authorization));
        if self.unknown {
            return Relayed::Unknown;
        }
        match self.answer.lock().unwrap().clone() {
            Some((s, b)) => Relayed::Answer(s, b),
            None => Relayed::NotSent,
        }
    }
    fn now_ms(&self) -> i64 {
        now_ms()
    }
}

fn server(stub: Stub) -> Server<Stub> {
    Server {
        key: KEY.to_vec(),
        path: "/mcp".into(),
        ports: stub,
        guard: ReplayGuard::default(),
    }
}

async fn post(s: &Server<Stub>, body: &str, token: Option<&str>) -> Reply {
    let auth = token.map(|t| format!("Bearer {t}").into_bytes());
    s.handle(
        &Method::POST,
        "/mcp",
        auth.as_deref(),
        Ok(Bytes::from(body.to_owned())),
    )
    .await
}

fn call(name: &str, args: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{{"name":"{name}","arguments":{args}}}}}"#
    )
}

fn body(r: &Reply) -> JValue {
    js_json::parse(r.body.as_deref().unwrap()).unwrap()
}

#[tokio::test]
async fn auth_methods_and_errors_answer_as_core() {
    let s = server(Stub {
        diary_write: true,
        storage: true,
        ..Stub::default()
    });
    let disc = mint(&Tok {
        d: true,
        ..Tok::default()
    });
    let init = post(
        &s,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
        Some(&disc),
    )
    .await;
    assert_eq!(init.status, 200);
    assert_eq!(
        init.body.as_deref().unwrap(),
        r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"noevia-internal","version":"1"}}}"#
    );
    let note = post(
        &s,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        Some(&disc),
    )
    .await;
    assert_eq!((note.status, note.body), (202, None));
    let list = post(
        &s,
        r#"{"jsonrpc":"2.0","id":"l","method":"tools/list"}"#,
        Some(&disc),
    )
    .await;
    assert_eq!(body(&list).get("result").get("tools").as_arr_len(), 16);
    let other = post(
        &s,
        r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
        Some(&disc),
    )
    .await;
    assert_eq!(
        other.body.as_deref().unwrap(),
        r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32601,"message":"method not found: ping"}}"#
    );
    let none = post(&s, r#"{"jsonrpc":"2.0","id":2}"#, Some(&disc)).await;
    assert!(none
        .body
        .as_deref()
        .unwrap()
        .contains("method not found: undefined"));

    // Refused tokens: 401 with core's reason.
    let good = mint(&user(None));
    let (b, sig) = good.split_once('.').unwrap();
    let cases = [
        (String::new(), "malformed"),
        ("abc".to_owned(), "malformed"),
        (format!(".{sig}"), "malformed"),
        (format!("{b}.{sig}.x"), "malformed"),
        (format!("{b}.AAAA"), "bad signature"),
        (
            format!("{}.{sig}", b64(br#"{"v":1,"uid":"qa-u2"}"#)),
            "bad signature",
        ),
        (
            mint(&Tok {
                ttl_ms: -10,
                ..user(None)
            }),
            "expired",
        ),
        (mint(&Tok { v: 2, ..user(None) }), "version"),
        ("x".repeat(4097), "malformed"),
    ];
    for (tok, why) in cases {
        let r = post(&s, &call("diary_read_today", "{}"), Some(&tok)).await;
        assert_eq!(r.status, 401, "{why}");
        assert_eq!(
            r.body.as_deref().unwrap(),
            format!(
                r#"{{"jsonrpc":"2.0","id":7,"error":{{"code":-32001,"message":"unauthorized: {why}"}}}}"#
            )
        );
    }
    let no_bearer = post(&s, &call("diary_read_today", "{}"), None).await;
    assert_eq!(no_bearer.status, 401);

    // A discovery token never calls; a call needs a user; a write needs the approval bit.
    let r = post(&s, &call("diary_read_today", "{}"), Some(&disc)).await;
    assert_eq!(
        (r.status, body(&r).get("error").get("code").as_num()),
        (403, Some(-32002.0))
    );
    let r = post(
        &s,
        &call("diary_read_today", "{}"),
        Some(&mint(&Tok::default())),
    )
    .await;
    assert!(r
        .body
        .as_deref()
        .unwrap()
        .contains("no user is in scope for this call"));
    for w in [
        "diary_append",
        "project_create_file",
        "project_append_file",
        "project_replace_text",
        "storage_write_file",
        "storage_create_folder",
        "storage_delete_file",
    ] {
        let r = post(&s, &call(w, "{}"), Some(&mint(&user(Some("qa-p1"))))).await;
        assert_eq!(r.status, 403, "{w}");
        assert!(r
            .body
            .as_deref()
            .unwrap()
            .contains(&format!(r#"\"{w}\" changes data and was not approved"#)));
    }
    assert!(
        s.ports.relayed.lock().unwrap().is_empty(),
        "nothing refused reached core"
    );
    let r = post(&s, &call("nope", "{}"), Some(&mint(&user(None)))).await;
    assert_eq!(
        r.body.as_deref().unwrap(),
        r#"{"jsonrpc":"2.0","id":7,"result":{"content":[{"type":"text","text":"ERROR: unknown tool \"nope\""}],"isError":true}}"#
    );
    // Not listed in this construction: unknown.
    let plain = server(Stub::default());
    let r = post(
        &plain,
        &call("diary_append", "{}"),
        Some(&mint(&Tok {
            w: true,
            ..user(None)
        })),
    )
    .await;
    assert!(r.body.as_deref().unwrap().contains("unknown tool"));

    // Path, method, body.
    let r = s.handle(&Method::GET, "/mcp", None, Ok(Bytes::new())).await;
    assert_eq!(
        (r.status, r.body.as_deref()),
        (404, Some(r#"{"error":"not found"}"#))
    );
    let r = s
        .handle(&Method::POST, "/other", None, Ok(Bytes::new()))
        .await;
    assert_eq!(r.status, 404);
    let r = s
        .handle(
            &Method::POST,
            "/mcp?x=1",
            None,
            Ok(Bytes::from_static(b"{")),
        )
        .await;
    assert_eq!(
        r.body.as_deref().unwrap(),
        r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"parse error"}}"#
    );
    let r = s.handle(&Method::POST, "/mcp", None, Err(())).await;
    assert_eq!(
        (r.status, r.body.as_deref()),
        (
            400,
            Some(
                r#"{"jsonrpc":"2.0","id":null,"error":{"code":-32600,"message":"invalid request"}}"#
            )
        )
    );
}

trait ArrLen {
    fn as_arr_len(&self) -> usize;
}
impl ArrLen for JValue {
    fn as_arr_len(&self) -> usize {
        match self {
            JValue::Arr(a) => a.len(),
            _ => 0,
        }
    }
}

#[tokio::test]
async fn calls_go_to_their_owner_once_per_token() {
    let s = server(Stub {
        storage: true,
        inapp: Some(js_json::parse(r#"{"content":[{"type":"text","text":"front read"}]}"#).unwrap()),
        answer: Mutex::new(Some((200, br#"{"jsonrpc":"2.0","id":7,"result":{"content":[{"type":"text","text":"core ran it"}]}}"#.to_vec()))),
        ..Stub::default()
    });
    // The front answers its own project reads.
    let r = post(
        &s,
        &call(
            "project_read_file",
            r#"{"name":"qa-notes.md","userId":"qa-u2"}"#,
        ),
        Some(&mint(&user(Some("qa-p1")))),
    )
    .await;
    assert_eq!(
        r.body.as_deref().unwrap(),
        r#"{"jsonrpc":"2.0","id":7,"result":{"content":[{"type":"text","text":"front read"}]}}"#
    );
    assert!(s.ports.relayed.lock().unwrap().is_empty());
    // Everything else is relayed verbatim (raw body, the same bearer) and core's answer passes through.
    let tok = mint(&Tok {
        w: true,
        ..user(Some("qa-p1"))
    });
    let raw = call("project_create_file", r#"{"name":"qa-new.md","text":"x"}"#);
    let r = post(&s, &raw, Some(&tok)).await;
    assert_eq!(
        (r.status, r.body.as_deref()),
        (
            200,
            Some(
                r#"{"jsonrpc":"2.0","id":7,"result":{"content":[{"type":"text","text":"core ran it"}]}}"#
            )
        )
    );
    assert_eq!(
        s.ports.relayed.lock().unwrap().last().cloned(),
        Some((raw.clone(), Some(format!("Bearer {tok}"))))
    );
    // One call per jti, here as in core.
    let again = post(&s, &raw, Some(&tok)).await;
    assert_eq!(again.status, 401);
    assert!(again
        .body
        .as_deref()
        .unwrap()
        .contains("this authorization has already been used"));
    assert_eq!(s.ports.relayed.lock().unwrap().len(), 1);
    // A refused write is never relayed, so its jti stays unspent for nobody: a write token without w is refused first.
    for name in [
        "diary_read_today",
        "diary_read_month",
        "diary_list_months",
        "project_search",
        "project_list_files",
        "storage_read_file",
    ] {
        let before = s.ports.relayed.lock().unwrap().len();
        let stub_inapp = matches!(name, "project_list_files");
        post(&s, &call(name, "{}"), Some(&mint(&user(Some("qa-p1"))))).await;
        let after = s.ports.relayed.lock().unwrap().len();
        assert_eq!(after - before, usize::from(!stub_inapp), "{name}");
    }
}

#[tokio::test]
async fn core_down_answers_an_error_text_and_a_write_says_its_outcome_is_unknown() {
    let s = server(Stub::default());
    let r = post(
        &s,
        &call("diary_read_today", "{}"),
        Some(&mint(&user(None))),
    )
    .await;
    assert_eq!(r.status, 200);
    let b = body(&r);
    assert_eq!(b.get("result").get("isError").as_bool(), Some(true));
    assert!(b
        .get("result")
        .get("content")
        .to_owned_text()
        .contains("cannot run this one right now"));
    let s = server(Stub {
        unknown: true,
        ..Stub::default()
    });
    let r = post(
        &s,
        &call("project_create_file", r#"{"name":"a","text":"b"}"#),
        Some(&mint(&Tok {
            w: true,
            ..user(Some("qa-p1"))
        })),
    )
    .await;
    assert!(r.body.as_deref().unwrap().contains("Outcome unknown"));
    let r = post(
        &s,
        &call("project_search", r#"{"query":"a"}"#),
        Some(&mint(&user(Some("qa-p1")))),
    )
    .await;
    assert!(!r.body.as_deref().unwrap().contains("Outcome unknown"));
}

trait Text {
    fn to_owned_text(&self) -> String;
}
impl Text for JValue {
    fn to_owned_text(&self) -> String {
        js_json::stringify(self).unwrap_or_default()
    }
}

#[tokio::test]
async fn the_http_relay_sends_the_store_token_and_the_bearer_and_reads_a_404_as_not_sent() {
    use axum::routing::post as route_post;
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let s2 = Arc::clone(&seen);
    let app = axum::Router::new().route(
        RELAY_PATH,
        route_post(move |h: axum::http::HeaderMap, b: Bytes| {
            let s2 = Arc::clone(&s2);
            async move {
                let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).map(str::to_owned);
                s2.lock().unwrap().push((
                    get("x-noevia-store-token"),
                    get("authorization"),
                    String::from_utf8_lossy(&b).into_owned(),
                ));
                (axum::http::StatusCode::FORBIDDEN, "{\"core\":1}")
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(l, app).await });
    let base = format!("http://127.0.0.1:{port}");
    let relay = HttpRelay::new(&base, Some("qa-secret".into()));
    match relay
        .send(
            Bytes::from_static(b"{\"a\":1}"),
            Some("Bearer qa-tok".into()),
        )
        .await
    {
        Relayed::Answer(403, b) => assert_eq!(b, b"{\"core\":1}"),
        _ => panic!("core's status and body pass through"),
    }
    assert_eq!(
        seen.lock().unwrap()[0],
        (
            Some("qa-secret".into()),
            Some("Bearer qa-tok".into()),
            "{\"a\":1}".into()
        )
    );
    // No store token: nothing is sent.
    assert!(matches!(
        HttpRelay::new(&base, None).send(Bytes::new(), None).await,
        Relayed::NotSent
    ));
    assert_eq!(seen.lock().unwrap().len(), 1);
    // A core without the route (404) and a core that is down: not sent.
    let other = HttpRelay::new(&format!("{base}/x"), Some("qa-secret".into()));
    assert!(matches!(
        other.send(Bytes::new(), None).await,
        Relayed::NotSent
    ));
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead = format!("http://127.0.0.1:{}", closed.local_addr().unwrap().port());
    drop(closed);
    assert!(matches!(
        HttpRelay::new(&dead, Some("qa-secret".into()))
            .send(Bytes::new(), None)
            .await,
        Relayed::NotSent
    ));
}

/// What the stand-in core relay saw: the store token, the bearer, the body.
type Seen = (Option<String>, Option<String>, String);

// ── Node oracle parity over all 16 tools ─────────────────────────────────────────────────────────

struct Oracle {
    child: std::process::Child,
    listener: u16,
    relay: u16,
    edit_target: String,
}

impl Drop for Oracle {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn oracle(core: &std::ffi::OsStr) -> Oracle {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mcp-internal-oracle.cjs");
    let key_hex: String = KEY.iter().map(|b| format!("{b:02x}")).collect();
    let mut child = std::process::Command::new("node")
        .arg(script)
        .arg(core)
        .arg(key_hex)
        .arg("qa-store-secret")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("node");
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let v = js_json::parse(line.trim()).unwrap_or_else(|_| panic!("oracle said {line:?}"));
    Oracle {
        listener: v.get("listener").as_num().unwrap() as u16,
        relay: v.get("relay").as_num().unwrap() as u16,
        edit_target: v.get("editTarget").as_str().unwrap().to_owned(),
        child,
    }
}

async fn send(
    port: u16,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &str,
) -> (u16, String, String) {
    let c = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut r = c
        .request(
            method.parse().unwrap(),
            format!("http://127.0.0.1:{port}{path}"),
        )
        .body(body.to_owned());
    if let Some(t) = token {
        r = r.header("authorization", format!("Bearer {t}"));
    }
    let resp = r.send().await.unwrap();
    let status = resp.status().as_u16();
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    (status, ct, resp.text().await.unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_front_listener_answers_what_cores_listener_answers() {
    let Some(core) = std::env::var_os("NOEVIA_MCP_INTERNAL_ORACLE_CORE") else {
        eprintln!("skipped: NOEVIA_MCP_INTERNAL_ORACLE_CORE unset");
        return;
    };
    assert!(
        std::path::Path::new(&core)
            .join("server/mcp-internal.cjs")
            .is_file(),
        "the named core checkout is missing"
    );
    let o = oracle(&core);
    let front = Arc::new(Server {
        key: KEY.to_vec(),
        path: "/mcp".into(),
        ports: Stub {
            diary_write: true,
            storage: true,
            http: Some(HttpRelay::new(
                &format!("http://127.0.0.1:{}", o.relay),
                Some("qa-store-secret".into()),
            )),
            ..Stub::default()
        },
        guard: ReplayGuard::default(),
    });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fport = l.local_addr().unwrap().port();
    let (_stop, rx) = tokio::sync::watch::channel(false);
    tokio::spawn(noevia_server::serve::serve_router(
        l,
        router(front, None),
        noevia_server::serve::Limits::default(),
        async move {
            let mut rx = rx;
            let _ = rx.wait_for(|s| *s).await;
        },
    ));

    let p1 = Some("qa-p1");
    let w = |pid| Tok {
        w: true,
        ..user(pid)
    };
    let pinned = Tok {
        t: Some(o.edit_target.clone()),
        ..w(p1)
    };
    let disc = Tok {
        d: true,
        ..Tok::default()
    };
    let gone = Tok {
        uid: Some("qa-gone"),
        ..Tok::default()
    };
    let other = Tok {
        uid: Some("qa-u2"),
        ..Tok::default()
    };
    let mut script: Vec<(Tok, String)> = vec![
        (disc.clone(), r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#.into()),
        (disc.clone(), r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#.into()),
        (disc.clone(), r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#.into()),
        (disc.clone(), r#"{"jsonrpc":"2.0","id":3,"method":"resources/list"}"#.into()),
        (disc.clone(), "0".into()),
        (disc.clone(), "null".into()),
        (disc.clone(), "[]".into()),
        (disc.clone(), call("diary_read_today", "{}")),
        (Tok::default(), call("diary_read_today", "{}")),
        (Tok { ttl_ms: -1, ..user(None) }, call("diary_read_today", "{}")),
        (user(None), call("no_such_tool", "{}")),
        (user(None), r#"{"jsonrpc":"2.0","id":"s","method":"tools/call","params":{"name":5}}"#.into()),
        (user(None), r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"diary_read_month","arguments":["2026-01"]}}"#.into()),
        (gone.clone(), call("diary_read_today", "{}")),
        (other.clone(), call("diary_read_today", "{}")),
    ];
    // Every tool: a good call, its error paths, and (writes) the missing approval.
    let tools: Vec<(Tok, &str, &str)> = vec![
        (user(None), "diary_read_today", "{}"),
        (user(None), "diary_read_month", r#"{"month":"2026-01"}"#),
        (user(None), "diary_read_month", r#"{"month":"2025-11"}"#),
        (user(None), "diary_read_month", r#"{"month":"Jan"}"#),
        (user(None), "diary_list_months", "{}"),
        (
            w(None),
            "diary_append",
            r#"{"text":"QA note","title":"QA","timezone":"UTC"}"#,
        ),
        (w(None), "diary_append", r#"{"text":"QA queue note"}"#),
        (w(None), "diary_append", r#"{"text":"   "}"#),
        (user(None), "diary_append", r#"{"text":"QA note"}"#),
        (user(p1), "project_list_files", "{}"),
        (user(None), "project_list_files", "{}"),
        (
            user(p1),
            "project_read_file",
            r#"{"name":"qa-notes.md","offset":3}"#,
        ),
        (
            user(Some("qa-p9")),
            "project_read_file",
            r#"{"name":"qa-notes.md"}"#,
        ),
        (user(p1), "project_search", r#"{"query":"alpha"}"#),
        (user(p1), "project_search", r#"{"query":"none"}"#),
        (user(p1), "project_search", r#"{"query":"  "}"#),
        (
            w(p1),
            "project_create_file",
            r#"{"name":"qa-new.md","text":"QA text"}"#,
        ),
        (
            w(p1),
            "project_create_file",
            r#"{"name":"qa-notes.md","text":"QA text"}"#,
        ),
        (
            w(p1),
            "project_create_file",
            r#"{"name":"qa/dir.md","text":"QA text"}"#,
        ),
        (
            user(p1),
            "project_create_file",
            r#"{"name":"qa-new.md","text":"QA text"}"#,
        ),
        (
            pinned.clone(),
            "project_append_file",
            r#"{"name":"qa-notes.md","text":"more"}"#,
        ),
        (
            w(p1),
            "project_append_file",
            r#"{"name":"qa-notes.md","text":"more"}"#,
        ),
        (
            pinned.clone(),
            "project_append_file",
            r#"{"name":"qa-plan.txt","text":"more"}"#,
        ),
        (
            pinned.clone(),
            "project_replace_text",
            r#"{"name":"qa-notes.md","find":"alpha","replace":"A","expectedCount":2}"#,
        ),
        (
            pinned.clone(),
            "project_replace_text",
            r#"{"name":"qa-notes.md","find":"alpha","replace":"A"}"#,
        ),
        (
            pinned.clone(),
            "project_replace_text",
            r#"{"name":"qa-notes.md","find":"zeta","replace":"A"}"#,
        ),
        (
            user(p1),
            "project_replace_text",
            r#"{"name":"qa-notes.md","find":"a","replace":"b"}"#,
        ),
        (user(None), "storage_list_folder", r#"{"path":""}"#),
        (user(None), "storage_read_file", r#"{"path":"Notes/qa.md"}"#),
        (user(None), "storage_find_files", r#"{"name":"qa"}"#),
        (
            w(None),
            "storage_write_file",
            r#"{"path":"Notes/qa.md","content":"x","mode":"create"}"#,
        ),
        (w(None), "storage_create_folder", r#"{"path":"Notes/qa"}"#),
        (w(None), "storage_delete_file", r#"{"path":"Notes/qa.md"}"#),
        (
            user(None),
            "storage_delete_file",
            r#"{"path":"Notes/qa.md"}"#,
        ),
    ];
    let mut names = std::collections::BTreeSet::new();
    for (tok, name, args) in tools {
        names.insert(name);
        script.push((tok, call(name, args)));
    }
    assert_eq!(names.len(), 16, "every tool is called");

    let mut compared = 0;
    for (tok, body) in &script {
        let token = mint(tok);
        let core_answer = send(o.listener, "POST", "/mcp", Some(&token), body).await;
        let front_answer = send(fport, "POST", "/mcp", Some(&token), body).await;
        assert_eq!(front_answer, core_answer, "request {body}");
        // The same token again: both refuse a second call.
        if body.contains("tools/call") {
            let c2 = send(o.listener, "POST", "/mcp", Some(&token), body).await;
            let f2 = send(fport, "POST", "/mcp", Some(&token), body).await;
            assert_eq!(f2, c2, "replay {body}");
        }
        compared += 1;
    }
    for (method, path, body) in [
        ("GET", "/mcp", ""),
        ("POST", "/elsewhere", "{}"),
        ("POST", "/mcp?q=1", "{nope"),
        ("PUT", "/mcp", "{}"),
    ] {
        let c = send(o.listener, method, path, None, body).await;
        let f = send(fport, method, path, None, body).await;
        assert_eq!(f, c, "{method} {path}");
        compared += 1;
    }
    let none = send(
        o.listener,
        "POST",
        "/mcp",
        None,
        &call("diary_read_today", "{}"),
    )
    .await;
    assert_eq!(
        send(fport, "POST", "/mcp", None, &call("diary_read_today", "{}")).await,
        none
    );
    eprintln!("mcp-internal oracle parity: {compared} requests identical");
}
