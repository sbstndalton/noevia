//! End-to-end HTTP integration tests for Goal Item 79 Slice 2 (`split_brain_vram_router`).
//! Strictly synthetic telemetry and tasks; zero `std::fs`, zero GPU/host mutations, zero network.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, HeaderMap, Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::split_brain_vram::{
    split_brain_vram_router, SplitBrainAuth, SplitBrainVramConfig, SplitBrainVramState,
    MAX_SPLIT_BRAIN_REQUEST_BYTES, MIN_CARD_RESERVE_MIB, SPLIT_BRAIN_CACHE_CONTROL,
    SPLIT_BRAIN_CSP, SPLIT_BRAIN_REFERRER_POLICY, SPLIT_BRAIN_X_CONTENT_TYPE_OPTIONS,
    SPLIT_BRAIN_X_FRAME_OPTIONS,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, PublicUser, Role};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;

const ORIGIN: &str = "https://engine.example.test";
const SESSION_COOKIE: &str = "sb_session=owner-valid";
const CSRF_TOKEN: &str = "sb-csrf-token-987654";
const DIGEST_A: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const DIGEST_B: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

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

impl SplitBrainAuth for StubAuth {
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
            "sb_session=member" => (
                Credential::Session {
                    id_hash: "mem-1".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Member,
                false,
            ),
            "sb_session=disabled" => (
                Credential::Session {
                    id_hash: "dis-1".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                true,
            ),
            "sb_session=device" => (
                Credential::Device {
                    grant_id: "g-1".to_owned(),
                    client_name: "cli".to_owned(),
                    expires_at: 9_999_999_999_999,
                },
                Role::Admin,
                false,
            ),
            "sb_session=legacy" => (Credential::Legacy, Role::Admin, false),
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
        Some(SPLIT_BRAIN_CACHE_CONTROL)
    );
    assert_eq!(
        h.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(SPLIT_BRAIN_X_CONTENT_TYPE_OPTIONS)
    );
    assert_eq!(
        h.get(header::X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
        Some(SPLIT_BRAIN_X_FRAME_OPTIONS)
    );
    assert_eq!(
        h.get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(SPLIT_BRAIN_CSP)
    );
    assert_eq!(
        h.get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some(SPLIT_BRAIN_REFERRER_POLICY)
    );
}

async fn body_json(res: Response<Body>) -> Value {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

fn make_state(enabled: bool) -> (SplitBrainVramState, Arc<StubAuth>) {
    let auth = Arc::new(StubAuth::new());
    let state = SplitBrainVramState {
        config: SplitBrainVramConfig { enabled },
        expected_origin: ORIGIN.to_owned(),
        auth: Arc::clone(&auth) as Arc<dyn SplitBrainAuth>,
    };
    (state, auth)
}

fn post_req(
    uri: &str,
    cookie: Option<&str>,
    origin: Option<&str>,
    fetch_site: Option<&str>,
    csrf: Option<&str>,
    content_type: Option<&str>,
    body: Vec<u8>,
) -> Request<Body> {
    let mut b = Request::builder().method(Method::POST).uri(uri);
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    if let Some(o) = origin {
        b = b.header(header::ORIGIN, o);
    }
    if let Some(s) = fetch_site {
        b = b.header("sec-fetch-site", s);
    }
    if let Some(t) = csrf {
        b = b.header("x-csrf-token", t);
    }
    if let Some(ct) = content_type {
        b = b.header(header::CONTENT_TYPE, ct);
    }
    b.body(Body::from(body)).unwrap()
}

fn valid_plan_body() -> Value {
    json!({
        "telemetry": {
            "cards": [
                {
                    "cardIndex": 0,
                    "totalVramMiB": 32768,
                    "usedVramMiB": 12768,
                    "freeVramMiB": 20000,
                    "reserveMiB": MIN_CARD_RESERVE_MIB,
                    "usableVramMiB": 20000 - MIN_CARD_RESERVE_MIB,
                    "activeModelPinnedUser": true
                }
            ],
            "totalFreeVramMiB": 20000,
            "minCardReserveMiB": MIN_CARD_RESERVE_MIB,
            "userModelNeverEvicted": true,
            "liveSsdKvAllowed": false,
            "capturedAtMs": 1700000000000u64
        },
        "activeContextTokens": 32768,
        "kvBytesPerToken": 16384,
        "baseModelVramMiB": 8000,
        "maxContextTokens": 65536
    })
}

#[tokio::test]
async fn off_by_default_returns_404_with_security_headers_before_auth() {
    let (state, auth) = make_state(false);
    let app = split_brain_vram_router(state);

    for (method, uri) in [
        (Method::POST, "/plan"),
        (Method::POST, "/merge-gate"),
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
async fn auth_csrf_method_content_type_and_body_size_fail_closed() {
    let (state, _) = make_state(true);
    let app = split_brain_vram_router(state);
    let ok_bytes = serde_json::to_vec(&valid_plan_body()).unwrap();

    // Missing session -> 401.
    let unauth = app
        .clone()
        .oneshot(post_req(
            "/plan",
            None,
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            Some("application/json"),
            ok_bytes.clone(),
        ))
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
    assert_security_headers(&unauth);

    // Bearer header (alone or with session) -> 403.
    let bearer = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/plan")
                .header(header::AUTHORIZATION, "Bearer nvs_fake")
                .header(header::COOKIE, SESSION_COOKIE)
                .header(header::ORIGIN, ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", CSRF_TOKEN)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(ok_bytes.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bearer.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&bearer);

    // Non-session (Device/Legacy), member, disabled -> 403.
    for cookie in [
        "sb_session=device",
        "sb_session=legacy",
        "sb_session=member",
        "sb_session=disabled",
    ] {
        let res = app
            .clone()
            .oneshot(post_req(
                "/plan",
                Some(cookie),
                Some(ORIGIN),
                Some("same-origin"),
                Some(CSRF_TOKEN),
                Some("application/json"),
                ok_bytes.clone(),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "cookie={cookie}");
        assert_security_headers(&res);
    }

    // Origin, Sec-Fetch-Site, and CSRF failures -> 403.
    for (o, s, c) in [
        (None, Some("same-origin"), Some(CSRF_TOKEN)),
        (Some("https://evil.example.test"), Some("same-origin"), Some(CSRF_TOKEN)),
        (Some(ORIGIN), Some("cross-site"), Some(CSRF_TOKEN)),
        (Some(ORIGIN), Some("none"), Some(CSRF_TOKEN)),
        (Some(ORIGIN), Some("same-origin"), None),
        (Some(ORIGIN), Some("same-origin"), Some("wrong-csrf")),
    ] {
        let res = app
            .clone()
            .oneshot(post_req(
                "/merge-gate",
                Some(SESSION_COOKIE),
                o,
                s,
                c,
                Some("application/json"),
                ok_bytes.clone(),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_security_headers(&res);
    }

    // Wrong HTTP method -> 405 with Allow + security headers.
    let bad_method = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/plan")
                .header(header::COOKIE, SESSION_COOKIE)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_method.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(bad_method.headers().get(header::ALLOW).unwrap(), "POST");
    assert_security_headers(&bad_method);

    // Wrong Content-Type -> 415.
    let bad_ct = app
        .clone()
        .oneshot(post_req(
            "/plan",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            Some("text/plain"),
            ok_bytes,
        ))
        .await
        .unwrap();
    assert_eq!(bad_ct.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_security_headers(&bad_ct);

    // Body > 32 KiB -> 413.
    let huge = vec![b' '; MAX_SPLIT_BRAIN_REQUEST_BYTES + 1];
    let too_big = app
        .clone()
        .oneshot(post_req(
            "/plan",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            Some("application/json"),
            huge,
        ))
        .await
        .unwrap();
    assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_security_headers(&too_big);
}

#[tokio::test]
async fn plan_endpoint_validates_telemetry_and_returns_dynamic_split_plan() {
    let (state, _) = make_state(true);
    let app = split_brain_vram_router(state);

    // Happy path -> 200 with DynamicSplitPlan.
    let ok_res = app
        .clone()
        .oneshot(post_req(
            "/plan",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            Some("application/json"),
            serde_json::to_vec(&valid_plan_body()).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(ok_res.status(), StatusCode::OK);
    assert_security_headers(&ok_res);
    let plan = body_json(ok_res).await;
    assert_eq!(
        plan.get("recommendedSplitCount").and_then(Value::as_u64),
        Some(3)
    );
    assert_eq!(
        plan.get("preSplitAction").and_then(Value::as_str),
        Some("none")
    );

    // liveSsdKvAllowed=true, userModelNeverEvicted=false, reserveMiB<1536, unknown field, duplicate key -> 400.
    let mut ssd_bad = valid_plan_body();
    if let Some(t) = ssd_bad.get_mut("telemetry").and_then(Value::as_object_mut) {
        t.insert("liveSsdKvAllowed".to_owned(), json!(true));
    }
    let mut evict_bad = valid_plan_body();
    if let Some(t) = evict_bad.get_mut("telemetry").and_then(Value::as_object_mut) {
        t.insert("userModelNeverEvicted".to_owned(), json!(false));
    }
    let mut res_bad = valid_plan_body();
    if let Some(c0) = res_bad.pointer_mut("/telemetry/cards/0").and_then(Value::as_object_mut) {
        c0.insert("reserveMiB".to_owned(), json!(1024));
        c0.insert("usableVramMiB".to_owned(), json!(20000 - 1024));
    }
    let mut extra_bad = valid_plan_body();
    if let Some(obj) = extra_bad.as_object_mut() {
        obj.insert("extra".to_owned(), json!(true));
    }

    let dup_key = br#"{"telemetry":null,"telemetry":null,"activeContextTokens":1,"kvBytesPerToken":1,"baseModelVramMiB":1,"maxContextTokens":1}"#.to_vec();
    let esc_dup = br#"{"telemetry":null,"\u0074elemetry":null,"activeContextTokens":1,"kvBytesPerToken":1,"baseModelVramMiB":1,"maxContextTokens":1}"#.to_vec();

    for (idx, body) in [
        serde_json::to_vec(&ssd_bad).unwrap(),
        serde_json::to_vec(&evict_bad).unwrap(),
        serde_json::to_vec(&res_bad).unwrap(),
        serde_json::to_vec(&extra_bad).unwrap(),
        dup_key,
        esc_dup,
    ]
    .into_iter()
    .enumerate()
    {
        let res = app
            .clone()
            .oneshot(post_req(
                "/plan",
                Some(SESSION_COOKIE),
                Some(ORIGIN),
                Some("same-origin"),
                Some(CSRF_TOKEN),
                Some("application/json"),
                body,
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "bad_plan[{idx}]");
        assert_security_headers(&res);
    }
}

#[tokio::test]
async fn merge_gate_endpoint_maps_403_409_and_200_fifo_cleanly() {
    let (state, _) = make_state(true);
    let app = split_brain_vram_router(state);

    let consent = json!({
        "receiptId": "consent-0001",
        "grantedBy": "novie",
        "scope": "split_brain_merge_novie_runtime",
        "issuedAtMs": 100u64,
        "expiresAtMs": 1000u64,
        "explicitYes": true
    });

    // 1. Diary/private taint in 2nd brain -> 403 EmptySecondBrainViolation.
    let diary_body = serde_json::to_vec(&json!({
        "tasks": [{
            "id": "diary-task",
            "state": "running",
            "isDiaryOrPrivate": true,
            "touchesNovieRuntime": false
        }],
        "nowMs": 200u64
    }))
    .unwrap();
    let res_diary = app
        .clone()
        .oneshot(post_req(
            "/merge-gate",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            Some("application/json"),
            diary_body,
        ))
        .await
        .unwrap();
    assert_eq!(res_diary.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&res_diary);
    assert_eq!(
        body_json(res_diary).await.get("error").and_then(Value::as_str),
        Some("empty_second_brain_violation")
    );

    // 2. Touches Novie runtime without consent -> 403 NovieConsentRequired.
    let no_consent_body = serde_json::to_vec(&json!({
        "tasks": [{
            "id": "novie-task",
            "state": "queued_serial",
            "checkpointSha256": DIGEST_A,
            "isDiaryOrPrivate": false,
            "touchesNovieRuntime": true,
            "enqueueOrder": 0
        }],
        "nowMs": 200u64
    }))
    .unwrap();
    let res_nc = app
        .clone()
        .oneshot(post_req(
            "/merge-gate",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            Some("application/json"),
            no_consent_body,
        ))
        .await
        .unwrap();
    assert_eq!(res_nc.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&res_nc);
    assert_eq!(
        body_json(res_nc).await.get("error").and_then(Value::as_str),
        Some("novie_consent_required")
    );

    // 3. One task still running -> 409 HeldDraining { remainingTaskIds }.
    let draining_body = serde_json::to_vec(&json!({
        "tasks": [
            {
                "id": "task-a",
                "state": "running",
                "isDiaryOrPrivate": false,
                "touchesNovieRuntime": false
            },
            {
                "id": "task-b",
                "state": "queued_serial",
                "checkpointSha256": DIGEST_B,
                "isDiaryOrPrivate": false,
                "touchesNovieRuntime": true,
                "enqueueOrder": 1
            }
        ],
        "novieConsentReceipt": consent,
        "nowMs": 200u64
    }))
    .unwrap();
    let res_drain = app
        .clone()
        .oneshot(post_req(
            "/merge-gate",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            Some("application/json"),
            draining_body,
        ))
        .await
        .unwrap();
    assert_eq!(res_drain.status(), StatusCode::CONFLICT);
    assert_security_headers(&res_drain);
    let drain_json = body_json(res_drain).await;
    assert_eq!(
        drain_json.get("status").and_then(Value::as_str),
        Some("held_draining")
    );
    assert_eq!(
        drain_json.get("remainingTaskIds"),
        Some(&json!(["task-a"]))
    );

    // 4. All drained, checkpointed, queued serial + valid consent -> 200 ReadyToMerge (FIFO order by enqueueOrder).
    let ready_body = serde_json::to_vec(&json!({
        "tasks": [
            {
                "id": "task-a",
                "state": "queued_serial",
                "checkpointSha256": DIGEST_A,
                "isDiaryOrPrivate": false,
                "touchesNovieRuntime": false,
                "enqueueOrder": 2
            },
            {
                "id": "task-b",
                "state": "queued_serial",
                "checkpointSha256": DIGEST_B,
                "isDiaryOrPrivate": false,
                "touchesNovieRuntime": true,
                "enqueueOrder": 1
            }
        ],
        "novieConsentReceipt": consent,
        "nowMs": 200u64
    }))
    .unwrap();
    let res_ready = app
        .clone()
        .oneshot(post_req(
            "/merge-gate",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            Some("application/json"),
            ready_body,
        ))
        .await
        .unwrap();
    assert_eq!(res_ready.status(), StatusCode::OK);
    assert_security_headers(&res_ready);
    let ready_json = body_json(res_ready).await;
    assert_eq!(
        ready_json.get("status").and_then(Value::as_str),
        Some("ready_to_merge")
    );
    assert_eq!(
        ready_json.get("serialQueueFifo"),
        Some(&json!(["task-b", "task-a"]))
    );
    assert_eq!(
        ready_json.get("maxConcurrentTasks").and_then(Value::as_u64),
        Some(1)
    );

    // 5. Duplicate enqueueOrder -> 400.
    let dup_order = serde_json::to_vec(&json!({
        "tasks": [
            {
                "id": "task-a",
                "state": "queued_serial",
                "checkpointSha256": DIGEST_A,
                "isDiaryOrPrivate": false,
                "touchesNovieRuntime": false,
                "enqueueOrder": 1
            },
            {
                "id": "task-b",
                "state": "queued_serial",
                "checkpointSha256": DIGEST_B,
                "isDiaryOrPrivate": false,
                "touchesNovieRuntime": false,
                "enqueueOrder": 1
            }
        ],
        "nowMs": 200u64
    }))
    .unwrap();
    let res_dup = app
        .oneshot(post_req(
            "/merge-gate",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            Some("application/json"),
            dup_order,
        ))
        .await
        .unwrap();
    assert_eq!(res_dup.status(), StatusCode::BAD_REQUEST);
    assert_security_headers(&res_dup);
}
