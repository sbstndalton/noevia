//! End-to-end HTTP integration tests for Goal Item 64 Slice 3 (`diary_diag_router`).
//! Strictly synthetic in-memory SQLite + logs; zero real Diary reads, zero `std::fs` writes,
//! zero outbound network calls.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, HeaderMap, Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::diary_diag::{
    diary_diag_router, filter_sanitized_logs, snapshot_from_sqlite, DiaryDiagAuth, DiaryDiagConfig,
    DiaryDiagError, DiaryDiagSource, DiaryDiagState, DiaryHealthStatus, DiaryStructureSnapshot,
    SanitizedErrorLogEntry, SliceDelegationRecord, SlicePatchReceipt, DIARY_DIAG_CACHE_CONTROL,
    DIARY_DIAG_CSP, DIARY_DIAG_REFERRER_POLICY, DIARY_DIAG_X_CONTENT_TYPE_OPTIONS,
    DIARY_DIAG_X_FRAME_OPTIONS, MAX_LOG_ENTRIES,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, PublicUser, Role};
use server_store::rusqlite::Connection;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tower::ServiceExt as _;

const ORIGIN: &str = "https://diary.example.test";
const SESSION_COOKIE: &str = "diag_session=valid-owner-session";
const CSRF_TOKEN: &str = "valid-csrf-token-123456";

struct StubAuth;

impl DiaryDiagAuth for StubAuth {
    fn authenticate(&self, headers: &HeaderMap) -> Result<Identity, StatusCode> {
        let cookie = headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let (credential, role, disabled, diary_enabled) = match cookie {
            SESSION_COOKIE => (
                Credential::Session {
                    id_hash: "sess-hash".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                false,
                true,
            ),
            "diag_session=member-session" => (
                Credential::Session {
                    id_hash: "mem-hash".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Member,
                false,
                true,
            ),
            "diag_session=disabled-session" => (
                Credential::Session {
                    id_hash: "dis-hash".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                true,
                true,
            ),
            "diag_session=diary-off-session" => (
                Credential::Session {
                    id_hash: "off-hash".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                false,
                false,
            ),
            "diag_session=legacy-cred" => (Credential::Legacy, Role::Admin, false, true),
            "diag_session=device-cred" => (
                Credential::Device {
                    grant_id: "dev-1".to_owned(),
                    client_name: "service:diag".to_owned(),
                    expires_at: 9_999_999_999_999,
                },
                Role::Admin,
                false,
                true,
            ),
            _ => return Err(StatusCode::UNAUTHORIZED),
        };
        Ok(Identity {
            user: PublicUser {
                id: "owner-1".to_owned(),
                username: "owner".to_owned(),
                display_name: "Owner".to_owned(),
                role,
                disabled,
                diary_enabled,
                onboarded: true,
            },
            account_role: role,
            credential,
        })
    }
}

struct StubSource {
    structure_calls: AtomicUsize,
    log_calls: AtomicUsize,
    recorded_audits: Mutex<Vec<SliceDelegationRecord>>,
    recorded_receipts: Mutex<Vec<SlicePatchReceipt>>,
}

impl StubSource {
    fn new() -> Self {
        Self {
            structure_calls: AtomicUsize::new(0),
            log_calls: AtomicUsize::new(0),
            recorded_audits: Mutex::new(Vec::new()),
            recorded_receipts: Mutex::new(Vec::new()),
        }
    }
}

impl DiaryDiagSource for StubSource {
    fn structure_snapshot(&self) -> Result<DiaryStructureSnapshot, DiaryDiagError> {
        self.structure_calls.fetch_add(1, Ordering::SeqCst);
        let conn = Connection::open_in_memory().map_err(|_| DiaryDiagError::SqliteError)?;
        conn.execute_batch(
            "PRAGMA user_version = 9;
             CREATE TABLE entries(
                 id INTEGER PRIMARY KEY,
                 title TEXT NOT NULL DEFAULT 'CANARY_DEFAULT_TITLE',
                 body TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE attachments(
                 id INTEGER PRIMARY KEY,
                 filename TEXT NOT NULL,
                 size_bytes INTEGER NOT NULL
             );
             INSERT INTO entries(id, title, body, updated_at) VALUES
                 (1, 'CANARY_TITLE_ALPHA', 'CANARY_PRIVATE_DIARY_BODY_TEXT', 1700000001000);
             INSERT INTO attachments(id, filename, size_bytes) VALUES
                 (1, '/var/tmp/CANARY_ATTACHMENT.png', 2048);",
        )
        .map_err(|_| DiaryDiagError::SqliteError)?;
        snapshot_from_sqlite(&conn, DiaryHealthStatus::Ok, 1_700_000_009_000)
    }

    fn sanitized_logs(&self, limit: usize) -> Result<Vec<SanitizedErrorLogEntry>, DiaryDiagError> {
        self.log_calls.fetch_add(1, Ordering::SeqCst);
        let lines = [
            r#"{"ts":1,"code":"sync_busy","subsystem":"sync","status":503,"reason":"private user quote CANARY_LOG_TEXT","body":"CANARY_BODY","username":"alice"}"#,
            r#"{"ts":2,"code":"vault_401","subsystem":"vault","status":401,"reason":"step_up_required"}"#,
            r#"{"ts":3,"code":"/etc/passwd","subsystem":"vault"}"#,
            r#"{"ts":4,"code":"backup_timeout","subsystem":"backup","status":504,"reason":"timeout"}"#,
        ];
        Ok(filter_sanitized_logs(&lines, limit))
    }

    fn record_delegate_audit(&self, record: SliceDelegationRecord) -> Result<(), DiaryDiagError> {
        self.recorded_audits
            .lock()
            .map_err(|_| DiaryDiagError::SqliteError)?
            .push(record);
        Ok(())
    }

    fn record_patch_receipt(&self, receipt: SlicePatchReceipt) -> Result<(), DiaryDiagError> {
        self.recorded_receipts
            .lock()
            .map_err(|_| DiaryDiagError::SqliteError)?
            .push(receipt);
        Ok(())
    }
}

fn assert_security_headers(res: &Response<Body>) {
    let h = res.headers();
    assert_eq!(
        h.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some(DIARY_DIAG_CACHE_CONTROL),
        "missing/wrong Cache-Control"
    );
    assert_eq!(
        h.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(DIARY_DIAG_X_CONTENT_TYPE_OPTIONS),
        "missing/wrong X-Content-Type-Options"
    );
    assert_eq!(
        h.get(header::X_FRAME_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(DIARY_DIAG_X_FRAME_OPTIONS),
        "missing/wrong X-Frame-Options"
    );
    assert_eq!(
        h.get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(DIARY_DIAG_CSP),
        "missing/wrong Content-Security-Policy"
    );
    assert_eq!(
        h.get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some(DIARY_DIAG_REFERRER_POLICY),
        "missing/wrong Referrer-Policy"
    );
}

async fn body_json(res: Response<Body>) -> Value {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

fn make_state(enabled: bool) -> (DiaryDiagState, Arc<StubSource>) {
    let source = Arc::new(StubSource::new());
    let state = DiaryDiagState {
        config: DiaryDiagConfig { enabled },
        expected_origin: ORIGIN.to_owned(),
        auth: Arc::new(StubAuth),
        source: Arc::clone(&source) as Arc<dyn DiaryDiagSource>,
    };
    (state, source)
}

fn valid_delegate_payload() -> Value {
    json!({
        "slice_scope": "rs/bins/noevia-server/src/diary_diag.rs:serve_diary_diag_logs",
        "symptom_code": "diag_timeout_504",
        "subsystem": "vault",
        "http_status": 504,
        "redacted_reason": "timeout",
        "expected_behavior": "Return bounded sanitized log slice within timeout",
        "allowed_files": ["rs/bins/noevia-server/src/diary_diag.rs"],
        "synthetic_first": true,
        "real_slice_audit_id": null,
        "testing_mode": false,
        "audit_id": "audit-20270102-0042",
        "timestamp_ms": 1700000020000u64
    })
}

fn post_brief_req(origin: Option<&str>, fetch_site: Option<&str>, csrf: Option<&str>, body: Vec<u8>) -> Request<Body> {
    let mut b = Request::builder()
        .method(Method::POST)
        .uri("/delegate-brief")
        .header(header::COOKIE, SESSION_COOKIE)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(o) = origin {
        b = b.header(header::ORIGIN, o);
    }
    if let Some(s) = fetch_site {
        b = b.header("sec-fetch-site", s);
    }
    if let Some(c) = csrf {
        b = b.header("x-csrf-token", c);
    }
    b.body(Body::from(body)).unwrap()
}

#[tokio::test]
async fn off_by_default_returns_404_with_security_headers_and_zero_source_calls() {
    let (state, source) = make_state(false);
    let app = diary_diag_router(state);

    for (method, uri) in [
        (Method::GET, "/structure"),
        (Method::GET, "/logs"),
        (Method::POST, "/delegate-brief"),
        (Method::GET, "/unknown"),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::COOKIE, SESSION_COOKIE)
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "uri={uri}");
        assert_security_headers(&res);
    }
    assert_eq!(source.structure_calls.load(Ordering::SeqCst), 0);
    assert_eq!(source.log_calls.load(Ordering::SeqCst), 0);
    assert!(source.recorded_audits.lock().unwrap().is_empty());
}

#[tokio::test]
async fn auth_and_csrf_fail_closed_with_security_headers() {
    let (state, source) = make_state(true);
    let app = diary_diag_router(state);

    // 1. Missing session -> 401.
    let unauth = app
        .clone()
        .oneshot(Request::builder().uri("/structure").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
    assert_security_headers(&unauth);

    // 2. Bearer header (alone or alongside session cookie) -> 403.
    for cookie in [None, Some(SESSION_COOKIE)] {
        let mut b = Request::builder()
            .uri("/structure")
            .header(header::AUTHORIZATION, "Bearer nvs_fake_token");
        if let Some(c) = cookie {
            b = b.header(header::COOKIE, c);
        }
        let res = app.clone().oneshot(b.body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_security_headers(&res);
    }

    // 3. Non-session credential (Device/Legacy), member role, disabled user, and diary_enabled=false -> 403.
    for bad_cookie in [
        "diag_session=device-cred",
        "diag_session=legacy-cred",
        "diag_session=member-session",
        "diag_session=disabled-session",
        "diag_session=diary-off-session",
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/logs")
                    .header(header::COOKIE, bad_cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "cookie={bad_cookie}");
        assert_security_headers(&res);
    }

    // 4. Cross-origin GET -> 403.
    let cross_get = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/structure")
                .header(header::COOKIE, SESSION_COOKIE)
                .header(header::ORIGIN, "https://evil.example.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_get.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&cross_get);

    // 5. Cross-site Sec-Fetch-Site on GET -> 403.
    let cross_site_get = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/logs")
                .header(header::COOKIE, SESSION_COOKIE)
                .header("sec-fetch-site", "cross-site")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_site_get.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&cross_site_get);

    // 6. POST /delegate-brief CSRF checks -> 403.
    let payload = serde_json::to_vec(&valid_delegate_payload()).unwrap();
    for (o, s, c) in [
        (None, Some("same-origin"), Some(CSRF_TOKEN)),
        (Some("https://evil.example.test"), Some("same-origin"), Some(CSRF_TOKEN)),
        (Some(ORIGIN), Some("cross-site"), Some(CSRF_TOKEN)),
        (Some(ORIGIN), Some("none"), Some(CSRF_TOKEN)),
        (Some(ORIGIN), None, Some(CSRF_TOKEN)),
        (Some(ORIGIN), Some("same-origin"), None),
        (Some(ORIGIN), Some("same-origin"), Some("wrong-csrf")),
    ] {
        let res = app
            .clone()
            .oneshot(post_brief_req(o, s, c, payload.clone()))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "origin={o:?} site={s:?} csrf={c:?}");
        assert_security_headers(&res);
    }

    // 6b. Duplicate Origin / Sec-Fetch-Site / X-CSRF-Token headers -> 403.
    let dup_origin = Request::builder()
        .method(Method::POST)
        .uri("/delegate-brief")
        .header(header::COOKIE, SESSION_COOKIE)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, ORIGIN)
        .header(header::ORIGIN, "https://evil.example.test")
        .header("sec-fetch-site", "same-origin")
        .header("x-csrf-token", CSRF_TOKEN)
        .body(Body::from(payload.clone()))
        .unwrap();
    let res_dup_o = app.clone().oneshot(dup_origin).await.unwrap();
    assert_eq!(res_dup_o.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&res_dup_o);

    let dup_csrf = Request::builder()
        .method(Method::POST)
        .uri("/delegate-brief")
        .header(header::COOKIE, SESSION_COOKIE)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("x-csrf-token", CSRF_TOKEN)
        .header("x-csrf-token", "other")
        .body(Body::from(payload))
        .unwrap();
    let res_dup_c = app.clone().oneshot(dup_csrf).await.unwrap();
    assert_eq!(res_dup_c.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&res_dup_c);

    // 7. Wrong HTTP method -> 405 with Allow + security headers.
    let bad_method = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/structure")
                .header(header::COOKIE, SESSION_COOKIE)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_method.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(bad_method.headers().get(header::ALLOW).unwrap(), "GET");
    assert_security_headers(&bad_method);

    assert_eq!(source.structure_calls.load(Ordering::SeqCst), 0);
    assert_eq!(source.log_calls.load(Ordering::SeqCst), 0);
    assert!(source.recorded_audits.lock().unwrap().is_empty());
}

#[tokio::test]
async fn structure_logs_and_delegate_brief_enforce_privacy_wall() {
    let (state, source) = make_state(true);
    let app = diary_diag_router(state);

    // 1. GET /structure returns metadata/counts ONLY — zero Diary content or default literals.
    let res_s = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/structure")
                .header(header::COOKIE, SESSION_COOKIE)
                .header(header::ORIGIN, ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_s.status(), StatusCode::OK);
    assert_security_headers(&res_s);
    let snap_val = body_json(res_s).await;
    let snap_text = snap_val.to_string();
    assert_eq!(snap_val.get("schema_version").and_then(Value::as_u64), Some(9));
    assert_eq!(
        snap_val.pointer("/counts/entries").and_then(Value::as_u64),
        Some(1)
    );
    assert_eq!(
        snap_val
            .pointer("/counts/attachment_bytes")
            .and_then(Value::as_u64),
        Some(2048)
    );
    for canary in [
        "CANARY_DEFAULT_TITLE",
        "CANARY_TITLE_ALPHA",
        "CANARY_PRIVATE_DIARY_BODY_TEXT",
        "CANARY_ATTACHMENT",
        "/var/tmp",
    ] {
        assert!(!snap_text.contains(canary), "structure leaked {canary}");
    }

    // Unexpected query on /structure -> 400.
    let res_sq = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/structure?raw=1")
                .header(header::COOKIE, SESSION_COOKIE)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_sq.status(), StatusCode::BAD_REQUEST);
    assert_security_headers(&res_sq);

    // 2. GET /logs returns sanitized bounded entries ONLY; bad limits rejected 400.
    let res_l = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/logs?limit=2")
                .header(header::COOKIE, SESSION_COOKIE)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_l.status(), StatusCode::OK);
    assert_security_headers(&res_l);
    let logs_val = body_json(res_l).await;
    let logs_arr = logs_val.as_array().unwrap();
    assert_eq!(logs_arr.len(), 2);
    assert_eq!(
        logs_arr
            .first()
            .and_then(|v| v.get("redacted_reason"))
            .and_then(Value::as_str),
        Some("redacted")
    );
    assert_eq!(
        logs_arr
            .get(1)
            .and_then(|v| v.get("redacted_reason"))
            .and_then(Value::as_str),
        Some("step_up_required")
    );
    let logs_text = logs_val.to_string();
    for canary in ["CANARY_LOG_TEXT", "CANARY_BODY", "alice", "/etc/passwd"] {
        assert!(!logs_text.contains(canary), "logs leaked {canary}");
    }

    for bad_q in [
        "/logs?limit=0",
        &format!("/logs?limit={}", MAX_LOG_ENTRIES + 1),
        "/logs?limit=1&limit=2",
        "/logs?limit=abc",
        "/logs?limit=%31",
        "/logs?limit=+1",
        "/logs?extra=1",
    ] {
        let res_lq = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(bad_q)
                    .header(header::COOKIE, SESSION_COOKIE)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_lq.status(), StatusCode::BAD_REQUEST, "query={bad_q}");
        assert_security_headers(&res_lq);
    }

    // 3. POST /delegate-brief happy path returns validated brief + envelope + delegation_record.
    let ok_body = serde_json::to_vec(&valid_delegate_payload()).unwrap();
    let res_p = app
        .clone()
        .oneshot(post_brief_req(
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            ok_body,
        ))
        .await
        .unwrap();
    assert_eq!(res_p.status(), StatusCode::OK);
    assert_security_headers(&res_p);
    let resp_json = body_json(res_p).await;
    assert_eq!(
        resp_json
            .pointer("/brief/symptom_code")
            .and_then(Value::as_str),
        Some("diag_timeout_504")
    );
    assert_eq!(
        resp_json
            .pointer("/envelope/synthetic_first")
            .and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        resp_json
            .pointer("/delegation_record/actor")
            .and_then(Value::as_str),
        Some("local_diag")
    );
    assert_eq!(source.recorded_audits.lock().unwrap().len(), 1);

    // 4. POST /delegate-brief fails closed 400 on privacy, forbidden-path, duplicate-key, and extra-key inputs.
    let mut bad_payloads = vec![
        serde_json::to_vec(&json!({
            "slice_scope": "noevia-diary/private.rs",
            "symptom_code": "err_500",
            "subsystem": "vault",
            "http_status": 500,
            "redacted_reason": "timeout",
            "expected_behavior": "Fail closed",
            "allowed_files": ["rs/bins/noevia-server/src/diary_diag.rs"],
            "synthetic_first": true,
            "testing_mode": false,
            "audit_id": "audit-20270102-0043",
            "timestamp_ms": 1u64
        }))
        .unwrap(),
        serde_json::to_vec(&json!({
            "slice_scope": "rs/bins/noevia-server/src/diary_diag.rs",
            "symptom_code": "err_500",
            "subsystem": "vault",
            "http_status": 500,
            "redacted_reason": "free text diary leak",
            "expected_behavior": "Fail closed",
            "allowed_files": ["rs/bins/noevia-server/src/diary_diag.rs"],
            "synthetic_first": true,
            "testing_mode": false,
            "audit_id": "audit-20270102-0044",
            "timestamp_ms": 1u64
        }))
        .unwrap(),
        serde_json::to_vec(&json!({
            "slice_scope": "rs/bins/noevia-server/src/diary_diag.rs",
            "symptom_code": "err_500",
            "subsystem": "vault",
            "http_status": 500,
            "redacted_reason": "timeout",
            "expected_behavior": "Fail closed",
            "allowed_files": ["hub/idea-sources/reddit-2027-01-01/src/lib.rs"],
            "synthetic_first": true,
            "testing_mode": false,
            "audit_id": "audit-20270102-0045",
            "timestamp_ms": 1u64
        }))
        .unwrap(),
        // Unknown extra field (e.g. client-spoofed actor).
        serde_json::to_vec(&json!({
            "slice_scope": "rs/bins/noevia-server/src/diary_diag.rs",
            "symptom_code": "err_500",
            "subsystem": "vault",
            "http_status": 500,
            "redacted_reason": "timeout",
            "expected_behavior": "Fail closed",
            "allowed_files": ["rs/bins/noevia-server/src/diary_diag.rs"],
            "synthetic_first": true,
            "testing_mode": false,
            "audit_id": "audit-20270102-0046",
            "timestamp_ms": 1u64,
            "actor": "novie"
        }))
        .unwrap(),
        // Duplicate key (literal and JSON-escaped).
        br#"{"slice_scope":"a","slice_scope":"b","symptom_code":"x","subsystem":"vault","redacted_reason":"timeout","expected_behavior":"ok","allowed_files":["rs/a.rs"],"synthetic_first":true,"testing_mode":false,"audit_id":"audit-1234","timestamp_ms":1}"#.to_vec(),
        br#"{"slice_scope":"a","\u0073lice_scope":"b","symptom_code":"x","subsystem":"vault","redacted_reason":"timeout","expected_behavior":"ok","allowed_files":["rs/a.rs"],"synthetic_first":true,"testing_mode":false,"audit_id":"audit-1234","timestamp_ms":1}"#.to_vec(),
        // Colon-prefixed forbidden relative root in slice_scope.
        serde_json::to_vec(&json!({
            "slice_scope": format!("pkg:{}/alice", "home"),
            "symptom_code": "err_500",
            "subsystem": "vault",
            "http_status": 500,
            "redacted_reason": "timeout",
            "expected_behavior": "Fail closed",
            "allowed_files": ["rs/bins/noevia-server/src/diary_diag.rs"],
            "synthetic_first": true,
            "testing_mode": false,
            "audit_id": "audit-20270102-0048",
            "timestamp_ms": 1u64
        }))
        .unwrap(),
        // Raw NUL byte in body.
        b"{\"slice_scope\":\"a\0b\"}".to_vec(),
        // Oversized body.
        vec![b' '; 2049],
    ];
    // Real-slice non-synthetic without testing_mode.
    bad_payloads.push(
        serde_json::to_vec(&json!({
            "slice_scope": "rs/bins/noevia-server/src/diary_diag.rs",
            "symptom_code": "err_500",
            "subsystem": "vault",
            "http_status": 500,
            "redacted_reason": "timeout",
            "expected_behavior": "Fail closed",
            "allowed_files": ["rs/bins/noevia-server/src/diary_diag.rs"],
            "synthetic_first": false,
            "real_slice_audit_id": "audit-20270102-0047",
            "testing_mode": false,
            "audit_id": "audit-20270102-0047",
            "timestamp_ms": 1u64
        }))
        .unwrap(),
    );

    for (i, body) in bad_payloads.into_iter().enumerate() {
        let res = app
            .clone()
            .oneshot(post_brief_req(
                Some(ORIGIN),
                Some("same-origin"),
                Some(CSRF_TOKEN),
                body,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "bad_payload[{i}]");
        assert_security_headers(&res);
    }

    // Wrong Content-Type -> 415 with security headers.
    let res_ct = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/delegate-brief")
                .header(header::COOKIE, SESSION_COOKIE)
                .header(header::ORIGIN, ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", CSRF_TOKEN)
                .header(header::CONTENT_TYPE, "text/plain")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_ct.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_security_headers(&res_ct);

    // Only the 1 valid request was recorded.
    assert_eq!(source.recorded_audits.lock().unwrap().len(), 1);
}

fn post_patch_req(
    origin: Option<&str>,
    fetch_site: Option<&str>,
    csrf: Option<&str>,
    body: Vec<u8>,
) -> Request<Body> {
    let mut b = Request::builder()
        .method(Method::POST)
        .uri("/patch-review")
        .header(header::COOKIE, SESSION_COOKIE)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(o) = origin {
        b = b.header(header::ORIGIN, o);
    }
    if let Some(s) = fetch_site {
        b = b.header("sec-fetch-site", s);
    }
    if let Some(c) = csrf {
        b = b.header("x-csrf-token", c);
    }
    b.body(Body::from(body)).unwrap()
}

#[tokio::test]
async fn patch_review_off_auth_csrf_and_slice_gate() {
    // 1. Strictly OFF by default -> 404 + security headers + zero source calls.
    let (off_state, off_source) = make_state(false);
    let off_app = diary_diag_router(off_state);
    let off_res = off_app
        .oneshot(post_patch_req(
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            b"{}".to_vec(),
        ))
        .await
        .unwrap();
    assert_eq!(off_res.status(), StatusCode::NOT_FOUND);
    assert_security_headers(&off_res);
    assert!(off_source.recorded_receipts.lock().unwrap().is_empty());

    // 2. Auth, CSRF, and method enforcement when ON.
    let (state, source) = make_state(true);
    let app = diary_diag_router(state);

    let unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/patch-review")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
    assert_security_headers(&unauth);

    let bad_method = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/patch-review")
                .header(header::COOKIE, SESSION_COOKIE)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_method.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(bad_method.headers().get(header::ALLOW).unwrap(), "POST");
    assert_security_headers(&bad_method);

    let valid_diff = "\
diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs
index 1234567..89abcdef 100644
--- a/rs/bins/noevia-server/src/diary_diag.rs
+++ b/rs/bins/noevia-server/src/diary_diag.rs
@@ -1,2 +1,2 @@
-pub const X: usize = 1;
+pub const X: usize = 2;
 pub const Y: usize = 3;
";
    let ok_payload = serde_json::to_vec(&json!({
        "audit_id": "audit-20270102-0200",
        "allowed_paths": ["rs/bins/noevia-server/src/diary_diag.rs"],
        "allow_new_files": false,
        "unified_diff": valid_diff
    }))
    .unwrap();

    // Bad CSRF -> 403.
    let bad_csrf = app
        .clone()
        .oneshot(post_patch_req(
            Some(ORIGIN),
            Some("same-origin"),
            Some("wrong-csrf"),
            ok_payload.clone(),
        ))
        .await
        .unwrap();
    assert_eq!(bad_csrf.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&bad_csrf);

    // Bearer header -> 403.
    let bearer_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/patch-review")
                .header(header::AUTHORIZATION, "Bearer nvs_fake")
                .header(header::COOKIE, SESSION_COOKIE)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(ok_payload.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bearer_res.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&bearer_res);

    // 3. Valid patch -> 200 OK SlicePatchReceipt (accepted_for_review, never auto-applied).
    let ok_res = app
        .clone()
        .oneshot(post_patch_req(
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            ok_payload,
        ))
        .await
        .unwrap();
    assert_eq!(ok_res.status(), StatusCode::OK);
    assert_security_headers(&ok_res);
    let receipt = body_json(ok_res).await;
    assert_eq!(
        receipt.get("audit_id").and_then(Value::as_str),
        Some("audit-20270102-0200")
    );
    assert_eq!(
        receipt.get("verdict").and_then(Value::as_str),
        Some("accepted_for_review")
    );
    assert_eq!(receipt.get("added_lines").and_then(Value::as_u64), Some(1));
    assert_eq!(receipt.get("removed_lines").and_then(Value::as_u64), Some(1));
    assert_eq!(
        receipt.get("patch_sha256").and_then(Value::as_str),
        Some(server_auth::js::digest(valid_diff).as_str())
    );
    assert_eq!(source.recorded_receipts.lock().unwrap().len(), 1);

    // 4. Out-of-scope file, forbidden Cargo.lock, binary patch, secret in hunk, unknown key, dup key -> 400.
    let secret_tok = format!("sk-{}", "abcdef0123456789");
    let bad_bodies = [
        serde_json::to_vec(&json!({
            "audit_id": "audit-20270102-0201",
            "allowed_paths": ["rs/bins/noevia-server/src/diary_diag.rs"],
            "allow_new_files": false,
            "unified_diff": "diff --git a/rs/bins/noevia-server/src/other.rs b/rs/bins/noevia-server/src/other.rs\n--- a/rs/bins/noevia-server/src/other.rs\n+++ b/rs/bins/noevia-server/src/other.rs\n@@ -1 +1 @@\n-a\n+b\n"
        }))
        .unwrap(),
        serde_json::to_vec(&json!({
            "audit_id": "audit-20270102-0202",
            "allowed_paths": ["rs/Cargo.lock"],
            "allow_new_files": false,
            "unified_diff": valid_diff
        }))
        .unwrap(),
        serde_json::to_vec(&json!({
            "audit_id": "audit-20270102-0203",
            "allowed_paths": ["rs/bins/noevia-server/src/diary_diag.rs"],
            "allow_new_files": false,
            "unified_diff": format!("diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\n--- a/rs/bins/noevia-server/src/diary_diag.rs\n+++ b/rs/bins/noevia-server/src/diary_diag.rs\n@@ -1 +1 @@\n-a\n+// {secret_tok}\n")
        }))
        .unwrap(),
        serde_json::to_vec(&json!({
            "audit_id": "audit-20270102-0204",
            "allowed_paths": ["rs/bins/noevia-server/src/diary_diag.rs"],
            "allow_new_files": false,
            "unified_diff": valid_diff,
            "auto_apply": true
        }))
        .unwrap(),
        serde_json::to_vec(&json!({
            "audit_id": "audit-20270102-0206",
            "allowed_paths": ["rs/bins/noevia-server/src/diary_diag.rs"],
            "allow_new_files": false,
            "unified_diff": "diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\nGIT binary patch\n"
        }))
        .unwrap(),
        serde_json::to_vec(&json!({
            "audit_id": "audit-20270102-0207",
            "allowed_paths": ["rs/bins/noevia-server/src/diary_diag.rs"],
            "allow_new_files": false,
            "unified_diff": format!("diff --git a/rs/bins/noevia-server/src/diary_diag.rs b/rs/bins/noevia-server/src/diary_diag.rs\n--- a/rs/bins/noevia-server/src/diary_diag.rs\n+++ b/rs/bins/noevia-server/src/diary_diag.rs\n@@ -1 +1 @@ fn f() /* {secret_tok} */\n-a\n+b\n")
        }))
        .unwrap(),
        br#"{"audit_id":"audit-20270102-0205","audit_id":"other","allowed_paths":["rs/a.rs"],"allow_new_files":false,"unified_diff":"x"}"#.to_vec(),
        br#"{"audit_id":"audit-20270102-0208","\u0061udit_id":"other","allowed_paths":["rs/a.rs"],"allow_new_files":false,"unified_diff":"x"}"#.to_vec(),
    ];
    for (i, body) in bad_bodies.into_iter().enumerate() {
        let res = app
            .clone()
            .oneshot(post_patch_req(
                Some(ORIGIN),
                Some("same-origin"),
                Some(CSRF_TOKEN),
                body,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "bad_bodies[{i}]");
        assert_security_headers(&res);
    }

    // Wrong Content-Type -> 415 with security headers.
    let res_ct = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/patch-review")
                .header(header::COOKIE, SESSION_COOKIE)
                .header(header::ORIGIN, ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", CSRF_TOKEN)
                .header(header::CONTENT_TYPE, "text/plain")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_ct.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_security_headers(&res_ct);
    assert_eq!(source.recorded_receipts.lock().unwrap().len(), 1);
}
