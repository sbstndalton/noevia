//! End-to-end HTTP integration tests for Goal Item 57 Slice 2 (`harness_quests_router`).
//! Pure in-memory synthetic inputs; zero `std::fs`, network/cloud calls, raw text, or auto-apply.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::harness_quests::{
    harness_quests_router, HarnessQuestsAuth, HarnessQuestsConfig, HarnessQuestsHttpState,
    QuestOptInRegistry, DAY_MS, MAX_QUESTS_REQUEST_BYTES, QUESTS_CACHE_CONTROL, QUESTS_CSP,
    QUESTS_REFERRER_POLICY, QUESTS_X_CONTENT_TYPE_OPTIONS, QUESTS_X_FRAME_OPTIONS,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, PublicUser, Role};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;

const ORIGIN: &str = "https://engine.example.test";
const COOKIE_ALICE: &str = "hq_session=alice-valid";
const COOKIE_BOB: &str = "hq_session=bob-valid";
const CSRF_TOKEN: &str = "hq-csrf-token-864209";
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

impl HarnessQuestsAuth for StubAuth {
    fn authenticate(&self, headers: &HeaderMap) -> Result<Identity, StatusCode> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let cookie = headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        let (user_id, credential, role, disabled) = match cookie {
            COOKIE_ALICE => (
                "user-alice",
                Credential::Session {
                    id_hash: "sess-a".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                false,
            ),
            COOKIE_BOB => (
                "user-bob",
                Credential::Session {
                    id_hash: "sess-b".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Member,
                false,
            ),
            "hq_session=disabled" => (
                "user-dis",
                Credential::Session {
                    id_hash: "sess-d".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                true,
            ),
            "hq_session=device" => (
                "user-dev",
                Credential::Device {
                    grant_id: "g-1".to_owned(),
                    client_name: "cli".to_owned(),
                    expires_at: 9_999_999_999_999,
                },
                Role::Admin,
                false,
            ),
            "hq_session=legacy" => ("user-leg", Credential::Legacy, Role::Admin, false),
            "hq_session=buggy_ok" => return Err(StatusCode::OK),
            _ => return Err(StatusCode::UNAUTHORIZED),
        };
        Ok(Identity {
            user: PublicUser {
                id: user_id.to_owned(),
                username: user_id.to_owned(),
                display_name: "Test User".to_owned(),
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
        Some(QUESTS_CACHE_CONTROL)
    );
    assert_eq!(
        h.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(QUESTS_X_CONTENT_TYPE_OPTIONS)
    );
    assert_eq!(
        h.get(header::X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
        Some(QUESTS_X_FRAME_OPTIONS)
    );
    assert_eq!(
        h.get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(QUESTS_CSP)
    );
    assert_eq!(
        h.get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some(QUESTS_REFERRER_POLICY)
    );
}

async fn body_json(res: Response<Body>) -> Value {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

fn make_state(enabled: bool) -> (HarnessQuestsHttpState, Arc<StubAuth>, Arc<AtomicU64>) {
    let auth = Arc::new(StubAuth::new());
    let now_ms = Arc::new(AtomicU64::new(BASE_NOW));
    let clock_ref = Arc::clone(&now_ms);
    let state = HarnessQuestsHttpState {
        config: HarnessQuestsConfig { enabled },
        expected_origin: ORIGIN.to_owned(),
        auth: Arc::clone(&auth) as Arc<dyn HarnessQuestsAuth>,
        opt_ins: QuestOptInRegistry::new(),
        clock: Arc::new(move || clock_ref.load(Ordering::SeqCst)),
    };
    (state, auth, now_ms)
}

fn get_req(
    uri: &str,
    cookie: Option<&str>,
    origin: Option<&str>,
    fetch_site: Option<&str>,
) -> Request<Body> {
    let mut b = Request::builder().method(Method::GET).uri(uri);
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    if let Some(o) = origin {
        b = b.header(header::ORIGIN, o);
    }
    if let Some(s) = fetch_site {
        b = b.header("sec-fetch-site", s);
    }
    b.body(Body::empty()).unwrap()
}

fn post_as(cookie: &str, uri: &str, body: Vec<u8>) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::COOKIE, cookie)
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
    let app = harness_quests_router(state);

    for (method, uri) in [
        (Method::GET, "/opt-in"),
        (Method::POST, "/opt-in"),
        (Method::POST, "/analyze-patterns"),
        (Method::GET, "/unknown"),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::COOKIE, COOKIE_ALICE)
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
    let app = harness_quests_router(state);
    let opt_in_body = serde_json::to_vec(&json!({ "optedIn": true })).unwrap();

    // Unauth -> 401.
    assert_eq!(
        app.clone()
            .oneshot(get_req("/opt-in", None, Some(ORIGIN), Some("same-origin")))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    // Device / Legacy / disabled / buggy OK -> 403.
    for cookie in [
        "hq_session=device",
        "hq_session=legacy",
        "hq_session=disabled",
        "hq_session=buggy_ok",
    ] {
        let res = app
            .clone()
            .oneshot(get_req(
                "/opt-in",
                Some(cookie),
                Some(ORIGIN),
                Some("same-origin"),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "cookie={cookie}");
        assert_security_headers(&res);
    }

    // Authorization header rejected -> 403.
    let mut bearer = post_as(COOKIE_ALICE, "/opt-in", opt_in_body.clone());
    bearer
        .headers_mut()
        .insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer nvs_fake"));
    let res_b = app.clone().oneshot(bearer).await.unwrap();
    assert_eq!(res_b.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&res_b);

    // Missing Origin / cross-site Sec-Fetch-Site / wrong CSRF -> 403.
    assert_eq!(
        app.clone()
            .oneshot(get_req(
                "/opt-in",
                Some(COOKIE_ALICE),
                None,
                Some("same-origin")
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.clone()
            .oneshot(get_req(
                "/opt-in",
                Some(COOKIE_ALICE),
                Some(ORIGIN),
                Some("cross-site")
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    let mut bad_csrf = post_as(COOKIE_ALICE, "/opt-in", opt_in_body.clone());
    bad_csrf
        .headers_mut()
        .insert("x-csrf-token", HeaderValue::from_static("wrong"));
    assert_eq!(
        app.clone().oneshot(bad_csrf).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Wrong method -> 405 with Allow.
    let bad_m = app
        .clone()
        .oneshot(get_req(
            "/analyze-patterns",
            Some(COOKIE_ALICE),
            Some(ORIGIN),
            Some("same-origin"),
        ))
        .await
        .unwrap();
    assert_eq!(bad_m.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(bad_m.headers().get(header::ALLOW).unwrap(), "POST");
    assert_security_headers(&bad_m);

    // Content-Type strictness -> 415.
    let mut bad_ct = post_as(COOKIE_ALICE, "/opt-in", opt_in_body.clone());
    bad_ct
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
    assert_eq!(
        app.clone().oneshot(bad_ct).await.unwrap().status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    // Exact 64 KiB boundary -> 200; 64 KiB + 1 -> 413.
    let mut exact = opt_in_body;
    exact.resize(MAX_QUESTS_REQUEST_BYTES, b' ');
    let exact_res = app
        .clone()
        .oneshot(post_as(COOKIE_ALICE, "/opt-in", exact))
        .await
        .unwrap();
    assert_eq!(exact_res.status(), StatusCode::OK);
    assert_security_headers(&exact_res);

    let too_big = app
        .clone()
        .oneshot(post_as(
            COOKIE_ALICE,
            "/opt-in",
            vec![b' '; MAX_QUESTS_REQUEST_BYTES + 1],
        ))
        .await
        .unwrap();
    assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_security_headers(&too_big);

    // Duplicate / escaped-duplicate / client-forged fields -> 400 on both POST endpoints.
    for raw in [
        br#"{"optedIn":true,"optedIn":false}"#.to_vec(),
        br#"{"optedIn":true,"\u006fptedIn":true}"#.to_vec(),
        br#"{"optedIn":true,"userId":"user-bob"}"#.to_vec(),
        br#""#.to_vec(),
        b"{\"optedIn\":true}\0".to_vec(),
    ] {
        let res = app
            .clone()
            .oneshot(post_as(COOKIE_ALICE, "/opt-in", raw))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_security_headers(&res);
    }
    for raw in [
        br#"{"analysisWindowDays":7,"sourceKind":"harness_workflow","events":[],"userOptedIn":true}"#.to_vec(),
        br#"{"analysisWindowDays":7,"sourceKind":"harness_workflow","events":[],"nowMs":0}"#.to_vec(),
        br#"{"analysisWindowDays":7,"sourceKind":"harness_workflow","events":[],"autoApplyAllowed":true}"#.to_vec(),
        br#"{"analysisWindowDays":7,"sourceKind":"harness_workflow","events":[],"userId":"user-alice"}"#.to_vec(),
        br#"{"analysisWindowDays":7,"analysisWindowDays":7,"sourceKind":"harness_workflow","events":[]}"#.to_vec(),
        br#"{"analysisWindowDays":7,"sourceKind":"harness_workflow","\u0073ourceKind":"harness_workflow","events":[]}"#.to_vec(),
    ] {
        let res = app
            .clone()
            .oneshot(post_as(COOKIE_ALICE, "/analyze-patterns", raw))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_security_headers(&res);
    }
}

#[tokio::test]
async fn opt_in_is_per_person_and_analyze_patterns_enforces_opt_in_privacy_and_no_auto_apply() {
    let (state, _, _) = make_state(true);
    let app = harness_quests_router(state);

    // Default opt-in is false for both Alice and Bob.
    let a_get = app
        .clone()
        .oneshot(get_req(
            "/opt-in",
            Some(COOKIE_ALICE),
            Some(ORIGIN),
            Some("same-origin"),
        ))
        .await
        .unwrap();
    assert_eq!(a_get.status(), StatusCode::OK);
    assert_security_headers(&a_get);
    let a_json = body_json(a_get).await;
    assert_eq!(a_json.get("optedIn").and_then(Value::as_bool), Some(false));
    assert_eq!(
        a_json.get("autoApplyAllowed").and_then(Value::as_bool),
        Some(false)
    );

    // Alice tries /analyze-patterns before opting in -> 403 user_not_opted_in.
    let events_payload = json!({
        "analysisWindowDays": 14,
        "sourceKind": "harness_workflow",
        "events": [
            { "source": "harness_workflow", "outcome": "failure", "patternToken": "build_timeout", "toolClassToken": "compiler_tool", "occurredAtMs": BASE_NOW - DAY_MS },
            { "source": "harness_workflow", "outcome": "timeout", "patternToken": "build_timeout", "toolClassToken": "compiler_tool", "occurredAtMs": BASE_NOW - 2 * DAY_MS }
        ]
    });
    let not_opted = app
        .clone()
        .oneshot(post_as(
            COOKIE_ALICE,
            "/analyze-patterns",
            serde_json::to_vec(&events_payload).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(not_opted.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&not_opted);
    assert_eq!(
        body_json(not_opted).await.get("error").and_then(Value::as_str),
        Some("user_not_opted_in")
    );

    // Alice opts in; Bob MUST remain opted out (per-person isolation!).
    let a_set = app
        .clone()
        .oneshot(post_as(
            COOKIE_ALICE,
            "/opt-in",
            serde_json::to_vec(&json!({ "optedIn": true })).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(a_set.status(), StatusCode::OK);
    assert_eq!(
        body_json(a_set).await.get("optedIn").and_then(Value::as_bool),
        Some(true)
    );

    let b_get = app
        .clone()
        .oneshot(get_req(
            "/opt-in",
            Some(COOKIE_BOB),
            Some(ORIGIN),
            Some("same-origin"),
        ))
        .await
        .unwrap();
    assert_eq!(
        body_json(b_get).await.get("optedIn").and_then(Value::as_bool),
        Some(false)
    );
    let b_denied = app
        .clone()
        .oneshot(post_as(
            COOKIE_BOB,
            "/analyze-patterns",
            serde_json::to_vec(&events_payload).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(b_denied.status(), StatusCode::FORBIDDEN);

    // Alice succeeds on clean HarnessWorkflow events -> 200 with invariant flags.
    let ok = app
        .clone()
        .oneshot(post_as(
            COOKIE_ALICE,
            "/analyze-patterns",
            serde_json::to_vec(&events_payload).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    assert_security_headers(&ok);
    let ok_json = body_json(ok).await;
    assert_eq!(ok_json.get("autoApplyAllowed").and_then(Value::as_bool), Some(false));
    assert_eq!(
        ok_json.get("novieNotifiedRequired").and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        ok_json.get("localNoviePlannedOnly").and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        ok_json.get("cloudPlanBriefSanitized").and_then(Value::as_bool),
        Some(true)
    );
    let proposals = ok_json.get("proposals").and_then(Value::as_array).unwrap();
    assert_eq!(proposals.len(), 1);
    assert_eq!(
        proposals
            .first()
            .unwrap()
            .get("patternToken")
            .and_then(Value::as_str),
        Some("build_timeout")
    );

    // Diary / PrivateTime / Unknown events refused even when Alice is opted in -> 403!
    for bad_src in ["diary", "private_time", "dreams", "mail", "credentials", "novie_home", "something_new"] {
        let bad_ev = json!({
            "analysisWindowDays": 7,
            "sourceKind": "harness_workflow",
            "events": [
                { "source": bad_src, "outcome": "failure", "patternToken": "retry_step", "toolClassToken": "build_tool", "occurredAtMs": BASE_NOW }
            ]
        });
        let res = app
            .clone()
            .oneshot(post_as(
                COOKIE_ALICE,
                "/analyze-patterns",
                serde_json::to_vec(&bad_ev).unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "src={bad_src}");
        assert_security_headers(&res);
        assert_eq!(
            body_json(res).await.get("error").and_then(Value::as_str),
            Some("sensitive_source_forbidden")
        );
    }

    // Tightened SafeShapeToken rejects UUIDs and embedded secret prefixes -> 400.
    for bad_tok in [
        "550e8400-e29b-41d4-a716-446655440000",
        "req_sk-1234567890",
        "tok_ghp_abc123",
        "email_retry",
        "novie1_step",
    ] {
        let bad_ev = json!({
            "analysisWindowDays": 7,
            "sourceKind": "harness_workflow",
            "events": [
                { "source": "harness_workflow", "outcome": "failure", "patternToken": bad_tok, "toolClassToken": "build_tool", "occurredAtMs": BASE_NOW }
            ]
        });
        let res = app
            .clone()
            .oneshot(post_as(
                COOKIE_ALICE,
                "/analyze-patterns",
                serde_json::to_vec(&bad_ev).unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "tok={bad_tok}");
        assert_security_headers(&res);
    }
}
