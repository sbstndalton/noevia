//! Integration tests for Goal Item 66(b) Slice 3:
//! standalone fail-closed Axum dry-run & audit handler layer in `noevia_server::admin_checker`.
//!
//! Synthetic accounts and local in-memory judges only; ZERO OS execution, ZERO `sudo`,
//! ZERO network calls, ZERO Diary access.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{header, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::admin_checker::{
    admin_checker_router, AdminCheckerConfig, AdminCheckerError, AdminCheckerHttpState,
    AdminCheckerState, CommandJudge, CommandSpec, GuardPolicyVersion, JudgeVerdict,
    ADMIN_CHECKER_CSP, ADMIN_CHECKER_ENV, MAX_ADMIN_CHECK_BODY_BYTES, MAX_AUDIT_ENTRIES,
    MAX_AUDIT_PAGE_LIMIT,
};
use noevia_server::config::Config;
use noevia_server::identity::IdentityLayer;
use serde_json::Value;
use server_store::rusqlite::Connection;
use sha2::{Digest as _, Sha256};
use tower::ServiceExt as _;

const SCHEMA: &str = include_str!("../../../crates/server-store/tests/fixtures/node-schema.sql");
const OWNER_ID: &str = "cccccccc-3333-4ccc-8ccc-cccccccccccc";
const OTHER_ADMIN_ID: &str = "bbbbbbbb-2222-4bbb-8bbb-bbbbbbbbbbbb";
const MEMBER_ID: &str = "aaaaaaaa-1111-4aaa-8aaa-aaaaaaaaaaaa";
const OWN_ORIGIN: &str = "https://checker.example.test";
const EVIL_ORIGIN: &str = "https://evil.example.test";
const COOKIE_OWNER: &str = "__Host-noevia_session=ac-owner-sess; __Host-noevia_csrf=ac-csrf";
const COOKIE_DISABLED_ADMIN: &str = "__Host-noevia_session=ac-disabled-sess; __Host-noevia_csrf=ac-csrf";
const COOKIE_OTHER_ADMIN: &str = "__Host-noevia_session=ac-admin2-sess; __Host-noevia_csrf=ac-csrf";
const COOKIE_MEMBER: &str = "__Host-noevia_session=ac-member-sess; __Host-noevia_csrf=ac-csrf";
const DEVICE_TOKEN: &str = "nva_ac-device-token-0001";
const SERVICE_TOKEN: &str = "nvs_ac-service-token-0001";
const LEGACY_TOKEN: &str = "ac-legacy-bearer-token-0123456789";
const DAY_MS: i64 = 86_400_000;

/// Serializes mutations of process-global `NOEVIA_ADMIN_CHECKER` across tests in this binary
/// without holding a `std::sync::MutexGuard` across `.await`.
static ENV_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct EnvGuard {
    _lock: tokio::sync::MutexGuard<'static, ()>,
    prev: Option<String>,
}

impl EnvGuard {
    async fn set(value: Option<&str>) -> Self {
        let lock = ENV_LOCK.lock().await;
        let prev = std::env::var(ADMIN_CHECKER_ENV).ok();
        match value {
            Some(v) => std::env::set_var(ADMIN_CHECKER_ENV, v),
            None => std::env::remove_var(ADMIN_CHECKER_ENV),
        }
        Self { _lock: lock, prev }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(v) => std::env::set_var(ADMIN_CHECKER_ENV, v),
            None => std::env::remove_var(ADMIN_CHECKER_ENV),
        }
    }
}

fn sha256_hex(input: &str) -> String {
    Sha256::digest(input.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

struct CountingJudge {
    verdict: Mutex<JudgeVerdict>,
    calls: AtomicUsize,
}

impl CountingJudge {
    fn allow() -> Self {
        Self {
            verdict: Mutex::new(JudgeVerdict::Allow),
            calls: AtomicUsize::new(0),
        }
    }

    fn set_verdict(&self, verdict: JudgeVerdict) {
        *self.verdict.lock().unwrap() = verdict;
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl CommandJudge for CountingJudge {
    fn judge(
        &self,
        _cmd: &CommandSpec,
        _policy: &GuardPolicyVersion,
    ) -> Result<JudgeVerdict, AdminCheckerError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(self.verdict.lock().unwrap().clone())
    }
}

fn seed_auth_db(data_dir: &Path) -> Connection {
    let db = Connection::open(data_dir.join("cowork.db")).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    let now = noevia_server::identity::now_ms();
    for (uid, name, role, sess) in [
        (OWNER_ID, "owner", "admin", "ac-owner-sess"),
        (OTHER_ADMIN_ID, "admin2", "admin", "ac-admin2-sess"),
        (MEMBER_ID, "member", "member", "ac-member-sess"),
    ] {
        db.execute(
            "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) VALUES(?1,?2,?2,'Synthetic',?3,'x',?1,1,1)",
            (uid, name, role),
        )
        .unwrap();
        db.execute(
            "INSERT INTO sessions VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1')",
            (sha256_hex(sess), uid, sha256_hex("ac-csrf"), now, now + DAY_MS),
        )
        .unwrap();
    }
    // Disabled admin user session (must fail closed 401).
    db.execute(
        "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,disabled_at,created_at,updated_at) VALUES('dddddddd-4444-4ddd-8ddd-dddddddddddd','disabled-admin','disabled-admin','Disabled','admin','x','dddddddd-4444-4ddd-8ddd-dddddddddddd',?1,1,1)",
        [now],
    )
    .unwrap();
    db.execute(
        "INSERT INTO sessions VALUES(?1,'dddddddd-4444-4ddd-8ddd-dddddddddddd',?2,?3,?3,?4,'ua','127.0.0.1')",
        (sha256_hex("ac-disabled-sess"), sha256_hex("ac-csrf"), now, now + DAY_MS),
    )
    .unwrap();
    // Admin native device grant (must NOT be accepted).
    db.execute(
        "INSERT INTO device_grants VALUES('ac-dev-grant',?1,'Mac',?2,?2,?3,'127.0.0.1','ua')",
        (OWNER_ID, now, now + DAY_MS),
    )
    .unwrap();
    db.execute(
        "INSERT INTO device_tokens VALUES(?1,'ac-dev-grant','access',?2,?3,NULL,NULL)",
        (sha256_hex(DEVICE_TOKEN), now, now + DAY_MS),
    )
    .unwrap();
    // Service grant (must NOT be accepted).
    db.execute(
        "INSERT INTO device_grants VALUES('ac-svc-grant',?1,'service:chat',?2,?2,?3,'127.0.0.1','ua')",
        (OWNER_ID, now, now + DAY_MS),
    )
    .unwrap();
    db.execute(
        "INSERT INTO device_tokens VALUES(?1,'ac-svc-grant','access',?2,?3,NULL,NULL)",
        (sha256_hex(SERVICE_TOKEN), now, now + DAY_MS),
    )
    .unwrap();
    db
}

fn build_identity(data_dir: &Path, public_origin: Option<&str>) -> Arc<IdentityLayer> {
    let mut env: HashMap<String, String> = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM".into(), "http://127.0.0.1:9".into()),
        ("UI_DATA_DIR".into(), data_dir.display().to_string()),
        ("NOEVIA_FEATURE_NATIVE_CLIENT_AUTH".into(), "1".into()),
        ("LEGACY_AUTH_COMPAT".into(), "true".into()),
        ("UI_AUTH_TOKEN".into(), LEGACY_TOKEN.into()),
    ]);
    if let Some(origin) = public_origin {
        env.insert("PUBLIC_ORIGIN".into(), origin.to_owned());
    }
    let cfg = Config::from_lookup(|k| env.get(k).cloned()).unwrap();
    Arc::new(IdentityLayer::new(&cfg))
}

struct Harness {
    _dir: tempfile::TempDir,
    checker: Arc<Mutex<AdminCheckerState>>,
    judge: Arc<CountingJudge>,
    identity: Arc<IdentityLayer>,
}

impl Harness {
    fn new(checker_enabled: bool, public_origin: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("ui-data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let _db = seed_auth_db(&data_dir);
        let identity = build_identity(&data_dir, public_origin);
        let checker = Arc::new(Mutex::new(AdminCheckerState::new(
            AdminCheckerConfig {
                enabled: checker_enabled,
            },
            GuardPolicyVersion::default_v1().unwrap(),
        )));
        let judge = Arc::new(CountingJudge::allow());
        Self {
            _dir: dir,
            checker,
            judge,
            identity,
        }
    }

    fn router(&self, owner_pin: Option<&str>) -> axum::Router {
        let mut state = AdminCheckerHttpState::new(
            Arc::clone(&self.checker),
            Arc::clone(&self.judge),
            Arc::clone(&self.identity),
        );
        if let Some(id) = owner_pin {
            state = state.with_owner_user_id(id);
        }
        admin_checker_router(state)
    }
}

fn assert_strict_headers(res: &Response<Body>) {
    let h = res.headers();
    assert_eq!(
        h.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        h.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert_eq!(
        h.get(header::X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        h.get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(ADMIN_CHECKER_CSP)
    );
    assert_eq!(
        h.get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    assert_eq!(
        h.get("cross-origin-resource-policy")
            .and_then(|v| v.to_str().ok()),
        Some("same-origin")
    );
    assert_eq!(
        h.get("x-noevia-api").and_then(|v| v.to_str().ok()),
        Some("1")
    );
    assert_eq!(
        h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("application/json")
    );
}

async fn send(router: &axum::Router, req: Request<Body>) -> (StatusCode, String, Value) {
    let res = router.clone().oneshot(req).await.unwrap();
    assert_strict_headers(&res);
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let json = serde_json::from_str(&text).unwrap_or(Value::Null);
    (status, text, json)
}

fn owner_dry_run_req(body: &str) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/dry-run")
        .header(header::COOKIE, COOKIE_OWNER)
        .header("x-csrf-token", "ac-csrf")
        .header(header::ORIGIN, OWN_ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_owned()))
        .unwrap()
}

fn owner_audit_req(uri: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(uri)
        .header(header::COOKIE, COOKIE_OWNER)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn feature_off_by_default_and_invalid_env_fail_closed_404() {
    let harness = Harness::new(true, Some(OWN_ORIGIN));
    let router = harness.router(None);

    for env_val in [None, Some(""), Some("0"), Some("true"), Some(" 1")] {
        let _guard = EnvGuard::set(env_val).await;
        let (st_dry, _, _) = send(
            &router,
            owner_dry_run_req(r#"{"program":"uptime","args":[],"cwd":"/"}"#),
        )
        .await;
        assert_eq!(st_dry, StatusCode::NOT_FOUND, "env={env_val:?}");

        let (st_audit, _, _) = send(&router, owner_audit_req("/audit")).await;
        assert_eq!(st_audit, StatusCode::NOT_FOUND, "env={env_val:?}");

        for (m, uri) in [("GET", "/dry-run"), ("OPTIONS", "/dry-run"), ("HEAD", "/audit")] {
            let (st_method, _, _) = send(
                &router,
                Request::builder()
                    .method(m)
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(st_method, StatusCode::NOT_FOUND, "env={env_val:?} {m} {uri}");
        }
    }
    assert_eq!(harness.judge.call_count(), 0);
    assert!(harness.checker.lock().unwrap().audit_log().is_empty());

    // Even when env is "1", a disabled AdminCheckerState still fails closed 404.
    let _guard = EnvGuard::set(Some("1")).await;
    let disabled_harness = Harness::new(false, Some(OWN_ORIGIN));
    let disabled_router = disabled_harness.router(None);
    let (st_dry, _, _) = send(
        &disabled_router,
        owner_dry_run_req(r#"{"program":"uptime","args":[],"cwd":"/"}"#),
    )
    .await;
    assert_eq!(st_dry, StatusCode::NOT_FOUND);
    let (st_audit, _, _) = send(&disabled_router, owner_audit_req("/audit")).await;
    assert_eq!(st_audit, StatusCode::NOT_FOUND);
    assert_eq!(disabled_harness.judge.call_count(), 0);
}

#[tokio::test]
async fn auth_and_csrf_enforced_session_owner_same_origin_only() {
    let _guard = EnvGuard::set(Some("1")).await;
    let harness = Harness::new(true, Some(OWN_ORIGIN));
    let router = harness.router(Some(OWNER_ID));
    let valid_body = r#"{"program":"uptime","args":[],"cwd":"/"}"#;

    // 1. Missing auth -> 401
    let (st, _, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::ORIGIN, OWN_ORIGIN)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(valid_body))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let (st, _, _) = send(
        &router,
        Request::builder()
            .method("GET")
            .uri("/audit")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 2. Bearer / API / Device / Service / Legacy tokens -> 401/403
    for tok in [DEVICE_TOKEN, SERVICE_TOKEN, LEGACY_TOKEN, "bogus-token"] {
        let (st_post, _, _) = send(
            &router,
            Request::builder()
                .method("POST")
                .uri("/dry-run")
                .header(header::AUTHORIZATION, format!("Bearer {tok}"))
                .header(header::ORIGIN, OWN_ORIGIN)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(valid_body))
                .unwrap(),
        )
        .await;
        assert!(
            matches!(st_post, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
            "POST with bearer {tok}: {st_post}"
        );

        let (st_get, _, _) = send(
            &router,
            Request::builder()
                .method("GET")
                .uri("/audit")
                .header(header::AUTHORIZATION, format!("Bearer {tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert!(
            matches!(st_get, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
            "GET with bearer {tok}: {st_get}"
        );
    }

    // 3. Valid owner cookie WITH smuggled Authorization header -> 403
    let (st, _, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::COOKIE, COOKIE_OWNER)
            .header(header::AUTHORIZATION, "Bearer smuggled")
            .header("x-csrf-token", "ac-csrf")
            .header(header::ORIGIN, OWN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(valid_body))
            .unwrap(),
    )
    .await;
    assert!(matches!(st, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN));

    // 4. Non-owner member session -> 403
    let (st, _, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::COOKIE, COOKIE_MEMBER)
            .header("x-csrf-token", "ac-csrf")
            .header(header::ORIGIN, OWN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(valid_body))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _, _) = send(
        &router,
        Request::builder()
            .method("GET")
            .uri("/audit")
            .header(header::COOKIE, COOKIE_MEMBER)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 5. Different admin session when owner_user_id is pinned -> 403
    let (st, _, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::COOKIE, COOKIE_OTHER_ADMIN)
            .header("x-csrf-token", "ac-csrf")
            .header(header::ORIGIN, OWN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(valid_body))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 6. Missing or mismatched CSRF token / cookie -> 403
    for (cookie, csrf) in [
        (COOKIE_OWNER, None),
        (COOKIE_OWNER, Some("wrong-csrf")),
        ("__Host-noevia_session=ac-owner-sess", Some("ac-csrf")),
    ] {
        let mut builder = Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, OWN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(tok) = csrf {
            builder = builder.header("x-csrf-token", tok);
        }
        let (st, _, _) = send(&router, builder.body(Body::from(valid_body)).unwrap()).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "csrf={csrf:?}");
    }

    // 7. Missing Origin, Origin: null, foreign Origin, bad Sec-Fetch-Site -> 403
    for (origin, site) in [
        (None, Some("same-origin")),
        (Some("null"), Some("same-origin")),
        (Some(EVIL_ORIGIN), Some("same-origin")),
        (Some(OWN_ORIGIN), Some("cross-site")),
        (Some(OWN_ORIGIN), Some("same-site")),
        (Some(OWN_ORIGIN), Some("none")),
    ] {
        let mut builder = Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::COOKIE, COOKIE_OWNER)
            .header("x-csrf-token", "ac-csrf")
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(o) = origin {
            builder = builder.header(header::ORIGIN, o);
        }
        if let Some(s) = site {
            builder = builder.header("sec-fetch-site", s);
        }
        let (st, _, _) = send(&router, builder.body(Body::from(valid_body)).unwrap()).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "origin={origin:?} site={site:?}");
    }

    // 8. Cross-origin GET /audit -> 403
    let (st, _, _) = send(
        &router,
        Request::builder()
            .method("GET")
            .uri("/audit")
            .header(header::COOKIE, COOKIE_OWNER)
            .header(header::ORIGIN, EVIL_ORIGIN)
            .header("sec-fetch-site", "cross-site")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // 9. Duplicate security headers -> 403 (both POST /dry-run and GET /audit)
    for (name, v1, v2) in [
        ("origin", OWN_ORIGIN, EVIL_ORIGIN),
        ("sec-fetch-site", "same-origin", "cross-site"),
        ("x-csrf-token", "ac-csrf", "other"),
        ("authorization", "Bearer a", "Bearer b"),
    ] {
        let mut b = Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::COOKIE, COOKIE_OWNER)
            .header(header::CONTENT_TYPE, "application/json");
        if name != "x-csrf-token" {
            b = b.header("x-csrf-token", "ac-csrf");
        }
        if name != "origin" {
            b = b.header(header::ORIGIN, OWN_ORIGIN);
        }
        if name != "sec-fetch-site" {
            b = b.header("sec-fetch-site", "same-origin");
        }
        let (st, _, _) = send(
            &router,
            b.header(name, v1)
                .header(name, v2)
                .body(Body::from(valid_body))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "dup header POST {name}");
    }
    for (name, v1, v2) in [
        ("origin", OWN_ORIGIN, EVIL_ORIGIN),
        ("sec-fetch-site", "same-origin", "cross-site"),
        ("authorization", "Bearer a", "Bearer b"),
    ] {
        let mut b = Request::builder()
            .method("GET")
            .uri("/audit")
            .header(header::COOKIE, COOKIE_OWNER);
        if name != "sec-fetch-site" {
            b = b.header("sec-fetch-site", "same-origin");
        }
        let (st, _, _) = send(&router, b.header(name, v1).header(name, v2).body(Body::empty()).unwrap()).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "dup header GET {name}");
    }

    // 9b. Disabled admin session -> 401
    let (st, _, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::COOKIE, COOKIE_DISABLED_ADMIN)
            .header("x-csrf-token", "ac-csrf")
            .header(header::ORIGIN, OWN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(valid_body))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 10. Unset PUBLIC_ORIGIN fails closed 403 on POST /dry-run
    let unset_harness = Harness::new(true, None);
    let unset_router = unset_harness.router(None);
    let (st, _, _) = send(&unset_router, owner_dry_run_req(valid_body)).await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Zero judge invocations across all rejected auth/CSRF requests.
    assert_eq!(harness.judge.call_count(), 0);
    assert_eq!(unset_harness.judge.call_count(), 0);
}

#[tokio::test]
async fn hard_deny_runs_before_judge_never_escalates_and_redacts_preview() {
    let _guard = EnvGuard::set(Some("1")).await;
    let harness = Harness::new(true, Some(OWN_ORIGIN));
    let router = harness.router(None);

    let diary_path = format!("/var/lib/{}/secret.db", "noevia-diary");
    let diary_zw = format!("/var/lib/noevia-\u{200b}{}/db", "diary");
    let diary_shy = format!("/var/lib/noevia-\u{00ad}{}/db", "diary");
    let novie_ctrl = format!("/{}/nov\x08ie/secret", "home");
    let novie_c1 = format!("/{}/nov\u{0085}ie/secret", "home");
    let home_other = format!("/{}/other", "home");
    let home_alice = format!("/{}/alice", "home");
    let novie_home = format!("/{}/{}/notes.txt", "home", "novie");
    let ssh_path = format!("~/{}/id_ed25519", ".ssh");
    let encoded_ssh = "/tmp/%2e%73%73%68/config";
    let sudoers_path = format!("/etc/{}", "sudoers");

    let cases = [
        ("cat", vec![diary_path.as_str()], "/", "diary_path", "noevia-diary"),
        ("cat", vec![diary_zw.as_str()], "/", "obfuscated_execution", "noevia-diary"),
        ("cat", vec![diary_shy.as_str()], "/", "obfuscated_execution", "noevia-diary"),
        ("cat", vec![novie_ctrl.as_str()], "/", "obfuscated_execution", "novie"),
        ("cat", vec![novie_c1.as_str()], "/", "obfuscated_execution", "novie"),
        ("cat", vec!["novie/secret"], "/home", "protected_private_home", "novie/secret"),
        ("cat", vec!["../novie/secret"], home_other.as_str(), "protected_private_home", "novie/secret"),
        ("dd", vec!["if=novie/secret"], "/home", "protected_private_home", "novie/secret"),
        ("dd", vec!["a=b=novie/secret"], "/home", "protected_private_home", "novie/secret"),
        ("echo", vec![">novie/secret"], "/home", "protected_private_home", "novie/secret"),
        ("echo", vec!["2>novie/secret"], "/home", "protected_private_home", "novie/secret"),
        ("echo", vec!["2> novie/secret"], "/home", "protected_private_home", "novie/secret"),
        ("ls", vec!["ls ~novie foo"], "/", "protected_private_home", "~novie"),
        ("ls", vec![novie_home.as_str()], "/", "protected_private_home", "home/novie"),
        ("cat", vec![ssh_path.as_str()], "/", "ssh_or_auth_config", ".ssh"),
        ("cat", vec![encoded_ssh], "/", "ssh_or_auth_config", "%2e%73%73%68"),
        ("vi", vec![sudoers_path.as_str()], "/", "guard_self_tamper", "sudoers"),
        ("rm", vec!["-rf", "/"], "/", "deletion_guard", ""),
        ("rm", vec!["-rf", "/*"], "/", "deletion_guard", ""),
        ("rm", vec!["-rf", "/home/**"], "/", "deletion_guard", ""),
        ("rm", vec!["-rf", "*"], "/", "deletion_guard", ""),
        ("rm", vec!["-rf", ".."], home_alice.as_str(), "deletion_guard", ""),
        ("rm", vec!["-rf", "/var/backups/db"], "/", "deletion_guard", ""),
        ("rm", vec!["-rf", "/mnt/models/llama.gguf"], "/", "deletion_guard", ""),
        ("mv", vec!["/mnt/models/llama.gguf", "/dev/null"], "/", "deletion_guard", ""),
        ("mv", vec!["/mnt/models/llama.gguf", "/dev/./null"], "/", "deletion_guard", ""),
        ("mv", vec!["/dev/null", "/var/backups/db"], "/", "deletion_guard", ""),
        ("cp", vec!["/dev/null", "/var/backups/db"], "/", "deletion_guard", ""),
        ("cp", vec!["/dev/./null", "/var/backups/db"], "/", "deletion_guard", ""),
        ("cp", vec!["null", "/var/backups/db"], "/dev", "deletion_guard", ""),
        ("cp", vec!["../null", "/var/backups/db"], "/dev/pts", "deletion_guard", ""),
        ("cp", vec!["../dev/null", "/var/backups/db"], "/tmp", "deletion_guard", ""),
        ("dd", vec!["if=/dev/null", "of=/var/backups/db"], "/", "deletion_guard", ""),
        ("dd", vec!["if=/dev/./null", "of=/var/backups/db"], "/", "deletion_guard", ""),
        ("dd", vec!["if=/dev/zero", "of=/var/backups/db"], "/", "deletion_guard", ""),
        ("dd", vec!["if=/dev/random", "of=/var/backups/db"], "/", "deletion_guard", ""),
        ("dd", vec!["if=zero", "of=/var/backups/db"], "/dev", "deletion_guard", ""),
        ("dd", vec!["if=../zero", "of=/var/backups/db"], "/dev/shm", "deletion_guard", ""),
        ("docker", vec!["system", "prune", "-af"], "/", "deletion_guard", ""),
        ("docker", vec!["--log-level", "debug", "system", "prune", "-af"], "/", "deletion_guard", ""),
        ("docker", vec!["buildx", "--builder", "mybuilder", "prune", "-af"], "/", "deletion_guard", ""),
        ("bash", vec!["-c", "id"], "/", "obfuscated_execution", ""),
        ("base64", vec!["-d"], "/", "obfuscated_execution", ""),
    ];

    for (prog, args, cwd, expected_reason, must_not_leak) in cases {
        let payload = serde_json::json!({
            "program": prog,
            "args": args,
            "cwd": cwd,
        })
        .to_string();

        // Repeat 3x to prove HardDeny NEVER escalates even past repeat_threshold (2).
        for attempt in 0..3 {
            let (st, raw_body, json) = send(&router, owner_dry_run_req(&payload)).await;
            assert_eq!(st, StatusCode::OK, "{prog} {args:?} attempt={attempt}");
            assert_eq!(json["ok"], true);
            assert_eq!(json["dry_run"], true);
            assert_eq!(json["executed"], false);
            assert_eq!(json["decision"], "hard_deny");
            assert_eq!(json["outcome"], "hard_deny");
            assert_eq!(json["hard_deny_reason"], expected_reason);
            assert_eq!(json["never_escalated"], true);
            assert_eq!(json["escalated"], false);
            assert!(json["policy_diff"]["active_version"].as_u64() == Some(1));
            if !must_not_leak.is_empty() {
                assert!(
                    !raw_body.to_ascii_lowercase().contains(must_not_leak),
                    "sensitive marker leaked for {prog} {args:?}: {raw_body}"
                );
                assert_eq!(json["preview"]["preview_redacted"], true);
            }
        }
    }
    assert_eq!(harness.judge.call_count(), 0);

    // Non-destructive cases MUST NOT be falsely blocked by deletion guard (must reach judge).
    for (prog, args, cwd) in [
        ("cp", vec!["/var/backups/db", "/dev/null"], "/"),
        ("docker", vec!["logs", "prune"], "/"),
    ] {
        let payload = serde_json::json!({
            "program": prog,
            "args": args,
            "cwd": cwd,
        })
        .to_string();
        let (st, _, json) = send(&router, owner_dry_run_req(&payload)).await;
        assert_eq!(st, StatusCode::OK, "non-destructive {prog} {args:?}");
        assert_eq!(json["decision"], "allow", "false positive on {prog} {args:?}");
    }
    assert_eq!(harness.judge.call_count(), 2);
}

#[tokio::test]
async fn dry_run_allow_ask_owner_policy_diff_and_bounded_redacted_audit() {
    let _guard = EnvGuard::set(Some("1")).await;
    let harness = Harness::new(true, Some(OWN_ORIGIN));
    let router = harness.router(None);

    // Stage a pending v2 policy notice containing a sensitive marker to prove pending_diff_summary is redacted.
    let v2 = GuardPolicyVersion::try_new(
        2,
        "1.1.0",
        2,
        &["novie"],
        &["admin_checker", "auto-mode", "guard-policy", "sudoers"],
        &format!("Audit review mentions /var/lib/noevia-{}/db.", "diary"),
    )
    .unwrap();
    harness
        .checker
        .lock()
        .unwrap()
        .prepare_policy_notice(&v2, 500)
        .unwrap();

    // 1. Safe command -> Allow with exact preview & policy_diff.
    let (st, _, allow_json) = send(
        &router,
        owner_dry_run_req(r#"{"program":"systemctl","args":["status","chronyd"],"cwd":"/"}"#),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(allow_json["decision"], "allow");
    assert_eq!(allow_json["outcome"], "allow");
    assert_eq!(allow_json["dry_run"], true);
    assert_eq!(allow_json["executed"], false);
    assert_eq!(allow_json["preview"]["program"], "systemctl");
    assert_eq!(allow_json["preview"]["args"], serde_json::json!(["status", "chronyd"]));
    assert_eq!(allow_json["preview"]["cwd"], "/");
    assert_eq!(allow_json["preview"]["preview_redacted"], false);
    assert_eq!(allow_json["policy_diff"]["active_version"], 1);
    assert_eq!(allow_json["policy_diff"]["active_semver"], "1.0.0");
    assert_eq!(allow_json["policy_diff"]["pending_version"], 2);
    assert_eq!(allow_json["policy_diff"]["pending_semver"], "1.1.0");
    assert_eq!(allow_json["policy_diff"]["pending_delivered"], false);
    assert_eq!(allow_json["policy_diff"]["pending_diff_summary"], "<redacted>");
    assert_eq!(harness.judge.call_count(), 1);

    // 2. Risky command with secret (`nvs_` & `nva_`) in args & secret / zero-width diary leak in judge reason.
    let secret = "nvs_supersecret1234567890";
    let device_secret = "nva_deviceleak1234567890";
    let diary_leak = format!("/var/lib/noevia-\u{200b}{}/private.db", "diary");
    harness.judge.set_verdict(JudgeVerdict::Block {
        reason: format!("Refused due to {secret}"),
    });
    let risky_body = serde_json::json!({
        "program": "curl",
        "args": ["-H", format!("Authorization: Bearer {secret}"), device_secret],
        "cwd": "/tmp"
    })
    .to_string();

    let (st1, raw1, j1) = send(&router, owner_dry_run_req(&risky_body)).await;
    assert_eq!(st1, StatusCode::OK);
    assert!(!raw1.contains(secret));
    assert!(!raw1.contains(device_secret));
    assert_eq!(j1["decision"], "ask_owner");
    assert_eq!(j1["outcome"], "block");
    assert_eq!(j1["repeat_count"], 1);
    assert_eq!(j1["escalated"], false);
    assert_eq!(j1["preview"]["preview_redacted"], true);
    assert_eq!(j1["preview"]["args"][1], "<redacted>");
    assert_eq!(j1["preview"]["args"][2], "<redacted>");
    assert_eq!(j1["redacted_summary"], "<redacted>");

    // Second exact repeat -> EscalateSingleExact (zero-width obfuscated diary leak in judge reason must redact).
    harness.judge.set_verdict(JudgeVerdict::Block {
        reason: format!("Judge leaked {diary_leak}"),
    });
    let (st2, raw2, j2) = send(&router, owner_dry_run_req(&risky_body)).await;
    assert_eq!(st2, StatusCode::OK);
    assert!(!raw2.contains(secret));
    assert!(!raw2.contains(device_secret));
    assert!(!raw2.contains("noevia-diary"));
    assert_eq!(j2["decision"], "ask_owner");
    assert_eq!(j2["outcome"], "escalate_single_exact");
    assert_eq!(j2["repeat_count"], 2);
    assert_eq!(j2["escalated"], true);
    assert_eq!(j2["redacted_summary"], "<redacted>");

    // 2b. Control-char obfuscated private home in judge reason must also redact.
    harness.judge.set_verdict(JudgeVerdict::Block {
        reason: format!("Saw /{}/nov\x08ie/secret", "home"),
    });
    let (st3, raw3, j3) = send(
        &router,
        owner_dry_run_req(r#"{"program":"date","args":[],"cwd":"/"}"#),
    )
    .await;
    assert_eq!(st3, StatusCode::OK);
    assert!(!raw3.contains("novie"));
    assert_eq!(j3["redacted_summary"], "<redacted>");

    // 3. GET /audit returns bounded, paginated, redacted entries newest-first.
    let (st_a, raw_a, audit_json) = send(&router, owner_audit_req("/audit?limit=2&offset=0")).await;
    assert_eq!(st_a, StatusCode::OK);
    assert!(!raw_a.contains(secret));
    assert!(!raw_a.contains(device_secret));
    assert!(!raw_a.contains("noevia-diary"));
    assert!(!raw_a.contains("novie"));
    assert_eq!(audit_json["ok"], true);
    assert_eq!(audit_json["limit"], 2);
    assert_eq!(audit_json["offset"], 0);
    assert_eq!(audit_json["has_more"], true);
    assert_eq!(audit_json["entries"].as_array().unwrap().len(), 2);
    assert_eq!(audit_json["entries"][0]["outcome"], "block");
    assert_eq!(audit_json["entries"][0]["reason_for_agent"], "<redacted>");
    assert_eq!(audit_json["entries"][1]["outcome"], "escalate_single_exact");
    assert_eq!(audit_json["entries"][1]["reason_for_agent"], "<redacted>");

    // Filter by policy_version=2 returns only the staged v2 notice event.
    let (st_p, _, p_json) = send(&router, owner_audit_req("/audit?policy_version=2")).await;
    assert_eq!(st_p, StatusCode::OK);
    assert_eq!(p_json["total"], 1);
    assert_eq!(p_json["has_more"], false);
    assert_eq!(p_json["entries"][0]["outcome"], "policy_notice_staged");

    // Ring wrap check: push past MAX_AUDIT_ENTRIES and verify dropped_count > 0 & has_more: false on last page.
    harness.judge.set_verdict(JudgeVerdict::Allow);
    let wrap_cmd = r#"{"program":"uptime","args":[],"cwd":"/"}"#;
    for _ in 0..(MAX_AUDIT_ENTRIES + 5) {
        let (st_w, _, _) = send(&router, owner_dry_run_req(wrap_cmd)).await;
        assert_eq!(st_w, StatusCode::OK);
    }
    let (st_wrap, _, wrap_json) = send(
        &router,
        owner_audit_req(&format!("/audit?limit=10&offset={}", MAX_AUDIT_ENTRIES - 5)),
    )
    .await;
    assert_eq!(st_wrap, StatusCode::OK);
    assert_eq!(wrap_json["total"], MAX_AUDIT_ENTRIES);
    assert!(wrap_json["dropped_count"].as_u64().unwrap() >= 5);
    assert_eq!(wrap_json["entries"].as_array().unwrap().len(), 5);
    assert_eq!(wrap_json["has_more"], false);

    // Invalid pagination query parameters fail closed 400.
    for bad_query in [
        "/audit?limit=0",
        &format!("/audit?limit={}", MAX_AUDIT_PAGE_LIMIT + 1),
        "/audit?offset=9999",
        "/audit?policy_version=0",
        "/audit?unknown=1",
        "/audit?limit=1&limit=2",
        "/audit?limit=-1",
    ] {
        let (st_bad, _, _) = send(&router, owner_audit_req(bad_query)).await;
        assert_eq!(st_bad, StatusCode::BAD_REQUEST, "query={bad_query}");
    }
}

#[tokio::test]
async fn request_body_hardening_size_utf8_json_unknown_fields_and_methods() {
    let _guard = EnvGuard::set(Some("1")).await;
    let harness = Harness::new(true, Some(OWN_ORIGIN));
    let router = harness.router(None);

    // 1. Oversized body (> 16 KiB) with Content-Length -> 413
    let too_big = format!(
        r#"{{"program":"echo","args":["{}"],"cwd":"/"}}"#,
        "x".repeat(MAX_ADMIN_CHECK_BODY_BYTES)
    );
    let (st, _, _) = send(&router, owner_dry_run_req(&too_big)).await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);

    // 2. Oversized streaming body WITHOUT Content-Length -> 413
    let chunk_data = vec![b'a'; MAX_ADMIN_CHECK_BODY_BYTES + 1];
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<axum::body::Bytes, std::io::Error>>(1);
    tx.send(Ok(axum::body::Bytes::from(chunk_data))).await.unwrap();
    drop(tx);
    let stream = futures_util::stream::unfold(rx, |mut r| async move {
        r.recv().await.map(|item| (item, r))
    });
    let (st, _, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::COOKIE, COOKIE_OWNER)
            .header("x-csrf-token", "ac-csrf")
            .header(header::ORIGIN, OWN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from_stream(stream))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);

    // 3. Exact 16 KiB valid JSON body passes size check (200 OK).
    let base = r#"{"program":"uptime","args":[],"cwd":"/"}"#;
    let exact_16k = format!(
        "{base}{}",
        " ".repeat(MAX_ADMIN_CHECK_BODY_BYTES - base.len())
    );
    assert_eq!(exact_16k.len(), MAX_ADMIN_CHECK_BODY_BYTES);
    let (st, _, j) = send(&router, owner_dry_run_req(&exact_16k)).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["decision"], "allow");
    assert_eq!(harness.judge.call_count(), 1);

    // 4. Non-UTF-8 body -> 400
    let (st, _, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::COOKIE, COOKIE_OWNER)
            .header("x-csrf-token", "ac-csrf")
            .header(header::ORIGIN, OWN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(vec![0xffu8, 0xfe, 0xfd]))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 5. Malformed JSON, trailing JSON, unknown extra field (`deny_unknown_fields`), invalid CommandSpec -> 400
    for bad_json in [
        r#"{not json"#,
        r#"{"program":"uptime","args":[],"cwd":"/"} {}"#,
        r#"{"program":"uptime","args":[],"cwd":"/","sudo":true}"#,
        r#"{"program":"uptime","args":[],"cwd":"/","extra":1}"#,
        r#"{"program":"","args":[],"cwd":"/"}"#,
        r#"{"program":"echo hi","args":[],"cwd":"/"}"#,
        r#"{"program":"echo","args":["bad\u0000arg"],"cwd":"/"}"#,
    ] {
        let (st, raw, _) = send(&router, owner_dry_run_req(bad_json)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "payload={bad_json}");
        assert!(!raw.contains("bad\u{0000}arg"));
    }

    // 6. Missing, duplicate, or disallowed Content-Type -> 415
    let (st_no_ct, _, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::COOKIE, COOKIE_OWNER)
            .header("x-csrf-token", "ac-csrf")
            .header(header::ORIGIN, OWN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .body(Body::from(base))
            .unwrap(),
    )
    .await;
    assert_eq!(st_no_ct, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let (st_dup_ct, _, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::COOKIE, COOKIE_OWNER)
            .header("x-csrf-token", "ac-csrf")
            .header(header::ORIGIN, OWN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(base))
            .unwrap(),
    )
    .await;
    assert_eq!(st_dup_ct, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    for bad_ct in ["text/plain", "application/x-www-form-urlencoded", "application/json; charset=utf-16"] {
        let (st, _, _) = send(
            &router,
            Request::builder()
                .method("POST")
                .uri("/dry-run")
                .header(header::COOKIE, COOKIE_OWNER)
                .header("x-csrf-token", "ac-csrf")
                .header(header::ORIGIN, OWN_ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header(header::CONTENT_TYPE, bad_ct)
                .body(Body::from(base))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::UNSUPPORTED_MEDIA_TYPE, "ct={bad_ct}");
    }

    // 6b. Duplicate Content-Length and signed Content-Length -> 400
    let (st_dup_cl, _, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::COOKIE, COOKIE_OWNER)
            .header("x-csrf-token", "ac-csrf")
            .header(header::ORIGIN, OWN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONTENT_LENGTH, base.len().to_string())
            .header(header::CONTENT_LENGTH, base.len().to_string())
            .body(Body::from(base))
            .unwrap(),
    )
    .await;
    assert_eq!(st_dup_cl, StatusCode::BAD_REQUEST);

    let (st_plus_cl, _, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/dry-run")
            .header(header::COOKIE, COOKIE_OWNER)
            .header("x-csrf-token", "ac-csrf")
            .header(header::ORIGIN, OWN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONTENT_LENGTH, format!("+{}", base.len()))
            .body(Body::from(base))
            .unwrap(),
    )
    .await;
    assert_eq!(st_plus_cl, StatusCode::BAD_REQUEST);

    // 7. Unexpected query string on POST /dry-run -> 400
    let (st, _, _) = send(
        &router,
        Request::builder()
            .method("POST")
            .uri("/dry-run?extra=1")
            .header(header::COOKIE, COOKIE_OWNER)
            .header("x-csrf-token", "ac-csrf")
            .header(header::ORIGIN, OWN_ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(base))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 8. Wrong methods -> 405, unknown route -> 404 (both with strict headers)
    for (m, uri) in [
        ("GET", "/dry-run"),
        ("OPTIONS", "/dry-run"),
        ("POST", "/audit"),
        ("HEAD", "/audit"),
    ] {
        let (st, _, _) = send(
            &router,
            Request::builder()
                .method(m)
                .uri(uri)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "{m} {uri}");
    }
    let (st, _, _) = send(
        &router,
        Request::builder()
            .method("GET")
            .uri("/does-not-exist")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Only the single valid 16 KiB command reached the judge.
    assert_eq!(harness.judge.call_count(), 1);
}
