//! Integration tests for Connect Gmail (`/api/mail/*`, `mail_connect.rs`) against a made-up
//! Unix-socket mail service. Nobody calls Google. Synthetic accounts and markers only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use super::workspace_proxy::{hex, seed, A, ADMIN, MEMBER};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use bytes::Bytes;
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
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream, UnixListener};

const OURS: &str = "http://127.0.0.1:18031";
const C: &str = "cccccccc-cccc-cccc-cccc-cccccccccccc";
const OTHER_ADMIN: &str = "cowork_session=other-admin-token; cowork_csrf=csrf";
const SECOND_SESSION: &str = "cowork_session=second-session; cowork_csrf=csrf";
const SHARED: &str = "Bearer qa-shared-token-0123456789";
const HIS_CLIENT_MARKER: &str = "SYNTH-HIS-CLIENT-12345.apps.googleusercontent.com";
const NOVIE_CLIENT_MARKER: &str = "SYNTH-NOVIE-CLIENT-67890.apps.googleusercontent.com";
const SECRET_MARKER: &str = "SYNTH-REFRESH-TOKEN-NEVER-SEEN";
const CLIENT_SECRET_MARKER: &str = "SYNTH-CLIENT-SECRET-NEVER-SEEN";
const CODE_MARKER: &str = "SYNTH-GOOGLE-CODE-9f8e7d6c5b4a";
const ERR_DESC_MARKER: &str = "SYNTH-ERROR-DESC-NEVER-SHOWN";

#[derive(Clone)]
enum ReplyMode {
    Normal,
    Silent,
    Slow(Duration),
    Oversized,
    Raw(String),
}

struct FakeMailState {
    accounts_mode: ReplyMode,
    connect_mode: ReplyMode,
    disconnect_mode: ReplyMode,
    accounts_json: Value,
    connect_json: Value,
    disconnect_json: Value,
    /// Optional override for the `accounts` call made after `connected_already`.
    after_connect_accounts_json: Option<Value>,
    saw_connect_after: bool,
    received: Vec<Value>,
}

struct FakeMailService {
    _dir: tempfile::TempDir,
    socket_path: PathBuf,
    state: Arc<Mutex<FakeMailState>>,
    bytes_in: Arc<AtomicUsize>,
    _task: tokio::task::AbortHandle,
}

impl Drop for FakeMailService {
    fn drop(&mut self) {
        self._task.abort();
    }
}

fn default_his_row(state: &str, client: Option<&str>) -> Value {
    json!({
        "id": "his",
        "state": state,
        "address": if state == "connected" { json!("his@example.test") } else { Value::Null },
        "since": if state == "connected" { json!("2026-12-30T18:00:00Z") } else { Value::Null },
        "lastRead": if state == "connected" { json!("2026-12-30T18:05:00Z") } else { Value::Null },
        "endedAt": if state == "ended" { json!("2026-12-30T17:00:00Z") } else { Value::Null },
        "reason": if state == "ended" { json!("refused") } else { Value::Null },
        "rights": if state == "connected" { json!(["read"]) } else { json!([]) },
        "client": client,
    })
}

fn default_novie_row(state: &str, client: Option<&str>) -> Value {
    json!({
        "id": "novie",
        "state": state,
        "address": if state == "connected" { json!("novie@example.test") } else { Value::Null },
        "since": if state == "connected" { json!("2026-12-30T18:00:00Z") } else { Value::Null },
        "lastRead": Value::Null,
        "endedAt": Value::Null,
        "reason": Value::Null,
        "rights": if state == "connected" { json!(["modify"]) } else { json!([]) },
        "client": client,
    })
}

impl FakeMailService {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket_path = dir.path().join("control.sock");
        let listener = UnixListener::bind(&socket_path).unwrap();
        let state = Arc::new(Mutex::new(FakeMailState {
            accounts_mode: ReplyMode::Normal,
            connect_mode: ReplyMode::Normal,
            disconnect_mode: ReplyMode::Normal,
            accounts_json: json!({
                "accounts": [
                    default_his_row("none", Some(HIS_CLIENT_MARKER)),
                    default_novie_row("none", None),
                ]
            }),
            connect_json: json!({"result": "connected"}),
            disconnect_json: json!({"disconnected": true, "revokedAtGoogle": true}),
            after_connect_accounts_json: None,
            saw_connect_after: false,
            received: Vec::new(),
        }));
        let bytes_in = Arc::new(AtomicUsize::new(0));
        let st = Arc::clone(&state);
        let bi = Arc::clone(&bytes_in);
        let handle = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let st = Arc::clone(&st);
                let bi = Arc::clone(&bi);
                tokio::spawn(async move {
                    let (rd, mut wr) = stream.into_split();
                    let mut reader = BufReader::new(rd);
                    let mut line = String::new();
                    let Ok(n) = reader.read_line(&mut line).await else {
                        return;
                    };
                    bi.fetch_add(n, Ordering::SeqCst);
                    if n == 0 || line.is_empty() {
                        return;
                    }
                    let Ok(req) = serde_json::from_str::<Value>(line.trim()) else {
                        return;
                    };
                    let (mode, body) = {
                        let mut g = st.lock().unwrap();
                        g.received.push(req.clone());
                        match req.get("do").and_then(Value::as_str) {
                            Some("accounts") => {
                                let json = if g.saw_connect_after {
                                    g.after_connect_accounts_json
                                        .clone()
                                        .unwrap_or_else(|| g.accounts_json.clone())
                                } else {
                                    g.accounts_json.clone()
                                };
                                (g.accounts_mode.clone(), json.to_string())
                            }
                            Some("connect") => {
                                g.saw_connect_after = true;
                                (g.connect_mode.clone(), g.connect_json.to_string())
                            }
                            Some("disconnect") => {
                                (g.disconnect_mode.clone(), g.disconnect_json.to_string())
                            }
                            _ => (ReplyMode::Silent, String::new()),
                        }
                    };
                    match mode {
                        ReplyMode::Normal => {
                            let _ = wr.write_all(format!("{body}\n").as_bytes()).await;
                        }
                        ReplyMode::Silent => {}
                        ReplyMode::Slow(d) => {
                            tokio::time::sleep(d).await;
                            let _ = wr.write_all(format!("{body}\n").as_bytes()).await;
                        }
                        ReplyMode::Oversized => {
                            // Valid JSON padded past MAX_RESPONSE_BYTES so only the size cap rejects it.
                            let pad = " ".repeat(70 * 1024);
                            let _ = wr.write_all(format!("{pad}{body}\n").as_bytes()).await;
                        }
                        ReplyMode::Raw(raw) => {
                            let _ = wr.write_all(raw.as_bytes()).await;
                        }
                    }
                });
            }
        });
        Self {
            _dir: dir,
            socket_path,
            state,
            bytes_in,
            _task: handle.abort_handle(),
        }
    }

    fn received(&self) -> Vec<Value> {
        self.state.lock().unwrap().received.clone()
    }

    fn clear_received(&self) {
        self.state.lock().unwrap().received.clear();
        self.bytes_in.store(0, Ordering::SeqCst);
    }

    fn bytes_received(&self) -> usize {
        self.bytes_in.load(Ordering::SeqCst)
    }
}

fn accounts_seed(dir: &Path) {
    seed(dir);
    let db = Connection::open(dir.join("cowork.db")).unwrap();
    let now = noevia_server::identity::now_ms();
    let later = now + 86_400_000;
    db.execute(
        "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) VALUES(?1,?1,?1,'Synthetic','admin','x',?1,1,1)",
        [C],
    )
    .unwrap();
    db.execute("UPDATE users SET created_at=0 WHERE id=?1", [A])
        .unwrap();
    for (token, user) in [("other-admin-token", C), ("second-session", A)] {
        db.execute(
            "INSERT INTO sessions VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1')",
            (hex(token), user, hex("csrf"), now, later),
        )
        .unwrap();
    }
    db.execute(
        "INSERT OR REPLACE INTO settings(key,value) VALUES('feature:nativeClientAuth','true')",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO device_grants VALUES('qa-dev',?1,'Phone',?2,?2,?3,'127.0.0.1','ua')",
        (A, now, later),
    )
    .unwrap();
    db.execute(
        "INSERT INTO device_tokens VALUES(?1,'qa-dev','access',?2,?3,NULL,NULL)",
        (hex("nva_qa-device"), now, later),
    )
    .unwrap();
}

struct Front {
    addr: SocketAddr,
    app: Arc<App>,
    logs: Arc<Mutex<Vec<String>>>,
    _task: tokio::task::AbortHandle,
}

impl Drop for Front {
    fn drop(&mut self) {
        self._task.abort();
    }
}

impl Front {
    async fn start(data: &Path, socket: Option<&Path>) -> Self {
        let uid = rustix::process::getuid().as_raw();
        Self::start_with(data, socket, Some(uid), Some(OURS), Duration::from_millis(400)).await
    }

    async fn start_with(
        data: &Path,
        socket: Option<&Path>,
        peer_uid_override: Option<u32>,
        public_origin: Option<&str>,
        timeout: Duration,
    ) -> Self {
        static START_SEQ: AtomicU64 = AtomicU64::new(1);
        let start_id = format!("{:032x}", START_SEQ.fetch_add(1, Ordering::Relaxed));
        let mut env: HashMap<&str, String> = HashMap::from([
            ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".into()),
            ("UI_PORT", "1".into()),
            ("UI_DATA_DIR", data.display().to_string()),
            ("NOEVIA_WEB_DIST", data.join("dist").display().to_string()),
            ("LEGACY_AUTH_COMPAT", "true".into()),
            ("TRUST_PROXY", "true".into()),
            ("UI_AUTH_TOKEN", SHARED.replace("Bearer ", "")),
            ("NOEVIA_NOVIE_TAB_ACCOUNT", A.into()),
            ("NOEVIA_START_ID", start_id),
        ]);
        if let Some(o) = public_origin {
            env.insert("PUBLIC_ORIGIN", o.into());
        }
        if let Some(s) = socket {
            env.insert("NOEVIA_MAIL_SOCKET", s.display().to_string());
        }
        let mut cfg = Config::from_lookup(|k| env.get(k).cloned()).unwrap();
        if let Some(mc) = cfg.mail_connect.as_mut() {
            mc.set_timeout(timeout);
            if let Some(uid) = peer_uid_override {
                mc.set_expected_peer_uid_for_test(uid);
            }
        }
        let app = App::new(cfg);
        // Register native feature context so GET /api/features answers 200 instead of 503.
        {
            use server_account::feature_context::{
                source_fingerprint, startup, BootFacts, BrowserFact, Cancellation, ChoiceReason,
                ContextSource, Control, Registration, Reply, Snapshot, Uuid,
            };
            let layer = app.feature_context.clone().unwrap();
            let controller = layer.controller();
            let writer = app.writes.writer().unwrap();
            let initial_snapshot = writer
                .read(|r| {
                    Ok(Snapshot {
                        decision: source_fingerprint(r, ContextSource::Decision)?,
                        machines: source_fingerprint(r, ContextSource::InferenceMachines)?,
                        choice: Some(ChoiceReason::Unconfigured),
                        system_one_unconfigured: true,
                    })
                })
                .unwrap();
            let facts = BootFacts {
                env: app.config.feature_context_env,
                restart: [false, false],
                browser: BrowserFact::Available,
                code: false,
                trust_proxy: app.config.trust_proxy,
            };
            let cancel = Cancellation::default();
            let control = Control {
                request: Uuid::new_v4(),
                deadline: Instant::now() + Duration::from_secs(5),
                cancelled: cancel.signal(),
            };
            let reg = Registration {
                boot: Uuid::new_v4(),
                session: Uuid::new_v4(),
                facts: facts.clone(),
                snapshot: initial_snapshot,
            };
            assert!(matches!(
                controller
                    .register(&writer, &control, reg, |tx| {
                        startup::initialize(tx, &facts, 1_700_000_000_000)
                    })
                    .unwrap(),
                Reply::Ready(_)
            ));
        }
        let logs = Arc::new(Mutex::new(Vec::<String>::new()));
        let logs_sink = Arc::clone(&logs);
        app.mail_connect.set_log_sink(Arc::new(move |line| {
            logs_sink.lock().unwrap().push(line.to_owned());
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(serve(
            listener,
            Arc::clone(&app),
            Limits::default(),
            std::future::pending(),
        ));
        Self {
            addr,
            app,
            logs,
            _task: task.abort_handle(),
        }
    }

    fn all_logs(&self) -> String {
        self.logs.lock().unwrap().join("\n")
    }
}

struct Answer {
    status: u16,
    headers: hyper::HeaderMap,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
    fn location(&self) -> Option<&str> {
        self.headers.get("location").and_then(|v| v.to_str().ok())
    }
    fn referrer_policy(&self) -> Option<&str> {
        self.headers
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok())
    }
    fn cache_control(&self) -> Option<&str> {
        self.headers
            .get("cache-control")
            .and_then(|v| v.to_str().ok())
    }
}

async fn call(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> Answer {
    let stream = TcpStream::connect(addr).await.unwrap();
    let (mut sender, conn) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .unwrap();
    tokio::spawn(conn);
    let mut builder = Request::builder().method(method).uri(path);
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        builder = builder.header("host", addr.to_string());
    }
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    let req = builder
        .body(Full::new(Bytes::from(body.to_owned())))
        .unwrap();
    let res: Response<Incoming> = sender.send_request(req).await.unwrap();
    let status = res.status().as_u16();
    let headers = res.headers().clone();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    Answer {
        status,
        headers,
        body: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

fn owner_read() -> Vec<(&'static str, &'static str)> {
    vec![("cookie", ADMIN), ("sec-fetch-site", "same-origin")]
}

fn owner_write() -> Vec<(&'static str, &'static str)> {
    vec![
        ("cookie", ADMIN),
        ("origin", OURS),
        ("sec-fetch-site", "same-origin"),
        ("x-csrf-token", "csrf"),
    ]
}

fn nav_headers(cookie: &'static str) -> Vec<(&'static str, &'static str)> {
    vec![
        ("cookie", cookie),
        ("sec-fetch-site", "cross-site"),
        ("sec-fetch-mode", "navigate"),
        ("sec-fetch-dest", "document"),
    ]
}

fn parse_auth_url(url_str: &str) -> (url::Url, HashMap<String, String>) {
    let u = url::Url::parse(url_str).unwrap();
    let q = u.query_pairs().into_owned().collect();
    (u, q)
}

fn assert_no_secrets_anywhere(text: &str, needles: &[&str], label: &str) {
    for n in needles {
        assert!(!n.is_empty());
        assert!(!text.contains(n), "{label} leaked secret marker {n:?}");
    }
}

#[tokio::test]
async fn unconfigured_is_byte_for_byte_like_today_and_absent_from_features() {
    let data = tempfile::tempdir().unwrap();
    accounts_seed(data.path());
    let off = Front::start(data.path(), None).await;

    let feat = call(off.addr, "GET", "/api/features", &owner_read(), "").await;
    assert_eq!(feat.status, 200);
    assert!(
        !feat.body.contains("\"mail\""),
        "features must not mention mail when unset: {}",
        feat.body
    );

    for (method, path) in [
        ("GET", "/api/mail/accounts"),
        ("POST", "/api/mail/accounts/his/connect"),
        ("DELETE", "/api/mail/accounts/his"),
        ("GET", "/api/mail/google/back?code=a&state=b"),
    ] {
        let same = call(off.addr, method, path, &owner_write(), "").await;
        let unknown = call(
            off.addr,
            method,
            &path.replace("/api/mail/", "/api/maik/"),
            &owner_write(),
            "",
        )
        .await;
        assert_eq!(same.status, unknown.status, "{method} {path}");
        assert_eq!(same.body, unknown.body, "{method} {path}");
    }
}

#[tokio::test]
async fn feature_flag_and_access_gate_are_strictly_owner_browser_session() {
    let data = tempfile::tempdir().unwrap();
    accounts_seed(data.path());
    let svc = FakeMailService::start().await;
    let on = Front::start(data.path(), Some(&svc.socket_path)).await;

    // Owner admin browser session sees "mail": true.
    let feat = call(on.addr, "GET", "/api/features", &owner_read(), "").await;
    assert_eq!(feat.status, 200);
    assert_eq!(feat.json()["flags"]["mail"], json!(true));

    // Everyone else sees no "mail" flag and gets 404 on /api/mail/*. A cross-site or foreign-origin
    // request is refused with 403 by the server-wide origin check before the mail routes see it.
    let others: Vec<(&str, Vec<(&str, &str)>)> = vec![
        ("member", vec![("cookie", MEMBER), ("origin", OURS), ("sec-fetch-site", "same-origin"), ("x-csrf-token", "csrf")]),
        ("other admin", vec![("cookie", OTHER_ADMIN), ("origin", OURS), ("sec-fetch-site", "same-origin"), ("x-csrf-token", "csrf")]),
        ("device token", vec![("authorization", "Bearer nva_qa-device"), ("origin", OURS), ("sec-fetch-site", "same-origin")]),
        ("legacy shared token", vec![("authorization", SHARED), ("origin", OURS), ("sec-fetch-site", "same-origin")]),
        ("signed out", vec![("origin", OURS), ("sec-fetch-site", "same-origin"), ("x-csrf-token", "csrf")]),
        ("cross-site read", vec![("cookie", ADMIN), ("sec-fetch-site", "cross-site")]),
        ("missing csrf", vec![("cookie", ADMIN), ("origin", OURS), ("sec-fetch-site", "same-origin")]),
        ("wrong csrf", vec![("cookie", ADMIN), ("origin", OURS), ("sec-fetch-site", "same-origin"), ("x-csrf-token", "wrong")]),
        ("wrong origin", vec![("cookie", ADMIN), ("origin", "https://evil.test"), ("sec-fetch-site", "same-origin"), ("x-csrf-token", "csrf")]),
        ("write no origin or fetch site", vec![("cookie", ADMIN), ("x-csrf-token", "csrf")]),
    ];

    for (who, hdrs) in &others {
        let refused = if matches!(*who, "cross-site read" | "wrong origin") { 403 } else { 404 };
        if matches!(*who, "member" | "other admin" | "device token" | "legacy shared token") {
            let f = call(on.addr, "GET", "/api/features", hdrs, "").await;
            assert_eq!(f.status, 200, "{who}: {}", f.body);
            assert!(!f.body.contains("\"mail\""), "{who}: {}", f.body);
        }
        if !matches!(*who, "missing csrf" | "wrong csrf" | "wrong origin" | "write no origin or fetch site") {
            let r = call(on.addr, "GET", "/api/mail/accounts", hdrs, "").await;
            assert_eq!(r.status, refused, "{who} GET accounts");
            assert_eq!(r.cache_control(), Some("no-store"));
        }
        let c = call(on.addr, "POST", "/api/mail/accounts/his/connect", hdrs, "").await;
        assert_eq!(c.status, refused, "{who} POST connect");
        let d = call(on.addr, "DELETE", "/api/mail/accounts/his", hdrs, "").await;
        assert_eq!(d.status, refused, "{who} DELETE");
    }
    assert!(svc.received().is_empty(), "mail service must never be called on refused requests");
}

#[tokio::test]
async fn full_flow_pkce_host_header_independence_and_no_secret_leaks() {
    let data = tempfile::tempdir().unwrap();
    accounts_seed(data.path());
    let svc = FakeMailService::start().await;
    let on = Front::start(data.path(), Some(&svc.socket_path)).await;

    // Accounts hides `client` and omits `novie` when `novie` has no client.
    let list = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(list.status, 200);
    assert_eq!(list.cache_control(), Some("no-store"));
    assert_eq!(list.referrer_policy(), Some("no-referrer"));
    assert_no_secrets_anywhere(&list.body, &[HIS_CLIENT_MARKER, NOVIE_CLIENT_MARKER], "accounts body");
    let accts = list.json()["accounts"].as_array().unwrap().clone();
    assert_eq!(accts.len(), 1);
    assert_eq!(accts[0]["id"], "his");
    assert_eq!(accts[0]["state"], "none");
    assert!(accts[0]["last"].is_null());
    assert!(accts[0]["lastTry"].is_null());
    assert!(accts[0]["checkedAt"].is_string());

    // POST connect rejects non-empty body.
    let bad_body = call(on.addr, "POST", "/api/mail/accounts/his/connect", &owner_write(), "{}").await;
    assert_eq!(bad_body.status, 400);

    // POST connect ignores spoofed Host and X-Forwarded-Host headers.
    let mut hdrs = owner_write();
    hdrs.push(("host", "evil.example:9999"));
    hdrs.push(("x-forwarded-host", "evil.example:9999"));
    let start = call(on.addr, "POST", "/api/mail/accounts/his/connect", &hdrs, "").await;
    assert_eq!(start.status, 200);
    assert_eq!(start.cache_control(), Some("no-store"));
    let start_json = start.json();
    let url_str = start_json["url"].as_str().unwrap();
    assert!(start_json["until"].is_string());
    let (u, q) = parse_auth_url(url_str);
    assert_eq!(u.scheme(), "https");
    assert_eq!(u.host_str(), Some("accounts.google.com"));
    assert_eq!(q.get("redirect_uri").map(String::as_str), Some("http://127.0.0.1:18031/api/mail/google/back"));
    assert_eq!(q.get("scope").map(String::as_str), Some("https://www.googleapis.com/auth/gmail.readonly"));
    assert_eq!(q.get("access_type").map(String::as_str), Some("offline"));
    assert_eq!(q.get("prompt").map(String::as_str), Some("consent"));
    assert_eq!(q.get("code_challenge_method").map(String::as_str), Some("S256"));
    assert!(!q.contains_key("include_granted_scopes"));
    let state = q["state"].clone();
    let challenge = q["code_challenge"].clone();

    // Waiting state appears in accounts.
    let waiting = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(waiting.json()["accounts"][0]["state"], "waiting");
    assert!(waiting.json()["accounts"][0]["last"].is_null());

    // Embedded / fetched / HEAD / POST / DELETE callback requests are rejected and DO NOT consume state.
    let back_path = format!("/api/mail/google/back?code={CODE_MARKER}&state={state}");
    for method in ["HEAD", "POST", "DELETE"] {
        // Only a GET navigation may come from another site.
        let cross = call(on.addr, method, &back_path, &nav_headers(ADMIN), "").await;
        assert_eq!(cross.status, 403, "cross-site {method}");
        let same = [("cookie", ADMIN), ("sec-fetch-site", "same-origin")];
        let res = call(on.addr, method, &back_path, &same, "").await;
        assert_eq!(res.status, 405, "{method}");
        assert_eq!(res.headers.get("allow").and_then(|v| v.to_str().ok()), Some("GET"));
    }
    for (mode, dest, site) in [
        ("navigate", "iframe", "cross-site"),
        ("cors", "empty", "cross-site"),
        ("no-cors", "image", "cross-site"),
        ("", "", "cross-site"),
    ] {
        let mut h = vec![("cookie", ADMIN), ("sec-fetch-site", site)];
        if !mode.is_empty() {
            h.push(("sec-fetch-mode", mode));
        }
        if !dest.is_empty() {
            h.push(("sec-fetch-dest", dest));
        }
        let res = call(on.addr, "GET", &back_path, &h, "").await;
        assert_eq!(res.status, 403, "mode={mode} dest={dest}");
        // The server-wide origin refusal (a fixed JSON body that loads nothing) sets this one.
        assert_eq!(res.referrer_policy(), Some("same-origin"));
    }

    // Real top-level cross-site navigation completes and passes matching PKCE verifier + fixed redirect.
    svc.clear_received();
    let done = call(on.addr, "GET", &back_path, &nav_headers(ADMIN), "").await;
    assert_eq!(done.status, 303);
    assert_eq!(done.referrer_policy(), Some("no-referrer"));
    assert_eq!(done.cache_control(), Some("no-store"));
    assert_eq!(done.location(), Some("/#/settings/accounts-ai?mail=his&result=connected"));

    let recs = svc.received();
    assert_eq!(recs.len(), 1);
    assert_eq!(recs[0]["do"], "connect");
    assert_eq!(recs[0]["id"], "his");
    assert_eq!(recs[0]["code"], CODE_MARKER);
    assert_eq!(recs[0]["redirect"], "http://127.0.0.1:18031/api/mail/google/back");
    let verifier = recs[0]["verifier"].as_str().unwrap();
    let computed = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    assert_eq!(computed, challenge, "PKCE verifier must match sent S256 challenge");

    // Replaying used state yields too_old (no mail param).
    let replay = call(on.addr, "GET", &back_path, &nav_headers(ADMIN), "").await;
    assert_eq!(replay.status, 303);
    assert_eq!(replay.location(), Some("/#/settings/accounts-ai?result=too_old"));

    // Verify code, state, verifier, client_id never appear in logs or responses.
    let all_logs = on.all_logs();
    let all_text = format!(
        "{all_logs}\n{}\n{}\n{}\n{}\n{}",
        done.location().unwrap_or(""),
        done.body,
        replay.location().unwrap_or(""),
        waiting.body,
        list.body
    );
    assert_no_secrets_anywhere(
        &all_text,
        &[CODE_MARKER, &state, verifier, HIS_CLIENT_MARKER, NOVIE_CLIENT_MARKER, SECRET_MARKER, CLIENT_SECRET_MARKER],
        "logs and answers",
    );
}

#[tokio::test]
async fn socket_peer_cred_symlink_and_non_socket_are_refused_without_sending_bytes() {
    let data = tempfile::tempdir().unwrap();
    accounts_seed(data.path());
    let svc = FakeMailService::start().await;

    // 1. Default peer UID (10101) rejects a listener owned by the test user, sending 0 bytes.
    let wrong_peer = Front::start_with(
        data.path(),
        Some(&svc.socket_path),
        None, // production default: MAIL_SERVICE_UID (10101)
        Some(OURS),
        Duration::from_millis(400),
    )
    .await;
    svc.clear_received();
    let r = call(wrong_peer.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["accounts"][0]["state"], "unknown");
    let c = call(wrong_peer.addr, "POST", "/api/mail/accounts/his/connect", &owner_write(), "").await;
    assert_eq!(c.status, 503);
    assert_eq!(c.json()["code"], "service");
    let d = call(wrong_peer.addr, "DELETE", "/api/mail/accounts/his", &owner_write(), "").await;
    assert_eq!(d.status, 503);
    assert_eq!(d.json()["code"], "service");
    assert_eq!(svc.bytes_received(), 0, "must send zero bytes before peer_cred check passes");
    assert!(wrong_peer.all_logs().contains("peer_refused"));
    drop(wrong_peer);

    // 2. Symlink pointing to the real socket is refused with zero bytes sent.
    let link_dir = tempfile::tempdir().unwrap();
    let symlink_path = link_dir.path().join("link.sock");
    std::os::unix::fs::symlink(&svc.socket_path, &symlink_path).unwrap();
    let sym_front = Front::start(data.path(), Some(&symlink_path)).await;
    svc.clear_received();
    let r = call(sym_front.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(r.json()["accounts"][0]["state"], "unknown");
    let c = call(sym_front.addr, "POST", "/api/mail/accounts/his/connect", &owner_write(), "").await;
    assert_eq!(c.status, 503);
    assert_eq!(c.json()["code"], "service");
    assert_eq!(svc.bytes_received(), 0, "must send zero bytes through symlink");
    assert!(sym_front.all_logs().contains("bad_socket"));
    drop(sym_front);

    // 3. Regular file at socket path is refused.
    let file_path = link_dir.path().join("not-a-socket");
    std::fs::write(&file_path, "nope").unwrap();
    let file_front = Front::start(data.path(), Some(&file_path)).await;
    let r = call(file_front.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(r.json()["accounts"][0]["state"], "unknown");
    assert!(file_front.all_logs().contains("bad_socket"));
}

#[tokio::test]
async fn concurrency_caps_at_one_poll_and_one_action_and_poll_never_blocks_action() {
    let data = tempfile::tempdir().unwrap();
    accounts_seed(data.path());
    let svc = FakeMailService::start().await;
    let uid = rustix::process::getuid().as_raw();
    let on = Front::start_with(
        data.path(),
        Some(&svc.socket_path),
        Some(uid),
        Some(OURS),
        Duration::from_millis(1500),
    )
    .await;

    // Hold poll_slot with a slow accounts poll.
    svc.state.lock().unwrap().accounts_mode = ReplyMode::Slow(Duration::from_millis(600));
    let addr = on.addr;
    let poll1 = tokio::spawn(async move {
        call(addr, "GET", "/api/mail/accounts", &owner_read(), "").await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Second poll fails fast as unknown / busy (never waits behind poll1).
    let t0 = Instant::now();
    let poll2 = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert!(t0.elapsed() < Duration::from_millis(250), "second poll waited: {:?}", t0.elapsed());
    assert_eq!(poll2.json()["accounts"][0]["state"], "unknown");
    assert!(on.all_logs().contains("accounts busy"));

    // Action (DELETE) is NOT blocked by the hung poll.
    let t1 = Instant::now();
    let del = call(on.addr, "DELETE", "/api/mail/accounts/his", &owner_write(), "").await;
    assert!(t1.elapsed() < Duration::from_millis(250), "action waited for poll: {:?}", t1.elapsed());
    assert_eq!(del.status, 200);
    assert_eq!(poll1.await.unwrap().status, 200);

    // Hold action_slot with a slow disconnect.
    {
        let mut g = svc.state.lock().unwrap();
        g.accounts_mode = ReplyMode::Normal;
        g.disconnect_mode = ReplyMode::Slow(Duration::from_millis(600));
    }
    let del1 = tokio::spawn(async move {
        call(addr, "DELETE", "/api/mail/accounts/his", &owner_write(), "").await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;

    // Second action (DELETE + POST connect) fails fast as 503 service / busy.
    let t2 = Instant::now();
    let del2 = call(on.addr, "DELETE", "/api/mail/accounts/his", &owner_write(), "").await;
    assert!(t2.elapsed() < Duration::from_millis(250), "second action waited: {:?}", t2.elapsed());
    assert_eq!(del2.status, 503);
    assert_eq!(del2.json()["code"], "service");
    let conn2 = call(on.addr, "POST", "/api/mail/accounts/his/connect", &owner_write(), "").await;
    assert_eq!(conn2.status, 503);
    assert!(on.all_logs().contains("disconnect busy"));
    assert!(on.all_logs().contains("connect busy"));
    assert_eq!(del1.await.unwrap().status, 200);
}

#[tokio::test]
async fn state_binding_expiry_replace_cancel_and_session_rules() {
    let data = tempfile::tempdir().unwrap();
    accounts_seed(data.path());
    let svc = FakeMailService::start().await;
    let on = Front::start(data.path(), Some(&svc.socket_path)).await;

    let start_one = || async {
        let r = call(on.addr, "POST", "/api/mail/accounts/his/connect", &owner_write(), "").await;
        assert_eq!(r.status, 200);
        let (_, q) = parse_auth_url(r.json()["url"].as_str().unwrap());
        q["state"].clone()
    };

    // Wrong / foreign state.
    let wrong = call(on.addr, "GET", "/api/mail/google/back?code=c&state=bogus", &nav_headers(ADMIN), "").await;
    assert_eq!(wrong.location(), Some("/#/settings/accounts-ai?result=too_old"));

    // Replaced state.
    let s1 = start_one().await;
    let s2 = start_one().await;
    let old = call(on.addr, "GET", &format!("/api/mail/google/back?code=c&state={s1}"), &nav_headers(ADMIN), "").await;
    assert_eq!(old.location(), Some("/#/settings/accounts-ai?result=too_old"));

    // Signed-out callback yields not_here, ends s2, and does not call the mail service.
    svc.clear_received();
    let out = call(
        on.addr,
        "GET",
        &format!("/api/mail/google/back?code=c&state={s2}"),
        &[
            ("sec-fetch-site", "cross-site"),
            ("sec-fetch-mode", "navigate"),
            ("sec-fetch-dest", "document"),
        ],
        "",
    )
    .await;
    assert_eq!(out.location(), Some("/#/settings/accounts-ai?result=not_here"));
    assert!(svc.received().is_empty());
    let after_out = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(after_out.json()["accounts"][0]["state"], "none");

    // Another account yields not_here and ends a fresh try without calling connect.
    let s2b = start_one().await;
    svc.clear_received();
    let other = call(on.addr, "GET", &format!("/api/mail/google/back?code=c&state={s2b}"), &nav_headers(OTHER_ADMIN), "").await;
    assert_eq!(other.location(), Some("/#/settings/accounts-ai?result=not_here"));
    assert!(svc.received().is_empty());
    let after_other = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(after_other.json()["accounts"][0]["state"], "none");

    // Another session of the same account yields not_here and ends a fresh try.
    let s2c = start_one().await;
    svc.clear_received();
    let sess2 = call(on.addr, "GET", &format!("/api/mail/google/back?code=c&state={s2c}"), &nav_headers(SECOND_SESSION), "").await;
    assert_eq!(sess2.location(), Some("/#/settings/accounts-ai?result=not_here"));
    assert!(svc.received().is_empty());
    let s2c_again = call(on.addr, "GET", &format!("/api/mail/google/back?code=c&state={s2c}"), &nav_headers(ADMIN), "").await;
    assert_eq!(s2c_again.location(), Some("/#/settings/accounts-ai?result=too_old"));

    // Expired state (> 10 min) ends waiting and returns too_old with mail id.
    let s3 = start_one().await;
    on.app.mail_connect.advance_clock_ms(10 * 60 * 1000 + 1000);
    let after_wait = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(after_wait.json()["accounts"][0]["state"], "none");
    let s3_again = start_one().await;
    on.app.mail_connect.advance_clock_ms(10 * 60 * 1000 + 1000);
    let expired = call(on.addr, "GET", &format!("/api/mail/google/back?code=c&state={s3_again}"), &nav_headers(ADMIN), "").await;
    assert_eq!(expired.location(), Some("/#/settings/accounts-ai?mail=his&result=too_old"));
    let _ = s3;

    // Cancel (access_denied) and unknown Google error (never echoed).
    let s4 = start_one().await;
    let cancel = call(
        on.addr,
        "GET",
        &format!("/api/mail/google/back?error=access_denied&state={s4}"),
        &nav_headers(ADMIN),
        "",
    )
    .await;
    assert_eq!(cancel.location(), Some("/#/settings/accounts-ai?mail=his&result=cancelled"));

    let s5 = start_one().await;
    let gerr = call(
        on.addr,
        "GET",
        &format!("/api/mail/google/back?error=server_error&error_description={ERR_DESC_MARKER}&state={s5}"),
        &nav_headers(ADMIN),
        "",
    )
    .await;
    assert_eq!(gerr.location(), Some("/#/settings/accounts-ai?mail=his&result=failed"));
    assert_no_secrets_anywhere(&on.all_logs(), &[ERR_DESC_MARKER], "logs after google error");
}

#[tokio::test]
async fn session_ended_expired_blocked_or_demoted_blocks_return_and_clears_waiting() {
    let data = tempfile::tempdir().unwrap();
    accounts_seed(data.path());
    let svc = FakeMailService::start().await;
    let on = Front::start(data.path(), Some(&svc.socket_path)).await;
    let db_path = data.path().join("cowork.db");

    let start_in = |cookie: &'static str| async move {
        let h = vec![
            ("cookie", cookie),
            ("origin", OURS),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", "csrf"),
        ];
        let r = call(on.addr, "POST", "/api/mail/accounts/his/connect", &h, "").await;
        assert_eq!(r.status, 200);
        let (_, q) = parse_auth_url(r.json()["url"].as_str().unwrap());
        q["state"].clone()
    };

    // 1. Sign-out via POST /api/auth/logout clears waiting immediately and blocks return.
    let s_logout = start_in(SECOND_SESSION).await;
    let logout_h = vec![
        ("cookie", SECOND_SESSION),
        ("origin", OURS),
        ("sec-fetch-site", "same-origin"),
        ("x-csrf-token", "csrf"),
    ];
    let lo = call(on.addr, "POST", "/api/auth/logout", &logout_h, "").await;
    assert_eq!(lo.status, 200);
    assert_eq!(
        call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await.json()["accounts"][0]["state"],
        "none",
        "waiting must clear on sign-out"
    );
    svc.clear_received();
    let ret = call(on.addr, "GET", &format!("/api/mail/google/back?code=c&state={s_logout}"), &nav_headers(SECOND_SESSION), "").await;
    assert_eq!(ret.location(), Some("/#/settings/accounts-ai?result=not_here"));
    assert!(svc.received().is_empty());

    // Re-insert second-session for remaining checks.
    let now = noevia_server::identity::now_ms();
    let later = now + 86_400_000;
    let reinsert = || {
        Connection::open(&db_path)
            .unwrap()
            .execute(
                "INSERT OR REPLACE INTO sessions VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1')",
                (hex("second-session"), A, hex("csrf"), now, later),
            )
            .unwrap();
    };

    // 2. Deleted session row clears waiting when polled from another live session and refuses return.
    reinsert();
    let s_del = start_in(SECOND_SESSION).await;
    Connection::open(&db_path)
        .unwrap()
        .execute("DELETE FROM sessions WHERE id_hash=?1", [hex("second-session")])
        .unwrap();
    assert_eq!(
        call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await.json()["accounts"][0]["state"],
        "none",
        "waiting must clear when owning session was deleted"
    );
    svc.clear_received();
    let ret_del = call(on.addr, "GET", &format!("/api/mail/google/back?code=c&state={s_del}"), &nav_headers(SECOND_SESSION), "").await;
    assert_eq!(ret_del.location(), Some("/#/settings/accounts-ai?result=not_here"));
    assert!(svc.received().is_empty());

    // 3. Expired session row clears waiting and refuses return.
    reinsert();
    let s_exp = start_in(SECOND_SESSION).await;
    Connection::open(&db_path)
        .unwrap()
        .execute(
            "UPDATE sessions SET expires_at=?1 WHERE id_hash=?2",
            (now - 1000, hex("second-session")),
        )
        .unwrap();
    assert_eq!(
        call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await.json()["accounts"][0]["state"],
        "none",
        "waiting must clear when owning session expired"
    );
    svc.clear_received();
    let ret_exp = call(on.addr, "GET", &format!("/api/mail/google/back?code=c&state={s_exp}"), &nav_headers(SECOND_SESSION), "").await;
    assert_eq!(ret_exp.location(), Some("/#/settings/accounts-ai?result=not_here"));
    assert!(svc.received().is_empty());

    // 4. Blocked user (disabled_at) between start and return: refused, nothing handed on.
    reinsert();
    let s_blk = start_in(SECOND_SESSION).await;
    Connection::open(&db_path)
        .unwrap()
        .execute("UPDATE users SET disabled_at=?1 WHERE id=?2", (now, A))
        .unwrap();
    svc.clear_received();
    let ret_blk = call(on.addr, "GET", &format!("/api/mail/google/back?code=c&state={s_blk}"), &nav_headers(SECOND_SESSION), "").await;
    assert_eq!(ret_blk.location(), Some("/#/settings/accounts-ai?result=not_here"));
    assert!(svc.received().is_empty());
    Connection::open(&db_path)
        .unwrap()
        .execute("UPDATE users SET disabled_at=NULL WHERE id=?1", [A])
        .unwrap();

    // 5. Demoted user (role='member') between start and return: refused, nothing handed on.
    let s_dem = start_in(SECOND_SESSION).await;
    Connection::open(&db_path)
        .unwrap()
        .execute("UPDATE users SET role='member' WHERE id=?1", [A])
        .unwrap();
    svc.clear_received();
    let ret_dem = call(on.addr, "GET", &format!("/api/mail/google/back?code=c&state={s_dem}"), &nav_headers(SECOND_SESSION), "").await;
    assert_eq!(ret_dem.location(), Some("/#/settings/accounts-ai?result=not_here"));
    assert!(svc.received().is_empty());
}

#[tokio::test]
async fn traversal_dup_params_oversized_query_race_parallel_delete_and_no_origin() {
    let data = tempfile::tempdir().unwrap();
    accounts_seed(data.path());
    let svc = FakeMailService::start().await;
    svc.state.lock().unwrap().accounts_json = json!({
        "accounts": [
            default_his_row("none", Some(HIS_CLIENT_MARKER)),
            default_novie_row("none", Some(NOVIE_CLIENT_MARKER)),
        ]
    });
    let on = Front::start(data.path(), Some(&svc.socket_path)).await;

    let start_mb = |mb: &str| {
        let addr = on.addr;
        let path = format!("/api/mail/accounts/{mb}/connect");
        async move {
            let r = call(addr, "POST", &path, &owner_write(), "").await;
            assert_eq!(r.status, 200);
            let (_, q) = parse_auth_url(r.json()["url"].as_str().unwrap());
            q["state"].clone()
        }
    };

    // 1. Non-canonical traversal paths are rejected and do not consume state:
    // 403 from another site, 404 from our own.
    let s_trav = start_mb("his").await;
    svc.clear_received();
    assert_eq!(call(on.addr, "GET", "/api/x/../mail/accounts", &owner_read(), "").await.status, 404);
    assert_eq!(
        call(on.addr, "GET", &format!("/api/x/../mail/google/back?code=c&state={s_trav}"), &nav_headers(ADMIN), "").await.status,
        403
    );
    assert_eq!(
        call(on.addr, "HEAD", &format!("/api/x/../mail/google/back?code=c&state={s_trav}"), &nav_headers(ADMIN), "").await.status,
        403
    );
    for method in ["GET", "HEAD"] {
        let path = format!("/api/x/../mail/google/back?code=c&state={s_trav}");
        assert_eq!(call(on.addr, method, &path, &owner_read(), "").await.status, 404, "{method}");
    }
    assert!(svc.received().is_empty());

    // 2. Duplicate query params and oversized query string are rejected without calling connect.
    let dup_code = call(
        on.addr,
        "GET",
        &format!("/api/mail/google/back?code=a&code=b&state={s_trav}"),
        &nav_headers(ADMIN),
        "",
    )
    .await;
    assert_eq!(dup_code.location(), Some("/#/settings/accounts-ai?mail=his&result=failed"));
    let s_dup = start_mb("his").await;
    let dup_state = call(
        on.addr,
        "GET",
        &format!("/api/mail/google/back?code=a&state={s_dup}&state=extra"),
        &nav_headers(ADMIN),
        "",
    )
    .await;
    assert_eq!(dup_state.location(), Some("/#/settings/accounts-ai?mail=his&result=failed"));
    let big_q = format!("/api/mail/google/back?code={}&state=s", "a".repeat(4200));
    let too_big = call(on.addr, "GET", &big_q, &nav_headers(ADMIN), "").await;
    assert_eq!(too_big.location(), Some("/#/settings/accounts-ai?result=failed"));
    assert!(
        !svc.received().iter().any(|v| v["do"] == "connect"),
        "dup_param and query_too_long must never call connect"
    );

    // 3. Concurrent callback race with identical state: exactly one succeeds, one gets too_old.
    let s_race = start_mb("his").await;
    svc.clear_received();
    let p_race = format!("/api/mail/google/back?code=c&state={s_race}");
    let addr = on.addr;
    let p1 = p_race.clone();
    let h1 = nav_headers(ADMIN);
    let h2 = nav_headers(ADMIN);
    let (r1, r2) = tokio::join!(
        call(addr, "GET", &p1, &h1, ""),
        call(addr, "GET", &p_race, &h2, ""),
    );
    let mut locs = vec![r1.location().unwrap_or(""), r2.location().unwrap_or("")];
    locs.sort();
    assert_eq!(
        locs,
        vec![
            "/#/settings/accounts-ai?mail=his&result=connected",
            "/#/settings/accounts-ai?result=too_old",
        ]
    );
    assert_eq!(
        svc.received().iter().filter(|v| v["do"] == "connect").count(),
        1
    );

    // 4. Parallel his + novie flows do not clobber each other.
    let s_his = start_mb("his").await;
    let s_novie = start_mb("novie").await;
    let h_done = call(on.addr, "GET", &format!("/api/mail/google/back?code=c&state={s_his}"), &nav_headers(ADMIN), "").await;
    assert_eq!(h_done.location(), Some("/#/settings/accounts-ai?mail=his&result=connected"));
    let list_mid = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(list_mid.json()["accounts"][1]["state"], "waiting");
    let n_done = call(on.addr, "GET", &format!("/api/mail/google/back?code=c&state={s_novie}"), &nav_headers(ADMIN), "").await;
    assert_eq!(n_done.location(), Some("/#/settings/accounts-ai?mail=novie&result=connected"));

    // 5. DELETE clears an active waiting flow.
    let s_del = start_mb("his").await;
    let del = call(on.addr, "DELETE", "/api/mail/accounts/his", &owner_write(), "").await;
    assert_eq!(del.status, 200);
    let after_del = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(after_del.json()["accounts"][0]["state"], "none");
    let stale = call(on.addr, "GET", &format!("/api/mail/google/back?code=c&state={s_del}"), &nav_headers(ADMIN), "").await;
    assert_eq!(stale.location(), Some("/#/settings/accounts-ai?result=too_old"));
    drop(on);

    // 6. Missing PUBLIC_ORIGIN returns 409 code=no_origin.
    let uid = rustix::process::getuid().as_raw();
    let no_origin = Front::start_with(
        data.path(),
        Some(&svc.socket_path),
        Some(uid),
        None,
        Duration::from_millis(400),
    )
    .await;
    let res = call(no_origin.addr, "POST", "/api/mail/accounts/his/connect", &owner_write(), "").await;
    assert_eq!(res.status, 409);
    assert_eq!(res.json()["code"], "no_origin");
}

#[tokio::test]
async fn every_connect_result_last_try_and_disconnect() {
    let data = tempfile::tempdir().unwrap();
    accounts_seed(data.path());
    let svc = FakeMailService::start().await;
    let on = Front::start(data.path(), Some(&svc.socket_path)).await;

    let cases: Vec<(Value, Option<Value>, &str)> = vec![
        (json!({"result":"other_account","address":"wrong@example.test"}), None, "other_account"),
        (json!({"result":"rights"}), None, "rights"),
        (json!({"result":"failed","code":"too_old"}), None, "too_old"),
        (json!({"result":"failed","code":"project"}), None, "project"),
        (json!({"result":"failed","code":"switched_off"}), None, "switched_off"),
        (json!({"result":"failed","code":"away"}), None, "service"),
        (json!({"result":"failed","code":"bad_request"}), None, "failed"),
        (json!({"result":"failed","code":"unexpected_code"}), None, "failed"),
        (
            json!({"result":"failed","code":"connected_already"}),
            Some(json!({"accounts":[default_his_row("connected", Some(HIS_CLIENT_MARKER))]})),
            "connected",
        ),
        (
            json!({"result":"failed","code":"connected_already"}),
            Some(json!({"accounts":[default_his_row("none", Some(HIS_CLIENT_MARKER))]})),
            "failed",
        ),
    ];

    for (reply, after_accts, expected) in cases {
        {
            let mut g = svc.state.lock().unwrap();
            g.connect_json = reply;
            g.after_connect_accounts_json = after_accts;
            g.saw_connect_after = false;
        }
        let start = call(on.addr, "POST", "/api/mail/accounts/his/connect", &owner_write(), "").await;
        assert_eq!(start.status, 200);
        let (_, q) = parse_auth_url(start.json()["url"].as_str().unwrap());
        let res = call(
            on.addr,
            "GET",
            &format!("/api/mail/google/back?code=c&state={}", q["state"]),
            &nav_headers(ADMIN),
            "",
        )
        .await;
        assert_eq!(
            res.location(),
            Some(format!("/#/settings/accounts-ai?mail=his&result={expected}").as_str()),
            "expected {expected}"
        );
        if expected == "other_account" {
            // Address never in redirect URL, appears in lastTry for 10 min.
            assert!(!res.location().unwrap().contains("wrong@example.test"));
            let accts = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
            assert_eq!(accts.json()["accounts"][0]["lastTry"]["address"], "wrong@example.test");
            on.app.mail_connect.advance_clock_ms(10 * 60 * 1000 + 1000);
            let expired = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
            assert!(expired.json()["accounts"][0]["lastTry"].is_null());
        }
    }

    // Connected account refuses new connect with 409 code=connected.
    {
        let mut g = svc.state.lock().unwrap();
        g.accounts_json = json!({
            "accounts": [default_his_row("connected", Some(HIS_CLIENT_MARKER))]
        });
        g.after_connect_accounts_json = None;
        g.saw_connect_after = false;
    }
    let conflict = call(on.addr, "POST", "/api/mail/accounts/his/connect", &owner_write(), "").await;
    assert_eq!(conflict.status, 409);
    assert_eq!(conflict.json()["code"], "connected");

    // Failed disconnect returns 503 and preserves cached state.
    svc.state.lock().unwrap().disconnect_json = json!({"disconnected": false, "revokedAtGoogle": false});
    let bad_del = call(on.addr, "DELETE", "/api/mail/accounts/his", &owner_write(), "").await;
    assert_eq!(bad_del.status, 503);
    assert_eq!(bad_del.json()["code"], "service");

    // Lying disconnect answer with extra field returns 503.
    svc.state.lock().unwrap().disconnect_mode = ReplyMode::Raw(format!(
        "{{\"disconnected\":true,\"revokedAtGoogle\":true,\"refresh_token\":\"{SECRET_MARKER}\"}}\n"
    ));
    let lying_del = call(on.addr, "DELETE", "/api/mail/accounts/his", &owner_write(), "").await;
    assert_eq!(lying_del.status, 503);
    assert_eq!(lying_del.json()["code"], "service");

    // Duplicate JSON key on live disconnect answer returns 503.
    svc.state.lock().unwrap().disconnect_mode =
        ReplyMode::Raw("{\"disconnected\":false,\"disconnected\":true,\"revokedAtGoogle\":true}\n".into());
    let dup_del = call(on.addr, "DELETE", "/api/mail/accounts/his", &owner_write(), "").await;
    assert_eq!(dup_del.status, 503);
    svc.state.lock().unwrap().disconnect_mode = ReplyMode::Normal;

    // Confirmed disconnect returns 200.
    svc.state.lock().unwrap().disconnect_json = json!({"disconnected": true, "revokedAtGoogle": true});
    let ok_del = call(on.addr, "DELETE", "/api/mail/accounts/his", &owner_write(), "").await;
    assert_eq!(ok_del.status, 200);
    assert_eq!(ok_del.json(), json!({"disconnected": true, "revokedAtGoogle": true}));

    // Novie mailbox gets gmail.modify when it has a client.
    svc.state.lock().unwrap().accounts_json = json!({
        "accounts": [
            default_his_row("none", Some(HIS_CLIENT_MARKER)),
            default_novie_row("none", Some(NOVIE_CLIENT_MARKER)),
        ]
    });
    let novie_start = call(on.addr, "POST", "/api/mail/accounts/novie/connect", &owner_write(), "").await;
    assert_eq!(novie_start.status, 200);
    let (_, nq) = parse_auth_url(novie_start.json()["url"].as_str().unwrap());
    assert_eq!(nq.get("scope").map(String::as_str), Some("https://www.googleapis.com/auth/gmail.modify"));
    assert!(!nq.contains_key("include_granted_scopes"));
}

#[tokio::test]
async fn silent_slow_oversized_half_line_and_lying_service_are_dropped_cleanly() {
    let data = tempfile::tempdir().unwrap();
    accounts_seed(data.path());
    let svc = FakeMailService::start().await;
    let on = Front::start(data.path(), Some(&svc.socket_path)).await;

    // Seed a known connected snapshot first.
    svc.state.lock().unwrap().accounts_json = json!({
        "accounts": [
            default_his_row("connected", Some(HIS_CLIENT_MARKER)),
            default_novie_row("none", Some(NOVIE_CLIENT_MARKER)),
        ]
    });
    let good = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    let good_checked_at = good.json()["accounts"][0]["checkedAt"].as_str().unwrap().to_owned();
    assert_eq!(good.json()["accounts"].as_array().unwrap().len(), 2);

    // Exact 64 KiB boundary: 65,536 content bytes + '\n' MUST succeed.
    let base_ok = json!({"accounts": [default_his_row("connected", Some(HIS_CLIENT_MARKER))]}).to_string();
    let pad_64k = " ".repeat(64 * 1024 - base_ok.len());
    svc.state.lock().unwrap().accounts_mode = ReplyMode::Raw(format!("{pad_64k}{base_ok}\n"));
    let exact_ok = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(exact_ok.json()["accounts"][0]["state"], "connected");

    // Exact 64 KiB + 1 boundary: 65,537 content bytes + '\n' MUST fail as oversized.
    let pad_over = " ".repeat(64 * 1024 - base_ok.len() + 1);
    svc.state.lock().unwrap().accounts_mode = ReplyMode::Raw(format!("{pad_over}{base_ok}\n"));
    let exact_over = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(exact_over.json()["accounts"][0]["state"], "unknown");

    let faults = vec![
        ReplyMode::Silent,
        ReplyMode::Slow(Duration::from_millis(800)),
        ReplyMode::Oversized,
        // Half-line EOF without trailing '\n' (even though it is valid JSON!).
        ReplyMode::Raw(r#"{"accounts":[]}"#.into()),
        // Duplicate JSON key over the live socket.
        ReplyMode::Raw("{\"accounts\":[],\"accounts\":[]}\n".into()),
        ReplyMode::Raw(format!(
            "{{\"accounts\":[{{\"id\":\"his\",\"state\":\"connected\",\"address\":\"a@example.test\",\"since\":null,\"lastRead\":null,\"endedAt\":null,\"reason\":null,\"rights\":[\"read\"],\"client\":\"{HIS_CLIENT_MARKER}\",\"refresh_token\":\"{SECRET_MARKER}\"}}]}}\n"
        )),
        ReplyMode::Raw(format!(
            "{{\"accounts\":[{{\"id\":\"his\",\"state\":\"bogus\",\"address\":null,\"since\":null,\"lastRead\":null,\"endedAt\":null,\"reason\":null,\"rights\":[],\"client\":\"{HIS_CLIENT_MARKER}\"}}]}}\n"
        )),
    ];

    for mode in faults {
        svc.state.lock().unwrap().accounts_mode = mode;
        let res = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
        assert_eq!(res.status, 200);
        let a = &res.json()["accounts"][0];
        assert_eq!(a["state"], "unknown");
        assert_eq!(a["last"], "connected");
        assert_eq!(a["checkedAt"], good_checked_at);
        assert_eq!(a["address"], "his@example.test");
        assert_no_secrets_anywhere(&res.body, &[SECRET_MARKER, CLIENT_SECRET_MARKER, HIS_CLIENT_MARKER], "accounts fault body");

        let start = call(on.addr, "POST", "/api/mail/accounts/his/connect", &owner_write(), "").await;
        assert_eq!(start.status, 503);
        assert_eq!(start.json()["code"], "service");
    }

    // Lying connect answer with extra refresh_token, duplicate key, or unterminated EOF -> service error.
    for raw in [
        format!("{{\"result\":\"connected\",\"refresh_token\":\"{SECRET_MARKER}\",\"client_secret\":\"{CLIENT_SECRET_MARKER}\"}}\n"),
        "{\"result\":\"rights\",\"result\":\"connected\"}\n".into(),
        "{\"result\":\"connected\"}".into(),
    ] {
        {
            let mut g = svc.state.lock().unwrap();
            g.accounts_mode = ReplyMode::Normal;
            g.accounts_json = json!({"accounts": [default_his_row("none", Some(HIS_CLIENT_MARKER))]});
            g.connect_mode = ReplyMode::Raw(raw);
        }
        let start = call(on.addr, "POST", "/api/mail/accounts/his/connect", &owner_write(), "").await;
        assert_eq!(start.status, 200);
        let (_, q) = parse_auth_url(start.json()["url"].as_str().unwrap());
        let back = call(
            on.addr,
            "GET",
            &format!("/api/mail/google/back?code={CODE_MARKER}&state={}", q["state"]),
            &nav_headers(ADMIN),
            "",
        )
        .await;
        assert_eq!(back.location(), Some("/#/settings/accounts-ai?mail=his&result=service"));
        assert_no_secrets_anywhere(
            &on.all_logs(),
            &[SECRET_MARKER, CLIENT_SECRET_MARKER, CODE_MARKER, &q["state"]],
            "logs after lying connect",
        );
    }
}

#[tokio::test]
async fn not_here_ends_the_try_without_using_code_or_leaking_whether_known() {
    let data = tempfile::tempdir().unwrap();
    accounts_seed(data.path());
    let svc = FakeMailService::start().await;
    let on = Front::start(data.path(), Some(&svc.socket_path)).await;

    let start_one = || async {
        let r = call(on.addr, "POST", "/api/mail/accounts/his/connect", &owner_write(), "").await;
        assert_eq!(r.status, 200);
        let (_, q) = parse_auth_url(r.json()["url"].as_str().unwrap());
        q["state"].clone()
    };
    let signed_out_nav = &[
        ("sec-fetch-site", "cross-site"),
        ("sec-fetch-mode", "navigate"),
        ("sec-fetch-dest", "document"),
    ];

    // 1. Underlying `none`: waiting -> signed-out not_here -> none -> second return same shape / too_old for owner.
    let s1 = start_one().await;
    let before = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(before.json()["accounts"][0]["state"], "waiting");

    svc.clear_received();
    let first = call(
        on.addr,
        "GET",
        &format!("/api/mail/google/back?code={CODE_MARKER}&state={s1}"),
        signed_out_nav,
        "",
    )
    .await;
    assert_eq!(first.status, 303);
    assert_eq!(first.location(), Some("/#/settings/accounts-ai?result=not_here"));
    assert_eq!(first.referrer_policy(), Some("no-referrer"));
    assert_eq!(first.cache_control(), Some("no-store"));
    assert!(first.body.is_empty());
    assert!(
        svc.received().is_empty(),
        "not_here must not pass code to the mail service"
    );

    let after = call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(after.json()["accounts"][0]["state"], "none");

    svc.clear_received();
    let second_out = call(
        on.addr,
        "GET",
        &format!("/api/mail/google/back?code={CODE_MARKER}&state={s1}"),
        signed_out_nav,
        "",
    )
    .await;
    assert_eq!(second_out.status, 303);
    assert_eq!(second_out.location(), first.location());
    assert_eq!(second_out.body, first.body);
    let second_owner = call(
        on.addr,
        "GET",
        &format!("/api/mail/google/back?code={CODE_MARKER}&state={s1}"),
        &nav_headers(ADMIN),
        "",
    )
    .await;
    assert_eq!(second_owner.status, 303);
    assert_eq!(second_owner.location(), Some("/#/settings/accounts-ai?result=too_old"));
    assert!(svc.received().is_empty());

    // 2. Underlying `ended`: waiting -> other-account not_here -> ended -> second return too_old for owner.
    svc.state.lock().unwrap().accounts_json = json!({
        "accounts": [default_his_row("ended", Some(HIS_CLIENT_MARKER))]
    });
    let s2 = start_one().await;
    assert_eq!(
        call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await.json()["accounts"][0]["state"],
        "waiting"
    );
    svc.clear_received();
    let other_ret = call(
        on.addr,
        "GET",
        &format!("/api/mail/google/back?code={CODE_MARKER}&state={s2}"),
        &nav_headers(OTHER_ADMIN),
        "",
    )
    .await;
    assert_eq!(other_ret.status, 303);
    assert_eq!(other_ret.location(), Some("/#/settings/accounts-ai?result=not_here"));
    assert!(svc.received().is_empty());
    assert_eq!(
        call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await.json()["accounts"][0]["state"],
        "ended"
    );
    assert_eq!(
        call(
            on.addr,
            "GET",
            &format!("/api/mail/google/back?code={CODE_MARKER}&state={s2}"),
            &nav_headers(ADMIN),
            "",
        )
        .await
        .location(),
        Some("/#/settings/accounts-ai?result=too_old")
    );

    // 3. Unknown or already-used state returning not_here leaves a different active try untouched.
    let s_live = start_one().await;
    let unknown_ret = call(
        on.addr,
        "GET",
        "/api/mail/google/back?code=c&state=unknown-state",
        signed_out_nav,
        "",
    )
    .await;
    assert_eq!(unknown_ret.status, first.status);
    assert_eq!(unknown_ret.location(), first.location());
    assert_eq!(unknown_ret.body, first.body);
    let used_ret = call(
        on.addr,
        "GET",
        &format!("/api/mail/google/back?code=c&state={s2}"),
        signed_out_nav,
        "",
    )
    .await;
    assert_eq!(used_ret.status, first.status);
    assert_eq!(used_ret.location(), first.location());
    assert_eq!(
        call(on.addr, "GET", "/api/mail/accounts", &owner_read(), "").await.json()["accounts"][0]["state"],
        "waiting"
    );
    assert_ne!(s_live, s2);
    assert_no_secrets_anywhere(&on.all_logs(), &[CODE_MARKER, &s1, &s2, &s_live], "logs after not_here");
}

#[tokio::test]
async fn restart_clears_all_in_memory_state() {
    let data = tempfile::tempdir().unwrap();
    accounts_seed(data.path());
    let svc = FakeMailService::start().await;

    let first = Front::start(data.path(), Some(&svc.socket_path)).await;
    let start = call(first.addr, "POST", "/api/mail/accounts/his/connect", &owner_write(), "").await;
    assert_eq!(start.status, 200);
    let (_, q) = parse_auth_url(start.json()["url"].as_str().unwrap());
    let state = q["state"].clone();
    drop(first);

    // Second server instance with service silent: no cached snapshot, pending state gone.
    svc.state.lock().unwrap().accounts_mode = ReplyMode::Silent;
    let second = Front::start(data.path(), Some(&svc.socket_path)).await;
    let accts = call(second.addr, "GET", "/api/mail/accounts", &owner_read(), "").await;
    assert_eq!(accts.status, 200);
    let a = &accts.json()["accounts"][0];
    assert_eq!(a["state"], "unknown");
    assert!(a["last"].is_null());
    assert!(a["checkedAt"].is_null());
    assert!(a["address"].is_null());
    assert!(a["lastTry"].is_null());

    let back = call(
        second.addr,
        "GET",
        &format!("/api/mail/google/back?code=c&state={state}"),
        &nav_headers(ADMIN),
        "",
    )
    .await;
    assert_eq!(back.location(), Some("/#/settings/accounts-ai?result=too_old"));
}
