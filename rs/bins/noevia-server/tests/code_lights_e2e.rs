//! End-to-end synthetic integration tests for `GET /api/code/threads/lights` (`code_lights.rs`).
//!
//! Synthetic SQLite fixtures and ephemeral loopback mock upstreams only — zero real Diary,
//! Novie, or personal data touched.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use noevia_server::code_lights::{
    ACCOUNT_ENV, ENABLE_ENV, ORCHESTRATION_PROTOCOL_HEADER, ROUTE_PATH, TIMEOUT_MS_ENV, TOKEN_ENV,
    UPSTREAM_ENV, UPSTREAM_LIGHTS_PATH,
};
use noevia_server::config::Config;
use serde_json::{json, Value};
use server_store::rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

const OWNER_A: &str = "00000000-0000-4000-8000-0000000000a1";
const OTHER_ADMIN: &str = "00000000-0000-4000-8000-0000000000b2";
const MEMBER: &str = "00000000-0000-4000-8000-0000000000c3";

const COOKIE_OWNER: &str = "cowork_session=qa-cl-owner; cowork_csrf=csrf";
const COOKIE_OTHER_ADMIN: &str = "cowork_session=qa-cl-other-admin; cowork_csrf=csrf";
const COOKIE_MEMBER: &str = "cowork_session=qa-cl-member; cowork_csrf=csrf";
const SVC_ORCH_READ_OWNER: &str = "nvs_qa-cl-orch-read-owner";
const SVC_ORCH_READ_MEMBER: &str = "nvs_qa-cl-orch-read-member";
const SVC_CHAT_OWNER: &str = "nvs_qa-cl-chat-owner";
const UPSTREAM_SECRET_TOKEN: &str = "synth-code-box-lights-bearer";
const DAY_MS: i64 = 86_400_000;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn sha256_hex(s: &str) -> String {
    let mut h = Sha256::new();
    h.update(s.as_bytes());
    let mut out = String::with_capacity(64);
    for b in h.finalize() {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

struct Reply {
    status: u16,
    headers: HashMap<String, String>,
    body: String,
}

impl Reply {
    fn hdr(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

async fn send(addr: SocketAddr, method: &str, target: &str, headers: &[(&str, &str)]) -> Reply {
    let mut raw = format!("{method} {target} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    for (k, v) in headers {
        raw.push_str(&format!("{k}: {v}\r\n"));
    }
    raw.push_str("\r\n");
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.write_all(raw.as_bytes()).await.unwrap();
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), s.read_to_end(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap();
    let mut lines = head.split("\r\n");
    let status: u16 = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let mut map = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            map.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    Reply {
        status,
        headers: map,
        body: body.to_owned(),
    }
}

fn seed_db(dir: &Path, taint_owner: bool) {
    std::fs::write(dir.join("secrets.key"), [0x55u8; 32]).unwrap();
    let db_p = server_store::db_path(dir);
    if let Some(parent) = db_p.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let db = Connection::open(&db_p).unwrap();
    db.execute_batch(include_str!(
        "../../../crates/server-store/tests/fixtures/node-schema.sql"
    ))
    .unwrap();
    let n = now_ms();
    for (id, role, tok) in [
        (OWNER_A, "admin", "qa-cl-owner"),
        (OTHER_ADMIN, "admin", "qa-cl-other-admin"),
        (MEMBER, "member", "qa-cl-member"),
    ] {
        db.execute(
            "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) VALUES(?1,?1,?1,'Synthetic',?2,'x',?1,1,1)",
            (id, role),
        )
        .unwrap();
        db.execute(
            "INSERT INTO sessions VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1')",
            (sha256_hex(tok), id, sha256_hex("csrf"), n, n + DAY_MS),
        )
        .unwrap();
    }

    for (grant_id, user_id, client_name, tok) in [
        (
            "qa-cl-svc-orch-owner",
            OWNER_A,
            "service:code-lights:orchestration:read",
            SVC_ORCH_READ_OWNER,
        ),
        (
            "qa-cl-svc-orch-member",
            MEMBER,
            "service:code-lights:orchestration:read",
            SVC_ORCH_READ_MEMBER,
        ),
        (
            "qa-cl-svc-chat-owner",
            OWNER_A,
            "service:chat-only:chat",
            SVC_CHAT_OWNER,
        ),
    ] {
        db.execute(
            "INSERT INTO device_grants VALUES(?1,?2,?3,?4,?4,?5,'127.0.0.1','svc')",
            (grant_id, user_id, client_name, n, n + DAY_MS),
        )
        .unwrap();
        db.execute(
            "INSERT INTO device_tokens VALUES(?1,?2,'access',?3,?4,NULL,NULL)",
            (sha256_hex(tok), grant_id, n, n + DAY_MS),
        )
        .unwrap();
    }

    if taint_owner {
        let udir = dir.join("users").join(OWNER_A);
        std::fs::create_dir_all(&udir).unwrap();
        std::fs::write(
            udir.join("hermes-diary-tainted.json"),
            serde_json::to_string(&json!({
                "version": 3,
                "taint": {
                    "tainted": true,
                    "firstTaintedAtMs": n - 60_000,
                    "lastReadAtMs": n - 60_000,
                    "minClearAtMs": n + DAY_MS,
                    "lastGrantId": "grant-synth",
                    "lastTokenId": "tok-synth",
                    "clearedAtMs": null
                }
            }))
            .unwrap(),
        )
        .unwrap();
    }
}

#[derive(Clone)]
enum MockMode {
    Live(Value),
    Status(StatusCode),
    Hang(Duration),
}

struct MockUpstream {
    addr: SocketAddr,
    mode: Arc<Mutex<MockMode>>,
    hits: Arc<AtomicUsize>,
    seen_auth: Arc<Mutex<Option<String>>>,
    seen_proto: Arc<Mutex<Option<String>>>,
    shutdown: Option<oneshot::Sender<()>>,
}

impl MockUpstream {
    async fn start(initial: MockMode) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mode = Arc::new(Mutex::new(initial));
        let hits = Arc::new(AtomicUsize::new(0));
        let seen_auth = Arc::new(Mutex::new(None));
        let seen_proto = Arc::new(Mutex::new(None));

        let m = Arc::clone(&mode);
        let h = Arc::clone(&hits);
        let sa = Arc::clone(&seen_auth);
        let sp = Arc::clone(&seen_proto);

        let router = Router::new().route(
            UPSTREAM_LIGHTS_PATH,
            get(move |req: Request<Body>| {
                let m = Arc::clone(&m);
                let h = Arc::clone(&h);
                let sa = Arc::clone(&sa);
                let sp = Arc::clone(&sp);
                async move {
                    h.fetch_add(1, Ordering::SeqCst);
                    *sa.lock().unwrap() = req
                        .headers()
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned);
                    *sp.lock().unwrap() = req
                        .headers()
                        .get(ORCHESTRATION_PROTOCOL_HEADER)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned);

                    let current = m.lock().unwrap().clone();
                    match current {
                        MockMode::Live(val) => Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Body::from(val.to_string()))
                            .unwrap(),
                        MockMode::Status(st) => Response::builder()
                            .status(st)
                            .header(header::CONTENT_TYPE, "text/plain")
                            .body(Body::from("upstream failure detail secret-host:3773"))
                            .unwrap(),
                        MockMode::Hang(dur) => {
                            tokio::time::sleep(dur).await;
                            Response::builder()
                                .status(StatusCode::OK)
                                .body(Body::from("{}"))
                                .unwrap()
                        }
                    }
                }
            }),
        );

        let (tx, rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await;
        });

        Self {
            addr,
            mode,
            hits,
            seen_auth,
            seen_proto,
            shutdown: Some(tx),
        }
    }

    fn set_mode(&self, next: MockMode) {
        *self.mode.lock().unwrap() = next;
    }

    fn stop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

async fn boot_server(data_dir: &Path, extra: &[(&str, &str)]) -> (SocketAddr, oneshot::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mut env: HashMap<String, String> = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM".into(), "http://127.0.0.1:9".into()),
        ("UI_DATA_DIR".into(), data_dir.display().to_string()),
        ("NOEVIA_FEATURE_NATIVE_CLIENT_AUTH".into(), "true".into()),
        ("PUBLIC_ORIGIN".into(), format!("http://{addr}")),
        (
            "NOEVIA_START_ID".into(),
            "11111111111111111111111111111111".into(),
        ),
        ("NOEVIA_HERMES_DIARY_BRIDGE".into(), "1".into()),
        ("NOEVIA_HERMES_DIARY_ALLOW_LOOPBACK".into(), "1".into()),
        ("NOEVIA_HERMES_DIARY_ALLOWED_IPS".into(), "127.0.0.1".into()),
    ]);
    for (k, v) in extra {
        env.insert((*k).to_owned(), (*v).to_owned());
    }
    let config = Config::from_lookup(|k| env.get(k).cloned()).unwrap();
    let app = noevia_server::App::new(config);
    let router = noevia_server::router(Arc::clone(&app));
    let (tx, rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<noevia_server::serve::Conn>(),
        )
        .with_graceful_shutdown(async {
            let _ = rx.await;
        })
        .await;
    });
    (addr, tx)
}

#[tokio::test]
async fn code_lights_disabled_by_default_returns_404_no_store() {
    let dir = tempfile::tempdir().unwrap();
    seed_db(dir.path(), false);
    let (addr, _stop) = boot_server(dir.path(), &[]).await;

    let res = send(
        addr,
        "GET",
        ROUTE_PATH,
        &[("Cookie", COOKIE_OWNER), ("Sec-Fetch-Site", "same-origin")],
    )
    .await;
    assert_eq!(res.status, 404);
    assert_eq!(res.hdr("cache-control"), Some("no-store"));
}

#[tokio::test]
async fn code_lights_auth_methods_title_strip_distinct_states_and_never_caches_working() {
    let dir = tempfile::tempdir().unwrap();
    seed_db(dir.path(), false);

    let live_payload = json!({
        "environmentId": "env-code-01",
        "extraSecret": "DO_NOT_LEAK_TOP",
        "threads": [
            {
                "source": "code",
                "id": "thr-work-1",
                "title": "CANARY_SECRET_TITLE_SHOULD_BE_STRIPPED",
                "state": "working",
                "since": "2026-12-31T12:00:00Z",
                "seq": 10,
                "branch": "secret/branch"
            },
            {
                "source": "code",
                "id": "thr-fail-1",
                "title": "CANARY_FAILED_TITLE",
                "state": "failed",
                "since": "2026-12-31T12:01:00Z",
                "seq": 11
            },
            {
                "source": "code",
                "id": "thr-stuck-1",
                "title": "CANARY_STUCK_TITLE",
                "state": "stuck",
                "since": "2026-12-31T12:02:00Z",
                "seq": 12
            },
            {
                "source": "code",
                "id": "thr-needs-1",
                "title": "CANARY_NEEDS_TITLE",
                "state": "needs",
                "since": "2026-12-31T12:03:00Z",
                "seq": 13
            }
        ]
    });

    let mut mock = MockUpstream::start(MockMode::Live(live_payload)).await;
    let upstream_url = format!("http://{}", mock.addr);
    let (addr, _stop) = boot_server(
        dir.path(),
        &[
            (ENABLE_ENV, "1"),
            (UPSTREAM_ENV, &upstream_url),
            (ACCOUNT_ENV, OWNER_A),
            (TOKEN_ENV, UPSTREAM_SECRET_TOKEN),
            (TIMEOUT_MS_ENV, "150"),
        ],
    )
    .await;

    // 1. Unauthenticated -> 401 no-store.
    let anon = send(addr, "GET", ROUTE_PATH, &[]).await;
    assert_eq!(anon.status, 401);
    assert_eq!(anon.hdr("cache-control"), Some("no-store"));

    // 2. Non-owner admin, member, member orchestration:read token, and wrong-scope chat token -> 403.
    let other_admin = send(
        addr,
        "GET",
        ROUTE_PATH,
        &[("Cookie", COOKIE_OTHER_ADMIN), ("Sec-Fetch-Site", "same-origin")],
    )
    .await;
    assert_eq!(other_admin.status, 403);

    let member = send(
        addr,
        "GET",
        ROUTE_PATH,
        &[("Cookie", COOKIE_MEMBER), ("Sec-Fetch-Site", "same-origin")],
    )
    .await;
    assert_eq!(member.status, 403);

    let member_svc = send(
        addr,
        "GET",
        ROUTE_PATH,
        &[("Authorization", &format!("Bearer {SVC_ORCH_READ_MEMBER}"))],
    )
    .await;
    assert_eq!(member_svc.status, 403);

    let wrong_scope = send(
        addr,
        "GET",
        ROUTE_PATH,
        &[("Authorization", &format!("Bearer {SVC_CHAT_OWNER}"))],
    )
    .await;
    assert_eq!(wrong_scope.status, 403);

    // 3. Non-GET methods -> 405 with Allow: GET and no-store.
    for method in ["POST", "DELETE", "HEAD"] {
        let m_res = send(
            addr,
            method,
            ROUTE_PATH,
            &[("Cookie", COOKIE_OWNER), ("Sec-Fetch-Site", "same-origin")],
        )
        .await;
        assert_eq!(m_res.status, 405, "{method} must return 405");
        assert_eq!(m_res.hdr("allow"), Some("GET"));
        assert_eq!(m_res.hdr("cache-control"), Some("no-store"));
    }

    assert_eq!(mock.hits.load(Ordering::SeqCst), 0);

    // 4. Signed-in owner succeeds: title-free, distinct failed/stuck, no-store, no upstream token echo.
    let owner_ok = send(
        addr,
        "GET",
        ROUTE_PATH,
        &[("Cookie", COOKIE_OWNER), ("Sec-Fetch-Site", "same-origin")],
    )
    .await;
    assert_eq!(owner_ok.status, 200);
    assert_eq!(owner_ok.hdr("cache-control"), Some("no-store"));
    assert_eq!(owner_ok.hdr("x-content-type-options"), Some("nosniff"));
    assert!(!owner_ok.body.contains("CANARY_"));
    assert!(!owner_ok.body.contains("DO_NOT_LEAK"));
    assert!(!owner_ok.body.contains("secret/branch"));
    assert!(!owner_ok.body.contains("\"title\""));
    assert!(!owner_ok.body.contains(UPSTREAM_SECRET_TOKEN));

    assert_eq!(
        mock.seen_auth.lock().unwrap().as_deref(),
        Some(format!("Bearer {UPSTREAM_SECRET_TOKEN}").as_str())
    );
    assert_eq!(mock.seen_proto.lock().unwrap().as_deref(), Some("2"));

    let parsed = owner_ok.json();
    assert_eq!(parsed["ok"], json!(true));
    assert_eq!(parsed["state"], json!("live"));
    assert_eq!(parsed["freshness"], json!("live"));
    assert_eq!(parsed["environmentId"], json!("env-code-01"));
    let rows = parsed["threads"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(
        rows[0],
        json!({ "source": "code", "id": "thr-needs-1", "state": "needs", "since": "2026-12-31T12:03:00Z", "seq": 13 })
    );
    assert_eq!(
        rows[1],
        json!({ "source": "code", "id": "thr-stuck-1", "state": "stuck", "since": "2026-12-31T12:02:00Z", "seq": 12 })
    );
    assert_eq!(
        rows[2],
        json!({ "source": "code", "id": "thr-fail-1", "state": "failed", "since": "2026-12-31T12:01:00Z", "seq": 11 })
    );
    assert_eq!(
        rows[3],
        json!({ "source": "code", "id": "thr-work-1", "state": "working", "since": "2026-12-31T12:00:00Z", "seq": 10 })
    );

    // 5. Admin `orchestration:read` service token also succeeds with the exact same title-free payload.
    let svc_ok = send(
        addr,
        "GET",
        ROUTE_PATH,
        &[("Authorization", &format!("Bearer {SVC_ORCH_READ_OWNER}"))],
    )
    .await;
    assert_eq!(svc_ok.status, 200);
    assert_eq!(svc_ok.hdr("cache-control"), Some("no-store"));
    assert_eq!(svc_ok.json(), parsed);

    // 6. Immediately flip upstream to 502 / 503 / 504 / timeout / unreachable:
    // MUST map strictly to state="unknown", freshness="stale", threads=[] (NEVER cached "working"!).
    for (mode, expected_status) in [
        (MockMode::Status(StatusCode::BAD_GATEWAY), 502u16),
        (MockMode::Status(StatusCode::SERVICE_UNAVAILABLE), 503u16),
        (MockMode::Status(StatusCode::GATEWAY_TIMEOUT), 504u16),
        (MockMode::Hang(Duration::from_millis(600)), 504u16),
    ] {
        mock.set_mode(mode);
        let err_res = send(
            addr,
            "GET",
            ROUTE_PATH,
            &[("Cookie", COOKIE_OWNER), ("Sec-Fetch-Site", "same-origin")],
        )
        .await;
        assert_eq!(err_res.status, expected_status);
        assert_eq!(err_res.hdr("cache-control"), Some("no-store"));
        assert!(!err_res.body.contains("secret-host"));
        assert!(!err_res.body.contains("working"));
        assert_eq!(
            err_res.json(),
            json!({
                "ok": false,
                "state": "unknown",
                "freshness": "stale",
                "environmentId": null,
                "threads": []
            })
        );
    }

    // 7. Stop mock upstream completely (connection refused / unreachable) -> 502 unknown + stale.
    mock.stop();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let down_res = send(
        addr,
        "GET",
        ROUTE_PATH,
        &[("Cookie", COOKIE_OWNER), ("Sec-Fetch-Site", "same-origin")],
    )
    .await;
    assert_eq!(down_res.status, 502);
    assert_eq!(down_res.hdr("cache-control"), Some("no-store"));
    assert!(!down_res.body.contains("127.0.0.1"));
    assert!(!down_res.body.contains("working"));
    assert_eq!(
        down_res.json(),
        json!({
            "ok": false,
            "state": "unknown",
            "freshness": "stale",
            "environmentId": null,
            "threads": []
        })
    );
}

#[tokio::test]
async fn code_lights_blocked_when_diary_tainted_with_zero_upstream_hits() {
    let dir = tempfile::tempdir().unwrap();
    seed_db(dir.path(), true);

    let mock = MockUpstream::start(MockMode::Live(json!({
        "environmentId": "env-code-01",
        "threads": []
    })))
    .await;
    let upstream_url = format!("http://{}", mock.addr);
    let (addr, _stop) = boot_server(
        dir.path(),
        &[
            (ENABLE_ENV, "1"),
            (UPSTREAM_ENV, &upstream_url),
            (ACCOUNT_ENV, OWNER_A),
        ],
    )
    .await;

    let res = send(
        addr,
        "GET",
        ROUTE_PATH,
        &[("Cookie", COOKIE_OWNER), ("Sec-Fetch-Site", "same-origin")],
    )
    .await;
    assert_eq!(res.status, 403);
    assert_eq!(mock.hits.load(Ordering::SeqCst), 0);
}
