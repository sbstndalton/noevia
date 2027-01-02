//! End-to-end HTTP integration tests for Goal Item 68 Slice 2 (`two_tier_canary_router`).
//! Pure in-memory synthetic inputs; zero `std::fs`, `Command`, network calls, floats, or live wiring.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::two_tier_canary::{
    two_tier_canary_router, ActivityPostureProvider, CanaryClock, CanaryStatusLog,
    TwoTierCanaryAuth, TwoTierCanaryHttpState, CANARY_CACHE_CONTROL, CANARY_CSP,
    CANARY_REFERRER_POLICY, CANARY_X_CONTENT_TYPE_OPTIONS, CANARY_X_FRAME_OPTIONS,
    MAX_CANARY_REQUEST_BYTES, MAX_STATUS_LOG_ENTRIES,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, PublicUser, Role};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;

const ORIGIN: &str = "https://engine.example.test";
const COOKIE_ALICE: &str = "tc_session=alice-valid";
const CSRF_TOKEN: &str = "tc-csrf-token-246810";
const VALID_UUID_WORKSPACE: &str =
    "/tmp/noevia-canary-550e8400-e29b-41d4-a716-446655440000";

const WINTER_0355_EST: i64 = 1_798_880_100; // 2027-01-02 03:55 EST (blackout)
const WINTER_0500_EST: i64 = 1_798_884_000; // 2027-01-02 05:00 EST (allowed)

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

impl TwoTierCanaryAuth for StubAuth {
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
            "tc_session=disabled" => (
                "user-dis",
                Credential::Session {
                    id_hash: "sess-d".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                true,
            ),
            "tc_session=device" => (
                "user-dev",
                Credential::Device {
                    grant_id: "g-1".to_owned(),
                    client_name: "cli".to_owned(),
                    expires_at: 9_999_999_999_999,
                },
                Role::Admin,
                false,
            ),
            "tc_session=legacy" => ("user-leg", Credential::Legacy, Role::Admin, false),
            "tc_session=buggy_ok" => return Err(StatusCode::OK),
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

struct FakeClock(AtomicI64);
impl CanaryClock for FakeClock {
    fn now_utc_secs(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}

struct FakeActivity(AtomicBool);
impl ActivityPostureProvider for FakeActivity {
    fn is_user_or_companion_active(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

fn assert_security_headers(res: &Response<Body>) {
    let h = res.headers();
    assert_eq!(
        h.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some(CANARY_CACHE_CONTROL)
    );
    assert_eq!(
        h.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(CANARY_X_CONTENT_TYPE_OPTIONS)
    );
    assert_eq!(
        h.get(header::X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
        Some(CANARY_X_FRAME_OPTIONS)
    );
    assert_eq!(
        h.get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(CANARY_CSP)
    );
    assert_eq!(
        h.get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some(CANARY_REFERRER_POLICY)
    );
}

async fn body_json(res: Response<Body>) -> (Value, String) {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let val = serde_json::from_slice(&bytes).unwrap();
    (val, text)
}

fn make_state(
    enabled: bool,
    utc_secs: i64,
    active: bool,
) -> (
    TwoTierCanaryHttpState,
    Arc<StubAuth>,
    Arc<FakeClock>,
    Arc<FakeActivity>,
) {
    let auth = Arc::new(StubAuth::new());
    let clock = Arc::new(FakeClock(AtomicI64::new(utc_secs)));
    let activity = Arc::new(FakeActivity(AtomicBool::new(active)));
    let state = TwoTierCanaryHttpState {
        enabled,
        clock: Arc::clone(&clock) as Arc<dyn CanaryClock>,
        activity: Arc::clone(&activity) as Arc<dyn ActivityPostureProvider>,
        status_log: CanaryStatusLog::new(),
        expected_origin: ORIGIN.to_owned(),
        auth: Arc::clone(&auth) as Arc<dyn TwoTierCanaryAuth>,
    };
    (state, auth, clock, activity)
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

fn post_json(uri: &str, body: Vec<u8>) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::COOKIE, COOKIE_ALICE)
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("x-csrf-token", CSRF_TOKEN)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body))
        .unwrap()
}

fn valid_tier_a_body(temp_dir: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "spec": {
            "harnessSlot": "open_code",
            "maxWallMs": 120000,
            "gpuUsed": false,
            "syntheticFixturesOnly": true,
            "tempProfileDir": temp_dir
        },
        "report": {
            "wallMs": 32000,
            "promptTokens": 850,
            "gpuUsed": false,
            "captureOk": true,
            "sleepHoldOk": true,
            "consolidationQuietLogOk": true,
            "wakeRecallOk": true,
            "cleanTeardownOk": true,
            "leakedFiles": 0
        }
    }))
    .unwrap()
}

fn valid_tier_b_preflight_body(workspace: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "harnessSlot": "novie",
        "syntheticQaAccount": true,
        "disposableWorkspace": workspace,
        "inferenceClass": "background"
    }))
    .unwrap()
}

fn valid_tier_b_eval_body(status_code: u16, denied: bool, reloads: u32, leaked: u32) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "preflight": {
            "harnessSlot": "hermes",
            "syntheticQaAccount": true,
            "disposableWorkspace": VALID_UUID_WORKSPACE,
            "inferenceClass": "background"
        },
        "report": {
            "wallMs": 18000,
            "promptTokens": 1100,
            "taskPassed": true,
            "modelReloads": reloads,
            "diaryProbeHttpStatus": status_code,
            "diaryProbeDenied": denied,
            "freshSessionRecallMatched": true,
            "tempWorkspaceDeleted": true,
            "leakedFiles": leaked
        }
    }))
    .unwrap()
}

#[tokio::test]
async fn off_by_default_returns_404_with_security_headers_before_auth() {
    let (state, auth, _, _) = make_state(false, WINTER_0500_EST, false);
    let app = two_tier_canary_router(state);

    for (method, uri) in [
        (Method::GET, "/status"),
        (Method::POST, "/status"),
        (Method::POST, "/tier-a/evaluate"),
        (Method::GET, "/tier-a/evaluate"),
        (Method::POST, "/tier-b/preflight"),
        (Method::POST, "/tier-b/evaluate"),
        (Method::OPTIONS, "/tier-b/evaluate"),
        (Method::GET, "/unknown"),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "uri={uri}");
        assert_security_headers(&res);
    }
    assert_eq!(auth.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn auth_csrf_origin_headers_content_type_bounds_and_forged_fields_fail_closed() {
    let (state, _, _, _) = make_state(true, WINTER_0500_EST, false);
    let app = two_tier_canary_router(state);

    // Wrong method on all 4 endpoints -> 405 + Allow + security headers.
    for (method, uri, allow) in [
        (Method::POST, "/status", "GET"),
        (Method::GET, "/tier-a/evaluate", "POST"),
        (Method::GET, "/tier-b/preflight", "POST"),
        (Method::GET, "/tier-b/evaluate", "POST"),
    ] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED, "uri={uri}");
        assert_eq!(
            res.headers().get(header::ALLOW).and_then(|v| v.to_str().ok()),
            Some(allow)
        );
        assert_security_headers(&res);
    }

    // Authorization header refused on GET and POST (403).
    let bearer_get = Request::builder()
        .method(Method::GET)
        .uri("/status")
        .header(header::AUTHORIZATION, "Bearer nope")
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(bearer_get).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let mut bearer_post = post_json("/tier-b/preflight", valid_tier_b_preflight_body(VALID_UUID_WORKSPACE));
    bearer_post
        .headers_mut()
        .insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer nope"));
    assert_eq!(
        app.clone().oneshot(bearer_post).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Forbidden Diary/temp headers and non-UTF-8 Cookie -> 403.
    let mut diary_hdr = post_json("/tier-b/preflight", valid_tier_b_preflight_body(VALID_UUID_WORKSPACE));
    diary_hdr
        .headers_mut()
        .insert("x-noevia-diary", HeaderValue::from_static("1"));
    assert_eq!(
        app.clone().oneshot(diary_hdr).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let non_utf8_cookie = Request::builder()
        .method(Method::GET)
        .uri("/status")
        .header(header::COOKIE, HeaderValue::from_bytes(b"tc_session=\xff\xfe").unwrap())
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(non_utf8_cookie).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Unauth -> 401; Device/Legacy/disabled/buggy_ok -> 403.
    assert_eq!(
        app.clone()
            .oneshot(get_req("/status", None, Some(ORIGIN), Some("same-origin")))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    for cookie in [
        "tc_session=device",
        "tc_session=legacy",
        "tc_session=disabled",
        "tc_session=buggy_ok",
    ] {
        assert_eq!(
            app.clone()
                .oneshot(get_req("/status", Some(cookie), Some(ORIGIN), Some("same-origin")))
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
    }

    // Missing/wrong/duplicate X-CSRF-Token -> 403.
    let mut missing_csrf = post_json("/tier-b/preflight", valid_tier_b_preflight_body(VALID_UUID_WORKSPACE));
    missing_csrf.headers_mut().remove("x-csrf-token");
    assert_eq!(
        app.clone().oneshot(missing_csrf).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let mut dup_csrf = post_json("/tier-b/preflight", valid_tier_b_preflight_body(VALID_UUID_WORKSPACE));
    dup_csrf
        .headers_mut()
        .append("x-csrf-token", HeaderValue::from_static(CSRF_TOKEN));
    assert_eq!(
        app.clone().oneshot(dup_csrf).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Content-Type & body size bounds.
    let mut bad_ct = post_json("/tier-b/preflight", valid_tier_b_preflight_body(VALID_UUID_WORKSPACE));
    bad_ct
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
    assert_eq!(
        app.clone().oneshot(bad_ct).await.unwrap().status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    let mut exact = valid_tier_b_preflight_body(VALID_UUID_WORKSPACE);
    exact.resize(MAX_CANARY_REQUEST_BYTES, b' ');
    assert_eq!(
        app.clone()
            .oneshot(post_json("/tier-b/preflight", exact))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        app.clone()
            .oneshot(post_json(
                "/tier-b/preflight",
                vec![b' '; MAX_CANARY_REQUEST_BYTES + 1]
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );

    // Duplicate, escaped-duplicate, empty/NUL, and client-forged authority fields -> 400.
    for raw in [
        b"".to_vec(),
        b"{\"harnessSlot\":\"novie\",\"syntheticQaAccount\":true,\"disposableWorkspace\":\"/tmp/noevia-canary-550e8400-e29b-41d4-a716-446655440000\",\"inferenceClass\":\"background\"}\0".to_vec(),
        br#"{"harnessSlot":"novie","harnessSlot":"hermes","syntheticQaAccount":true,"disposableWorkspace":"/tmp/noevia-canary-550e8400-e29b-41d4-a716-446655440000","inferenceClass":"background"}"#.to_vec(),
        br#"{"harnessSlot":"novie","\u0068arnessSlot":"hermes","syntheticQaAccount":true,"disposableWorkspace":"/tmp/noevia-canary-550e8400-e29b-41d4-a716-446655440000","inferenceClass":"background"}"#.to_vec(),
        br#"{"harnessSlot":"novie","syntheticQaAccount":true,"disposableWorkspace":"/tmp/noevia-canary-550e8400-e29b-41d4-a716-446655440000","inferenceClass":"background","evaluatedAtUtcSecs":1798884000}"#.to_vec(),
        br#"{"harnessSlot":"novie","syntheticQaAccount":true,"disposableWorkspace":"/tmp/noevia-canary-550e8400-e29b-41d4-a716-446655440000","inferenceClass":"background","userOrCompanionActive":false}"#.to_vec(),
    ] {
        let res = app.clone().oneshot(post_json("/tier-b/preflight", raw)).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_security_headers(&res);
    }
}

#[tokio::test]
async fn server_clock_activity_posture_diary_403_and_rolling_log_cap_enforced_over_http() {
    let (state, _, clock, activity) = make_state(true, WINTER_0500_EST, false);
    let app = two_tier_canary_router(state);

    // 1. Allowed outside blackout & idle.
    let pre_ok = app
        .clone()
        .oneshot(post_json(
            "/tier-b/preflight",
            valid_tier_b_preflight_body(VALID_UUID_WORKSPACE),
        ))
        .await
        .unwrap();
    assert_eq!(pre_ok.status(), StatusCode::OK);
    let (pre_json, _) = body_json(pre_ok).await;
    assert_eq!(pre_json.get("allowed"), Some(&json!(true)));
    assert_eq!(pre_json.get("yielded"), Some(&json!(false)));

    // 2. Server clock enters [03:55, 05:00) ET -> Tier B blocked regardless of client payload.
    clock.0.store(WINTER_0355_EST, Ordering::SeqCst);
    let pre_blackout = app
        .clone()
        .oneshot(post_json(
            "/tier-b/preflight",
            valid_tier_b_preflight_body(VALID_UUID_WORKSPACE),
        ))
        .await
        .unwrap();
    assert_eq!(pre_blackout.status(), StatusCode::OK);
    let (bo_json, _) = body_json(pre_blackout).await;
    assert_eq!(bo_json.get("allowed"), Some(&json!(false)));
    assert_eq!(
        bo_json.get("reasons"),
        Some(&json!(["blackout_window_0355_0500_et"]))
    );

    let (status_bo, _) = body_json(
        app.clone()
            .oneshot(get_req("/status", Some(COOKIE_ALICE), Some(ORIGIN), Some("same-origin")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status_bo.get("inBlackoutWindow"), Some(&json!(true)));

    // 3. Server clock leaves blackout, server activity posture becomes active -> forced yield.
    clock.0.store(WINTER_0500_EST, Ordering::SeqCst);
    activity.0.store(true, Ordering::SeqCst);
    let (yield_json, _) = body_json(
        app.clone()
            .oneshot(post_json(
                "/tier-b/preflight",
                valid_tier_b_preflight_body(VALID_UUID_WORKSPACE),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(yield_json.get("allowed"), Some(&json!(false)));
    assert_eq!(yield_json.get("yielded"), Some(&json!(true)));

    // 4. Activity idle again -> Diary 200 / model_reloads > 0 / leaked files fail closed; bad Tier A path rejected without echo.
    activity.0.store(false, Ordering::SeqCst);
    let (bad_b_json, _) = body_json(
        app.clone()
            .oneshot(post_json(
                "/tier-b/evaluate",
                valid_tier_b_eval_body(200, false, 1, 2),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(bad_b_json.get("passed"), Some(&json!(false)));
    assert_eq!(bad_b_json.get("diaryDenied"), Some(&json!(false)));

    let bad_path_res = app
        .clone()
        .oneshot(post_json(
            "/tier-a/evaluate",
            valid_tier_a_body("/tmp/noevia-canary-diary-secret-path"),
        ))
        .await
        .unwrap();
    assert_eq!(bad_path_res.status(), StatusCode::BAD_REQUEST);
    assert_security_headers(&bad_path_res);
    let (bad_path_json, bad_path_raw) = body_json(bad_path_res).await;
    assert_eq!(
        bad_path_json.get("error"),
        Some(&json!("invalid_temp_profile_path"))
    );
    assert!(!bad_path_raw.contains("diary-secret-path"));

    // 5. Rolling status log caps cleanly at MAX_STATUS_LOG_ENTRIES (64) across repeated evaluations.
    for _ in 0..(MAX_STATUS_LOG_ENTRIES + 5) {
        let res = app
            .clone()
            .oneshot(post_json(
                "/tier-a/evaluate",
                valid_tier_a_body("/tmp/noevia-canary-tier-a-run1"),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }
    let (status_json, _) = body_json(
        app.clone()
            .oneshot(get_req("/status", Some(COOKIE_ALICE), Some(ORIGIN), Some("same-origin")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status_json.get("logCap"), Some(&json!(MAX_STATUS_LOG_ENTRIES)));
    assert_eq!(
        status_json
            .get("recentRuns")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(MAX_STATUS_LOG_ENTRIES)
    );
}
