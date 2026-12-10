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
    let r = status(addr, "POST", "/v1/chat/completions", &token, "{}").await;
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
