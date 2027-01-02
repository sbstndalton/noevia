//! End-to-end HTTP integration tests for Goal Item 78 Slice 2 (`workflow_closet_router`).
//! Pure in-memory synthetic inputs; zero `std::fs`, `Command`, network calls, floats, or live wiring.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::workflow_closet::{
    workflow_closet_router, WorkflowClosetAuth, WorkflowClosetHttpState, WorkflowRegistry,
    MAX_WORKFLOW_CLOSET_REQUEST_BYTES, WORKFLOW_CLOSET_CACHE_CONTROL, WORKFLOW_CLOSET_CSP,
    WORKFLOW_CLOSET_REFERRER_POLICY, WORKFLOW_CLOSET_X_CONTENT_TYPE_OPTIONS,
    WORKFLOW_CLOSET_X_FRAME_OPTIONS,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, PublicUser, Role};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;

const ORIGIN: &str = "https://engine.example.test";
const COOKIE_ALICE: &str = "wc_session=alice-valid";
const CSRF_TOKEN: &str = "wc-csrf-token-135790";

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

impl WorkflowClosetAuth for StubAuth {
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
            "wc_session=disabled" => (
                "user-dis",
                Credential::Session {
                    id_hash: "sess-d".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                true,
            ),
            "wc_session=device" => (
                "user-dev",
                Credential::Device {
                    grant_id: "g-1".to_owned(),
                    client_name: "cli".to_owned(),
                    expires_at: 9_999_999_999_999,
                },
                Role::Admin,
                false,
            ),
            "wc_session=legacy" => ("user-leg", Credential::Legacy, Role::Admin, false),
            "wc_session=buggy_ok" => return Err(StatusCode::OK),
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
        Some(WORKFLOW_CLOSET_CACHE_CONTROL)
    );
    assert_eq!(
        h.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(WORKFLOW_CLOSET_X_CONTENT_TYPE_OPTIONS)
    );
    assert_eq!(
        h.get(header::X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
        Some(WORKFLOW_CLOSET_X_FRAME_OPTIONS)
    );
    assert_eq!(
        h.get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(WORKFLOW_CLOSET_CSP)
    );
    assert_eq!(
        h.get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some(WORKFLOW_CLOSET_REFERRER_POLICY)
    );
}

async fn body_json(res: Response<Body>) -> (Value, String) {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let val = serde_json::from_slice(&bytes).unwrap();
    (val, text)
}

fn make_state(enabled: bool, activity_audit_opt_in: bool) -> (WorkflowClosetHttpState, Arc<StubAuth>) {
    let auth = Arc::new(StubAuth::new());
    let state = WorkflowClosetHttpState {
        enabled,
        activity_audit_opt_in,
        registry: WorkflowRegistry::new(),
        expected_origin: ORIGIN.to_owned(),
        auth: Arc::clone(&auth) as Arc<dyn WorkflowClosetAuth>,
    };
    (state, auth)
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

fn valid_part_render_body() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "templateId": "make_3d_printed_part",
        "mode": "fixed_steps_only",
        "filledBlanks": {
            "part_name": { "kind": "text", "value": "desk-lamp clip" },
            "width_mm": { "kind": "dimension_mm", "value": 42 },
            "material": { "kind": "material", "value": "petg" },
            "use_case": { "kind": "choice", "value": "workshop_jig" }
        }
    }))
    .unwrap()
}

fn valid_activity_body(label: &str, source_kind: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "input": {
            "sourceKind": source_kind,
            "activityLabel": label,
            "notesSummary": "repeatable bench check",
            "isRepeatable": true,
            "hasFixedIo": true,
            "deterministicPossible": true,
            "needsJudgmentOrCoordination": false,
            "requiresPhysicalOnlyStep": false,
            "personalCreativeOrSensitive": false,
            "hasPhysicalImprovementOpportunity": false
        }
    }))
    .unwrap()
}

#[tokio::test]
async fn off_by_default_returns_404_with_security_headers_before_auth() {
    let (state, auth) = make_state(false, false);
    let app = workflow_closet_router(state);

    for (method, uri) in [
        (Method::GET, "/templates"),
        (Method::POST, "/templates"),
        (Method::POST, "/render-plan"),
        (Method::GET, "/render-plan"),
        (Method::POST, "/compare-benchmark"),
        (Method::POST, "/activity-audit"),
        (Method::OPTIONS, "/activity-audit"),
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
    let (state, _) = make_state(true, false);
    let app = workflow_closet_router(state);

    // Wrong method on all 4 endpoints -> 405 + Allow + security headers.
    for (method, uri, allow) in [
        (Method::POST, "/templates", "GET"),
        (Method::GET, "/render-plan", "POST"),
        (Method::GET, "/compare-benchmark", "POST"),
        (Method::GET, "/activity-audit", "POST"),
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
        .uri("/templates")
        .header(header::AUTHORIZATION, "Bearer nope")
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.clone().oneshot(bearer_get).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let mut bearer_post = post_json("/render-plan", valid_part_render_body());
    bearer_post
        .headers_mut()
        .insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer nope"));
    assert_eq!(
        app.clone().oneshot(bearer_post).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Forbidden Diary / temporary-session headers & cookies refused (403).
    for (hdr, val) in [
        ("x-noevia-diary", "1"),
        ("x-temp-session", "1"),
        ("x-private-time", "1"),
        ("x-testing-mode", "1"),
    ] {
        let mut req = post_json("/render-plan", valid_part_render_body());
        req.headers_mut().insert(hdr, HeaderValue::from_static(val));
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "header={hdr}");
        assert_security_headers(&res);
    }

    for diary_cookie in [
        "wc_session=alice-valid; __Host-noevia_diary_vault=abc",
        "wc_session=alice-valid; noevia-diary=1",
        "wc_session=alice-valid; private_time=1",
    ] {
        let res = app
            .clone()
            .oneshot(get_req(
                "/templates",
                Some(diary_cookie),
                Some(ORIGIN),
                Some("same-origin"),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_security_headers(&res);
    }

    // Non-UTF-8 Cookie header fails closed (403).
    let non_utf8_cookie = Request::builder()
        .method(Method::GET)
        .uri("/templates")
        .header(header::COOKIE, HeaderValue::from_bytes(b"wc_session=\xff\xfe").unwrap())
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    let non_utf8_res = app.clone().oneshot(non_utf8_cookie).await.unwrap();
    assert_eq!(non_utf8_res.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&non_utf8_res);

    // Wrong, missing, non-canonical, or duplicate Origin / Sec-Fetch-Site -> 403.
    for (origin, site) in [
        (None, Some("same-origin")),
        (Some("http://engine.example.test"), Some("same-origin")),
        (Some("https://evil.example.test"), Some("same-origin")),
        (Some(ORIGIN), Some("cross-site")),
        (Some(ORIGIN), None),
    ] {
        let res = app
            .clone()
            .oneshot(get_req("/templates", Some(COOKIE_ALICE), origin, site))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_security_headers(&res);
    }
    let mut dup_origin = get_req("/templates", Some(COOKIE_ALICE), Some(ORIGIN), Some("same-origin"));
    dup_origin
        .headers_mut()
        .append(header::ORIGIN, HeaderValue::from_static(ORIGIN));
    assert_eq!(
        app.clone().oneshot(dup_origin).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Unauth -> 401; Device/Legacy/disabled/buggy_ok -> 403.
    assert_eq!(
        app.clone()
            .oneshot(get_req("/templates", None, Some(ORIGIN), Some("same-origin")))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    for cookie in [
        "wc_session=device",
        "wc_session=legacy",
        "wc_session=disabled",
        "wc_session=buggy_ok",
    ] {
        assert_eq!(
            app.clone()
                .oneshot(get_req("/templates", Some(cookie), Some(ORIGIN), Some("same-origin")))
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
    }

    // Missing/wrong/duplicate X-CSRF-Token -> 403.
    let mut missing_csrf = post_json("/render-plan", valid_part_render_body());
    missing_csrf.headers_mut().remove("x-csrf-token");
    assert_eq!(
        app.clone().oneshot(missing_csrf).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let mut wrong_csrf = post_json("/render-plan", valid_part_render_body());
    wrong_csrf
        .headers_mut()
        .insert("x-csrf-token", HeaderValue::from_static("bad-token"));
    assert_eq!(
        app.clone().oneshot(wrong_csrf).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let mut dup_csrf = post_json("/render-plan", valid_part_render_body());
    dup_csrf
        .headers_mut()
        .append("x-csrf-token", HeaderValue::from_static(CSRF_TOKEN));
    assert_eq!(
        app.clone().oneshot(dup_csrf).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Content-Type: application/json; charset=utf-8 -> 200; missing/text/plain/duplicate -> 415.
    let mut ct_utf8 = post_json("/render-plan", valid_part_render_body());
    ct_utf8.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    assert_eq!(
        app.clone().oneshot(ct_utf8).await.unwrap().status(),
        StatusCode::OK
    );
    let mut missing_ct = post_json("/render-plan", valid_part_render_body());
    missing_ct.headers_mut().remove(header::CONTENT_TYPE);
    assert_eq!(
        app.clone().oneshot(missing_ct).await.unwrap().status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    let mut dup_ct = post_json("/render-plan", valid_part_render_body());
    dup_ct
        .headers_mut()
        .append(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    assert_eq!(
        app.clone().oneshot(dup_ct).await.unwrap().status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    // Bad Content-Type -> 415; oversized -> 413; exact 32 KiB -> 200.
    let mut bad_ct = post_json("/render-plan", valid_part_render_body());
    bad_ct
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain"));
    assert_eq!(
        app.clone().oneshot(bad_ct).await.unwrap().status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    let mut exact = valid_part_render_body();
    exact.resize(MAX_WORKFLOW_CLOSET_REQUEST_BYTES, b' ');
    assert_eq!(
        app.clone()
            .oneshot(post_json("/render-plan", exact))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    assert_eq!(
        app.clone()
            .oneshot(post_json(
                "/render-plan",
                vec![b' '; MAX_WORKFLOW_CLOSET_REQUEST_BYTES + 1]
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );

    // Empty, NUL, duplicate, escaped-duplicate (top-level & filledBlanks), extra BlankValue field, and forged server-owned fields -> 400.
    for raw in [
        b"".to_vec(),
        b"{\"templateId\":\"make_3d_printed_part\",\"filledBlanks\":{},\"mode\":\"fixed_steps_only\"}\0".to_vec(),
        br#"{"templateId":"make_3d_printed_part","templateId":"make_mould","filledBlanks":{},"mode":"fixed_steps_only"}"#.to_vec(),
        br#"{"templateId":"make_3d_printed_part","\u0074emplateId":"make_mould","filledBlanks":{},"mode":"fixed_steps_only"}"#.to_vec(),
        br#"{"templateId":"make_3d_printed_part","filledBlanks":{"part_name":{"kind":"text","value":"noevia-diary"},"part_name":{"kind":"text","value":"safe"}},"mode":"fixed_steps_only"}"#.to_vec(),
        br#"{"templateId":"make_3d_printed_part","filledBlanks":{"part_name":{"kind":"text","value":"noevia-diary"},"\u0070art_name":{"kind":"text","value":"safe"}},"mode":"fixed_steps_only"}"#.to_vec(),
        br#"{"templateId":"make_3d_printed_part","filledBlanks":{"part_name":{"kind":"text","value":"clip","extra":1}},"mode":"fixed_steps_only"}"#.to_vec(),
        br#"{"templateId":"make_3d_printed_part","filledBlanks":{},"mode":"fixed_steps_only","template":{}}"#.to_vec(),
        br#"{"input":{"sourceKind":"workflow_summary","activityLabel":"x","isRepeatable":true,"hasFixedIo":true,"deterministicPossible":true,"needsJudgmentOrCoordination":false,"requiresPhysicalOnlyStep":false,"personalCreativeOrSensitive":false,"hasPhysicalImprovementOpportunity":false},"optInEnabled":true}"#.to_vec(),
    ] {
        let uri = if raw.starts_with(br#"{"input""#) {
            "/activity-audit"
        } else {
            "/render-plan"
        };
        let res = app.clone().oneshot(post_json(uri, raw)).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_security_headers(&res);
    }
}

#[tokio::test]
async fn all_four_endpoints_enforce_server_opt_in_and_redact_sensitive_payloads() {
    // 1. Server enabled=true, activity_audit_opt_in=false -> activity audit fails closed (403).
    let (no_opt_in_state, _) = make_state(true, false);
    let no_opt_in_app = workflow_closet_router(no_opt_in_state);

    let (tpl_json, _) = body_json(
        no_opt_in_app
            .clone()
            .oneshot(get_req("/templates", Some(COOKIE_ALICE), Some(ORIGIN), Some("same-origin")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(tpl_json.get("activityAuditOptIn"), Some(&json!(false)));
    assert_eq!(tpl_json.get("autoExecuteAllowed"), Some(&json!(false)));
    assert_eq!(
        tpl_json
            .get("templates")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(4)
    );

    let denied_audit = no_opt_in_app
        .clone()
        .oneshot(post_json(
            "/activity-audit",
            valid_activity_body("weekly sorting", "workflow_summary"),
        ))
        .await
        .unwrap();
    assert_eq!(denied_audit.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&denied_audit);
    let (denied_json, _) = body_json(denied_audit).await;
    assert_eq!(denied_json.get("error"), Some(&json!("opt_in_required")));

    // 2. Server enabled=true, activity_audit_opt_in=true -> all 4 endpoints work & fence secrets.
    let (on_state, _) = make_state(true, true);
    let on_app = workflow_closet_router(on_state);

    // Render valid plan.
    let render_res = on_app
        .clone()
        .oneshot(post_json("/render-plan", valid_part_render_body()))
        .await
        .unwrap();
    assert_eq!(render_res.status(), StatusCode::OK);
    let (plan_json, _) = body_json(render_res).await;
    assert_eq!(plan_json.get("autoExecuteAllowed"), Some(&json!(false)));
    assert_eq!(plan_json.get("requiresUserConfirmation"), Some(&json!(true)));

    // Render with Diary/secret/SSRF/injection fails 403 WITHOUT echoing raw input.
    let secret_payload = serde_json::to_vec(&json!({
        "templateId": "watch_link",
        "mode": "fixed_steps_only",
        "filledBlanks": {
            "link_url": { "kind": "safe_url", "value": "https://example.org/noevia%2ddiary?q=%22sk-987654%22" },
            "focus_note": { "kind": "text", "value": "summary" }
        }
    }))
    .unwrap();
    let wall_res = on_app
        .clone()
        .oneshot(post_json("/render-plan", secret_payload))
        .await
        .unwrap();
    assert_eq!(wall_res.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&wall_res);
    let (wall_json, wall_raw) = body_json(wall_res).await;
    assert_eq!(wall_json.get("error"), Some(&json!("unsafe_url")));
    assert!(!wall_raw.contains("987654"));
    assert!(!wall_raw.contains("noevia"));

    // Integer benchmark comparison works.
    let bench_body = serde_json::to_vec(&json!({
        "baseline": {
            "accuracyBps": 8000,
            "thinkingTokens": 10000,
            "wallMs": 20000,
            "deterministicSteps": 1,
            "totalSteps": 5
        },
        "guided": {
            "accuracyBps": 8500,
            "thinkingTokens": 2500,
            "wallMs": 10000,
            "deterministicSteps": 4,
            "totalSteps": 5
        }
    }))
    .unwrap();
    let bench_res = on_app
        .clone()
        .oneshot(post_json("/compare-benchmark", bench_body))
        .await
        .unwrap();
    assert_eq!(bench_res.status(), StatusCode::OK);
    let (bench_json, _) = body_json(bench_res).await;
    assert_eq!(bench_json.get("accuracyDeltaBps"), Some(&json!(500)));
    assert_eq!(bench_json.get("thinkingTokenReductionBps"), Some(&json!(7500)));
    assert_eq!(bench_json.get("meetsPromotionBar"), Some(&json!(true)));

    // Activity audit works for valid input, rejects Diary source without echo.
    let audit_ok = on_app
        .clone()
        .oneshot(post_json(
            "/activity-audit",
            valid_activity_body("weekly sorting", "workflow_summary"),
        ))
        .await
        .unwrap();
    assert_eq!(audit_ok.status(), StatusCode::OK);
    let (audit_json, _) = body_json(audit_ok).await;
    assert_eq!(audit_json.get("outcome"), Some(&json!("code_can_do_it")));
    assert_eq!(audit_json.get("autoCreateAllowed"), Some(&json!(false)));
    assert_eq!(audit_json.get("autoRunAllowed"), Some(&json!(false)));

    let audit_diary = on_app
        .clone()
        .oneshot(post_json(
            "/activity-audit",
            valid_activity_body("private-secret-label", "diary"),
        ))
        .await
        .unwrap();
    assert_eq!(audit_diary.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&audit_diary);
    let (audit_err, audit_raw) = body_json(audit_diary).await;
    assert_eq!(
        audit_err.get("error"),
        Some(&json!("sensitive_activity_forbidden"))
    );
    assert!(!audit_raw.contains("private-secret-label"));
}
