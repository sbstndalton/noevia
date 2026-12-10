//! The inbound OpenAI-compatible gateway through the real HTTP front (step B: key, errors, rate, /v1/models).
//! Synthetic data only.
#![allow(
    dead_code,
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
use std::{collections::HashMap, net::SocketAddr, path::Path, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};

const ADMIN: &str = "cccccccc-3333-4ccc-8ccc-cccccccccccc";
const MEMBER: &str = "aaaaaaaa-1111-4aaa-8aaa-aaaaaaaaaaaa";
const COOKIE_ADMIN: &str = "cowork_session=qa-token-admin; cowork_csrf=csrf";
const COOKIE_MEMBER: &str = "cowork_session=qa-token-member; cowork_csrf=csrf";
const DEVICE: &str = "nva_qa-device-token-0001";
const FORBIDDEN: &str = r#"{"error":"forbidden"}"#;
const DAY: i64 = 86_400_000;

fn hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn now() -> i64 {
    noevia_server::identity::now_ms()
}

struct Reply {
    status: u16,
    body: String,
    head: String,
}

impl Reply {
    /// A response header's value (name compared without case).
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case(name)
                .then(|| v.trim().to_owned())
        })
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

/// One raw HTTP/1.1 request: `target` goes on the wire exactly as given.
async fn send(
    addr: SocketAddr,
    method: &str,
    target: &str,
    headers: &[String],
    body: &str,
) -> Reply {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let mut head = format!("{method} {target} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    for h in headers {
        head.push_str(h);
        head.push_str("\r\n");
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));
    s.write_all(head.as_bytes()).await.unwrap();
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), s.read_to_end(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (h, b) = text.split_once("\r\n\r\n").unwrap();
    Reply {
        status: h.split_whitespace().nth(1).unwrap().parse().unwrap(),
        body: b.to_string(),
        head: h.to_string(),
    }
}

fn bearer(token: &str) -> Vec<String> {
    vec![
        format!("Authorization: Bearer {token}"),
        "Content-Type: application/json".into(),
    ]
}

fn cookie(addr: SocketAddr, cookie: &str) -> Vec<String> {
    vec![
        format!("Cookie: {cookie}"),
        "X-CSRF-Token: csrf".into(),
        format!("Origin: http://{addr}"),
        "Content-Type: application/json".into(),
    ]
}

fn seed(dir: &Path) -> Connection {
    let db = Connection::open(dir.join("cowork.db")).unwrap();
    db.execute_batch(include_str!(
        "../../../crates/server-store/tests/fixtures/node-schema.sql"
    ))
    .unwrap();
    let n = now();
    for (user, token, role) in [
        (MEMBER, "qa-token-member", "member"),
        (ADMIN, "qa-token-admin", "admin"),
    ] {
        db.execute("INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) VALUES(?1,?1,?1,'Synthetic QA',?2,'x',?1,1,1)", [user, role]).unwrap();
        db.execute(
            "INSERT INTO sessions VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1')",
            (hex(token), user, hex("csrf"), n, n + DAY),
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO device_grants VALUES('qa-device-grant',?1,'Mac',?2,?2,?3,'ip','ua')",
        (ADMIN, n, n + DAY),
    )
    .unwrap();
    db.execute(
        "INSERT INTO device_tokens VALUES(?1,'qa-device-grant','access',?2,?3,NULL,NULL)",
        (hex(DEVICE), n, n + DAY),
    )
    .unwrap();
    db
}

async fn start(dir: &Path, switch_on: bool) -> (SocketAddr, oneshot::Sender<()>) {
    start_with(dir, switch_on, &[]).await
}

async fn start_with(
    dir: &Path,
    switch_on: bool,
    more: &[(&str, &str)],
) -> (SocketAddr, oneshot::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mut env: HashMap<&str, String> = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".into()),
        ("UI_DATA_DIR", dir.display().to_string()),
        ("TRUST_PROXY", "true".into()),
        ("PUBLIC_ORIGIN", format!("http://{addr}")),
        ("MODEL_MANAGER_BASE_URL", "http://127.0.0.1:9".into()),
    ]);
    if switch_on {
        env.insert("NOEVIA_FEATURE_NATIVE_CLIENT_AUTH", "1".into());
    }
    for (k, v) in more {
        env.insert(k, (*v).to_string());
    }
    let app = App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    let (stop, rx) = oneshot::channel();
    tokio::spawn(serve(listener, app, Limits::default(), async {
        let _ = rx.await;
    }));
    (addr, stop)
}

/// The administrator issues a token; returns the 201's JSON.
async fn issue(addr: SocketAddr, label: &str, scopes: &[&str]) -> Value {
    let r = send(
        addr,
        "POST",
        "/api/admin/service-tokens",
        &cookie(addr, COOKIE_ADMIN),
        &json!({"label": label, "scopes": scopes}).to_string(),
    )
    .await;
    assert_eq!(r.status, 201, "{}", r.body);
    r.json()
}

fn token_of(v: &Value) -> String {
    v["token"].as_str().unwrap().to_string()
}

async fn status(addr: SocketAddr, method: &str, target: &str, token: &str, body: &str) -> Reply {
    send(addr, method, target, &bearer(token), body).await
}

fn is_forbidden(r: &Reply) -> bool {
    r.status == 403 && r.body == FORBIDDEN
}

/// The request got past the scope check to a handler or to Node (dead here, so a 502).
fn passed(r: &Reply) -> bool {
    r.status != 401 && !is_forbidden(r)
}

fn write_roles(dir: &Path, roles: &Value) {
    let user = dir.join("users").join(ADMIN);
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(user.join("auto-roles.json"), roles.to_string()).unwrap();
}

fn is_openai_error(r: &Reply, status: u16, code: &str) -> bool {
    let v = r.json();
    r.status == status
        && v["error"]["code"] == code
        && v["error"]["message"].is_string()
        && v["error"]["type"].is_string()
}

#[tokio::test]
async fn off_by_default_the_v1_paths_are_not_the_gateways() {
    let dir = tempfile::tempdir().unwrap();
    let _db = seed(dir.path());
    let (addr, _stop) = start(dir.path(), true).await;
    let token = token_of(&issue(addr, "gw", &["inference"]).await);
    let r = status(addr, "GET", "/v1/models", &token, "").await;
    assert!(r.json()["object"] != "list", "{} {}", r.status, r.body);
    assert_ne!(r.status, 200);
}

#[tokio::test]
async fn the_key_decides_before_anything_else() {
    let dir = tempfile::tempdir().unwrap();
    let _db = seed(dir.path());
    let (addr, _stop) = start_with(dir.path(), true, &[("NOEVIA_GATEWAY", "1")]).await;
    let chat_only = token_of(&issue(addr, "chat", &["chat"]).await);
    let inference = token_of(&issue(addr, "gw", &["inference"]).await);
    // No key, a bad key, a session cookie: 401 in the OpenAI shape.
    let none = send(addr, "GET", "/v1/models", &[], "").await;
    assert!(
        is_openai_error(&none, 401, "invalid_api_key"),
        "{}",
        none.body
    );
    let bad = status(addr, "GET", "/v1/models", "nvs_not-a-token", "").await;
    assert!(
        is_openai_error(&bad, 401, "invalid_api_key"),
        "{}",
        bad.body
    );
    let cookie_only = send(addr, "GET", "/v1/models", &cookie(addr, COOKIE_ADMIN), "").await;
    assert!(is_openai_error(&cookie_only, 401, "invalid_api_key"));
    // A token without the scope: 403, whatever the path (even one that does not exist).
    for path in ["/v1/models", "/v1/chat/completions", "/v1/nothing"] {
        let r = status(addr, "GET", path, &chat_only, "").await;
        assert!(
            is_openai_error(&r, 403, "permission_denied"),
            "{path}: {}",
            r.body
        );
    }
    // And the inference token reaches nothing outside /v1: the generic 403.
    for (method, path) in [
        ("POST", "/api/chat"),
        ("GET", "/api/brain/pages/x"),
        ("GET", "/api/auth/session"),
    ] {
        let r = status(addr, method, path, &inference, "").await;
        assert!(is_forbidden(&r), "{method} {path}: {} {}", r.status, r.body);
    }
}

#[tokio::test]
async fn models_lists_auto_and_the_configured_roles_and_no_model_name() {
    let dir = tempfile::tempdir().unwrap();
    let _db = seed(dir.path());
    write_roles(
        dir.path(),
        &json!({"fast": "qa-secret-fast.gguf", "vision": "qa-secret-vision", "smart": ""}),
    );
    let (addr, _stop) = start_with(dir.path(), true, &[("NOEVIA_GATEWAY", "1")]).await;
    let token = token_of(&issue(addr, "gw", &["inference"]).await);
    let r = status(addr, "GET", "/v1/models", &token, "").await;
    assert_eq!(r.status, 200, "{}", r.body);
    let ids: Vec<String> = r.json()["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, ["auto", "fast", "vision"]);
    assert!(
        !r.body.contains("qa-secret") && !r.body.contains(".gguf"),
        "{}",
        r.body
    );
    // One model by id; an unknown one is a model_not_found 404.
    let one = status(addr, "GET", "/v1/models/fast", &token, "").await;
    assert_eq!(one.status, 200);
    assert_eq!(one.json()["id"], "fast");
    let missing = status(addr, "GET", "/v1/models/smart", &token, "").await;
    assert!(
        is_openai_error(&missing, 404, "model_not_found"),
        "{}",
        missing.body
    );
}

#[tokio::test]
async fn unknown_paths_wrong_methods_and_unbuilt_endpoints_answer_in_the_openai_shape() {
    let dir = tempfile::tempdir().unwrap();
    let _db = seed(dir.path());
    let (addr, _stop) = start_with(dir.path(), true, &[("NOEVIA_GATEWAY", "1")]).await;
    let token = token_of(&issue(addr, "gw", &["inference"]).await);
    let r = status(addr, "GET", "/v1/files", &token, "").await;
    assert!(is_openai_error(&r, 404, "not_found"), "{}", r.body);
    let r = status(addr, "POST", "/v1/models", &token, "{}").await;
    assert!(is_openai_error(&r, 405, "method_not_allowed"), "{}", r.body);
    let r = status(addr, "GET", "/v1/chat/completions", &token, "").await;
    assert!(is_openai_error(&r, 405, "method_not_allowed"), "{}", r.body);
    let r = status(addr, "POST", "/v1/embeddings", &token, "{}").await;
    assert!(is_openai_error(&r, 501, "not_implemented"), "{}", r.body);
}

#[tokio::test]
async fn a_token_over_its_rate_gets_a_429_and_another_token_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let _db = seed(dir.path());
    let (addr, _stop) = start_with(
        dir.path(),
        true,
        &[("NOEVIA_GATEWAY", "1"), ("NOEVIA_GATEWAY_RPM", "2")],
    )
    .await;
    let a = token_of(&issue(addr, "a", &["inference"]).await);
    let b = token_of(&issue(addr, "b", &["inference"]).await);
    for _ in 0..2 {
        assert_eq!(status(addr, "GET", "/v1/models", &a, "").await.status, 200);
    }
    let r = status(addr, "GET", "/v1/models", &a, "").await;
    assert!(
        is_openai_error(&r, 429, "rate_limit_exceeded"),
        "{}",
        r.body
    );
    assert_eq!(status(addr, "GET", "/v1/models", &b, "").await.status, 200);
}

#[tokio::test]
async fn a_bad_switch_value_refuses_startup() {
    let dir = tempfile::tempdir().unwrap();
    let env: HashMap<&str, String> = HashMap::from([
        ("UI_DATA_DIR", dir.path().display().to_string()),
        ("NOEVIA_GATEWAY", "true".into()),
    ]);
    assert!(Config::from_lookup(|k| env.get(k).cloned()).is_err());
}

#[tokio::test]
async fn the_code_network_guard_comes_before_the_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let _db = seed(dir.path());
    // A front that is not guarded issues the token; a second one on the same data, whose own address is the
    // guarded one, must refuse even a good key.
    let (open, _s1) = start_with(dir.path(), true, &[("NOEVIA_GATEWAY", "1")]).await;
    let token = token_of(&issue(open, "gw", &["inference"]).await);
    assert_eq!(
        status(open, "GET", "/v1/models", &token, "").await.status,
        200
    );
    let (guarded, _s2) = start_with(
        dir.path(),
        true,
        &[
            ("NOEVIA_GATEWAY", "1"),
            ("COWORK_CODE_NET_ADDR", "127.0.0.1"),
        ],
    )
    .await;
    for path in ["/v1/models", "/v1/chat/completions", "/v1/nothing"] {
        let r = status(guarded, "GET", path, &token, "").await;
        assert_eq!(r.status, 403, "{path}: {}", r.body);
        assert!(!r.body.contains("\"object\""), "{}", r.body);
    }
}

#[test]
fn the_rate_is_read_only_when_the_gateway_is_on() {
    let env = |gateway: &str, rpm: &str| -> HashMap<&'static str, String> {
        HashMap::from([
            ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".to_string()),
            ("UI_DATA_DIR", "/data".to_string()),
            ("NOEVIA_GATEWAY", gateway.to_string()),
            ("NOEVIA_GATEWAY_RPM", rpm.to_string()),
        ])
    };
    // Off: a bad rate does not stop the front.
    for rpm in ["0", "abc", "-5"] {
        let e = env("0", rpm);
        let c = Config::from_lookup(|k| e.get(k).cloned()).unwrap();
        assert!(!c.gateway);
    }
    // On: it does.
    for rpm in ["0", "abc", "100001"] {
        let e = env("1", rpm);
        let err = Config::from_lookup(|k| e.get(k).cloned()).unwrap_err();
        assert!(err.contains("NOEVIA_GATEWAY_RPM"), "{err}");
    }
    let e = env("1", "30");
    assert_eq!(
        Config::from_lookup(|k| e.get(k).cloned())
            .unwrap()
            .gateway_rpm,
        30
    );
}

// ---- step C: POST /v1/chat/completions through the gate, on the agent lane ----

#[derive(Default)]
struct Seen {
    /// (lowercased headers text, body) per request the stub engine got.
    reqs: Vec<(String, String)>,
}

/// A stub engine: records each request, then answers as `mode` says. `mode`: "json", "sse", "busy", "slow".
/// `delay_ms` is waited before the first byte (a swap or a queue).
async fn stub_engine(
    mode: &'static str,
    delay_ms: u64,
) -> (SocketAddr, std::sync::Arc<std::sync::Mutex<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Seen::default()));
    let log = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let log = log.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let (head, body) = loop {
                    let n = s.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    if let Some((h, b)) = text.split_once("\r\n\r\n") {
                        let want = h
                            .lines()
                            .find_map(|l| {
                                l.to_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if b.len() >= want {
                            break (h.to_lowercase(), b.to_owned());
                        }
                    }
                };
                log.lock().unwrap().reqs.push((head, body));
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                let reply = match mode {
                    "busy" => "HTTP/1.1 503 Service Unavailable\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nqa-engine-secret-detail".to_owned(),
                    "sse" => {
                        let c1 = json!({"model":"qa-smart-real","choices":[{"delta":{"reasoning_content":"hmm","content":"Hel"}}]});
                        let c2 = json!({"model":"qa-smart-real","choices":[{"delta":{"content":"lo"}}],"usage":{"prompt_tokens":4,"completion_tokens":2},"timings":{"cache_n":3}});
                        format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {c1}\n\ndata: {c2}\n\ndata: [DONE]\n\n")
                    }
                    _ => {
                        let v = json!({"id":"x","model":"qa-smart-real","timings":{"cache_n":1},
                            "choices":[{"message":{"role":"assistant","content":"Hello","reasoning_content":"hmm"}}],
                            "usage":{"prompt_tokens":4,"completion_tokens":2}});
                        let b = v.to_string();
                        format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len())
                    }
                };
                let _ = s.write_all(reply.as_bytes()).await;
                let _ = s.shutdown().await;
            });
        }
    });
    (addr, seen)
}

fn chat_env(engine: SocketAddr) -> Vec<(&'static str, String)> {
    vec![
        ("NOEVIA_GATEWAY", "1".into()),
        ("MODEL_MANAGER_KIND", "llamacpp".into()),
        ("MODEL_MANAGER_BASE_URL", format!("http://{engine}")),
        ("MODEL_MANAGER_API_KEY", "qa-engine-key".into()),
        ("INFERENCE_GATE_USER_TOKEN", "qa-user-lane-secret".into()),
        ("INFERENCE_GATE_AGENT_TOKEN", "qa-agent-lane-secret".into()),
    ]
}

async fn chat_app(
    dir: &Path,
    engine: SocketAddr,
    extra: &[(&str, &str)],
) -> (SocketAddr, oneshot::Sender<()>, String) {
    write_roles(
        dir,
        &json!({"smart": "qa-smart-real", "fast": "qa-fast-real"}),
    );
    let owned = chat_env(engine);
    let mut more: Vec<(&str, &str)> = owned.iter().map(|(k, v)| (*k, v.as_str())).collect();
    more.extend_from_slice(extra);
    let (addr, stop) = start_with(dir, true, &more).await;
    let token = token_of(&issue(addr, "gw", &["inference"]).await);
    (addr, stop, token)
}

fn ask(model: &str, stream: bool) -> String {
    json!({"model": model, "stream": stream, "user": "someone", "n": 1,
        "messages": [{"role":"user","content":"hi"}],
        "tools": [{"type":"function","function":{"name":"qa_tool"}}]})
    .to_string()
}

#[tokio::test]
async fn chat_goes_on_the_agent_lane_and_the_answer_shows_only_the_callers_model() {
    let dir = tempfile::tempdir().unwrap();
    let _db = seed(dir.path());
    let (engine, seen) = stub_engine("json", 0).await;
    let (addr, _stop, token) = chat_app(dir.path(), engine, &[]).await;
    let r = status(
        addr,
        "POST",
        "/v1/chat/completions",
        &token,
        &ask("auto", false),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let v = r.json();
    assert_eq!(v["model"], "auto");
    assert_eq!(v["choices"][0]["message"]["content"], "Hello");
    assert!(
        !r.body.contains("qa-smart-real")
            && !r.body.contains("reasoning")
            && !r.body.contains("timings"),
        "{}",
        r.body
    );
    let reqs = seen.lock().unwrap().reqs.clone();
    assert_eq!(reqs.len(), 1);
    let (head, body) = &reqs[0];
    assert!(head.contains("x-noevia-class: agent"), "{head}");
    assert!(
        head.contains("x-noevia-class-token: qa-agent-lane-secret"),
        "{head}"
    );
    assert!(
        !head.contains("qa-user-lane-secret") && !head.contains("x-noevia-class: user"),
        "{head}"
    );
    assert!(head.contains("x-noevia-ticket: q"), "{head}");
    assert!(
        head.contains("authorization: bearer qa-engine-key"),
        "{head}"
    );
    // The caller's own key never goes upstream.
    assert!(!head.contains(&token.to_lowercase()), "{head}");
    let sent: Value = serde_json::from_str(body).unwrap();
    assert_eq!(sent["model"], "qa-smart-real");
    assert!(sent["tools"][0]["function"]["name"] == "qa_tool");
    assert!(sent.get("user").is_none() && sent.get("n").is_none());
    // A role is its own id.
    let r = status(
        addr,
        "POST",
        "/v1/chat/completions",
        &token,
        &ask("fast", false),
    )
    .await;
    assert_eq!(r.json()["model"], "fast");
    let reqs = seen.lock().unwrap().reqs.clone();
    assert_eq!(
        serde_json::from_str::<Value>(&reqs[1].1).unwrap()["model"],
        "qa-fast-real"
    );
}

#[tokio::test]
async fn chat_refuses_bad_requests_before_the_engine() {
    let dir = tempfile::tempdir().unwrap();
    let _db = seed(dir.path());
    let (engine, seen) = stub_engine("json", 0).await;
    let (addr, _stop, token) = chat_app(dir.path(), engine, &[]).await;
    let m = json!([{"role":"user","content":"x"}]);
    let go = |b: Value| {
        let t = token.clone();
        async move { status(addr, "POST", "/v1/chat/completions", &t, &b.to_string()).await }
    };
    assert!(is_openai_error(
        &go(json!({"messages": m})).await,
        400,
        "missing_model"
    ));
    assert!(is_openai_error(
        &go(json!({"model":"auto","messages":[]})).await,
        400,
        "invalid_messages"
    ));
    assert!(is_openai_error(
        &go(json!({"model":"qa-smart-real","messages": m})).await,
        404,
        "model_not_found"
    ));
    assert!(is_openai_error(
        &go(json!({"model":"code","messages": m})).await,
        404,
        "model_not_found"
    ));
    let r = status(addr, "POST", "/v1/chat/completions", &token, "not json").await;
    assert!(is_openai_error(&r, 400, "invalid_json"), "{}", r.body);
    // No key: refused before the body is read.
    let r = send(
        addr,
        "POST",
        "/v1/chat/completions",
        &["Content-Type: application/json".to_string()],
        &m.to_string(),
    )
    .await;
    assert_eq!(r.status, 401);
    assert!(seen.lock().unwrap().reqs.is_empty());
}

#[tokio::test]
async fn a_stream_keeps_alive_while_it_waits_and_never_names_the_real_model() {
    let dir = tempfile::tempdir().unwrap();
    let _db = seed(dir.path());
    let (engine, _seen) = stub_engine("sse", 2500).await;
    let (addr, _stop, token) = chat_app(
        dir.path(),
        engine,
        &[("NOEVIA_GATEWAY_KEEPALIVE_MS", "1000")],
    )
    .await;
    let r = status(
        addr,
        "POST",
        "/v1/chat/completions",
        &token,
        &ask("smart", true),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("text/event-stream")
    );
    assert!(r.body.contains(": keep-alive"), "{}", r.body);
    assert!(r.body.contains(r#""model":"smart""#), "{}", r.body);
    // The body is chunked on the wire: the last event is in it, ahead of the terminating chunk.
    assert!(r.body.contains("data: [DONE]"), "{}", r.body);
    assert!(
        !r.body.contains("qa-smart-real")
            && !r.body.contains("reasoning")
            && !r.body.contains("timings"),
        "{}",
        r.body
    );
    assert!(
        r.body.contains("\"content\":\"Hel\"") && r.body.contains("\"content\":\"lo\""),
        "{}",
        r.body
    );
}

#[tokio::test]
async fn waiting_past_the_limit_is_a_503_with_retry_after() {
    let dir = tempfile::tempdir().unwrap();
    let _db = seed(dir.path());
    let (engine, _seen) = stub_engine("json", 6000).await;
    let (addr, _stop, token) =
        chat_app(dir.path(), engine, &[("NOEVIA_GATEWAY_MAX_WAIT_S", "1")]).await;
    let r = status(
        addr,
        "POST",
        "/v1/chat/completions",
        &token,
        &ask("auto", false),
    )
    .await;
    assert!(
        is_openai_error(&r, 503, "model_busy"),
        "{} {}",
        r.status,
        r.body
    );
    assert!(r.header("retry-after").is_some());
    // A stream tells it in an event (its 200 has already gone out).
    let r = status(
        addr,
        "POST",
        "/v1/chat/completions",
        &token,
        &ask("auto", true),
    )
    .await;
    assert!(
        r.body.contains("model_busy") && r.body.contains("[DONE]"),
        "{}",
        r.body
    );
}

#[tokio::test]
async fn an_engine_that_refuses_is_a_busy_503_without_its_words() {
    let dir = tempfile::tempdir().unwrap();
    let _db = seed(dir.path());
    let (engine, _seen) = stub_engine("busy", 0).await;
    let (addr, _stop, token) = chat_app(dir.path(), engine, &[]).await;
    let r = status(
        addr,
        "POST",
        "/v1/chat/completions",
        &token,
        &ask("auto", false),
    )
    .await;
    assert!(
        is_openai_error(&r, 503, "model_busy"),
        "{} {}",
        r.status,
        r.body
    );
    assert!(r.header("retry-after").is_some());
    assert!(!r.body.contains("qa-engine-secret"), "{}", r.body);
}

#[tokio::test]
async fn an_account_has_its_own_rate_and_a_cap_on_running_requests() {
    let dir = tempfile::tempdir().unwrap();
    let _db = seed(dir.path());
    let (engine, _seen) = stub_engine("json", 1500).await;
    let (addr, _stop, token) = chat_app(
        dir.path(),
        engine,
        &[
            ("NOEVIA_GATEWAY_STREAMS", "1"),
            ("NOEVIA_GATEWAY_ACCOUNT_RPM", "3"),
        ],
    )
    .await;
    // A second token of the same account shares the cap: one runs, the next is refused at once.
    let token2 = token_of(&issue(addr, "gw2", &["inference"]).await);
    let first = {
        let t = token.clone();
        tokio::spawn(async move {
            status(
                addr,
                "POST",
                "/v1/chat/completions",
                &t,
                &ask("auto", false),
            )
            .await
        })
    };
    tokio::time::sleep(Duration::from_millis(400)).await;
    let r = status(
        addr,
        "POST",
        "/v1/chat/completions",
        &token2,
        &ask("auto", false),
    )
    .await;
    assert!(
        is_openai_error(&r, 429, "rate_limit_exceeded"),
        "{} {}",
        r.status,
        r.body
    );
    assert_eq!(first.await.unwrap().status, 200);
    // The slot is free again; the third request of the minute still passes, the fourth does not.
    let r = status(
        addr,
        "POST",
        "/v1/chat/completions",
        &token,
        &ask("auto", false),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let r = status(
        addr,
        "POST",
        "/v1/chat/completions",
        &token2,
        &ask("auto", false),
    )
    .await;
    assert_eq!(r.status, 429, "{}", r.body);
    assert!(r.header("retry-after").is_some());
}
