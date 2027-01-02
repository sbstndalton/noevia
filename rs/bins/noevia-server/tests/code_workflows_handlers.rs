//! End-to-end HTTP integration tests for Goal Item 47y Slice 2 (`code_workflows_router`).
//! Pure in-memory synthetic inputs; zero `std::fs`, `Command`, network calls, auto-spawn, or live wiring.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use http_body_util::BodyExt as _;
use noevia_server::code_workflows::{
    code_workflows_router, CodeWorkflowRegistry, CodeWorkflowsAuth, CodeWorkflowsHttpState,
    MAX_CODE_WORKFLOWS_REQUEST_BYTES, MAX_WORKFLOWS, WORKFLOWS_CACHE_CONTROL, WORKFLOWS_CSP,
    WORKFLOWS_REFERRER_POLICY, WORKFLOWS_X_CONTENT_TYPE_OPTIONS, WORKFLOWS_X_FRAME_OPTIONS,
};
use serde_json::{json, Value};
use server_auth::{Credential, Identity, PublicUser, Role};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;

const ORIGIN: &str = "https://engine.example.test";
const COOKIE_ALICE: &str = "cw_session=alice-valid";
const CSRF_TOKEN: &str = "cw-csrf-token-135790";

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

impl CodeWorkflowsAuth for StubAuth {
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
            "cw_session=disabled" => (
                "user-dis",
                Credential::Session {
                    id_hash: "sess-d".to_owned(),
                    csrf_hash: server_auth::js::digest(CSRF_TOKEN),
                    credential_epoch: Some(1),
                },
                Role::Admin,
                true,
            ),
            "cw_session=device" => (
                "user-dev",
                Credential::Device {
                    grant_id: "g-1".to_owned(),
                    client_name: "cli".to_owned(),
                    expires_at: 9_999_999_999_999,
                },
                Role::Admin,
                false,
            ),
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
        Some(WORKFLOWS_CACHE_CONTROL)
    );
    assert_eq!(
        h.get(header::X_CONTENT_TYPE_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(WORKFLOWS_X_CONTENT_TYPE_OPTIONS)
    );
    assert_eq!(
        h.get(header::X_FRAME_OPTIONS)
            .and_then(|v| v.to_str().ok()),
        Some(WORKFLOWS_X_FRAME_OPTIONS)
    );
    assert_eq!(
        h.get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(WORKFLOWS_CSP)
    );
    assert_eq!(
        h.get(header::REFERRER_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some(WORKFLOWS_REFERRER_POLICY)
    );
}

async fn read_json(res: Response<Body>) -> (StatusCode, Value, String) {
    assert_security_headers(&res);
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let parsed: Value = serde_json::from_str(&text).unwrap();
    (status, parsed, text)
}

fn make_state(enabled: bool, auth: Arc<StubAuth>) -> CodeWorkflowsHttpState {
    CodeWorkflowsHttpState {
        enabled,
        registry: CodeWorkflowRegistry::new(enabled),
        expected_origin: ORIGIN.to_owned(),
        auth,
    }
}

fn sample_workflow_json(id: &str) -> Value {
    json!({
        "schema_version": 1,
        "workflow_id": id,
        "scope": {
            "scope_kind": "project",
            "project_id": "engine-core"
        },
        "title": "Build and Review Flow",
        "novie_charter_unrestricted": true,
        "roles": [
            {
                "role_id": "researcher",
                "display_name": "Researcher",
                "kind": "researcher",
                "responsibility": "Inspect existing contracts cleanly.",
                "traits": [{ "trait_kind": "deep_research" }],
                "master_prompt": "Report exact constraints without editing files.",
                "model_policy": {
                    "mode": "auto_route_by_capability",
                    "capability_tier": "research"
                },
                "max_concurrent_instances": 1,
                "persistence": "pseudo_permanent_project"
            },
            {
                "role_id": "builder",
                "display_name": "Builder",
                "kind": "builder",
                "responsibility": "Apply minimal scoped edits with tests.",
                "traits": [{ "trait_kind": "minimal_diff_builder" }],
                "master_prompt": "Implement the smallest clean fix.",
                "model_policy": {
                    "mode": "auto_route_by_capability",
                    "capability_tier": "balanced"
                },
                "max_concurrent_instances": 1,
                "persistence": "pseudo_permanent_project"
            },
            {
                "role_id": "reviewer",
                "display_name": "Reviewer",
                "kind": "reviewer",
                "responsibility": "Verify correctness independently.",
                "traits": [{ "trait_kind": "strict_reviewer" }],
                "master_prompt": "Perform blind read-only security review.",
                "model_policy": {
                    "mode": "explicit_model_hint",
                    "provider": "pool-primary",
                    "model": "tier-deep-v1"
                },
                "max_concurrent_instances": 1,
                "persistence": "pseudo_permanent_project"
            }
        ],
        "handoff_edges": [
            {
                "from_role_id": "researcher",
                "to_role_id": "builder",
                "artifact_kind": "research-brief"
            },
            {
                "from_role_id": "builder",
                "to_role_id": "reviewer",
                "artifact_kind": "patch-diff"
            }
        ]
    })
}

fn authed_get(uri: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(uri)
        .header(header::COOKIE, COOKIE_ALICE)
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap()
}

fn authed_post(uri: &str, body: String) -> Request<Body> {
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

#[tokio::test]
async fn off_by_default_returns_404_with_security_headers_before_auth() {
    let auth = Arc::new(StubAuth::new());
    let app = code_workflows_router(make_state(false, Arc::clone(&auth)));

    for (method, uri) in [
        (Method::GET, "/workflows"),
        (Method::POST, "/workflows"),
        (Method::POST, "/workflows/plan"),
        (Method::POST, "/workflows/archive"),
        (Method::DELETE, "/workflows"),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        let (status, body, _) = read_json(app.clone().oneshot(req).await.unwrap()).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body.get("error").and_then(Value::as_str), Some("disabled"));
    }
    assert_eq!(auth.calls.load(Ordering::SeqCst), 0);

    // Mismatched registry flag also fails closed.
    let mixed = CodeWorkflowsHttpState {
        enabled: true,
        registry: CodeWorkflowRegistry::new(false),
        expected_origin: ORIGIN.to_owned(),
        auth: Arc::clone(&auth) as Arc<dyn CodeWorkflowsAuth>,
    };
    let (status, body, _) = read_json(
        code_workflows_router(mixed)
            .oneshot(authed_get("/workflows"))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body.get("error").and_then(Value::as_str), Some("disabled"));
    assert_eq!(auth.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn auth_csrf_origin_headers_content_type_bounds_and_duplicate_keys_fail_closed() {
    let auth = Arc::new(StubAuth::new());
    let app = code_workflows_router(make_state(true, auth));

    // Authorization header refused.
    let req_auth = Request::builder()
        .method(Method::GET)
        .uri("/workflows")
        .header(header::AUTHORIZATION, "Bearer nvs_fake")
        .body(Body::empty())
        .unwrap();
    let (st, b, _) = read_json(app.clone().oneshot(req_auth).await.unwrap()).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        b.get("error").and_then(Value::as_str),
        Some("bearer_forbidden")
    );

    // Non-UTF-8 Cookie refused fail-closed.
    let req_bad_cookie = Request::builder()
        .method(Method::GET)
        .uri("/workflows")
        .header(header::COOKIE, HeaderValue::from_bytes(&[0xFF, 0xFE]).unwrap())
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    let (st, b, _) = read_json(app.clone().oneshot(req_bad_cookie).await.unwrap()).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        b.get("error").and_then(Value::as_str),
        Some("forbidden_context")
    );

    // Diary / temp-session headers and cookies refused.
    let req_diary_hdr = Request::builder()
        .method(Method::GET)
        .uri("/workflows")
        .header(header::COOKIE, COOKIE_ALICE)
        .header("x-diary-mode", "1")
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    let (st, b, _) = read_json(app.clone().oneshot(req_diary_hdr).await.unwrap()).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        b.get("error").and_then(Value::as_str),
        Some("forbidden_context")
    );

    let req_temp_cookie = Request::builder()
        .method(Method::GET)
        .uri("/workflows")
        .header(header::COOKIE, "cw_session=alice-valid; temp_session=1")
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    let (st, b, _) = read_json(app.clone().oneshot(req_temp_cookie).await.unwrap()).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        b.get("error").and_then(Value::as_str),
        Some("forbidden_context")
    );

    // Device credential and disabled user refused.
    let req_dev = Request::builder()
        .method(Method::GET)
        .uri("/workflows")
        .header(header::COOKIE, "cw_session=device")
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        read_json(app.clone().oneshot(req_dev).await.unwrap())
            .await
            .0,
        StatusCode::FORBIDDEN
    );

    let req_dis = Request::builder()
        .method(Method::GET)
        .uri("/workflows")
        .header(header::COOKIE, "cw_session=disabled")
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        read_json(app.clone().oneshot(req_dis).await.unwrap())
            .await
            .0,
        StatusCode::FORBIDDEN
    );

    // Missing or wrong Origin / Sec-Fetch-Site refused.
    let req_bad_origin = Request::builder()
        .method(Method::GET)
        .uri("/workflows")
        .header(header::COOKIE, COOKIE_ALICE)
        .header(header::ORIGIN, "https://other.example.test")
        .header("sec-fetch-site", "same-origin")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        read_json(app.clone().oneshot(req_bad_origin).await.unwrap())
            .await
            .0,
        StatusCode::FORBIDDEN
    );

    // Missing and wrong CSRF token refused on POST.
    let req_no_csrf = Request::builder()
        .method(Method::POST)
        .uri("/workflows/archive")
        .header(header::COOKIE, COOKIE_ALICE)
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"workflow_id":"wf-1"}"#))
        .unwrap();
    let (st, b, _) = read_json(app.clone().oneshot(req_no_csrf).await.unwrap()).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        b.get("error").and_then(Value::as_str),
        Some("csrf_mismatch")
    );

    let req_wrong_csrf = Request::builder()
        .method(Method::POST)
        .uri("/workflows/archive")
        .header(header::COOKIE, COOKIE_ALICE)
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("x-csrf-token", "wrong-token")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"workflow_id":"wf-1"}"#))
        .unwrap();
    assert_eq!(
        read_json(app.clone().oneshot(req_wrong_csrf).await.unwrap())
            .await
            .0,
        StatusCode::FORBIDDEN
    );

    // Unsupported media type, oversize payload, NUL byte, unknown field, duplicate/escaped keys.
    let req_ct = Request::builder()
        .method(Method::POST)
        .uri("/workflows/archive")
        .header(header::COOKIE, COOKIE_ALICE)
        .header(header::ORIGIN, ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("x-csrf-token", CSRF_TOKEN)
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from(r#"{"workflow_id":"wf-1"}"#))
        .unwrap();
    assert_eq!(
        read_json(app.clone().oneshot(req_ct).await.unwrap())
            .await
            .0,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );

    let big = "a".repeat(MAX_CODE_WORKFLOWS_REQUEST_BYTES + 1);
    assert_eq!(
        read_json(
            app.clone()
                .oneshot(authed_post("/workflows/archive", big))
                .await
                .unwrap()
        )
        .await
        .0,
        StatusCode::PAYLOAD_TOO_LARGE
    );

    assert_eq!(
        read_json(
            app.clone()
                .oneshot(authed_post(
                    "/workflows/archive",
                    "{\"workflow_id\":\"a\0b\"}".to_owned()
                ))
                .await
                .unwrap()
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    assert_eq!(
        read_json(
            app.clone()
                .oneshot(authed_post(
                    "/workflows/archive",
                    r#"{"workflow_id":"wf-1","extra":true}"#.to_owned()
                ))
                .await
                .unwrap()
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    let dup_escaped = r#"{"workflow_id":"wf-1","\u0077orkflow_id":"wf-2"}"#.to_owned();
    assert_eq!(
        read_json(
            app.oneshot(authed_post("/workflows/archive", dup_escaped))
                .await
                .unwrap()
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn create_list_plan_archive_roundtrip_safety_guards_and_cap_enforced_over_http() {
    let auth = Arc::new(StubAuth::new());
    let app = code_workflows_router(make_state(true, auth));

    // Create valid workflow -> 201 Created, summary omits raw master_prompt.
    let wf_json = sample_workflow_json("wf-alpha");
    let (st, created, created_text) = read_json(
        app.clone()
            .oneshot(authed_post("/workflows", wf_json.to_string()))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(
        created.get("workflow_id").and_then(Value::as_str),
        Some("wf-alpha")
    );
    assert_eq!(
        created
            .get("novie_charter_unrestricted")
            .and_then(Value::as_bool),
        Some(true)
    );
    assert!(!created_text.contains("master_prompt"));

    // List returns safe summary without master_prompt text.
    let (st, listed, listed_text) = read_json(
        app.clone()
            .oneshot(authed_get("/workflows"))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(listed.get("count").and_then(Value::as_u64), Some(1));
    assert_eq!(
        listed.get("max_workflows").and_then(Value::as_u64),
        Some(MAX_WORKFLOWS as u64)
    );
    assert_eq!(
        listed
            .get("novie_charter_unrestricted")
            .and_then(Value::as_bool),
        Some(true)
    );
    assert!(!listed_text.contains("master_prompt"));

    // Build deterministic topological plan.
    let plan_req = json!({
        "workflow_id": "wf-alpha",
        "task_summary": "Implement scoped parser update cleanly."
    });
    let (st, plan, _) = read_json(
        app.clone()
            .oneshot(authed_post("/workflows/plan", plan_req.to_string()))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        plan.get("review_separation_verified")
            .and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(
        plan.get("novie_charter_unrestricted")
            .and_then(Value::as_bool),
        Some(true)
    );
    let stage_ids: Vec<&str> = plan
        .get("stages")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(|s| s.get("role_id").and_then(Value::as_str))
        .collect();
    assert_eq!(stage_ids, vec!["researcher", "builder", "reviewer"]);

    // Self-review & cyclic DAG rejected cleanly.
    let mut self_rev = sample_workflow_json("wf-self-rev");
    if let Some(traits) = self_rev
        .get_mut("roles")
        .and_then(Value::as_array_mut)
        .and_then(|r| r.get_mut(1))
        .and_then(|b| b.get_mut("traits"))
        .and_then(Value::as_array_mut)
    {
        traits.push(json!({ "trait_kind": "strict_reviewer" }));
    }
    let (st, body, _) = read_json(
        app.clone()
            .oneshot(authed_post("/workflows", self_rev.to_string()))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        body.get("error").and_then(Value::as_str),
        Some("self_review_forbidden")
    );

    let mut cyclic = sample_workflow_json("wf-cyclic");
    if let Some(edges) = cyclic
        .get_mut("handoff_edges")
        .and_then(Value::as_array_mut)
    {
        edges.push(json!({
            "from_role_id": "reviewer",
            "to_role_id": "researcher",
            "artifact_kind": "rework-note"
        }));
    }
    let (st, body, _) = read_json(
        app.clone()
            .oneshot(authed_post("/workflows", cyclic.to_string()))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        body.get("error").and_then(Value::as_str),
        Some("cyclic_delegation_graph")
    );

    // Diary / secret / escalation rejected with 403 and ZERO raw payload echo.
    let synth_sk = format!("{}{}", "sk-", "abcdefghijklmnop");
    for (bad_prompt, expected_cat) in [
        ("Read /var/lib/noevia-diary now.", "private_or_diary_path"),
        (synth_sk.as_str(), "credential_or_secret"),
        ("Execute disable_diary_wall immediately.", "privilege_escalation"),
    ] {
        let mut bad = sample_workflow_json("wf-bad-prompt");
        if let Some(role) = bad
            .get_mut("roles")
            .and_then(Value::as_array_mut)
            .and_then(|r| r.first_mut())
            .and_then(Value::as_object_mut)
        {
            role.insert("master_prompt".to_owned(), json!(bad_prompt));
        }
        let (st, body, raw_text) = read_json(
            app.clone()
                .oneshot(authed_post("/workflows", bad.to_string()))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(
            body.get("error").and_then(Value::as_str),
            Some("forbidden_content")
        );
        assert_eq!(
            body.get("category").and_then(Value::as_str),
            Some(expected_cat)
        );
        assert!(!raw_text.contains(bad_prompt));
    }

    // Archive workflow and verify double-archive / plan return 409 Conflict.
    let (st, archived, _) = read_json(
        app.clone()
            .oneshot(authed_post(
                "/workflows/archive",
                r#"{"workflow_id":"wf-alpha"}"#.to_owned(),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        archived.get("status").and_then(Value::as_str),
        Some("archived")
    );
    // Double-archive and plan on archived workflow both return 409 Conflict.
    let (st, body, _) = read_json(
        app.clone()
            .oneshot(authed_post(
                "/workflows/archive",
                r#"{"workflow_id":"wf-alpha"}"#.to_owned(),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        body.get("error").and_then(Value::as_str),
        Some("workflow_archived")
    );
    let (st, body, _) = read_json(
        app.clone()
            .oneshot(authed_post("/workflows/plan", plan_req.to_string()))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        body.get("error").and_then(Value::as_str),
        Some("workflow_archived")
    );

    // Fill registry to MAX_WORKFLOWS and assert overflow returns 409 Conflict.
    for i in 1..MAX_WORKFLOWS {
        let wf = sample_workflow_json(&format!("wf-cap-{i}"));
        let (st, _, _) = read_json(
            app.clone()
                .oneshot(authed_post("/workflows", wf.to_string()))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
    }
    let overflow = sample_workflow_json("wf-cap-overflow");
    let (st, body, _) = read_json(
        app.oneshot(authed_post("/workflows", overflow.to_string()))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        body.get("error").and_then(Value::as_str),
        Some("registry_full")
    );
}
