//! End-to-end HTTP integration tests for Goal Item 75 Slice 2 (`video_watcher_router`).
//! Strictly pure in-memory synthetic inputs; zero downloads, zero `std::fs`, zero network.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::video_watcher::{
    video_watcher_router, VideoWatcherAuth, VideoWatcherConfig, VideoWatcherHttpState,
    MAX_VIDEO_REQUEST_BYTES, VIDEO_WATCHER_CACHE_CONTROL, VIDEO_WATCHER_CSP,
    VIDEO_WATCHER_REFERRER_POLICY, VIDEO_WATCHER_X_CONTENT_TYPE_OPTIONS,
    VIDEO_WATCHER_X_FRAME_OPTIONS,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, PublicUser, Role};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;

const ORIGIN: &str = "https://engine.example.test";
const SESSION_COOKIE: &str = "vw_session=owner-valid";
const CSRF_TOKEN: &str = "vw-csrf-token-123456";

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

impl VideoWatcherAuth for StubAuth {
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
            "vw_session=member" => (
                Credential::Session {
                    id_hash: "mem-1".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Member,
                false,
            ),
            "vw_session=disabled" => (
                Credential::Session {
                    id_hash: "dis-1".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                true,
            ),
            "vw_session=device" => (
                Credential::Device {
                    grant_id: "g-1".to_owned(),
                    client_name: "cli".to_owned(),
                    expires_at: 9_999_999_999_999,
                },
                Role::Admin,
                false,
            ),
            "vw_session=legacy" => (Credential::Legacy, Role::Admin, false),
            "vw_session=buggy_ok" => return Err(StatusCode::OK),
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
        Some(VIDEO_WATCHER_CACHE_CONTROL)
    );
    assert_eq!(
        h.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(VIDEO_WATCHER_X_CONTENT_TYPE_OPTIONS)
    );
    assert_eq!(
        h.get(header::X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
        Some(VIDEO_WATCHER_X_FRAME_OPTIONS)
    );
    assert_eq!(
        h.get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(VIDEO_WATCHER_CSP)
    );
    assert_eq!(
        h.get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some(VIDEO_WATCHER_REFERRER_POLICY)
    );
}

async fn body_text_and_json(res: Response<Body>) -> (String, Value) {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let val = serde_json::from_slice(&bytes).unwrap();
    (text, val)
}

fn make_state(enabled: bool) -> (VideoWatcherHttpState, Arc<StubAuth>) {
    let auth = Arc::new(StubAuth::new());
    let state = VideoWatcherHttpState {
        config: VideoWatcherConfig { enabled },
        expected_origin: ORIGIN.to_owned(),
        auth: Arc::clone(&auth) as Arc<dyn VideoWatcherAuth>,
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

fn valid_align_body() -> Value {
    json!({
        "budget": {
            "diskWritesAllowed": false,
            "ramOnly": true,
            "maxRamBytes": 16384
        },
        "audioSegments": [
            {
                "startMs": 0,
                "endMs": 10000,
                "text": "install the blue wire carefully",
                "confidenceBps": 9600
            },
            {
                "startMs": 10000,
                "endMs": 20000,
                "text": "cut the red cable now",
                "confidenceBps": 9400
            }
        ],
        "captionSegments": [
            {
                "startMs": 0,
                "endMs": 10000,
                "text": "install the blue wire carefully"
            },
            {
                "startMs": 10000,
                "endMs": 20000,
                "text": "paint the green fence tomorrow"
            }
        ],
        "sceneFrames": [
            {
                "timestampMs": 5000,
                "changeScoreBps": 2000,
                "ramFrameBytes": 1024,
                "visualNote": "steady shot"
            },
            {
                "timestampMs": 14000,
                "changeScoreBps": 3000,
                "ramFrameBytes": 1024,
                "visualNote": "close-up of cable"
            }
        ],
        "elapsedReadMs": 4000
    })
}

#[tokio::test]
async fn off_by_default_returns_404_with_security_headers_before_auth() {
    let (state, auth) = make_state(false);
    let app = video_watcher_router(state);

    for (method, uri) in [
        (Method::POST, "/validate-stream"),
        (Method::GET, "/validate-stream"),
        (Method::POST, "/align-timeline"),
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
async fn auth_csrf_method_content_type_body_bounds_and_strict_json_fail_closed() {
    let (state, _) = make_state(true);
    let app = video_watcher_router(state);
    let ok_bytes =
        serde_json::to_vec(&json!({ "urls": ["https://media.example.org/watch/v1"] })).unwrap();

    // Missing session -> 401.
    let unauth = app
        .clone()
        .oneshot(post_req(
            "/validate-stream",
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

    // Bearer header -> 403.
    let bearer = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/validate-stream")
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

    // Device / Legacy / Member / Disabled / buggy Err(200) -> 403.
    for cookie in [
        "vw_session=device",
        "vw_session=legacy",
        "vw_session=member",
        "vw_session=disabled",
        "vw_session=buggy_ok",
    ] {
        let res = app
            .clone()
            .oneshot(post_req(
                "/align-timeline",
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

    // Origin / Sec-Fetch-Site / CSRF / duplicate Origin -> 403.
    for (o, s, c) in [
        (None, Some("same-origin"), Some(CSRF_TOKEN)),
        (
            Some("https://evil.example.test"),
            Some("same-origin"),
            Some(CSRF_TOKEN),
        ),
        (Some(ORIGIN), Some("cross-site"), Some(CSRF_TOKEN)),
        (Some(ORIGIN), Some("same-origin"), Some("wrong-csrf")),
    ] {
        let res = app
            .clone()
            .oneshot(post_req(
                "/validate-stream",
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
    let mut dup_origin = authed_post("/validate-stream", ok_bytes.clone());
    dup_origin
        .headers_mut()
        .append(header::ORIGIN, HeaderValue::from_static(ORIGIN));
    let dup_res = app.clone().oneshot(dup_origin).await.unwrap();
    assert_eq!(dup_res.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&dup_res);

    // Fallback when enabled -> 404 + security headers.
    let fb = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/unknown")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(fb.status(), StatusCode::NOT_FOUND);
    assert_security_headers(&fb);

    // Wrong method -> 405 + Allow: POST.
    let bad_method = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/validate-stream")
                .header(header::COOKIE, SESSION_COOKIE)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_method.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(bad_method.headers().get(header::ALLOW).unwrap(), "POST");
    assert_security_headers(&bad_method);

    // Content-Type strictness.
    let ok_utf8 = app
        .clone()
        .oneshot(post_req(
            "/validate-stream",
            Some(SESSION_COOKIE),
            Some(ORIGIN),
            Some("same-origin"),
            Some(CSRF_TOKEN),
            Some("application/json; charset=utf-8"),
            ok_bytes.clone(),
        ))
        .await
        .unwrap();
    assert_eq!(ok_utf8.status(), StatusCode::OK);
    assert_security_headers(&ok_utf8);

    for ct in ["text/plain", "application/json;", "application/json; charset=latin1"] {
        let bad_ct = app
            .clone()
            .oneshot(post_req(
                "/validate-stream",
                Some(SESSION_COOKIE),
                Some(ORIGIN),
                Some("same-origin"),
                Some(CSRF_TOKEN),
                Some(ct),
                ok_bytes.clone(),
            ))
            .await
            .unwrap();
        assert_eq!(bad_ct.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
        assert_security_headers(&bad_ct);
    }

    // Exact 64 KiB boundary -> 200; 64 KiB + 1 -> 413.
    let mut exact = ok_bytes;
    exact.resize(MAX_VIDEO_REQUEST_BYTES, b' ');
    let exact_res = app
        .clone()
        .oneshot(authed_post("/validate-stream", exact))
        .await
        .unwrap();
    assert_eq!(exact_res.status(), StatusCode::OK);
    assert_security_headers(&exact_res);

    let too_big = app
        .clone()
        .oneshot(authed_post(
            "/validate-stream",
            vec![b' '; MAX_VIDEO_REQUEST_BYTES + 1],
        ))
        .await
        .unwrap();
    assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_security_headers(&too_big);

    // Duplicate / escaped-duplicate / unknown JSON keys -> 400.
    for raw in [
        br#"{"urls":["https://a.example.org/1"],"urls":["https://b.example.org/2"]}"#.to_vec(),
        br#"{"urls":["https://a.example.org/1"],"\u0075rls":["https://b.example.org/2"]}"#.to_vec(),
        br#"{"urls":["https://a.example.org/1"],"extra":true}"#.to_vec(),
        br#""#.to_vec(),
        b"{\"urls\":[]}\0".to_vec(),
    ] {
        let res = app
            .clone()
            .oneshot(authed_post("/validate-stream", raw))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_security_headers(&res);
    }
}

#[tokio::test]
async fn validate_stream_canonicalizes_https_chain_and_redacts_422_errors() {
    let (state, _) = make_state(true);
    let app = video_watcher_router(state);

    let ok = app
        .clone()
        .oneshot(authed_post(
            "/validate-stream",
            serde_json::to_vec(&json!({
                "urls": [
                    "https://MEDIA.example.org:443/watch/v1",
                    "https://cdn.example.org/stream/v1.m3u8"
                ]
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    assert_security_headers(&ok);
    let (_, val) = body_text_and_json(ok).await;
    assert_eq!(val.get("ramOnly").and_then(Value::as_bool), Some(true));
    assert_eq!(val.get("diskWritesAllowed").and_then(Value::as_bool), Some(false));
    assert_eq!(
        val.get("urls"),
        Some(&json!([
            "https://media.example.org/watch/v1",
            "https://cdn.example.org/stream/v1.m3u8"
        ]))
    );

    // SSRF / private / Diary / traversal / duplicate / too-many -> 422 ZERO echo!
    for (urls, expected_code, forbidden_echo) in [
        (
            vec!["https://10.0.0.5/secret.mp4"], // host-hygiene: allow private-ipv4 -- synthetic SSRF test literal
            "unsafe_url_target",
            "10.0.0.5", // host-hygiene: allow private-ipv4 -- synthetic SSRF test literal
        ),
        (
            vec!["https://media.example.org/diary/private.mp4"],
            "unsafe_url_target",
            "private.mp4",
        ),
        (
            vec!["https://media.example.org/v1", "https://media.example.org/v1#t=2"],
            "duplicate_fallback_url",
            "media.example.org",
        ),
        (
            vec![
                "https://a.example.org/1",
                "https://b.example.org/2",
                "https://c.example.org/3",
                "https://d.example.org/4",
                "https://e.example.org/5",
            ],
            "too_many_fallback_urls",
            "e.example.org",
        ),
    ] {
        let res = app
            .clone()
            .oneshot(authed_post(
                "/validate-stream",
                serde_json::to_vec(&json!({ "urls": urls })).unwrap(),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_security_headers(&res);
        let (raw, json_val) = body_text_and_json(res).await;
        assert_eq!(json_val.get("error").and_then(Value::as_str), Some(expected_code));
        assert!(
            !raw.contains(forbidden_echo),
            "error body must never echo {forbidden_echo}"
        );
    }
}

#[tokio::test]
async fn align_timeline_enforces_ram_only_budget_and_returns_metrics() {
    let (state, _) = make_state(true);
    let app = video_watcher_router(state);

    // Happy path -> 200 with aligned timeline + VideoReadMetrics (diskBytesWritten: 0).
    let ok = app
        .clone()
        .oneshot(authed_post(
            "/align-timeline",
            serde_json::to_vec(&valid_align_body()).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    assert_security_headers(&ok);
    let (_, val) = body_text_and_json(ok).await;
    assert_eq!(val.get("ramOnly").and_then(Value::as_bool), Some(true));
    assert_eq!(val.get("diskWritesAllowed").and_then(Value::as_bool), Some(false));
    assert_eq!(val.get("audioIsPrimary").and_then(Value::as_bool), Some(true));
    assert_eq!(
        val.pointer("/metrics/speedupMilliX").and_then(Value::as_u64),
        Some(5_000)
    );
    assert_eq!(
        val.pointer("/metrics/diskBytesWritten").and_then(Value::as_u64),
        Some(0)
    );
    assert_eq!(
        val.pointer("/metrics/framesInspectedCount").and_then(Value::as_u64),
        Some(1)
    );

    // diskWritesAllowed: true -> 422 ram_only_violation.
    let mut disk_bad = valid_align_body();
    if let Some(b) = disk_bad.get_mut("budget").and_then(Value::as_object_mut) {
        b.insert("diskWritesAllowed".to_owned(), json!(true));
    }
    let res_disk = app
        .clone()
        .oneshot(authed_post(
            "/align-timeline",
            serde_json::to_vec(&disk_bad).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(res_disk.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_security_headers(&res_disk);
    let (_, v_disk) = body_text_and_json(res_disk).await;
    assert_eq!(
        v_disk.get("error").and_then(Value::as_str),
        Some("ram_only_violation")
    );

    // Exceeded RAM budget -> 422 ram_budget_exceeded.
    let mut over_budget = valid_align_body();
    if let Some(b) = over_budget.get_mut("budget").and_then(Value::as_object_mut) {
        b.insert("maxRamBytes".to_owned(), json!(512));
    }
    let res_over = app
        .clone()
        .oneshot(authed_post(
            "/align-timeline",
            serde_json::to_vec(&over_budget).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(res_over.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_security_headers(&res_over);
    let (_, v_over) = body_text_and_json(res_over).await;
    assert_eq!(
        v_over.get("error").and_then(Value::as_str),
        Some("ram_budget_exceeded")
    );

    // Duplicate key in AlignTimelineRequest -> 400.
    let dup = br#"{"budget":{"diskWritesAllowed":false,"ramOnly":true,"maxRamBytes":1024},"audioSegments":[],"captionSegments":[],"sceneFrames":[],"elapsedReadMs":1,"elapsedReadMs":1}"#.to_vec();
    let res_dup = app
        .oneshot(authed_post("/align-timeline", dup))
        .await
        .unwrap();
    assert_eq!(res_dup.status(), StatusCode::BAD_REQUEST);
    assert_security_headers(&res_dup);
}
