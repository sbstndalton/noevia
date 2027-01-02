//! End-to-end HTTP integration tests for Goal Item 79 Slices 2–3 (`split_brain_vram_router`).
//! Strictly synthetic telemetry and tasks; zero `std::fs`, zero GPU/host mutations, zero network.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::split_brain_vram::{
    split_brain_vram_router, AuthoritativeConsentRegistry, SplitBrainAuth, SplitBrainGateStore,
    SplitBrainHttpState, SplitBrainMergeGate, SplitBrainVramConfig, MAX_SPLIT_BRAIN_REQUEST_BYTES,
    MIN_CARD_RESERVE_MIB, SPLIT_BRAIN_CACHE_CONTROL, SPLIT_BRAIN_CSP, SPLIT_BRAIN_REFERRER_POLICY,
    SPLIT_BRAIN_X_CONTENT_TYPE_OPTIONS, SPLIT_BRAIN_X_FRAME_OPTIONS,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, PublicUser, Role};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;

const ORIGIN: &str = "https://engine.example.test";
const SESSION_COOKIE: &str = "sb_session=owner-valid";
const CSRF_TOKEN: &str = "sb-csrf-token-987654";
const CONSENT_SCOPE: &str = "split_brain_merge_novie_runtime";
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
            "sb_session=teapot" => return Err(StatusCode::FORBIDDEN),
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

fn make_state(enabled: bool) -> (SplitBrainHttpState, Arc<StubAuth>, Arc<AtomicU64>) {
    let auth = Arc::new(StubAuth::new());
    let now_ms = Arc::new(AtomicU64::new(1_000_000));
    let clock_ref = Arc::clone(&now_ms);
    let state = SplitBrainHttpState {
        config: SplitBrainVramConfig { enabled },
        expected_origin: ORIGIN.to_owned(),
        auth: Arc::clone(&auth) as Arc<dyn SplitBrainAuth>,
        gate_store: SplitBrainGateStore::new(SplitBrainMergeGate::new()),
        clock: Arc::new(move || clock_ref.load(Ordering::SeqCst)),
        consent_registry: AuthoritativeConsentRegistry::new(),
    };
    (state, auth, now_ms)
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

fn authed_post(uri: &str, body: Vec<u8>) -> Request<Body> {
    post_req(
        uri,
        Some(SESSION_COOKIE),
        Some(ORIGIN),
        Some("same-origin"),
        Some(CSRF_TOKEN),
        Some("application/json"),
        body,
    )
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
    let (state, auth, _) = make_state(false);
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
async fn auth_csrf_headers_content_type_and_body_bounds_fail_closed() {
    let (state, _, _) = make_state(true);
    let app = split_brain_vram_router(state.clone());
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

    // Non-401 error returned by SplitBrainAuth propagates matching error code.
    let auth_forb = app
        .clone()
        .oneshot(post_req(
            "/plan",
            Some("sb_session=teapot"),
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            Some("application/json"),
            ok_bytes.clone(),
        ))
        .await
        .unwrap();
    assert_eq!(auth_forb.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        body_json(auth_forb).await.get("error").and_then(Value::as_str),
        Some("forbidden")
    );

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
        (
            Some("https://evil.example.test"),
            Some("same-origin"),
            Some(CSRF_TOKEN),
        ),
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
                b"{}".to_vec(),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_security_headers(&res);
    }

    // Duplicate and non-UTF-8 Origin / Sec-Fetch-Site / X-CSRF-Token -> 403.
    for (hdr_name, val1, val2) in [
        (
            header::ORIGIN.as_str(),
            HeaderValue::from_static(ORIGIN),
            HeaderValue::from_static(ORIGIN),
        ),
        (
            "sec-fetch-site",
            HeaderValue::from_static("same-origin"),
            HeaderValue::from_static("same-origin"),
        ),
        (
            "x-csrf-token",
            HeaderValue::from_static(CSRF_TOKEN),
            HeaderValue::from_static(CSRF_TOKEN),
        ),
    ] {
        let mut req = authed_post("/plan", ok_bytes.clone());
        req.headers_mut().append(hdr_name, val1);
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "dup={hdr_name}");
        assert_security_headers(&res);

        let mut req_bin = authed_post("/plan", ok_bytes.clone());
        req_bin
            .headers_mut()
            .insert(hdr_name, HeaderValue::from_bytes(&[0xff]).unwrap());
        let _ = val2;
        let res_bin = app.clone().oneshot(req_bin).await.unwrap();
        assert_eq!(res_bin.status(), StatusCode::FORBIDDEN, "nonutf8={hdr_name}");
        assert_security_headers(&res_bin);
    }

    // Invalid configured expected_origin fails closed -> 403.
    for bad_origin in [
        "https://engine.example.test:08443",
        "https://..",
        "https://-bad.example.test",
    ] {
        let mut bad_state = state.clone();
        bad_state.expected_origin = bad_origin.to_owned();
        let bad_app = split_brain_vram_router(bad_state);
        let res = bad_app
            .oneshot(post_req(
                "/plan",
                Some(SESSION_COOKIE),
                Some(bad_origin),
                Some("same-origin"),
                Some(CSRF_TOKEN),
                Some("application/json"),
                ok_bytes.clone(),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "origin={bad_origin}");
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

    // Valid Content-Type with charset=utf-8 -> 200.
    let ct_utf8 = app
        .clone()
        .oneshot(post_req(
            "/plan",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            Some("application/json; charset=utf-8"),
            ok_bytes.clone(),
        ))
        .await
        .unwrap();
    assert_eq!(ct_utf8.status(), StatusCode::OK);
    assert_security_headers(&ct_utf8);

    // Rejected Content-Type variants -> 415.
    for ct in [
        "text/plain",
        "application/json; charset=latin1",
        "application/json;",
        "application/json; charset=utf-8; charset=utf-8",
        "application/json; char set = utf-8",
    ] {
        let bad_ct = app
            .clone()
            .oneshot(post_req(
                "/plan",
                Some(SESSION_COOKIE),
                Some(ORIGIN),
                Some("same-origin"),
                Some(CSRF_TOKEN),
                Some(ct),
                ok_bytes.clone(),
            ))
            .await
            .unwrap();
        assert_eq!(bad_ct.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE, "ct={ct}");
        assert_security_headers(&bad_ct);
    }

    // Duplicate Content-Type header -> 415.
    let mut dup_ct = authed_post("/plan", ok_bytes.clone());
    dup_ct
        .headers_mut()
        .append(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let dup_ct_res = app.clone().oneshot(dup_ct).await.unwrap();
    assert_eq!(dup_ct_res.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_security_headers(&dup_ct_res);

    // Empty body and raw NUL byte -> 400.
    for bad_body in [Vec::new(), b"{\"a\":0}\0".to_vec()] {
        let res = app
            .clone()
            .oneshot(authed_post("/plan", bad_body))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_security_headers(&res);
    }

    // Exact 32 KiB boundary -> 200; 32 KiB + 1 -> 413.
    let mut exact_bytes = ok_bytes;
    assert!(exact_bytes.len() < MAX_SPLIT_BRAIN_REQUEST_BYTES);
    exact_bytes.resize(MAX_SPLIT_BRAIN_REQUEST_BYTES, b' ');
    let exact_res = app
        .clone()
        .oneshot(authed_post("/plan", exact_bytes))
        .await
        .unwrap();
    assert_eq!(exact_res.status(), StatusCode::OK);
    assert_security_headers(&exact_res);

    let huge = vec![b' '; MAX_SPLIT_BRAIN_REQUEST_BYTES + 1];
    let too_big = app
        .clone()
        .oneshot(authed_post("/plan", huge))
        .await
        .unwrap();
    assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_security_headers(&too_big);
}

#[tokio::test]
async fn plan_endpoint_validates_telemetry_and_returns_exact_error_codes() {
    let (state, _, _) = make_state(true);
    let app = split_brain_vram_router(state);

    // Happy path -> 200 with DynamicSplitPlan.
    let ok_res = app
        .clone()
        .oneshot(authed_post(
            "/plan",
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

    // Exact error codes on telemetry invariant violations.
    let mut ssd_bad = valid_plan_body();
    if let Some(t) = ssd_bad.get_mut("telemetry").and_then(Value::as_object_mut) {
        t.insert("liveSsdKvAllowed".to_owned(), json!(true));
    }
    let mut evict_bad = valid_plan_body();
    if let Some(t) = evict_bad.get_mut("telemetry").and_then(Value::as_object_mut) {
        t.insert("userModelNeverEvicted".to_owned(), json!(false));
    }
    let mut res_bad = valid_plan_body();
    if let Some(c0) = res_bad
        .pointer_mut("/telemetry/cards/0")
        .and_then(Value::as_object_mut)
    {
        c0.insert("reserveMiB".to_owned(), json!(1024));
        c0.insert("usableVramMiB".to_owned(), json!(20000 - 1024));
    }

    for (body, expected_code) in [
        (serde_json::to_vec(&ssd_bad).unwrap(), "live_ssd_kv_forbidden"),
        (
            serde_json::to_vec(&evict_bad).unwrap(),
            "user_model_eviction_forbidden",
        ),
        (serde_json::to_vec(&res_bad).unwrap(), "reserve_below_floor"),
    ] {
        let res = app
            .clone()
            .oneshot(authed_post("/plan", body))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_security_headers(&res);
        assert_eq!(
            body_json(res).await.get("error").and_then(Value::as_str),
            Some(expected_code)
        );
    }

    // Unknown field and valid-scalar duplicate / unicode-escaped duplicate keys -> 400.
    let mut extra_bad = valid_plan_body();
    if let Some(obj) = extra_bad.as_object_mut() {
        obj.insert("extra".to_owned(), json!(true));
    }
    let valid_tel = serde_json::to_string(valid_plan_body().get("telemetry").unwrap()).unwrap();
    let dup_scalar = format!(
        "{{\"telemetry\":{valid_tel},\"activeContextTokens\":32768,\"activeContextTokens\":32768,\"kvBytesPerToken\":16384,\"baseModelVramMiB\":8000,\"maxContextTokens\":65536}}"
    )
    .into_bytes();
    let esc_dup_scalar = format!(
        "{{\"telemetry\":{valid_tel},\"activeContextTokens\":32768,\"\\u0061ctiveContextTokens\":32768,\"kvBytesPerToken\":16384,\"baseModelVramMiB\":8000,\"maxContextTokens\":65536}}"
    )
    .into_bytes();

    for (idx, body) in [
        serde_json::to_vec(&extra_bad).unwrap(),
        dup_scalar,
        esc_dup_scalar,
    ]
    .into_iter()
    .enumerate()
    {
        let res = app
            .clone()
            .oneshot(authed_post("/plan", body))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "bad_plan[{idx}]");
        assert_security_headers(&res);
    }
}

#[tokio::test]
async fn merge_gate_uses_authoritative_state_clock_and_single_use_consent() {
    let (state, _, now_ms) = make_state(true);
    let app = split_brain_vram_router(state.clone());

    // 1. Client-supplied tasks / nowMs / novieConsentReceipt / duplicate consentToken -> 400.
    let forged_bodies = [
        json!({"tasks": []}),
        json!({"nowMs": 100}),
        json!({
            "novieConsentReceipt": {
                "receiptId": "forged-0001",
                "grantedBy": "novie",
                "scope": CONSENT_SCOPE,
                "issuedAtMs": 0,
                "expiresAtMs": 9_999_999_999u64,
                "explicitYes": true
            }
        }),
    ];
    for (idx, body) in forged_bodies.into_iter().enumerate() {
        let res = app
            .clone()
            .oneshot(authed_post(
                "/merge-gate",
                serde_json::to_vec(&body).unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "forged[{idx}]");
        assert_security_headers(&res);
    }
    for raw in [
        br#"{"consentToken":null,"consentToken":null}"#.to_vec(),
        br#"{"consentToken":null,"\u0063onsentToken":null}"#.to_vec(),
    ] {
        let res = app
            .clone()
            .oneshot(authed_post("/merge-gate", raw))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_security_headers(&res);
    }

    // 2. Register authoritative server-side tasks: task-a running, task-b queued serial (Novie runtime).
    state
        .gate_store
        .with_gate_mut(|g| {
            g.register_running_task("task-b", false, true).unwrap();
            g.mark_soft_stopped("task-b").unwrap();
            g.save_checkpoint("task-b", DIGEST_B).unwrap();
            g.queue_serial("task-b").unwrap();
            g.register_running_task("task-a", false, false).unwrap();
        })
        .unwrap();

    // Missing consent token -> 403 novie_consent_required.
    let res_no_tok = app
        .clone()
        .oneshot(authed_post("/merge-gate", b"{}".to_vec()))
        .await
        .unwrap();
    assert_eq!(res_no_tok.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&res_no_tok);
    assert_eq!(
        body_json(res_no_tok).await.get("error").and_then(Value::as_str),
        Some("novie_consent_required")
    );

    // Forged / malformed token -> 403 novie_consent_required.
    for fake_tok in ["not-hex", DIGEST_A] {
        let res = app
            .clone()
            .oneshot(authed_post(
                "/merge-gate",
                serde_json::to_vec(&json!({ "consentToken": fake_tok })).unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_security_headers(&res);
        assert_eq!(
            body_json(res).await.get("error").and_then(Value::as_str),
            Some("novie_consent_required")
        );
    }

    // Issue expired consent receipt (TTL 5000ms at t=1_000_000), advance server clock past expiry.
    let (_, exp_token) = state
        .consent_registry
        .issue_consent_receipt("exp-consent-01", CONSENT_SCOPE, 5_000, now_ms.load(Ordering::SeqCst))
        .unwrap();
    now_ms.store(1_006_000, Ordering::SeqCst);
    let res_exp = app
        .clone()
        .oneshot(authed_post(
            "/merge-gate",
            serde_json::to_vec(&json!({ "consentToken": exp_token })).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(res_exp.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&res_exp);
    assert_eq!(
        body_json(res_exp).await.get("error").and_then(Value::as_str),
        Some("novie_consent_required")
    );

    // Issue revoked consent -> 403.
    let (_, rev_token) = state
        .consent_registry
        .issue_consent_receipt("rev-consent-01", CONSENT_SCOPE, 60_000, now_ms.load(Ordering::SeqCst))
        .unwrap();
    assert!(state.consent_registry.revoke_consent("rev-consent-01").unwrap());
    let res_rev = app
        .clone()
        .oneshot(authed_post(
            "/merge-gate",
            serde_json::to_vec(&json!({ "consentToken": rev_token })).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(res_rev.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&res_rev);

    // Issue valid consent while task-a is still running -> 409 HeldDraining (and consent NOT burned!).
    let (_, valid_token) = state
        .consent_registry
        .issue_consent_receipt("ok-consent-001", CONSENT_SCOPE, 60_000, now_ms.load(Ordering::SeqCst))
        .unwrap();
    let tok_body = serde_json::to_vec(&json!({ "consentToken": valid_token })).unwrap();
    let res_drain = app
        .clone()
        .oneshot(authed_post("/merge-gate", tok_body.clone()))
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
    assert_eq!(
        state
            .consent_registry
            .active_count(now_ms.load(Ordering::SeqCst))
            .unwrap(),
        1
    );

    // Complete draining task-a on the authoritative server gate.
    state
        .gate_store
        .with_gate_mut(|g| {
            g.mark_soft_stopped("task-a").unwrap();
            g.save_checkpoint("task-a", DIGEST_A).unwrap();
            g.queue_serial("task-a").unwrap();
        })
        .unwrap();

    // Two concurrent requests with the same single-use consent token: strictly one 200 and one 403!
    let (r1, r2) = tokio::join!(
        app.clone().oneshot(authed_post("/merge-gate", tok_body.clone())),
        app.clone().oneshot(authed_post("/merge-gate", tok_body.clone())),
    );
    let (r1, r2) = (r1.unwrap(), r2.unwrap());
    assert_security_headers(&r1);
    assert_security_headers(&r2);
    let (ok_res, rej_res) = if r1.status() == StatusCode::OK {
        (r1, r2)
    } else {
        (r2, r1)
    };
    assert_eq!(ok_res.status(), StatusCode::OK);
    assert_eq!(rej_res.status(), StatusCode::FORBIDDEN);
    let ready_json = body_json(ok_res).await;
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

    // Explicit replay after atomic burn -> 403 novie_consent_required.
    let res_replay = app
        .oneshot(authed_post("/merge-gate", tok_body))
        .await
        .unwrap();
    assert_eq!(res_replay.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&res_replay);
    assert_eq!(
        body_json(res_replay).await.get("error").and_then(Value::as_str),
        Some("novie_consent_required")
    );
    assert_eq!(
        state
            .consent_registry
            .active_count(now_ms.load(Ordering::SeqCst))
            .unwrap(),
        0
    );
}
