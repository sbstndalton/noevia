//! End-to-end HTTP integration tests for Goal Item 46 Slice 2 (`permission_policy_router`).
//! Pure in-memory synthetic inputs; zero `std::fs`, `Command`, network calls, or live route wiring.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::permission_policy::{
    permission_policy_router, ActionClass, CustomRoomPolicyStore, DecisionEffect,
    PermissionPolicyAuth, PermissionPolicyConfig, PermissionPolicyHttpState, RoomKind,
    RuntimeWallPosture, MAX_PERMISSION_POLICY_REQUEST_BYTES, PERMISSION_POLICY_CACHE_CONTROL,
    PERMISSION_POLICY_CSP, PERMISSION_POLICY_REFERRER_POLICY,
    PERMISSION_POLICY_X_CONTENT_TYPE_OPTIONS, PERMISSION_POLICY_X_FRAME_OPTIONS,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, PublicUser, Role};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;

const ORIGIN: &str = "https://engine.example.test";
const COOKIE_ALICE: &str = "pp_session=alice-valid";
const COOKIE_BOB: &str = "pp_session=bob-valid";
const CSRF_TOKEN: &str = "pp-csrf-token-975310";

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

impl PermissionPolicyAuth for StubAuth {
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
            "pp_session=disabled" => (
                "user-dis",
                Credential::Session {
                    id_hash: "sess-d".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                true,
            ),
            "pp_session=device" => (
                "user-dev",
                Credential::Device {
                    grant_id: "g-1".to_owned(),
                    client_name: "cli".to_owned(),
                    expires_at: 9_999_999_999_999,
                },
                Role::Admin,
                false,
            ),
            "pp_session=legacy" => ("user-leg", Credential::Legacy, Role::Admin, false),
            "pp_session=buggy_ok" => return Err(StatusCode::OK),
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
        Some(PERMISSION_POLICY_CACHE_CONTROL)
    );
    assert_eq!(
        h.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(PERMISSION_POLICY_X_CONTENT_TYPE_OPTIONS)
    );
    assert_eq!(
        h.get(header::X_FRAME_OPTIONS).and_then(|v| v.to_str().ok()),
        Some(PERMISSION_POLICY_X_FRAME_OPTIONS)
    );
    assert_eq!(
        h.get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(PERMISSION_POLICY_CSP)
    );
    assert_eq!(
        h.get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()),
        Some(PERMISSION_POLICY_REFERRER_POLICY)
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
    posture: RuntimeWallPosture,
    custom_policies: CustomRoomPolicyStore,
) -> (PermissionPolicyHttpState, Arc<StubAuth>) {
    let auth = Arc::new(StubAuth::new());
    let state = PermissionPolicyHttpState {
        config: PermissionPolicyConfig { enabled },
        expected_origin: ORIGIN.to_owned(),
        auth: Arc::clone(&auth) as Arc<dyn PermissionPolicyAuth>,
        posture,
        custom_policies,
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

fn post_eval(cookie: &str, body: Vec<u8>) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri("/evaluate")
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
    let (state, auth) = make_state(
        false,
        RuntimeWallPosture::default(),
        CustomRoomPolicyStore::new(),
    );
    let app = permission_policy_router(state);

    for (method, uri) in [
        (Method::GET, "/posture"),
        (Method::POST, "/posture"),
        (Method::OPTIONS, "/posture"),
        (Method::POST, "/evaluate"),
        (Method::GET, "/evaluate"),
        (Method::DELETE, "/evaluate"),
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
async fn auth_origin_csrf_method_content_type_body_bounds_and_forged_fields_fail_closed() {
    let (state, _) = make_state(
        true,
        RuntimeWallPosture::default(),
        CustomRoomPolicyStore::new(),
    );
    let app = permission_policy_router(state);

    // Method enforcement with Allow header.
    let wrong_get = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/posture")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong_get.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        wrong_get.headers().get(header::ALLOW).and_then(|v| v.to_str().ok()),
        Some("GET")
    );
    assert_security_headers(&wrong_get);

    let wrong_post = app
        .clone()
        .oneshot(get_req("/evaluate", Some(COOKIE_ALICE), Some(ORIGIN), Some("same-origin")))
        .await
        .unwrap();
    assert_eq!(wrong_post.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        wrong_post.headers().get(header::ALLOW).and_then(|v| v.to_str().ok()),
        Some("POST")
    );
    assert_security_headers(&wrong_post);

    // Authorization header refused (403).
    let bearer_req = Request::builder()
        .method(Method::GET)
        .uri("/posture")
        .header(header::AUTHORIZATION, "Bearer some-token")
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    let bearer_res = app.clone().oneshot(bearer_req).await.unwrap();
    assert_eq!(bearer_res.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&bearer_res);

    // Unauthenticated -> 401; Device/Legacy/disabled/buggy_ok -> 403.
    assert_eq!(
        app.clone()
            .oneshot(get_req("/posture", None, Some(ORIGIN), Some("same-origin")))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    for cookie in [
        "pp_session=device",
        "pp_session=legacy",
        "pp_session=disabled",
        "pp_session=buggy_ok",
    ] {
        let res = app
            .clone()
            .oneshot(get_req("/posture", Some(cookie), Some(ORIGIN), Some("same-origin")))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "cookie={cookie}");
        assert_security_headers(&res);
    }

    // Wrong, missing, non-canonical, or cross-site Origin / Sec-Fetch-Site -> 403.
    for (origin, site) in [
        (None, Some("same-origin")),
        (Some("http://engine.example.test"), Some("same-origin")),
        (Some("https://engine.example.test:443"), Some("same-origin")),
        (Some("https://engine.example.test/"), Some("same-origin")),
        (Some("https://evil.example.test"), Some("same-origin")),
        (Some(ORIGIN), Some("cross-site")),
        (Some(ORIGIN), None),
    ] {
        let res = app
            .clone()
            .oneshot(get_req("/posture", Some(COOKIE_ALICE), origin, site))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        assert_security_headers(&res);
    }

    // Duplicate Origin header -> 403.
    let mut dup_origin = get_req("/posture", Some(COOKIE_ALICE), Some(ORIGIN), Some("same-origin"));
    dup_origin
        .headers_mut()
        .append(header::ORIGIN, HeaderValue::from_static(ORIGIN));
    assert_eq!(
        app.clone().oneshot(dup_origin).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Missing, wrong, or duplicate X-CSRF-Token on POST -> 403.
    let valid_body = serde_json::to_vec(&json!({
        "room": "code",
        "mode": "read_only",
        "planOnly": false,
        "action": "read_inspect",
        "targets": ["src/lib.rs"]
    }))
    .unwrap();

    let mut missing_csrf = post_eval(COOKIE_ALICE, valid_body.clone());
    missing_csrf.headers_mut().remove("x-csrf-token");
    let missing_csrf_res = app.clone().oneshot(missing_csrf).await.unwrap();
    assert_eq!(missing_csrf_res.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&missing_csrf_res);

    let mut post_bearer = post_eval(COOKIE_ALICE, valid_body.clone());
    post_bearer
        .headers_mut()
        .insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer nope"));
    assert_eq!(
        app.clone().oneshot(post_bearer).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    let mut bad_csrf = post_eval(COOKIE_ALICE, valid_body.clone());
    bad_csrf
        .headers_mut()
        .insert("x-csrf-token", HeaderValue::from_static("wrong-csrf"));
    let bad_csrf_res = app.clone().oneshot(bad_csrf).await.unwrap();
    assert_eq!(bad_csrf_res.status(), StatusCode::FORBIDDEN);
    assert_security_headers(&bad_csrf_res);

    let mut dup_csrf = post_eval(COOKIE_ALICE, valid_body.clone());
    dup_csrf
        .headers_mut()
        .append("x-csrf-token", HeaderValue::from_static(CSRF_TOKEN));
    assert_eq!(
        app.clone().oneshot(dup_csrf).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );

    // Content-Type: application/json; charset=utf-8 -> 200; latin1/text/plain/duplicate -> 415.
    let mut ct_utf8 = post_eval(COOKIE_ALICE, valid_body.clone());
    ct_utf8.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    assert_eq!(
        app.clone().oneshot(ct_utf8).await.unwrap().status(),
        StatusCode::OK
    );

    for bad_ct_val in [
        "application/json; charset=iso-8859-1",
        "text/plain",
    ] {
        let mut bad_ct = post_eval(COOKIE_ALICE, valid_body.clone());
        bad_ct
            .headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(bad_ct_val));
        assert_eq!(
            app.clone().oneshot(bad_ct).await.unwrap().status(),
            StatusCode::UNSUPPORTED_MEDIA_TYPE
        );
    }

    let mut dup_ct = post_eval(COOKIE_ALICE, valid_body.clone());
    dup_ct
        .headers_mut()
        .append(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    assert_eq!(
        app.clone().oneshot(dup_ct).await.unwrap().status(),
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    // Exact 32 KiB boundary -> 200; 32 KiB + 1 -> 413.
    let mut exact = valid_body;
    exact.resize(MAX_PERMISSION_POLICY_REQUEST_BYTES, b' ');
    let exact_res = app.clone().oneshot(post_eval(COOKIE_ALICE, exact)).await.unwrap();
    assert_eq!(exact_res.status(), StatusCode::OK);
    assert_security_headers(&exact_res);

    let too_big = app
        .clone()
        .oneshot(post_eval(
            COOKIE_ALICE,
            vec![b' '; MAX_PERMISSION_POLICY_REQUEST_BYTES + 1],
        ))
        .await
        .unwrap();
    assert_eq!(too_big.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_security_headers(&too_big);

    // Empty, NUL, duplicate, escaped-duplicate, and client-forged authority fields -> 400.
    for raw in [
        b"".to_vec(),
        b"{\"room\":\"code\",\"mode\":\"read_only\",\"planOnly\":false,\"action\":\"read_inspect\"}\0".to_vec(),
        br#"{"room":"code","room":"tasks","mode":"ask","planOnly":false,"action":"read_inspect"}"#.to_vec(),
        br#"{"room":"code","\u0072oom":"tasks","mode":"ask","planOnly":false,"action":"read_inspect"}"#.to_vec(),
        br#"{"room":"code","mode":"full","planOnly":false,"action":"execute_command","splitOsUserIsolated":true}"#.to_vec(),
        br#"{"room":"code","mode":"full","planOnly":false,"action":"execute_command","h10GuardActive":true}"#.to_vec(),
        br#"{"room":"code","mode":"custom","planOnly":false,"action":"write_edit","customPolicy":{}}"#.to_vec(),
        br#"{"room":"code","mode":"custom","planOnly":false,"action":"write_edit","customRules":{}}"#.to_vec(),
        br#"{"room":"code","mode":"ask","planOnly":false,"action":"read_inspect","novieCharterUnrestricted":false}"#.to_vec(),
    ] {
        let res = app.clone().oneshot(post_eval(COOKIE_ALICE, raw)).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert_security_headers(&res);
    }
}

#[tokio::test]
async fn server_posture_custom_store_hard_wall_chat_and_plan_mode_enforced_over_http() {
    // 1. Default posture (false, false): Code + Full ExecuteCommand downgrades to Ask.
    let store = CustomRoomPolicyStore::new();
    store
        .set_rule(RoomKind::Code, ActionClass::WriteEdit, DecisionEffect::Allow)
        .unwrap();
    store
        .set_rule(RoomKind::Code, ActionClass::ExecuteCommand, DecisionEffect::Allow)
        .unwrap();
    let (closed_state, _) = make_state(true, RuntimeWallPosture::default(), store.clone());
    let closed_app = permission_policy_router(closed_state);

    let posture_res = closed_app
        .clone()
        .oneshot(get_req("/posture", Some(COOKIE_BOB), Some(ORIGIN), Some("same-origin")))
        .await
        .unwrap();
    assert_eq!(posture_res.status(), StatusCode::OK);
    assert_security_headers(&posture_res);
    let (posture_json, _) = body_json(posture_res).await;
    assert_eq!(posture_json.get("splitOsUserIsolated"), Some(&json!(false)));
    assert_eq!(posture_json.get("h10GuardActive"), Some(&json!(false)));
    assert_eq!(posture_json.get("codeFullWallReady"), Some(&json!(false)));
    assert_eq!(posture_json.get("customRuleCount"), Some(&json!(2)));
    assert_eq!(posture_json.get("novieCharterUnrestricted"), Some(&json!(true)));

    let eval_full_closed = closed_app
        .clone()
        .oneshot(post_eval(
            COOKIE_BOB,
            serde_json::to_vec(&json!({
                "room": "code",
                "mode": "full",
                "planOnly": false,
                "action": "execute_command",
                "targets": ["src/main.rs"]
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(eval_full_closed.status(), StatusCode::OK);
    let (dec_closed, _) = body_json(eval_full_closed).await;
    assert_eq!(dec_closed.get("effect"), Some(&json!("ask")));
    assert_eq!(dec_closed.get("reasonCode"), Some(&json!("code_full_wall_incomplete")));
    assert_eq!(dec_closed.get("downgradedFromFull"), Some(&json!(true)));
    assert_eq!(dec_closed.get("novieCharterUnrestricted"), Some(&json!(true)));

    // Custom ExecuteCommand Allow clamps to Ask when posture is not ready.
    let eval_custom_exec = closed_app
        .clone()
        .oneshot(post_eval(
            COOKIE_ALICE,
            serde_json::to_vec(&json!({
                "room": "code",
                "mode": "custom",
                "planOnly": false,
                "action": "execute_command",
                "targets": ["src/main.rs"]
            }))
            .unwrap(),
        ))
        .await
        .unwrap();
    let (dec_custom_exec, _) = body_json(eval_custom_exec).await;
    assert_eq!(dec_custom_exec.get("effect"), Some(&json!("ask")));
    assert_eq!(dec_custom_exec.get("reasonCode"), Some(&json!("code_full_wall_incomplete")));

    // 2. Walled posture (true, true): Code + Full ExecuteCommand allowed, Hard Wall still blocks
    //    with zero raw target path echo in response JSON.
    let (open_state, _) = make_state(
        true,
        RuntimeWallPosture {
            split_os_user_isolated: true,
            h10_guard_active: true,
        },
        store,
    );
    let open_app = permission_policy_router(open_state);

    let (posture_open, _) = body_json(
        open_app
            .clone()
            .oneshot(get_req("/posture", Some(COOKIE_ALICE), Some(ORIGIN), Some("same-origin")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(posture_open.get("codeFullWallReady"), Some(&json!(true)));

    let (dec_open, _) = body_json(
        open_app
            .clone()
            .oneshot(post_eval(
                COOKIE_ALICE,
                serde_json::to_vec(&json!({
                    "room": "code",
                    "mode": "full",
                    "planOnly": false,
                    "action": "execute_command",
                    "targets": ["rs/bins/noevia-server/src/chat_prepare_shadow.rs"]
                }))
                .unwrap(),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(dec_open.get("effect"), Some(&json!("allow")));
    assert_eq!(dec_open.get("downgradedFromFull"), Some(&json!(false)));

    // Custom configured WriteEdit Allow works; missing NetworkEgress falls back to Ask.
    let (dec_custom_write, _) = body_json(
        open_app
            .clone()
            .oneshot(post_eval(
                COOKIE_ALICE,
                serde_json::to_vec(&json!({
                    "room": "code",
                    "mode": "custom",
                    "planOnly": false,
                    "action": "write_edit",
                    "targets": ["src/lib.rs"]
                }))
                .unwrap(),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(dec_custom_write.get("effect"), Some(&json!("allow")));
    assert_eq!(dec_custom_write.get("reasonCode"), Some(&json!("custom_rule_applied")));

    let (dec_custom_missing, _) = body_json(
        open_app
            .clone()
            .oneshot(post_eval(
                COOKIE_ALICE,
                serde_json::to_vec(&json!({
                    "room": "code",
                    "mode": "custom",
                    "planOnly": false,
                    "action": "network_egress",
                    "targets": ["https://example.test"]
                }))
                .unwrap(),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(dec_custom_missing.get("effect"), Some(&json!("ask")));
    assert_eq!(dec_custom_missing.get("reasonCode"), Some(&json!("nearest_stricter_fallback")));

    // Hard Wall blocks UNC admin share without echoing raw target or command.
    let unc_target = "//?/UNC/localhost/c$/Windows/win.ini";
    let (dec_wall, raw_wall) = body_json(
        open_app
            .clone()
            .oneshot(post_eval(
                COOKIE_ALICE,
                serde_json::to_vec(&json!({
                    "room": "code",
                    "mode": "full",
                    "planOnly": false,
                    "action": "read_inspect",
                    "targets": [unc_target]
                }))
                .unwrap(),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(dec_wall.get("effect"), Some(&json!("hard_deny_wall")));
    assert_eq!(dec_wall.get("reasonCode"), Some(&json!("hard_deny_wall")));
    assert_eq!(dec_wall.get("wallCategory"), Some(&json!("windows_forbidden_drive")));
    assert!(!raw_wall.contains("localhost"));
    assert!(!raw_wall.contains("win.ini"));

    // Command-string hard-wall hit also avoids echoing the command text.
    let (dec_cmd, raw_cmd) = body_json(
        open_app
            .clone()
            .oneshot(post_eval(
                COOKIE_ALICE,
                serde_json::to_vec(&json!({
                    "room": "code",
                    "mode": "full",
                    "planOnly": false,
                    "action": "execute_command",
                    "targets": ["src/lib.rs"],
                    "command": "cat /etc/shadow"
                }))
                .unwrap(),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(dec_cmd.get("effect"), Some(&json!("hard_deny_wall")));
    assert_eq!(dec_cmd.get("wallCategory"), Some(&json!("secrets_and_credentials")));
    assert!(!raw_cmd.contains("shadow"));

    // CustomRoomPolicyStore rejects invalid rooms and maps Unknown effect -> Deny.
    let store_check = CustomRoomPolicyStore::new();
    for bad_room in [RoomKind::Chat, RoomKind::Diary, RoomKind::Unknown] {
        assert!(store_check
            .set_rule(bad_room, ActionClass::WriteEdit, DecisionEffect::Allow)
            .is_err());
    }
    store_check
        .set_rule(RoomKind::Code, ActionClass::WriteEdit, DecisionEffect::Unknown)
        .unwrap();
    assert_eq!(
        store_check.get_room_rules(RoomKind::Code).unwrap().get(&ActionClass::WriteEdit),
        Some(&DecisionEffect::Deny)
    );

    // Chat tool-free & Plan mode separation over HTTP.
    let (dec_chat, _) = body_json(
        open_app
            .clone()
            .oneshot(post_eval(
                COOKIE_ALICE,
                serde_json::to_vec(&json!({
                    "room": "chat",
                    "mode": "full",
                    "planOnly": false,
                    "action": "read_inspect",
                    "targets": ["README.md"]
                }))
                .unwrap(),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(dec_chat.get("effect"), Some(&json!("deny")));
    assert_eq!(dec_chat.get("reasonCode"), Some(&json!("deny_chat_tool_free")));

    let (dec_plan, _) = body_json(
        open_app
            .clone()
            .oneshot(post_eval(
                COOKIE_ALICE,
                serde_json::to_vec(&json!({
                    "room": "code",
                    "mode": "full",
                    "planOnly": true,
                    "action": "write_edit",
                    "targets": ["src/lib.rs"]
                }))
                .unwrap(),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(dec_plan.get("effect"), Some(&json!("deny")));
    assert_eq!(dec_plan.get("reasonCode"), Some(&json!("deny_plan_mode")));
}
