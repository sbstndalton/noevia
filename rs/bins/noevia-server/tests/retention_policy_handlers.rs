//! End-to-end HTTP integration tests for Goal Item 32 Slice 2 (`retention_policy_router`).
//! Pure in-memory dry-run planning; zero `std::fs`, zero `Command`, zero deletions, zero network.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::retention_policy::{
    retention_policy_router, OwnerDeletionApprovalStore, RegisterApprovalInput,
    RetentionPolicyAuth, RetentionPolicyConfig, RetentionPolicyHttpState,
    MAX_RETENTION_REQUEST_BYTES, RETENTION_CACHE_CONTROL, RETENTION_CSP, RETENTION_REFERRER_POLICY,
    RETENTION_X_CONTENT_TYPE_OPTIONS, RETENTION_X_FRAME_OPTIONS,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, PublicUser, Role};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;

const ORIGIN: &str = "https://engine.example.test";
const SESSION_COOKIE: &str = "rp_session=owner-valid";
const CSRF_TOKEN: &str = "rp-csrf-token-246810";
const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const BASE_NOW: u64 = 30 * DAY_MS;

struct StubAuth {
    calls: AtomicUsize,
}

impl StubAuth {
    fn new() -> Self {
        Self {
            calls: AtomicUsize::new(0),
        }
    }
}

impl RetentionPolicyAuth for StubAuth {
    fn authenticate(&self, headers: &HeaderMap) -> Result<Identity, StatusCode> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let cookie = headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let (credential, role, disabled) = match cookie {
            SESSION_COOKIE => (
                Credential::Session {
                    id_hash: "sess-1".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                false,
            ),
            "rp_session=member" => (
                Credential::Session {
                    id_hash: "mem-1".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Member,
                false,
            ),
            "rp_session=disabled" => (
                Credential::Session {
                    id_hash: "dis-1".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                true,
            ),
            "rp_session=device" => (
                Credential::Device {
                    grant_id: "g-1".to_owned(),
                    client_name: "cli".to_owned(),
                    expires_at: 9_999_999_999_999,
                },
                Role::Admin,
                false,
            ),
            "rp_session=legacy" => (Credential::Legacy, Role::Admin, false),
            "rp_session=buggy_ok" => return Err(StatusCode::OK),
            _ => return Err(StatusCode::UNAUTHORIZED),
        };
        Ok(Identity {
            user: PublicUser {
                id: "owner-1".to_owned(),
                username: "owner".to_owned(),
                display_name: "Owner".to_owned(),
                role,
                disabled,
                diary_enabled: true,
                onboarded: true,
            },
            account_role: role,
            credential,
        })
    }
}

fn assert_security_headers(res: &Response<Body>) {
    let h = res.headers();
    assert_eq!(
        h.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some(RETENTION_CACHE_CONTROL)
    );
    assert_eq!(
        h.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(RETENTION_X_CONTENT_TYPE_OPTIONS)
    );
    assert_eq!(
        h.get(header::X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
        Some(RETENTION_X_FRAME_OPTIONS)
    );
    assert_eq!(
        h.get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(RETENTION_CSP)
    );
    assert_eq!(
        h.get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some(RETENTION_REFERRER_POLICY)
    );
}

async fn body_text_and_json(res: Response<Body>) -> (String, Value) {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let val = serde_json::from_slice(&bytes).unwrap();
    (text, val)
}

fn make_state(enabled: bool) -> (RetentionPolicyHttpState, Arc<StubAuth>, Arc<AtomicU64>) {
    let auth = Arc::new(StubAuth::new());
    let now_ms = Arc::new(AtomicU64::new(BASE_NOW));
    let clock_ref = Arc::clone(&now_ms);
    let state = RetentionPolicyHttpState {
        config: RetentionPolicyConfig { enabled },
        expected_origin: ORIGIN.to_owned(),
        auth: Arc::clone(&auth) as Arc<dyn RetentionPolicyAuth>,
        approval_store: OwnerDeletionApprovalStore::new(),
        clock: Arc::new(move || clock_ref.load(Ordering::SeqCst)),
    };
    (state, auth, now_ms)
}

fn authed_post(uri: &str, body: Vec<u8>) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::COOKIE, SESSION_COOKIE)
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("x-csrf-token", CSRF_TOKEN)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap()
}

#[tokio::test]
async fn off_by_default_returns_404_with_security_headers_before_auth() {
    let (state, auth, _) = make_state(false);
    let app = retention_policy_router(state);

    for (method, uri) in [
        (Method::POST, "/plan-builds"),
        (Method::POST, "/plan-backups"),
        (Method::GET, "/plan-builds"),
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
    assert_eq!(auth.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn auth_origin_csrf_method_content_type_body_bounds_and_forged_fields_fail_closed() {
    let (state, _, _) = make_state(true);
    let app = retention_policy_router(state);
    let ok_body = serde_json::to_vec(&json!({ "entries": [] })).unwrap();

    // Unauthenticated -> 401.
    let unauth = Request::builder()
        .method(Method::POST)
        .uri("/plan-builds")
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("x-csrf-token", CSRF_TOKEN)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(ok_body.clone()))
        .unwrap();
    let res_unauth = app.clone().oneshot(unauth).await.unwrap();
    assert_eq!(res_unauth.status(), StatusCode::UNAUTHORIZED);
    assert_security_headers(&res_unauth);

    // Device / Legacy / Member / disabled / buggy StatusCode::OK -> 403.
    for cookie in [
        "rp_session=device",
        "rp_session=legacy",
        "rp_session=member",
        "rp_session=disabled",
        "rp_session=buggy_ok",
    ] {
        let req = Request::builder()
            .method(Method::POST)
            .uri("/plan-backups")
            .header(header::COOKIE, cookie)
            .header(header::ORIGIN, ORIGIN)
            .header("sec-fetch-site", "same-origin")
            .header("x-csrf-token", CSRF_TOKEN)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(ok_body.clone()))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "cookie={cookie}");
        assert_security_headers(&res);
    }

    // Authorization header rejected -> 403.
    let mut bearer = authed_post("/plan-builds", ok_body.clone());
    bearer
        .headers_mut()
        .insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer nvs_fake"));
    let res_b = app.clone().oneshot(bearer).await.unwrap();
    assert_eq!(res_b.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&res_b);

    // Wrong method -> 405 with Allow: POST.
    let bad_m = Request::builder()
        .method(Method::GET)
        .uri("/plan-builds")
        .header(header::COOKIE, SESSION_COOKIE)
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    let res_m = app.clone().oneshot(bad_m).await.unwrap();
    assert_eq!(res_m.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(res_m.headers().get(header::ALLOW).unwrap(), "POST");
    assert_security_headers(&res_m);

    // Missing/wrong CSRF -> 403.
    let mut bad_csrf = authed_post("/plan-backups", ok_body.clone());
    bad_csrf
        .headers_mut()
        .insert("x-csrf-token", HeaderValue::from_static("wrong"));
    assert_eq!(
        app.clone().oneshot(bad_csrf).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Duplicate Origin / wrong Sec-Fetch-Site -> 403.
    let mut dup_o = authed_post("/plan-builds", ok_body.clone());
    dup_o
        .headers_mut()
        .append(header::ORIGIN, HeaderValue::from_static(ORIGIN));
    assert_eq!(
        app.clone().oneshot(dup_o).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let mut cross = authed_post("/plan-builds", ok_body.clone());
    cross
        .headers_mut()
        .insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
    assert_eq!(
        app.clone().oneshot(cross).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Content-Type strictness -> 415.
    let mut bad_ct = authed_post("/plan-builds", ok_body.clone());
    bad_ct
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
    assert_eq!(
        app.clone().oneshot(bad_ct).await.unwrap().status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    // Exact 64 KiB boundary -> 200; 64 KiB + 1 -> 413.
    let mut exact = ok_body;
    exact.resize(MAX_RETENTION_REQUEST_BYTES, b' ');
    let exact_res = app
        .clone()
        .oneshot(authed_post("/plan-builds", exact))
        .await
        .unwrap();
    assert_eq!(exact_res.status(), StatusCode::OK);
    assert_security_headers(&exact_res);

    let too_big = app
        .clone()
        .oneshot(authed_post(
            "/plan-builds",
            vec![b' '; MAX_RETENTION_REQUEST_BYTES + 1],
        ))
        .await
        .unwrap();
    assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_security_headers(&too_big);

    // Duplicate / escaped-duplicate / client-forged nowMs / ownerApprovals -> 400.
    for raw in [
        br#"{"entries":[],"entries":[]}"#.to_vec(),
        br#"{"entries":[],"\u0065ntries":[]}"#.to_vec(),
        br#"{"entries":[],"nowMs":0}"#.to_vec(),
        br#"{"entries":[],"ownerApprovals":[]}"#.to_vec(),
        br#"{"entries":[],"approvals":[]}"#.to_vec(),
        br#""#.to_vec(),
        b"{\"entries\":[]}\0".to_vec(),
    ] {
        let res_b = app
            .clone()
            .oneshot(authed_post("/plan-backups", raw.clone()))
            .await
            .unwrap();
        assert_eq!(res_b.status(), StatusCode::BAD_REQUEST);
        assert_security_headers(&res_b);
    }
}

#[tokio::test]
async fn plan_builds_enforces_cap_4_dry_run_only_no_path_echo_and_duplicate_path_409() {
    let (state, _, _) = make_state(true);
    let app = retention_policy_router(state);

    let secret_diary_path = "/srv/my-diary-secret-xyz";
    let entries = json!([
        { "id": "b-6", "path": "E:\\noevia-build\\old-builds\\b-6", "createdAtMs": 600, "sizeBytes": 10, "isLiveActive": false, "isRollbackTarget": false, "isInsideOldBuildsRoot": true },
        { "id": "b-5", "path": "E:\\noevia-build\\old-builds\\b-5", "createdAtMs": 500, "sizeBytes": 10, "isLiveActive": false, "isRollbackTarget": false, "isInsideOldBuildsRoot": true },
        { "id": "b-4", "path": "E:\\noevia-build\\old-builds\\b-4", "createdAtMs": 400, "sizeBytes": 10, "isLiveActive": false, "isRollbackTarget": false, "isInsideOldBuildsRoot": true },
        { "id": "b-3", "path": "E:\\noevia-build\\old-builds\\b-3", "createdAtMs": 300, "sizeBytes": 10, "isLiveActive": false, "isRollbackTarget": false, "isInsideOldBuildsRoot": true },
        { "id": "b-2", "path": "E:\\noevia-build\\old-builds\\b-2", "createdAtMs": 200, "sizeBytes": 10, "isLiveActive": false, "isRollbackTarget": false, "isInsideOldBuildsRoot": true },
        { "id": "b-diary", "path": secret_diary_path, "createdAtMs": 100, "sizeBytes": 10, "isLiveActive": false, "isRollbackTarget": false, "isInsideOldBuildsRoot": true },
        { "id": "b-83", "path": "E:\\NOEVIA~1\\ubuntu", "createdAtMs": 50, "sizeBytes": 10, "isLiveActive": false, "isRollbackTarget": false, "isInsideOldBuildsRoot": true }
    ]);
    let res = app
        .clone()
        .oneshot(authed_post(
            "/plan-builds",
            serde_json::to_vec(&json!({ "entries": entries })).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_security_headers(&res);
    let (raw, body) = body_text_and_json(res).await;
    assert_eq!(body.get("dryRunOnly").and_then(Value::as_bool), Some(true));
    assert_eq!(
        body.get("deletionsExecuted").and_then(Value::as_u64),
        Some(0)
    );
    // Protected raw paths MUST NEVER appear in HTTP response.
    assert!(!raw.contains("my-diary-secret-xyz"));
    assert!(!raw.contains("NOEVIA~1"));

    let plan = body.get("plan").and_then(Value::as_array).unwrap();
    assert_eq!(plan.len(), 7);
    let action_for = |id: &str| {
        plan.iter()
            .find(|p| p.get("id").and_then(Value::as_str) == Some(id))
            .and_then(|p| p.pointer("/decision/action"))
            .and_then(Value::as_str)
    };
    assert_eq!(action_for("b-6"), Some("keep"));
    assert_eq!(action_for("b-2"), Some("eligible_for_retire"));
    assert_eq!(action_for("b-diary"), Some("protected_refuse"));
    assert_eq!(action_for("b-83"), Some("protected_refuse"));

    // Duplicate canonical path across distinct IDs -> 409 duplicate_path.
    let dup = json!({
        "entries": [
            { "id": "b-a", "path": "E:\\noevia-build\\old-builds\\same", "createdAtMs": 200, "sizeBytes": 10, "isLiveActive": false, "isRollbackTarget": false, "isInsideOldBuildsRoot": true },
            { "id": "b-b", "path": "e:/noevia-build/old-builds/same", "createdAtMs": 100, "sizeBytes": 10, "isLiveActive": false, "isRollbackTarget": false, "isInsideOldBuildsRoot": true }
        ]
    });
    let dup_res = app
        .oneshot(authed_post(
            "/plan-builds",
            serde_json::to_vec(&dup).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(dup_res.status(), StatusCode::CONFLICT);
    assert_security_headers(&dup_res);
    let (_, dup_json) = body_text_and_json(dup_res).await;
    assert_eq!(
        dup_json.get("error").and_then(Value::as_str),
        Some("duplicate_path")
    );
}

#[tokio::test]
async fn plan_backups_uses_server_approval_store_keeps_newest_passing_and_refuses_protected() {
    let (state, _, now_ms) = make_state(true);
    let app = retention_policy_router(state.clone());
    let now = now_ms.load(Ordering::SeqCst);

    // Server refuses registering approval for a protected path or without sole_copy_checked.
    assert!(state
        .approval_store
        .register_approval(RegisterApprovalInput {
            approval_id: "appr-bad-path",
            exact_path: "/srv/backups/noevia-2026-12-22.tar.zst",
            exact_size_bytes: 5000,
            sole_copy_checked: true,
            ttl_ms: 60_000,
            now_ms: now,
        })
        .is_err());
    assert!(state
        .approval_store
        .register_approval(RegisterApprovalInput {
            approval_id: "appr-no-sole",
            exact_path: "/srv/backups/noevia-fail-14d.tar.zst",
            exact_size_bytes: 6000,
            sole_copy_checked: false,
            ttl_ms: 60_000,
            now_ms: now,
        })
        .is_err());

    // Register valid server-side approval for expired failed backup AND one for newest passing
    // backup (which MUST still stay KeepNewestPassing!).
    state
        .approval_store
        .register_approval(RegisterApprovalInput {
            approval_id: "appr-fail-14d",
            exact_path: "/srv/backups/noevia-fail-14d.tar.zst",
            exact_size_bytes: 6000,
            sole_copy_checked: true,
            ttl_ms: 60_000,
            now_ms: now,
        })
        .unwrap();
    state
        .approval_store
        .register_approval(RegisterApprovalInput {
            approval_id: "appr-pass-old",
            exact_path: "/srv/backups/noevia-pass-old.tar.zst",
            exact_size_bytes: 1000,
            sole_copy_checked: true,
            ttl_ms: 60_000,
            now_ms: now,
        })
        .unwrap();

    let payload = serde_json::to_vec(&json!({
        "entries": [
            { "id": "bk-pass-old", "path": "/srv/backups/noevia-pass-old.tar.zst", "createdAtMs": now - 20 * DAY_MS, "sizeBytes": 1000, "passedVerification": true, "soleCopyChecked": true },
            { "id": "bk-fail-approved", "path": "/srv/backups/noevia-fail-14d.tar.zst", "createdAtMs": now - 14 * DAY_MS, "sizeBytes": 6000, "passedVerification": false, "soleCopyChecked": true },
            { "id": "bk-fail-no-appr", "path": "/srv/backups/noevia-fail-12d.tar.zst", "createdAtMs": now - 12 * DAY_MS, "sizeBytes": 5000, "passedVerification": false, "soleCopyChecked": true },
            { "id": "bk-protected", "path": "/srv/backups/noevia-2026-12-22.tar.zst", "createdAtMs": now - 15 * DAY_MS, "sizeBytes": 7000, "passedVerification": false, "soleCopyChecked": true }
        ]
    }))
    .unwrap();

    let res = app
        .clone()
        .oneshot(authed_post("/plan-backups", payload.clone()))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_security_headers(&res);
    let (raw, body) = body_text_and_json(res).await;
    assert_eq!(body.get("dryRunOnly").and_then(Value::as_bool), Some(true));
    assert_eq!(
        body.get("deletionsExecuted").and_then(Value::as_u64),
        Some(0)
    );
    assert!(!raw.contains("2026-12-22"));

    let plan = body.get("plan").and_then(Value::as_array).unwrap();
    let action_for = |id: &str| {
        plan.iter()
            .find(|p| p.get("id").and_then(Value::as_str) == Some(id))
            .and_then(|p| p.pointer("/decision/action"))
            .and_then(Value::as_str)
    };
    assert_eq!(action_for("bk-pass-old"), Some("keep_newest_passing"));
    assert_eq!(action_for("bk-fail-approved"), Some("approved_for_delete"));
    assert_eq!(
        action_for("bk-fail-no-appr"),
        Some("needs_exact_list_owner_yes")
    );
    assert_eq!(action_for("bk-protected"), Some("protected_refuse"));

    // Revoke approval -> immediately falls back to needs_exact_list_owner_yes, tombstone blocks reuse.
    assert!(state.approval_store.revoke_approval("appr-fail-14d").unwrap());
    assert!(state
        .approval_store
        .register_approval(RegisterApprovalInput {
            approval_id: "appr-fail-14d",
            exact_path: "/srv/backups/noevia-fail-14d.tar.zst",
            exact_size_bytes: 6000,
            sole_copy_checked: true,
            ttl_ms: 60_000,
            now_ms: now + 10_000,
        })
        .is_err());

    let rev_res = app
        .oneshot(authed_post("/plan-backups", payload))
        .await
        .unwrap();
    assert_eq!(rev_res.status(), StatusCode::OK);
    let (_, rev_body) = body_text_and_json(rev_res).await;
    let rev_plan = rev_body.get("plan").and_then(Value::as_array).unwrap();
    let rev_action = rev_plan
        .iter()
        .find(|p| p.get("id").and_then(Value::as_str) == Some("bk-fail-approved"))
        .and_then(|p| p.pointer("/decision/action"))
        .and_then(Value::as_str);
    assert_eq!(rev_action, Some("needs_exact_list_owner_yes"));
}
