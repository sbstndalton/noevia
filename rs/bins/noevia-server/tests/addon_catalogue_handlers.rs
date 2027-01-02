//! End-to-end HTTP integration tests for Goal Item 76 Slice 2 (`addon_catalogue_router`).
//! Pure in-memory synthetic inputs; zero downloads, installs, `std::fs`, `Command`, or network.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::addon_catalogue::{
    addon_catalogue_router, AddonCatalogueAuth, AddonCatalogueConfig, AddonCatalogueHttpState,
    AddonId, AddonRegistry, TrustedSecurityReceiptStore, ADDON_CACHE_CONTROL, ADDON_CSP,
    ADDON_REFERRER_POLICY, ADDON_X_CONTENT_TYPE_OPTIONS, ADDON_X_FRAME_OPTIONS,
    MAX_ADDON_REQUEST_BYTES,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, PublicUser, Role};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;

const ORIGIN: &str = "https://engine.example.test";
const SESSION_COOKIE: &str = "ac_session=owner-valid";
const CSRF_TOKEN: &str = "ac-csrf-token-555555";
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

impl AddonCatalogueAuth for StubAuth {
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
            "ac_session=member" => (
                Credential::Session {
                    id_hash: "mem-1".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Member,
                false,
            ),
            "ac_session=disabled" => (
                Credential::Session {
                    id_hash: "dis-1".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                true,
            ),
            "ac_session=device" => (
                Credential::Device {
                    grant_id: "g-1".to_owned(),
                    client_name: "cli".to_owned(),
                    expires_at: 9_999_999_999_999,
                },
                Role::Admin,
                false,
            ),
            "ac_session=legacy" => (Credential::Legacy, Role::Admin, false),
            "ac_session=buggy_ok" => return Err(StatusCode::OK),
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
        Some(ADDON_CACHE_CONTROL)
    );
    assert_eq!(
        h.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(ADDON_X_CONTENT_TYPE_OPTIONS)
    );
    assert_eq!(
        h.get(header::X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
        Some(ADDON_X_FRAME_OPTIONS)
    );
    assert_eq!(
        h.get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(ADDON_CSP)
    );
    assert_eq!(
        h.get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some(ADDON_REFERRER_POLICY)
    );
}

async fn body_text_and_json(res: Response<Body>) -> (String, Value) {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let val = serde_json::from_slice(&bytes).unwrap();
    (text, val)
}

fn make_state(enabled: bool) -> (AddonCatalogueHttpState, Arc<StubAuth>, Arc<AtomicU64>) {
    let auth = Arc::new(StubAuth::new());
    let now_ms = Arc::new(AtomicU64::new(1_000_000));
    let clock_ref = Arc::clone(&now_ms);
    let state = AddonCatalogueHttpState {
        config: AddonCatalogueConfig { enabled },
        expected_origin: ORIGIN.to_owned(),
        auth: Arc::clone(&auth) as Arc<dyn AddonCatalogueAuth>,
        registry: AddonRegistry::default(),
        receipt_store: TrustedSecurityReceiptStore::new(),
        clock: Arc::new(move || clock_ref.load(Ordering::SeqCst)),
    };
    (state, auth, now_ms)
}

fn get_req(uri: &str, cookie: Option<&str>, origin: Option<&str>, fetch_site: Option<&str>) -> Request<Body> {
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
    let app = addon_catalogue_router(state);

    for (method, uri) in [
        (Method::GET, "/catalogue"),
        (Method::POST, "/resolve-intent"),
        (Method::POST, "/evaluate-install"),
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
    let app = addon_catalogue_router(state);
    let ok_intent = serde_json::to_vec(&json!({ "intent": "email_read" })).unwrap();

    // GET /catalogue requires session, valid HTTPS Origin, and Sec-Fetch-Site: same-origin.
    assert_eq!(
        app.clone()
            .oneshot(get_req("/catalogue", None, Some(ORIGIN), Some("same-origin")))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.clone()
            .oneshot(get_req("/catalogue", Some(SESSION_COOKIE), None, Some("same-origin")))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.clone()
            .oneshot(get_req("/catalogue", Some(SESSION_COOKIE), Some(ORIGIN), Some("cross-site")))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    for cookie in [
        "ac_session=device",
        "ac_session=legacy",
        "ac_session=member",
        "ac_session=disabled",
        "ac_session=buggy_ok",
    ] {
        let res = app
            .clone()
            .oneshot(get_req("/catalogue", Some(cookie), Some(ORIGIN), Some("same-origin")))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "cookie={cookie}");
        assert_security_headers(&res);
    }

    // Bearer header rejected on GET and POST -> 403.
    let bearer_get = Request::builder()
        .method(Method::GET)
        .uri("/catalogue")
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
            "/resolve-intent",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
        ))
        .await
        .unwrap();
    assert_eq!(bad_m.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(bad_m.headers().get(header::ALLOW).unwrap(), "POST");
    assert_security_headers(&bad_m);

    // Missing/wrong CSRF on POST -> 403.
    let bad_csrf = Request::builder()
        .method(Method::POST)
        .uri("/resolve-intent")
        .header(header::COOKIE, SESSION_COOKIE)
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("x-csrf-token", "wrong-token")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(ok_intent.clone()))
        .unwrap();
    let res_csrf = app.clone().oneshot(bad_csrf).await.unwrap();
    assert_eq!(res_csrf.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&res_csrf);

    // Duplicate Origin -> 403.
    let mut dup_o = authed_post("/resolve-intent", ok_intent.clone());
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
        .uri("/resolve-intent")
        .header(header::COOKIE, SESSION_COOKIE)
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("x-csrf-token", CSRF_TOKEN)
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from(ok_intent.clone()))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(bad_ct).await.unwrap().status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    // Exact 32 KiB boundary -> 200; 32 KiB + 1 -> 413.
    let mut exact = ok_intent;
    exact.resize(MAX_ADDON_REQUEST_BYTES, b' ');
    let exact_res = app
        .clone()
        .oneshot(authed_post("/resolve-intent", exact))
        .await
        .unwrap();
    assert_eq!(exact_res.status(), StatusCode::OK);
    assert_security_headers(&exact_res);

    let too_big = app
        .clone()
        .oneshot(authed_post(
            "/resolve-intent",
            vec![b' '; MAX_ADDON_REQUEST_BYTES + 1],
        ))
        .await
        .unwrap();
    assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_security_headers(&too_big);

    // Duplicate / escaped-duplicate / unknown JSON fields -> 400.
    for raw in [
        br#"{"intent":"email_read","intent":"email_read"}"#.to_vec(),
        br#"{"intent":"email_read","\u0069ntent":"email_read"}"#.to_vec(),
        br#"{"intent":"email_read","extra":true}"#.to_vec(),
        br#""#.to_vec(),
        b"{\"intent\":\"email_read\"}\0".to_vec(),
    ] {
        let res = app
            .clone()
            .oneshot(authed_post("/resolve-intent", raw))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_security_headers(&res);
    }
}

#[tokio::test]
async fn catalogue_and_resolve_intent_enforce_no_substitutes_and_propagate_local_only() {
    let (state, _, _) = make_state(true);
    let app = addon_catalogue_router(state.clone());

    // GET /catalogue returns all 5 curated entries, all uninstalled and unapproved.
    let cat_res = app
        .clone()
        .oneshot(get_req(
            "/catalogue",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
        ))
        .await
        .unwrap();
    assert_eq!(cat_res.status(), StatusCode::OK);
    assert_security_headers(&cat_res);
    let (_, cat_json) = body_text_and_json(cat_res).await;
    assert_eq!(cat_json.get("addons").and_then(Value::as_array).map(Vec::len), Some(5));

    // Uninstalled email_read -> AddonRequiredAskOwner, handCodedSubstituteAllowed: false.
    let res_uninst = app
        .clone()
        .oneshot(authed_post(
            "/resolve-intent",
            serde_json::to_vec(&json!({ "intent": "email_read" })).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(res_uninst.status(), StatusCode::OK);
    assert_security_headers(&res_uninst);
    let (_, uninst_json) = body_text_and_json(res_uninst).await;
    assert_eq!(
        uninst_json.get("action").and_then(Value::as_str),
        Some("addon_required_ask_owner")
    );
    assert_eq!(
        uninst_json.get("addonId").and_then(Value::as_str),
        Some("himalaya")
    );
    assert_eq!(
        uninst_json
            .get("handCodedSubstituteAllowed")
            .and_then(Value::as_bool),
        Some(false)
    );

    // Mark Himalaya installed & security-approved on server registry -> propagates localModelOnlyForSensitive: true.
    state
        .registry
        .with_specs_mut(|specs| {
            if let Some(h) = specs.iter_mut().find(|s| s.addon_id == AddonId::Himalaya) {
                h.installed = true;
                h.security_approved = true;
            }
        })
        .unwrap();
    let res_inst = app
        .oneshot(authed_post(
            "/resolve-intent",
            serde_json::to_vec(&json!({ "intent": "email_read" })).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(res_inst.status(), StatusCode::OK);
    assert_security_headers(&res_inst);
    let (_, inst_json) = body_text_and_json(res_inst).await;
    assert_eq!(
        inst_json.get("action").and_then(Value::as_str),
        Some("use_installed_addon")
    );
    assert_eq!(
        inst_json
            .get("localModelOnlyForSensitive")
            .and_then(Value::as_bool),
        Some(true)
    );
}

#[tokio::test]
async fn evaluate_install_binds_to_trusted_receipt_store_and_redacts_422_paths() {
    let (state, _, now_ms) = make_state(true);
    let app = addon_catalogue_router(state.clone());

    // 1. Client-forged securityApproved / ownerExplicitYes booleans rejected -> 400.
    let forged = json!({
        "addonId": "himalaya",
        "pinnedRef": format!("sha256:{PINNED_SHA_A}"),
        "requestedIsolation": "isolated_sidecar_or_subprocess",
        "mountPaths": ["/srv/addons/work"],
        "securityReviewReceiptId": "sec-001",
        "securityApproved": true,
        "ownerExplicitYes": true
    });
    let res_forged = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-install",
            serde_json::to_vec(&forged).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(res_forged.status(), StatusCode::BAD_REQUEST);
    assert_security_headers(&res_forged);

    // 2. Register receipt ONLY for (Himalaya, PINNED_SHA_A).
    state
        .receipt_store
        .register_receipt(
            "sec-himalaya-001",
            AddonId::Himalaya,
            &format!("sha256:{PINNED_SHA_A}"),
            60_000,
            now_ms.load(Ordering::SeqCst),
        )
        .unwrap();

    // Unregistered receipt -> 403 security_review_required.
    let missing_rcpt = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-install",
            serde_json::to_vec(&json!({
                "addonId": "himalaya",
                "pinnedRef": format!("sha256:{PINNED_SHA_A}"),
                "requestedIsolation": "isolated_sidecar_or_subprocess",
                "mountPaths": ["/srv/addons/work"],
                "securityReviewReceiptId": "sec-forged-999"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(missing_rcpt.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&missing_rcpt);

    // Wrong digest or wrong addon for valid receipt -> 403 security_review_required.
    for (addon_id, sha) in [
        ("himalaya", PINNED_SHA_B),
        ("blender", PINNED_SHA_A),
    ] {
        let res = app
            .clone()
            .oneshot(authed_post(
                "/evaluate-install",
                serde_json::to_vec(&json!({
                    "addonId": addon_id,
                    "pinnedRef": format!("sha256:{sha}"),
                    "requestedIsolation": "isolated_sidecar_or_subprocess",
                    "mountPaths": ["/srv/addons/work"],
                    "securityReviewReceiptId": "sec-himalaya-001"
                }))
                .unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_security_headers(&res);
    }

    // Unknown addon -> 404; copyleft in-process link -> 403.
    let unk = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-install",
            serde_json::to_vec(&json!({
                "addonId": "not_real",
                "pinnedRef": format!("sha256:{PINNED_SHA_A}"),
                "requestedIsolation": "isolated_sidecar_or_subprocess",
                "mountPaths": [],
                "securityReviewReceiptId": "sec-himalaya-001"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(unk.status(), StatusCode::NOT_FOUND);
    assert_security_headers(&unk);

    let gpl_link = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-install",
            serde_json::to_vec(&json!({
                "addonId": "blender",
                "pinnedRef": format!("sha256:{PINNED_SHA_A}"),
                "requestedIsolation": "in_process_link",
                "mountPaths": [],
                "securityReviewReceiptId": "sec-himalaya-001"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(gpl_link.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&gpl_link);
    let (_, gpl_json) = body_text_and_json(gpl_link).await;
    assert_eq!(
        gpl_json.get("error").and_then(Value::as_str),
        Some("copyleft_link_forbidden")
    );

    // Forbidden mount path (including dot-folded notes.to.check) -> 422 ZERO path echo!
    let secret_path = "/srv/notes.to.check/private_secret";
    let res_bad_mount = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-install",
            serde_json::to_vec(&json!({
                "addonId": "himalaya",
                "pinnedRef": format!("sha256:{PINNED_SHA_A}"),
                "requestedIsolation": "isolated_sidecar_or_subprocess",
                "mountPaths": [secret_path],
                "securityReviewReceiptId": "sec-himalaya-001"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(res_bad_mount.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_security_headers(&res_bad_mount);
    let (raw, bad_json) = body_text_and_json(res_bad_mount).await;
    assert_eq!(
        bad_json.get("error").and_then(Value::as_str),
        Some("forbidden_mount_path")
    );
    assert!(!raw.contains("private_secret"));
    assert!(!raw.contains("notes.to.check"));

    // Happy path with valid server-registered receipt -> 200.
    let ok_res = app
        .clone()
        .oneshot(authed_post(
            "/evaluate-install",
            serde_json::to_vec(&json!({
                "addonId": "himalaya",
                "pinnedRef": format!("sha256:{PINNED_SHA_A}"),
                "requestedIsolation": "isolated_sidecar_or_subprocess",
                "mountPaths": ["/srv/addons/work"],
                "securityReviewReceiptId": "sec-himalaya-001"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(ok_res.status(), StatusCode::OK);
    assert_security_headers(&ok_res);
    let (_, ok_json) = body_text_and_json(ok_res).await;
    assert_eq!(ok_json.get("diaryMountAllowed").and_then(Value::as_bool), Some(false));
    assert_eq!(
        ok_json.get("novieHomeMountAllowed").and_then(Value::as_bool),
        Some(false)
    );

    // Advance server clock past expiry -> 403 security_review_required.
    now_ms.store(1_061_000, Ordering::SeqCst);
    let exp_res = app
        .oneshot(authed_post(
            "/evaluate-install",
            serde_json::to_vec(&json!({
                "addonId": "himalaya",
                "pinnedRef": format!("sha256:{PINNED_SHA_A}"),
                "requestedIsolation": "isolated_sidecar_or_subprocess",
                "mountPaths": ["/srv/addons/work"],
                "securityReviewReceiptId": "sec-himalaya-001"
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(exp_res.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&exp_res);
}
