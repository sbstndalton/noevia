//! End-to-end HTTP integration tests for Goal Item 30 Slice 2 (`update_watch_router`).
//! Pure in-memory synthetic inputs; zero downloads, auto-updates, `std::fs`, `Command`, or network.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::addon_catalogue::AddonId;
use noevia_server::update_watch::{
    update_watch_router, ComponentVersionInput, ReceiptKind, RegisterReceiptInput,
    TrackedComponent, UpdateReceiptStore, UpdateWatchAuth, UpdateWatchConfig,
    UpdateWatchHttpState, UpdateWatchRegistry, MAX_UPDATE_WATCH_REQUEST_BYTES,
    UPDATE_WATCH_CACHE_CONTROL, UPDATE_WATCH_CSP, UPDATE_WATCH_REFERRER_POLICY,
    UPDATE_WATCH_X_CONTENT_TYPE_OPTIONS, UPDATE_WATCH_X_FRAME_OPTIONS,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, PublicUser, Role};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;

const ORIGIN: &str = "https://engine.example.test";
const SESSION_COOKIE: &str = "uw_session=owner-valid";
const CSRF_TOKEN: &str = "uw-csrf-token-987654";
const PINNED_SHA_A: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const PINNED_SHA_B: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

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

impl UpdateWatchAuth for StubAuth {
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
            "uw_session=member" => (
                Credential::Session {
                    id_hash: "mem-1".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Member,
                false,
            ),
            "uw_session=disabled" => (
                Credential::Session {
                    id_hash: "dis-1".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                true,
            ),
            "uw_session=device" => (
                Credential::Device {
                    grant_id: "g-1".to_owned(),
                    client_name: "cli".to_owned(),
                    expires_at: 9_999_999_999_999,
                },
                Role::Admin,
                false,
            ),
            "uw_session=legacy" => (Credential::Legacy, Role::Admin, false),
            "uw_session=buggy_ok" => return Err(StatusCode::OK),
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
        Some(UPDATE_WATCH_CACHE_CONTROL)
    );
    assert_eq!(
        h.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(UPDATE_WATCH_X_CONTENT_TYPE_OPTIONS)
    );
    assert_eq!(
        h.get(header::X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
        Some(UPDATE_WATCH_X_FRAME_OPTIONS)
    );
    assert_eq!(
        h.get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(UPDATE_WATCH_CSP)
    );
    assert_eq!(
        h.get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some(UPDATE_WATCH_REFERRER_POLICY)
    );
}

async fn body_text_and_json(res: Response<Body>) -> (String, Value) {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let val = serde_json::from_slice(&bytes).unwrap();
    (text, val)
}

fn sample_registry() -> UpdateWatchRegistry {
    UpdateWatchRegistry::with_entries(vec![
        ComponentVersionInput {
            component: TrackedComponent::Hermes,
            current_ref: "0.9.0".to_owned(),
            latest_ref: "0.9.1".to_owned(),
            targets_live_novie_runtime: false, // Hermes ALWAYS requires Novie yes.
        },
        ComponentVersionInput {
            component: TrackedComponent::LlamaForkThing,
            current_ref: "v1.0.0".to_owned(),
            latest_ref: "1.1.0".to_owned(),
            targets_live_novie_runtime: true,
        },
        ComponentVersionInput {
            component: TrackedComponent::T3Code,
            current_ref: "1.2.2".to_owned(),
            latest_ref: "1.2.3".to_owned(),
            targets_live_novie_runtime: false,
        },
        ComponentVersionInput {
            component: TrackedComponent::CuratedAddon(AddonId::Blender),
            current_ref: "4.2.0".to_owned(),
            latest_ref: "4.2.0".to_owned(),
            targets_live_novie_runtime: false,
        },
    ])
    .unwrap()
}

fn make_state(enabled: bool) -> (UpdateWatchHttpState, Arc<StubAuth>, Arc<AtomicU64>) {
    let auth = Arc::new(StubAuth::new());
    let now_ms = Arc::new(AtomicU64::new(1_000_000));
    let clock_ref = Arc::clone(&now_ms);
    let state = UpdateWatchHttpState {
        config: UpdateWatchConfig { enabled },
        expected_origin: ORIGIN.to_owned(),
        auth: Arc::clone(&auth) as Arc<dyn UpdateWatchAuth>,
        registry: sample_registry(),
        receipt_store: UpdateReceiptStore::new(),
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
    let app = update_watch_router(state);

    for (method, uri) in [
        (Method::GET, "/daily-table"),
        (Method::POST, "/evaluate-apply"),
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
async fn auth_origin_csrf_method_content_type_and_body_bounds_fail_closed() {
    let (state, _, _) = make_state(true);
    let app = update_watch_router(state);
    let ok_body = serde_json::to_vec(&json!({
        "component": { "kind": "t3_code" },
        "targetRef": "1.2.3",
        "pinnedSha256": PINNED_SHA_A,
        "securityReviewReceiptId": "sec-missing"
    }))
    .unwrap();

    // GET /daily-table requires authenticated Admin session + Origin + Sec-Fetch-Site.
    assert_eq!(
        app.clone()
            .oneshot(get_req("/daily-table", None, Some(ORIGIN), Some("same-origin")))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.clone()
            .oneshot(get_req(
                "/daily-table",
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
                "/daily-table",
                Some(SESSION_COOKIE),
                Some(ORIGIN),
                Some("cross-site")
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    for cookie in [
        "uw_session=device",
        "uw_session=legacy",
        "uw_session=member",
        "uw_session=disabled",
        "uw_session=buggy_ok",
    ] {
        let res = app
            .clone()
            .oneshot(get_req(
                "/daily-table",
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
    let bearer_get = Request::builder()
        .method(Method::GET)
        .uri("/daily-table")
        .header(header::AUTHORIZATION, "Bearer nvs_fake")
        .header(header::COOKIE, SESSION_COOKIE)
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    let res_bg = app.clone().oneshot(bearer_get).await.unwrap();
    assert_eq!(res_bg.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&res_bg);

    // Wrong method -> 405 with Allow.
    let bad_m = app
        .clone()
        .oneshot(get_req(
            "/evaluate-apply",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
        ))
        .await
        .unwrap();
    assert_eq!(bad_m.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(bad_m.headers().get(header::ALLOW).unwrap(), "POST");
    assert_security_headers(&bad_m);

    let bad_m_get = app
        .clone()
        .oneshot(authed_post("/daily-table", vec![]))
        .await
        .unwrap();
    assert_eq!(bad_m_get.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(bad_m_get.headers().get(header::ALLOW).unwrap(), "GET");
    assert_security_headers(&bad_m_get);

    // Missing/wrong CSRF on POST -> 403.
    let bad_csrf = Request::builder()
        .method(Method::POST)
        .uri("/evaluate-apply")
        .header(header::COOKIE, SESSION_COOKIE)
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("x-csrf-token", "wrong-token")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(ok_body.clone()))
        .unwrap();
    let res_csrf = app.clone().oneshot(bad_csrf).await.unwrap();
    assert_eq!(res_csrf.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&res_csrf);

    // Duplicate Origin -> 403.
    let mut dup_o = authed_post("/evaluate-apply", ok_body.clone());
    dup_o
        .headers_mut()
        .append(header::ORIGIN, HeaderValue::from_static(ORIGIN));
    assert_eq!(
        app.clone().oneshot(dup_o).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Content-Type strictness -> 415.
    let bad_ct = Request::builder()
        .method(Method::POST)
        .uri("/evaluate-apply")
        .header(header::COOKIE, SESSION_COOKIE)
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("x-csrf-token", CSRF_TOKEN)
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from(ok_body.clone()))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(bad_ct).await.unwrap().status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    // Exact 32 KiB boundary reaches handler (403 missing receipt, not 413); 32 KiB + 1 -> 413.
    let mut exact = ok_body;
    exact.resize(MAX_UPDATE_WATCH_REQUEST_BYTES, b' ');
    let exact_res = app
        .clone()
        .oneshot(authed_post("/evaluate-apply", exact))
        .await
        .unwrap();
    assert_eq!(exact_res.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&exact_res);

    let too_big = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-apply",
            vec![b' '; MAX_UPDATE_WATCH_REQUEST_BYTES + 1],
        ))
        .await
        .unwrap();
    assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_security_headers(&too_big);

    // Duplicate / escaped-duplicate / client-forged authority fields -> 400.
    for raw in [
        format!(r#"{{"component":{{"kind":"t3_code"}},"targetRef":"1.2.3","targetRef":"1.2.3","pinnedSha256":"{PINNED_SHA_A}","securityReviewReceiptId":"sec-1"}}"#).into_bytes(),
        format!(r#"{{"component":{{"kind":"t3_code"}},"targetRef":"1.2.3","\u0074argetRef":"1.2.3","pinnedSha256":"{PINNED_SHA_A}","securityReviewReceiptId":"sec-1"}}"#).into_bytes(),
        format!(r#"{{"component":{{"kind":"t3_code"}},"targetRef":"1.2.3","pinnedSha256":"{PINNED_SHA_A}","securityReviewReceiptId":"sec-1","novieYesReceiptId":null,"novieYesReceiptId":"x"}}"#).into_bytes(),
        format!(r#"{{"component":{{"kind":"t3_code"}},"targetRef":"1.2.3","pinnedSha256":"{PINNED_SHA_A}","securityReviewReceiptId":"sec-1","affectsNovieRuntime":false}}"#).into_bytes(),
        format!(r#"{{"component":{{"kind":"t3_code"}},"targetRef":"1.2.3","pinnedSha256":"{PINNED_SHA_A}","securityReviewReceiptId":"sec-1","securityReviewed":true}}"#).into_bytes(),
        format!(r#"{{"component":{{"kind":"t3_code"}},"targetRef":"1.2.3","pinnedSha256":"{PINNED_SHA_A}","securityReviewReceiptId":"sec-1","novieConsented":true}}"#).into_bytes(),
        format!(r#"{{"component":{{"kind":"t3_code"}},"targetRef":"1.2.3","pinnedSha256":"{PINNED_SHA_A}","securityReviewReceiptId":"sec-1","nowMs":0}}"#).into_bytes(),
        format!(r#"{{"component":{{"kind":"t3_code"}},"targetRef":"1.2.3","pinnedSha256":"{PINNED_SHA_A}","securityReviewReceiptId":"sec-1","autoApplyRequested":false}}"#).into_bytes(),
        vec![],
        format!(r#"{{"component":{{"kind":"t3_code"}},"targetRef":"1.2.3","pinnedSha256":"{PINNED_SHA_A}","securityReviewReceiptId":"sec-1"}}\0"#).into_bytes(),
    ] {
        let res = app
            .clone()
            .oneshot(authed_post("/evaluate-apply", raw))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_security_headers(&res);
    }
}

#[tokio::test]
async fn daily_table_returns_sorted_server_owned_rows_with_auto_apply_always_false() {
    let (state, _, _) = make_state(true);
    let app = update_watch_router(state);

    let res = app
        .oneshot(get_req(
            "/daily-table",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_security_headers(&res);
    let (_, body) = body_text_and_json(res).await;
    assert_eq!(body.get("autoApplyAllowed").and_then(Value::as_bool), Some(false));
    let rows = body.get("rows").and_then(Value::as_array).unwrap();
    assert_eq!(rows.len(), 4);

    // Deterministic sort order: T3Code -> LlamaForkThing -> Hermes -> Blender.
    let kinds: Vec<&str> = rows
        .iter()
        .map(|r| r.pointer("/component/kind").and_then(Value::as_str).unwrap())
        .collect();
    assert_eq!(kinds, vec!["t3_code", "llama_fork_thing", "hermes", "curated_addon"]);
    assert_eq!(rows.get(1).unwrap().get("currentRef").and_then(Value::as_str), Some("1.0.0"));
    assert_eq!(rows.get(1).unwrap().get("affectsNovieRuntime").and_then(Value::as_bool), Some(true));
    assert_eq!(rows.get(1).unwrap().get("requiresNovieYes").and_then(Value::as_bool), Some(true));
    assert_eq!(rows.get(2).unwrap().get("affectsNovieRuntime").and_then(Value::as_bool), Some(true));
    assert_eq!(rows.get(2).unwrap().get("requiresNovieYes").and_then(Value::as_bool), Some(true));
    assert_eq!(rows.get(3).unwrap().get("updateAvailable").and_then(Value::as_bool), Some(false));
    for r in rows {
        assert_eq!(r.get("autoApplyAllowed").and_then(Value::as_bool), Some(false));
    }
}

#[tokio::test]
async fn evaluate_apply_enforces_hermes_asks_novie_first_atomic_burn_tombstones_and_redaction() {
    let (state, _, now_ms) = make_state(true);
    let app = update_watch_router(state.clone());
    let now = now_ms.load(Ordering::SeqCst);

    // Register SecurityReview + NovieYes for Hermes 0.9.1.
    state
        .receipt_store
        .register_receipt(RegisterReceiptInput {
            receipt_id: "sec-hermes-http",
            kind: ReceiptKind::SecurityReview,
            component: TrackedComponent::Hermes,
            target_ref: "0.9.1",
            pinned_ref: &format!("sha256:{PINNED_SHA_A}"),
            ttl_ms: 60_000,
            now_ms: now,
        })
        .unwrap();
    state
        .receipt_store
        .register_receipt(RegisterReceiptInput {
            receipt_id: "novie-hermes-http",
            kind: ReceiptKind::NovieYes,
            component: TrackedComponent::Hermes,
            target_ref: "0.9.1",
            pinned_ref: &format!("sha256:{PINNED_SHA_A}"),
            ttl_ms: 60_000,
            now_ms: now,
        })
        .unwrap();

    // Missing NovieYes on Hermes -> 403 novie_consent_required, sec-hermes-http NOT burned!
    let no_novie = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-apply",
            serde_json::to_vec(&json!({
                "component": { "kind": "hermes" },
                "targetRef": "0.9.1",
                "pinnedSha256": format!("sha256:{PINNED_SHA_A}"),
                "securityReviewReceiptId": "sec-hermes-http"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(no_novie.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&no_novie);
    let (_, no_novie_json) = body_text_and_json(no_novie).await;
    assert_eq!(
        no_novie_json.get("error").and_then(Value::as_str),
        Some("novie_consent_required")
    );
    assert_eq!(state.receipt_store.active_count(now).unwrap(), 2);

    // Invalid ref (V0-0101 / V1-0102.1) & unpinned digest -> 422 without echoing raw values.
    let bad_ref = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-apply",
            serde_json::to_vec(&json!({
                "component": { "kind": "hermes" },
                "targetRef": "V1-0102.1",
                "pinnedSha256": PINNED_SHA_A,
                "securityReviewReceiptId": "sec-hermes-http"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(bad_ref.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_security_headers(&bad_ref);
    let (raw_bad_ref, _) = body_text_and_json(bad_ref).await;
    assert!(!raw_bad_ref.contains("V1-0102.1"));

    let bad_sha = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-apply",
            serde_json::to_vec(&json!({
                "component": { "kind": "hermes" },
                "targetRef": "0.9.1",
                "pinnedSha256": "secret-bad-digest",
                "securityReviewReceiptId": "sec-hermes-http"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(bad_sha.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_security_headers(&bad_sha);
    let (raw_bad_sha, _) = body_text_and_json(bad_sha).await;
    assert!(!raw_bad_sha.contains("secret-bad-digest"));

    // Unregistered component (OpenCode not in registry) & Unknown addon -> 404.
    for comp in [
        json!({ "kind": "open_code" }),
        json!({ "kind": "curated_addon", "addonId": "not_real" }),
    ] {
        let res = app
            .clone()
            .oneshot(authed_post(
                "/evaluate-apply",
                serde_json::to_vec(&json!({
                    "component": comp,
                    "targetRef": "1.0.1",
                    "pinnedSha256": PINNED_SHA_A,
                    "securityReviewReceiptId": "sec-hermes-http"
                }))
                .unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        assert_security_headers(&res);
    }

    // Already at target version (Blender 4.2.0) -> 409 no_update_available.
    let same_res = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-apply",
            serde_json::to_vec(&json!({
                "component": { "kind": "curated_addon", "addonId": "blender" },
                "targetRef": "v4.2.0",
                "pinnedSha256": PINNED_SHA_A,
                "securityReviewReceiptId": "sec-hermes-http"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(same_res.status(), StatusCode::CONFLICT);
    assert_security_headers(&same_res);

    // Wrong digest for valid receipt -> 403 security_review_required.
    let wrong_sha = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-apply",
            serde_json::to_vec(&json!({
                "component": { "kind": "hermes" },
                "targetRef": "0.9.1",
                "pinnedSha256": PINNED_SHA_B,
                "securityReviewReceiptId": "sec-hermes-http",
                "novieYesReceiptId": "novie-hermes-http"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(wrong_sha.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&wrong_sha);

    // Happy path on Hermes -> 200 OK, autoApplyAllowed: false, BOTH receipts atomically burned!
    let ok_res = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-apply",
            serde_json::to_vec(&json!({
                "component": { "kind": "hermes" },
                "targetRef": "v0.9.1",
                "pinnedSha256": format!("sha256:{PINNED_SHA_A}"),
                "securityReviewReceiptId": "sec-hermes-http",
                "novieYesReceiptId": "novie-hermes-http"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(ok_res.status(), StatusCode::OK);
    assert_security_headers(&ok_res);
    let (_, ok_json) = body_text_and_json(ok_res).await;
    assert_eq!(ok_json.get("autoApplyAllowed").and_then(Value::as_bool), Some(false));
    assert_eq!(ok_json.get("affectsNovieRuntime").and_then(Value::as_bool), Some(true));
    assert_eq!(ok_json.get("toRef").and_then(Value::as_str), Some("0.9.1"));
    assert_eq!(state.receipt_store.active_count(now).unwrap(), 0);

    // Immediate replay -> 403 security_review_required.
    let replay_res = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-apply",
            serde_json::to_vec(&json!({
                "component": { "kind": "hermes" },
                "targetRef": "0.9.1",
                "pinnedSha256": format!("sha256:{PINNED_SHA_A}"),
                "securityReviewReceiptId": "sec-hermes-http",
                "novieYesReceiptId": "novie-hermes-http"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(replay_res.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&replay_res);

    // Revoked receipt rejected AND tombstone prevents reuse before TTL expires.
    state
        .receipt_store
        .register_receipt(RegisterReceiptInput {
            receipt_id: "sec-t3-rev",
            kind: ReceiptKind::SecurityReview,
            component: TrackedComponent::T3Code,
            target_ref: "1.2.3",
            pinned_ref: PINNED_SHA_B,
            ttl_ms: 60_000,
            now_ms: now,
        })
        .unwrap();
    assert!(state.receipt_store.revoke_receipt("sec-t3-rev").unwrap());
    let rev_res = app
        .oneshot(authed_post(
            "/evaluate-apply",
            serde_json::to_vec(&json!({
                "component": { "kind": "t3_code" },
                "targetRef": "1.2.3",
                "pinnedSha256": PINNED_SHA_B,
                "securityReviewReceiptId": "sec-t3-rev"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(rev_res.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&rev_res);
    assert!(state
        .receipt_store
        .register_receipt(RegisterReceiptInput {
            receipt_id: "sec-t3-rev",
            kind: ReceiptKind::SecurityReview,
            component: TrackedComponent::T3Code,
            target_ref: "1.2.3",
            pinned_ref: PINNED_SHA_B,
            ttl_ms: 60_000,
            now_ms: now + 10_000,
        })
        .is_err());
}
