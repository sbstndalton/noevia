//! End-to-end HTTP integration tests for Goal Items 47w & 47k Slice 2 (`usage_router_http_router`).
//! Pure in-memory synthetic inputs; zero network calls, `std::fs`, `Command`, or plan mutations.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::usage_router::{
    usage_router_http_router, ProviderKind, ProviderQuotaSnapshot, QuotaSnapshotStore,
    ServerCandidateSpec, UsageRouterAuth, UsageRouterConfig, UsageRouterHttpState,
    CLAUDE_HARD_STOP_BPS, MAX_USAGE_ROUTER_REQUEST_BYTES, USAGE_ROUTER_CACHE_CONTROL,
    USAGE_ROUTER_CSP, USAGE_ROUTER_REFERRER_POLICY, USAGE_ROUTER_X_CONTENT_TYPE_OPTIONS,
    USAGE_ROUTER_X_FRAME_OPTIONS,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, PublicUser, Role};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;

const ORIGIN: &str = "https://engine.example.test";
const SESSION_COOKIE: &str = "ur_session=owner-valid";
const CSRF_TOKEN: &str = "ur-csrf-token-135790";
const BASE_NOW: u64 = 1_000_000;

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

impl UsageRouterAuth for StubAuth {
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
            "ur_session=member" => (
                Credential::Session {
                    id_hash: "mem-1".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Member,
                false,
            ),
            "ur_session=disabled" => (
                Credential::Session {
                    id_hash: "dis-1".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                true,
            ),
            "ur_session=device" => (
                Credential::Device {
                    grant_id: "g-1".to_owned(),
                    client_name: "cli".to_owned(),
                    expires_at: 9_999_999_999_999,
                },
                Role::Admin,
                false,
            ),
            "ur_session=legacy" => (Credential::Legacy, Role::Admin, false),
            "ur_session=buggy_ok" => return Err(StatusCode::OK),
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
        Some(USAGE_ROUTER_CACHE_CONTROL)
    );
    assert_eq!(
        h.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(USAGE_ROUTER_X_CONTENT_TYPE_OPTIONS)
    );
    assert_eq!(
        h.get(header::X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
        Some(USAGE_ROUTER_X_FRAME_OPTIONS)
    );
    assert_eq!(
        h.get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(USAGE_ROUTER_CSP)
    );
    assert_eq!(
        h.get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some(USAGE_ROUTER_REFERRER_POLICY)
    );
}

async fn body_text_and_json(res: Response<Body>) -> (String, Value) {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let val = serde_json::from_slice(&bytes).unwrap();
    (text, val)
}

fn quota(used: u64, elapsed: u64, weekly: u64, reserve: u64) -> ProviderQuotaSnapshot {
    ProviderQuotaSnapshot {
        window_used_bps: used,
        window_elapsed_bps: elapsed,
        weekly_used_bps: weekly,
        reserve_bps: reserve,
        stale: false,
        reset_credits_available: false,
        paid_extra_enabled: false,
    }
}

fn make_state(enabled: bool) -> (UsageRouterHttpState, Arc<StubAuth>, Arc<AtomicU64>) {
    let auth = Arc::new(StubAuth::new());
    let now_ms = Arc::new(AtomicU64::new(BASE_NOW));
    let clock_ref = Arc::clone(&now_ms);
    let store = QuotaSnapshotStore::new();
    store
        .replace_models(vec![
            ServerCandidateSpec {
                model_id: "local-qwen".to_owned(),
                provider: ProviderKind::Local,
                capability_score_bps: 7_500,
                healthy: true,
            },
            ServerCandidateSpec {
                model_id: "gemini-helium".to_owned(),
                provider: ProviderKind::Gemini,
                capability_score_bps: 9_200,
                healthy: true,
            },
            ServerCandidateSpec {
                model_id: "codex-main".to_owned(),
                provider: ProviderKind::Codex,
                capability_score_bps: 9_000,
                healthy: true,
            },
            ServerCandidateSpec {
                model_id: "claude-opus".to_owned(),
                provider: ProviderKind::Claude,
                capability_score_bps: 9_800,
                healthy: true,
            },
        ])
        .unwrap();
    store
        .upsert_quota(
            ProviderKind::Gemini,
            quota(2_000, 5_000, 3_000, 300),
            BASE_NOW,
            60_000,
        )
        .unwrap();
    store
        .upsert_quota(
            ProviderKind::Codex,
            quota(1_500, 5_000, 2_000, 300),
            BASE_NOW,
            60_000,
        )
        .unwrap();
    store
        .upsert_quota(
            ProviderKind::Claude,
            quota(4_000, 5_000, CLAUDE_HARD_STOP_BPS, 100),
            BASE_NOW,
            60_000,
        )
        .unwrap();

    let state = UsageRouterHttpState {
        config: UsageRouterConfig { enabled },
        expected_origin: ORIGIN.to_owned(),
        auth: Arc::clone(&auth) as Arc<dyn UsageRouterAuth>,
        store,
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
    let app = usage_router_http_router(state);

    for (method, uri) in [
        (Method::GET, "/quota-status"),
        (Method::POST, "/select-route"),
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
    let app = usage_router_http_router(state);
    let ok_body = serde_json::to_vec(&json!({
        "role": "code_builder",
        "sensitivity": "public",
        "targetsNovieLiveRuntime": false
    }))
    .unwrap();

    // Unauth -> 401 on GET and POST.
    assert_eq!(
        app.clone()
            .oneshot(get_req("/quota-status", None, Some(ORIGIN), Some("same-origin")))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    // Device / Legacy / Member / disabled / buggy OK -> 403.
    for cookie in [
        "ur_session=device",
        "ur_session=legacy",
        "ur_session=member",
        "ur_session=disabled",
        "ur_session=buggy_ok",
    ] {
        let res = app
            .clone()
            .oneshot(get_req(
                "/quota-status",
                Some(cookie),
                Some(ORIGIN),
                Some("same-origin"),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "cookie={cookie}");
        assert_security_headers(&res);
    }

    // Authorization header rejected on GET and POST -> 403.
    let mut bearer = authed_post("/select-route", ok_body.clone());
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
                "/quota-status",
                Some(SESSION_COOKIE),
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
                "/quota-status",
                Some(SESSION_COOKIE),
                Some(ORIGIN),
                Some("cross-site")
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    let mut bad_csrf = authed_post("/select-route", ok_body.clone());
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
            "/select-route",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
        ))
        .await
        .unwrap();
    assert_eq!(bad_m.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(bad_m.headers().get(header::ALLOW).unwrap(), "POST");
    assert_security_headers(&bad_m);

    let bad_m2 = app
        .clone()
        .oneshot(authed_post("/quota-status", vec![]))
        .await
        .unwrap();
    assert_eq!(bad_m2.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(bad_m2.headers().get(header::ALLOW).unwrap(), "GET");
    assert_security_headers(&bad_m2);

    // Content-Type strictness -> 415.
    let mut bad_ct = authed_post("/select-route", ok_body.clone());
    bad_ct
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
    assert_eq!(
        app.clone().oneshot(bad_ct).await.unwrap().status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    // Exact 32 KiB boundary -> 200; 32 KiB + 1 -> 413.
    let mut exact = ok_body;
    exact.resize(MAX_USAGE_ROUTER_REQUEST_BYTES, b' ');
    let exact_res = app
        .clone()
        .oneshot(authed_post("/select-route", exact))
        .await
        .unwrap();
    assert_eq!(exact_res.status(), StatusCode::OK);
    assert_security_headers(&exact_res);

    let too_big = app
        .clone()
        .oneshot(authed_post(
            "/select-route",
            vec![b' '; MAX_USAGE_ROUTER_REQUEST_BYTES + 1],
        ))
        .await
        .unwrap();
    assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_security_headers(&too_big);

    // Duplicate / escaped-duplicate / client-forged quota/authority fields -> 400.
    for raw in [
        br#"{"role":"code_builder","role":"code_builder","sensitivity":"public","targetsNovieLiveRuntime":false}"#.to_vec(),
        br#"{"role":"code_builder","\u0072ole":"code_builder","sensitivity":"public","targetsNovieLiveRuntime":false}"#.to_vec(),
        br#"{"role":"code_builder","sensitivity":"public","targetsNovieLiveRuntime":false,"quota":{}}"#.to_vec(),
        br#"{"role":"code_builder","sensitivity":"public","targetsNovieLiveRuntime":false,"candidates":[]}"#.to_vec(),
        br#"{"role":"code_builder","sensitivity":"public","targetsNovieLiveRuntime":false,"nowMs":0}"#.to_vec(),
        br#"{"role":"code_builder","sensitivity":"public","targetsNovieLiveRuntime":false,"paidExtraAllowed":true}"#.to_vec(),
        br#"{"role":"code_builder","sensitivity":"public","targetsNovieLiveRuntime":false,"resetCreditsUsed":true}"#.to_vec(),
        br#""#.to_vec(),
        b"{\"role\":\"code_builder\",\"sensitivity\":\"public\",\"targetsNovieLiveRuntime\":false}\0".to_vec(),
    ] {
        let res = app
            .clone()
            .oneshot(authed_post("/select-route", raw))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_security_headers(&res);
    }
}

#[tokio::test]
async fn select_route_uses_server_quota_store_enforces_privacy_claude_stop_and_503() {
    let (state, _, now_ms) = make_state(true);
    let app = usage_router_http_router(state.clone());

    // 1. Sensitive scope (Diary) with ONLY cloud model IDs -> 403 cloud_forbidden_for_sensitive_scope.
    let diary_cloud_only = app
        .clone()
        .oneshot(authed_post(
            "/select-route",
            serde_json::to_vec(&json!({
                "role": "general_chat",
                "sensitivity": "diary",
                "targetsNovieLiveRuntime": false,
                "modelIds": ["gemini-helium", "codex-main"]
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(diary_cloud_only.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&diary_cloud_only);
    let (_, d_json) = body_text_and_json(diary_cloud_only).await;
    assert_eq!(
        d_json.get("error").and_then(Value::as_str),
        Some("cloud_forbidden_for_sensitive_scope")
    );

    // 2. targetsNovieLiveRuntime: true -> 403 novie_consent_required.
    let novie_live = app
        .clone()
        .oneshot(authed_post(
            "/select-route",
            serde_json::to_vec(&json!({
                "role": "general_chat",
                "sensitivity": "public",
                "targetsNovieLiveRuntime": true
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(novie_live.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&novie_live);
    let (_, n_json) = body_text_and_json(novie_live).await;
    assert_eq!(
        n_json.get("error").and_then(Value::as_str),
        Some("novie_consent_required")
    );

    // 3. Valid request picks local-qwen (local-first bonus at 7500), paidExtraAllowed/resetCreditsUsed false.
    let ok = app
        .clone()
        .oneshot(authed_post(
            "/select-route",
            serde_json::to_vec(&json!({
                "role": "code_builder",
                "sensitivity": "internal",
                "targetsNovieLiveRuntime": false
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    assert_security_headers(&ok);
    let (_, ok_json) = body_text_and_json(ok).await;
    assert_eq!(ok_json.get("provider").and_then(Value::as_str), Some("local"));
    assert_eq!(ok_json.get("paidExtraAllowed").and_then(Value::as_bool), Some(false));
    assert_eq!(ok_json.get("resetCreditsUsed").and_then(Value::as_bool), Some(false));

    // 4. Advance server clock past quota TTL (stale cloud) -> cloud-only request returns 503 + Retry-After!
    now_ms.store(BASE_NOW + 61_000, Ordering::SeqCst);
    let stale = app
        .clone()
        .oneshot(authed_post(
            "/select-route",
            serde_json::to_vec(&json!({
                "role": "research",
                "sensitivity": "public",
                "targetsNovieLiveRuntime": false,
                "modelIds": ["gemini-helium", "codex-main"]
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(stale.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(stale.headers().get(header::RETRY_AFTER).unwrap(), "60");
    assert_security_headers(&stale);

    // 5. Claude-only CouncilSeat at 99% weekly hard stop -> 503 + Retry-After.
    let claude_stop = app
        .oneshot(authed_post(
            "/select-route",
            serde_json::to_vec(&json!({
                "role": "council_seat",
                "sensitivity": "public",
                "targetsNovieLiveRuntime": false,
                "modelIds": ["claude-opus"]
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(claude_stop.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(claude_stop.headers().get(header::RETRY_AFTER).unwrap(), "60");
    assert_security_headers(&claude_stop);
}

#[tokio::test]
async fn quota_status_returns_redacted_headroom_and_hard_stop_flags() {
    let (state, _, now_ms) = make_state(true);
    let app = usage_router_http_router(state);

    let res = app
        .clone()
        .oneshot(get_req(
            "/quota-status",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_security_headers(&res);
    let (raw, body) = body_text_and_json(res).await;
    assert!(!raw.contains("owner-valid"));
    assert!(!raw.contains("sess-1"));
    assert!(!raw.contains("accountId"));

    let providers = body.get("providers").and_then(Value::as_array).unwrap();
    assert_eq!(providers.len(), 3);
    let claude = providers
        .iter()
        .find(|p| p.get("provider").and_then(Value::as_str) == Some("claude"))
        .unwrap();
    assert_eq!(
        claude.get("claudeHardStopActive").and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        claude.get("paidExtraAllowed").and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        claude.get("resetCreditsUsed").and_then(Value::as_bool),
        Some(false)
    );

    // Advance server clock to u64::MAX fallback -> all cloud providers report stale: true.
    now_ms.store(u64::MAX, Ordering::SeqCst);
    let fb_res = app
        .oneshot(get_req(
            "/quota-status",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
        ))
        .await
        .unwrap();
    assert_eq!(fb_res.status(), StatusCode::OK);
    let (_, fb_body) = body_text_and_json(fb_res).await;
    for p in fb_body.get("providers").and_then(Value::as_array).unwrap() {
        assert_eq!(p.get("stale").and_then(Value::as_bool), Some(true));
    }
}
