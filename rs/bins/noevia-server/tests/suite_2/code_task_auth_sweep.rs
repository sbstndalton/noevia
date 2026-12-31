//! Code & Task route stranger-refusal sweep (BE Round 1 Block 5 — L46).
//!
//! Enumerates every Code and Task HTTP route registered in `noevia-server`
//! (`routes.toml`, `code_policy_routes.rs`, `code_harness_routes.rs`, `code_egress.rs`,
//! `task_routes.rs`, `code_routes.rs`, `task_offer_routes.rs`, `browser_routes.rs`, and the
//! separate `code_relay.rs` listener) and checks exact refusal status codes, zero upstream
//! sentinel fallback, and zero canary/secret/cross-user body leakage under:
//! - signed-out, bogus bearer, and disabled-account session (`401`);
//! - different valid admin and valid member (`403`/`404` or strict caller-scoped isolation);
//! - owner device token (`nva_...`) and wrong-scope service tokens (`nvs_...`, `403`);
//! - missing CSRF token and wrong `Origin` on unsafe methods (`403`);
//! - feature flag / `try_new` off-switches (`404`, with gate `401`/`403` still running first);
//! - Diary / internal project IDs (`404`) and Diary-provenance `task-offer` exclusion (`200` empty);
//! - `code_relay` bearer auth (`401` missing/wrong/malformed/revoked, `404` unknown path, `200` live).
//!
//! Synthetic accounts and loopback listeners only. Zero edits to production code.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use bytes::Bytes;
use code_engine_relay::Target;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response};
use noevia_server::code_relay::{serve_with, turn_opener, FrontMachines};
use noevia_server::config::Config;
use noevia_server::routes::ROUTES;
use noevia_server::serve::{serve, Limits};
use serde_json::{json, Value};
use server_store::rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};

const SCHEMA: &str = include_str!("../../../../crates/server-store/tests/fixtures/node-schema.sql");
const ORIGIN: &str = "http://127.0.0.1:18021";
const HOST: &str = "front.test";
const EVIL_ORIGIN: &str = "https://evil.example";
const START_ID: &str = "0123456789abcdef0123456789abcdef";
const STORE_TOKEN: &str = "synthetic-l46-store-token-0123456789";
const DEADLINE: Duration = Duration::from_secs(15);

const OWNER_ID: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const OTHER_ADMIN_ID: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const MEMBER_ID: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const DISABLED_ADMIN_ID: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";

const OWNER_PROJ: &str = "owner-proj-alpha";
const OWNER_PROJ_ENCODED: &str = "%6fwner-proj-alpha";
const OWNER_PROJ_TWO: &str = "owner-proj-two";
const OTHER_ADMIN_PROJ: &str = "other-proj-beta";
const MEMBER_PROJ: &str = "member-proj-gamma";
const DIARY_INTERNAL_PROJ: &str = "cowork-diary-extras";

const OWNER_TASK: &str = "11111111-1111-4111-8111-111111111111";
const OWNER_BROWSER_TASK: &str = "22222222-2222-4222-8222-222222222222";
const OWNER_DIARY_TASK: &str = "33333333-3333-4333-8333-333333333333";
const OTHER_TASK: &str = "44444444-4444-4444-8444-444444444444";
const MISSING_TASK: &str = "99999999-9999-4999-8999-999999999999";

// Distinct owner-only / secret canaries checked in every refused or cross-user reply.
const CANARY_PROJ_NAME: &str = "canary-owner-project-secret-8f1c";
const CANARY_TASK_TEXT: &str = "canary-owner-task-prompt-9b4e";
const CANARY_DOMAIN: &str = "canary-owner-domain.invalid";
const CANARY_BROWSER_TEXT: &str = "canary-owner-browser-prompt-6c3a";
const CANARY_DIARY_TEXT: &str = "canary-owner-diary-secret-4e7d";
const CANARY_STORE_SECRET: &str = STORE_TOKEN;

const ALL_CANARIES: [&str; 6] = [
    CANARY_PROJ_NAME,
    CANARY_TASK_TEXT,
    CANARY_DOMAIN,
    CANARY_BROWSER_TEXT,
    CANARY_DIARY_TEXT,
    CANARY_STORE_SECRET,
];

const OWNER_DEVICE_TOKEN: &str = "nva_synthetic-l46-owner-device-0001";
const SERVICE_CHAT_TOKEN: &str = "nvs_synthetic-l46-service-chat-0001";
const SERVICE_AGENT_TOKEN: &str = "nvs_synthetic-l46-service-agent-0001";
const BOGUS_BEARER: &str = "nva_synthetic-l46-bogus-invalid-9999";

/// Every Code & Task route registered in `rs/contracts/http/routes.toml` that this sweep covers.
const EXPECTED_ROUTE_PATTERNS: [&str; 13] = [
    "/api/code/policy",
    "/api/code/harnesses",
    "/api/code/egress",
    "/api/code/active",
    "/api/code/tasks",
    "/api/projects/{projectId}/code",
    "/api/projects/{projectId}/code/{task}",
    "/api/projects/{projectId}/code/{task}/changes",
    "/api/projects/{projectId}/code/{task}/approve",
    "/api/projects/{projectId}/code/{task}/cancel",
    "/api/chat/task-offer",
    "/api/projects/{projectId}/browser",
    "/api/projects/{projectId}/browser/{task}",
];

/// Upstream sentinel: any request reaching Node fails our `proxied == false` assertion.
async fn sentinel() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(|r: Request<Incoming>| async move {
                    let _ = r.into_body().collect().await;
                    Ok::<_, std::convert::Infallible>(
                        Response::builder()
                            .status(599)
                            .header("x-residual-sentinel", "1")
                            .body(Full::new(Bytes::new()))
                            .unwrap(),
                    )
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    addr
}

struct Session {
    jar: String,
    csrf: String,
}

#[derive(Clone, Copy, Debug)]
enum Actor {
    SignedOut,
    BogusBearer,
    DisabledAdmin,
    OtherAdmin,
    OtherMember,
    OwnerDevice,
    ServiceChat,
    ServiceAgent,
    OwnerNoCsrf,
    OwnerBadOrigin,
    OwnerValid,
}

struct Stack {
    _dir: tempfile::TempDir,
    addr: SocketAddr,
    owner: Session,
    other_admin: Session,
    member: Session,
    disabled_admin: Session,
}

struct Reply {
    status: u16,
    proxied: bool,
    text: String,
    headers: BTreeMap<String, String>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or(Value::Null)
    }

    fn assert_no_canaries(&self, ctx: &str) {
        let lower = self.text.to_ascii_lowercase();
        for c in ALL_CANARIES {
            assert!(
                !lower.contains(&c.to_ascii_lowercase()),
                "{ctx}: leaked canary {c:?} in body: {}",
                self.text
            );
        }
        assert!(
            !lower.contains(OWNER_TASK) && !lower.contains(OWNER_BROWSER_TASK),
            "{ctx}: leaked owner task id in body: {}",
            self.text
        );
    }

    fn assert_exact_status(&self, want: u16, ctx: &str) {
        assert!(!self.proxied, "{ctx}: unexpectedly hit Node sentinel");
        assert_eq!(
            self.status, want,
            "{ctx}: expected HTTP {want}, got {} body={}",
            self.status, self.text
        );
    }
}

fn insert_user(c: &Connection, id: &str, name: &str, role: &str, disabled_at: Option<i64>) {
    let norm = name.to_ascii_lowercase();
    c.execute(
        "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,disabled_at,created_at,updated_at) \
         VALUES(?1,?2,?3,?2,?4,'synthetic-hash',?5,?6,1,1)",
        server_store::rusqlite::params![id, name, norm, role, format!("w-{id}"), disabled_at],
    )
    .unwrap();
}

fn insert_session(c: &Connection, user_id: &str, sid: &str, csrf: &str, now: i64) -> Session {
    c.execute(
        "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip) \
         VALUES(?1,?2,?3,?4,?4,?5,'synthetic-ua','127.0.0.1')",
        server_store::rusqlite::params![
            server_auth::js::digest(sid),
            user_id,
            server_auth::js::digest(csrf),
            now,
            now + 86_400_000
        ],
    )
    .unwrap();
    Session {
        jar: format!("cowork_session={sid}; cowork_csrf={csrf}"),
        csrf: csrf.to_owned(),
    }
}

fn insert_grant(c: &Connection, grant_id: &str, user_id: &str, client_name: &str, token: &str, now: i64) {
    c.execute(
        "INSERT INTO device_grants VALUES(?1,?2,?3,?4,?4,?5,'127.0.0.1','synthetic-ua')",
        server_store::rusqlite::params![grant_id, user_id, client_name, now, now + 86_400_000],
    )
    .unwrap();
    c.execute(
        "INSERT INTO device_tokens VALUES(?1,?2,'access',?3,?4,NULL,NULL)",
        server_store::rusqlite::params![
            server_auth::js::digest(token),
            grant_id,
            now,
            now + 3_600_000
        ],
    )
    .unwrap();
}

fn project_json(id: &str, name: &str) -> String {
    format!(
        r#"{{"id":"{id}","name":"{name}","goal":"g","instructions":"i","pinned":false,"archived":false,"sourceFolders":[],"memories":[],"files":[],"routing":"auto","modes":["chat"],"toolboxes":["core"],"toolsMode":"auto","chats":[],"createdAt":1,"updatedAt":2}}"#
    )
}

fn write_journal(
    data: &std::path::Path,
    user_id: &str,
    job_id: &str,
    kind: &str,
    project_id: &str,
    task_text: &str,
    domain: &str,
) {
    let dir = data.join("users").join(user_id).join("jobs");
    std::fs::create_dir_all(&dir).unwrap();
    let lines = [
        format!(
            r#"{{"job":"{job_id}","seq":1,"type":"job.created","at":1000,"data":{{"kind":"{kind}","projectId":"{project_id}","capabilities":["read_repository"]}}}}"#
        ),
        format!(
            r#"{{"job":"{job_id}","seq":2,"type":"checkpoint.created","at":1001,"data":{{"task":"{task_text}","domains":["{domain}"]}}}}"#
        ),
        format!(r#"{{"job":"{job_id}","seq":3,"type":"job.started","at":1002,"data":{{}}}}"#),
        format!(
            r#"{{"job":"{job_id}","seq":4,"type":"job.completed","at":1003,"data":{{}}}}"#
        ),
    ];
    std::fs::write(dir.join(format!("{job_id}.jsonl")), lines.join("\n") + "\n").unwrap();
}

async fn boot_stack(extra_env: &[(&'static str, &str)]) -> Stack {
    let up = sentinel().await;
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let db = Connection::open(server_store::db_path(&data)).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    let now = noevia_server::identity::now_ms();

    insert_user(&db, OWNER_ID, "OwnerAdmin", "admin", None);
    insert_user(&db, OTHER_ADMIN_ID, "OtherAdmin", "admin", None);
    insert_user(&db, MEMBER_ID, "OtherMember", "member", None);
    insert_user(&db, DISABLED_ADMIN_ID, "DisabledAdmin", "admin", Some(now - 10_000));

    let owner = insert_session(&db, OWNER_ID, "sid-owner-l46", "csrf-owner-l46", now);
    let other_admin = insert_session(&db, OTHER_ADMIN_ID, "sid-other-admin-l46", "csrf-other-admin-l46", now);
    let member = insert_session(&db, MEMBER_ID, "sid-member-l46", "csrf-member-l46", now);
    let disabled_admin =
        insert_session(&db, DISABLED_ADMIN_ID, "sid-disabled-l46", "csrf-disabled-l46", now);

    insert_grant(&db, "g-l46-owner-dev", OWNER_ID, "Synthetic Mac", OWNER_DEVICE_TOKEN, now);
    insert_grant(&db, "g-l46-svc-chat", OWNER_ID, "service:wrong:chat", SERVICE_CHAT_TOKEN, now);
    insert_grant(&db, "g-l46-svc-agent", OWNER_ID, "service:wrong:agent", SERVICE_AGENT_TOKEN, now);

    // Give owner a distinctive non-default Code policy (`network = block` -> "never").
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS tool_policies(user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE, \
         tool TEXT NOT NULL, mode TEXT NOT NULL CHECK(mode IN ('allow','ask','block')), updated_at INTEGER NOT NULL, \
         PRIMARY KEY(user_id, tool))",
    )
    .unwrap();
    db.execute(
        "INSERT INTO tool_policies(user_id,tool,mode,updated_at) VALUES(?1,'code:network','block',?2)",
        server_store::rusqlite::params![OWNER_ID, now],
    )
    .unwrap();
    drop(db);

    // Owner projects + journals (including a Diary-internal project with a canary secret).
    let owner_home = data.join("users").join(OWNER_ID);
    std::fs::create_dir_all(&owner_home).unwrap();
    std::fs::write(
        owner_home.join("projects.json"),
        format!(
            r#"{{"projects":[{},{},{}]}}"#,
            project_json(OWNER_PROJ, CANARY_PROJ_NAME),
            project_json(OWNER_PROJ_TWO, "Owner Two"),
            project_json(DIARY_INTERNAL_PROJ, "Internal Diary"),
        ),
    )
    .unwrap();
    write_journal(
        &data,
        OWNER_ID,
        OWNER_TASK,
        "code",
        OWNER_PROJ,
        CANARY_TASK_TEXT,
        CANARY_DOMAIN,
    );
    write_journal(
        &data,
        OWNER_ID,
        OWNER_BROWSER_TASK,
        "browser",
        OWNER_PROJ,
        CANARY_BROWSER_TEXT,
        CANARY_DOMAIN,
    );
    write_journal(
        &data,
        OWNER_ID,
        OWNER_DIARY_TASK,
        "code",
        DIARY_INTERNAL_PROJ,
        CANARY_DIARY_TEXT,
        CANARY_DOMAIN,
    );

    // Other admin project + journal (distinct from owner).
    let other_home = data.join("users").join(OTHER_ADMIN_ID);
    std::fs::create_dir_all(&other_home).unwrap();
    std::fs::write(
        other_home.join("projects.json"),
        format!(r#"{{"projects":[{}]}}"#, project_json(OTHER_ADMIN_PROJ, "Other Beta")),
    )
    .unwrap();
    write_journal(
        &data,
        OTHER_ADMIN_ID,
        OTHER_TASK,
        "code",
        OTHER_ADMIN_PROJ,
        "other-admin-own-task",
        "other.invalid",
    );

    // Member project (empty).
    let member_home = data.join("users").join(MEMBER_ID);
    std::fs::create_dir_all(&member_home).unwrap();
    std::fs::write(
        member_home.join("projects.json"),
        format!(r#"{{"projects":[{}]}}"#, project_json(MEMBER_PROJ, "Member Gamma")),
    )
    .unwrap();

    let mut env: HashMap<&str, String> = HashMap::new();
    env.insert("NOEVIA_LEGACY_UPSTREAM", format!("http://{up}"));
    env.insert("UI_PORT", "1".into());
    env.insert("UI_DATA_DIR", data.display().to_string());
    env.insert("NOEVIA_WEB_DIST", data.join("dist").display().to_string());
    env.insert("PUBLIC_ORIGIN", ORIGIN.into());
    env.insert("NOEVIA_START_ID", START_ID.into());
    env.insert("TRUST_PROXY", "true".into());
    env.insert("NOEVIA_FEATURE_NATIVE_CLIENT_AUTH", "true".into());
    env.insert("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into());
    for (k, v) in extra_env {
        env.insert(k, (*v).to_owned());
    }
    let app = noevia_server::App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve(
        listener,
        Arc::clone(&app),
        Limits::default(),
        std::future::pending(),
    ));
    Stack {
        _dir: dir,
        addr,
        owner,
        other_admin,
        member,
        disabled_admin,
    }
}

impl Stack {
    async fn req(
        &self,
        actor: Actor,
        method: &str,
        path: &str,
        body: Option<&str>,
        extra_headers: &[(&str, &str)],
    ) -> Reply {
        let mut headers: Vec<(String, String)> = Vec::new();
        let origin = match actor {
            Actor::OwnerBadOrigin => EVIL_ORIGIN,
            _ => ORIGIN,
        };
        headers.push(("origin".into(), origin.into()));
        match actor {
            Actor::SignedOut => {}
            Actor::BogusBearer => {
                headers.push(("authorization".into(), format!("Bearer {BOGUS_BEARER}")));
            }
            Actor::DisabledAdmin => {
                headers.push(("cookie".into(), self.disabled_admin.jar.clone()));
                headers.push(("x-csrf-token".into(), self.disabled_admin.csrf.clone()));
            }
            Actor::OtherAdmin => {
                headers.push(("cookie".into(), self.other_admin.jar.clone()));
                headers.push(("x-csrf-token".into(), self.other_admin.csrf.clone()));
            }
            Actor::OtherMember => {
                headers.push(("cookie".into(), self.member.jar.clone()));
                headers.push(("x-csrf-token".into(), self.member.csrf.clone()));
            }
            Actor::OwnerDevice => {
                headers.push((
                    "authorization".into(),
                    format!("Bearer {OWNER_DEVICE_TOKEN}"),
                ));
            }
            Actor::ServiceChat => {
                headers.push((
                    "authorization".into(),
                    format!("Bearer {SERVICE_CHAT_TOKEN}"),
                ));
            }
            Actor::ServiceAgent => {
                headers.push((
                    "authorization".into(),
                    format!("Bearer {SERVICE_AGENT_TOKEN}"),
                ));
            }
            Actor::OwnerNoCsrf => {
                headers.push(("cookie".into(), self.owner.jar.clone()));
            }
            Actor::OwnerBadOrigin | Actor::OwnerValid => {
                headers.push(("cookie".into(), self.owner.jar.clone()));
                headers.push(("x-csrf-token".into(), self.owner.csrf.clone()));
            }
        }
        if body.is_some() {
            headers.push(("content-type".into(), "application/json".into()));
        }
        for (k, v) in extra_headers {
            headers.push(((*k).to_owned(), (*v).to_owned()));
        }
        let exchange = async {
            let stream = TcpStream::connect(self.addr).await.unwrap();
            let (mut send, conn) =
                hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
                    .await
                    .unwrap();
            tokio::spawn(conn);
            let mut b = Request::builder()
                .method(method)
                .uri(path)
                .header("host", HOST)
                .header("connection", "close");
            for (k, v) in &headers {
                b = b.header(k.as_str(), v.as_str());
            }
            let payload = body.unwrap_or("").to_owned();
            if body.is_some() {
                b = b.header("content-length", payload.len());
            }
            let res = send
                .send_request(b.body(Full::new(Bytes::from(payload)).boxed()).unwrap())
                .await
                .unwrap();
            let status = res.status().as_u16();
            let proxied = res.headers().contains_key("x-residual-sentinel");
            let map = res
                .headers()
                .iter()
                .map(|(k, v)| (k.as_str().to_owned(), v.to_str().unwrap_or("").to_owned()))
                .collect();
            let bytes = res.into_body().collect().await.unwrap().to_bytes();
            Reply {
                status,
                proxied,
                text: String::from_utf8(bytes.to_vec()).unwrap(),
                headers: map,
            }
        };
        tokio::time::timeout(DEADLINE, exchange)
            .await
            .unwrap_or_else(|_| panic!("{actor:?} {method} {path}: timed out after {DEADLINE:?}"))
    }
}

/// Meta-check: every Code, Task, and Browser route registered in `routes.toml` must be named in
/// `EXPECTED_ROUTE_PATTERNS`, so a newly added route cannot silently escape this sweep.
#[test]
fn route_table_code_and_task_patterns_are_all_accounted_for() {
    let covered: BTreeSet<&str> = EXPECTED_ROUTE_PATTERNS.into_iter().collect();
    let registered: BTreeSet<&str> = ROUTES
        .iter()
        .map(|r| r.path)
        .filter(|p| {
            p.starts_with("/api/code/")
                || *p == "/api/chat/task-offer"
                || (p.starts_with("/api/projects/")
                    && (p.contains("/code") || p.contains("/browser")))
        })
        .collect();
    let missing: Vec<_> = registered.difference(&covered).copied().collect();
    let stale: Vec<_> = covered.difference(&registered).copied().collect();
    assert!(
        missing.is_empty() && stale.is_empty(),
        "Code/Task route inventory drifted! missing={missing:?} stale={stale:?}"
    );
}

/// Full stranger-refusal matrix when Code, Browser, and Task Offer features are ON.
#[tokio::test]
async fn code_and_task_routes_refuse_strangers_and_never_leak_cross_user_data() {
    let stack = boot_stack(&[
        ("NOEVIA_FEATURE_CODE_HARNESS", "true"),
        ("NOEVIA_FEATURE_BROWSER_EXECUTOR", "true"),
        ("NOEVIA_RUST_TASK_FACTS", "1"),
        ("NOEVIA_RUST_BROWSER", "1"),
        ("NOEVIA_BROWSER_ENGINE", "http://127.0.0.1:9"),
        ("NOEVIA_TASK_OFFER", "1"),
        ("NOEVIA_TRY_NEW_ACCOUNTS", OWNER_ID),
    ])
    .await;

    let code_state_path = format!("/api/projects/{OWNER_PROJ}/code");
    let code_state_enc = format!("/api/projects/{OWNER_PROJ_ENCODED}/code");
    let code_start_no_id = format!("/api/projects/{OWNER_PROJ}/code/approve");
    let code_task_path = format!("/api/projects/{OWNER_PROJ}/code/{OWNER_TASK}");
    let code_changes_path = format!("/api/projects/{OWNER_PROJ}/code/{OWNER_TASK}/changes");
    let code_approve_path = format!("/api/projects/{OWNER_PROJ}/code/{OWNER_TASK}/approve");
    let code_cancel_path = format!("/api/projects/{OWNER_PROJ}/code/{OWNER_TASK}/cancel");
    let browser_state_path = format!("/api/projects/{OWNER_PROJ}/browser");
    let browser_task_path = format!("/api/projects/{OWNER_PROJ}/browser/{OWNER_BROWSER_TASK}");
    let diary_state_path = format!("/api/projects/{DIARY_INTERNAL_PROJ}/code");
    let diary_task_path = format!("/api/projects/{DIARY_INTERNAL_PROJ}/code/{OWNER_DIARY_TASK}");
    let wrong_proj_task = format!("/api/projects/{OWNER_PROJ_TWO}/code/{OWNER_TASK}");
    let wrong_proj_changes = format!("/api/projects/{OWNER_PROJ_TWO}/code/{OWNER_TASK}/changes");

    let valid_policy = r#"{"policy":{"read_workspace":"always","network":"never"}}"#;
    let valid_offer = r#"{"message":"Refactor auth middleware across all handlers and add tests"}"#;
    let valid_decide = r#"{"decision":"deny","approvalId":"a-1"}"#;
    let valid_start = r#"{"prompt":"synthetic noop"}"#;

    struct Row<'a> {
        method: &'a str,
        path: &'a str,
        body: Option<&'a str>,
        other_admin: u16,
        other_member: u16,
        owner_device: u16,
        service: u16,
        owner_no_csrf: Option<u16>,
        owner_bad_origin: Option<u16>,
        /// Expected status when owner admin sends a valid request (positive control).
        owner_valid: u16,
        check_owner_valid_leaks: bool,
    }

    let rows: Vec<Row<'_>> = vec![
        Row {
            method: "GET",
            path: "/api/code/policy",
            body: None,
            other_admin: 200,
            other_member: 200,
            owner_device: 200,
            service: 403,
            owner_no_csrf: None,
            owner_bad_origin: None,
            owner_valid: 200,
            check_owner_valid_leaks: false,
        },
        Row {
            method: "PUT",
            path: "/api/code/policy",
            body: Some(valid_policy),
            other_admin: 200,
            other_member: 200,
            owner_device: 403,
            service: 403,
            owner_no_csrf: Some(403),
            owner_bad_origin: Some(403),
            owner_valid: 200,
            check_owner_valid_leaks: false,
        },
        Row {
            method: "GET",
            path: "/api/code/harnesses",
            body: None,
            other_admin: 200,
            other_member: 200,
            owner_device: 200,
            service: 403,
            owner_no_csrf: None,
            owner_bad_origin: None,
            owner_valid: 200,
            check_owner_valid_leaks: true,
        },
        Row {
            method: "GET",
            path: "/api/code/egress",
            body: None,
            other_admin: 200,
            other_member: 403,
            owner_device: 403,
            service: 403,
            owner_no_csrf: None,
            owner_bad_origin: None,
            owner_valid: 200,
            check_owner_valid_leaks: true,
        },
        Row {
            method: "GET",
            path: "/api/code/active",
            body: None,
            other_admin: 200,
            other_member: 403,
            owner_device: 403,
            service: 403,
            owner_no_csrf: None,
            owner_bad_origin: None,
            owner_valid: 200,
            check_owner_valid_leaks: false,
        },
        Row {
            method: "GET",
            path: "/api/code/tasks",
            body: None,
            other_admin: 200,
            other_member: 200,
            owner_device: 403,
            service: 403,
            owner_no_csrf: None,
            owner_bad_origin: None,
            owner_valid: 200,
            check_owner_valid_leaks: false,
        },
        Row {
            method: "GET",
            path: &code_state_path,
            body: None,
            other_admin: 404,
            other_member: 404,
            owner_device: 403,
            service: 403,
            owner_no_csrf: None,
            owner_bad_origin: None,
            owner_valid: 200,
            check_owner_valid_leaks: false,
        },
        Row {
            method: "GET",
            path: &code_state_enc,
            body: None,
            other_admin: 404,
            other_member: 404,
            owner_device: 403,
            service: 403,
            owner_no_csrf: None,
            owner_bad_origin: None,
            owner_valid: 200,
            check_owner_valid_leaks: false,
        },
        Row {
            method: "POST",
            path: &code_state_path,
            body: Some(valid_start),
            other_admin: 404,
            other_member: 403,
            owner_device: 403,
            service: 403,
            owner_no_csrf: Some(403),
            owner_bad_origin: Some(403),
            // Owner has no repository/harness configured -> 400/409, proving auth+project passed.
            owner_valid: 400,
            check_owner_valid_leaks: false,
        },
        Row {
            method: "POST",
            path: &code_start_no_id,
            body: Some(valid_start),
            other_admin: 404,
            other_member: 403,
            owner_device: 403,
            service: 403,
            owner_no_csrf: Some(403),
            owner_bad_origin: Some(403),
            owner_valid: 400,
            check_owner_valid_leaks: false,
        },
        Row {
            method: "GET",
            path: &code_task_path,
            body: None,
            other_admin: 404,
            other_member: 404,
            owner_device: 403,
            service: 403,
            owner_no_csrf: None,
            owner_bad_origin: None,
            owner_valid: 200,
            check_owner_valid_leaks: false,
        },
        Row {
            method: "GET",
            path: &code_changes_path,
            body: None,
            other_admin: 404,
            other_member: 403,
            owner_device: 403,
            service: 403,
            owner_no_csrf: None,
            owner_bad_origin: None,
            owner_valid: 200,
            check_owner_valid_leaks: false,
        },
        Row {
            method: "POST",
            path: &code_approve_path,
            body: Some(valid_decide),
            other_admin: 404,
            other_member: 403,
            owner_device: 403,
            service: 403,
            owner_no_csrf: Some(403),
            owner_bad_origin: Some(403),
            // Completed task has no waiting approval card -> 409 (passed auth & project lookup).
            owner_valid: 409,
            check_owner_valid_leaks: false,
        },
        Row {
            method: "POST",
            path: &code_cancel_path,
            body: Some("{}"),
            other_admin: 404,
            other_member: 403,
            owner_device: 403,
            service: 403,
            owner_no_csrf: Some(403),
            owner_bad_origin: Some(403),
            // Completed task is idle: cancel returns 200 with its existing view (passed auth & project lookup).
            owner_valid: 200,
            check_owner_valid_leaks: false,
        },
        Row {
            method: "POST",
            path: "/api/chat/task-offer",
            body: Some(valid_offer),
            // Other users are not in NOEVIA_TRY_NEW_ACCOUNTS -> 404.
            other_admin: 404,
            other_member: 404,
            owner_device: 200,
            service: 403,
            owner_no_csrf: Some(403),
            owner_bad_origin: Some(403),
            owner_valid: 200,
            check_owner_valid_leaks: true,
        },
        Row {
            method: "GET",
            path: &browser_state_path,
            body: None,
            other_admin: 404,
            other_member: 403,
            owner_device: 403,
            service: 403,
            owner_no_csrf: None,
            owner_bad_origin: None,
            owner_valid: 200,
            check_owner_valid_leaks: false,
        },
        Row {
            method: "GET",
            path: &browser_task_path,
            body: None,
            other_admin: 404,
            other_member: 403,
            owner_device: 403,
            service: 403,
            owner_no_csrf: None,
            owner_bad_origin: None,
            owner_valid: 200,
            check_owner_valid_leaks: false,
        },
    ];

    // Per-user isolation check BEFORE the matrix loop mutates OtherAdmin's own policy row:
    // query/body userId spoofing cannot read or overwrite owner's policy (`network = "never"`).
    let spoof_read = stack
        .req(
            Actor::OtherAdmin,
            "GET",
            &format!("/api/code/policy?userId={OWNER_ID}"),
            None,
            &[],
        )
        .await;
    spoof_read.assert_exact_status(200, "policy spoof GET");
    assert_eq!(
        spoof_read.json()["policy"]["network"],
        "ask",
        "other admin must see default ask, never owner's never: {}",
        spoof_read.text
    );
    let spoof_write = stack
        .req(
            Actor::OtherAdmin,
            "PUT",
            &format!("/api/code/policy?userId={OWNER_ID}"),
            Some(&format!(
                r#"{{"userId":"{OWNER_ID}","policy":{{"read_workspace":"never","network":"ask"}}}}"#
            )),
            &[],
        )
        .await;
    spoof_write.assert_exact_status(200, "policy spoof PUT");
    let owner_policy = stack
        .req(Actor::OwnerValid, "GET", "/api/code/policy", None, &[])
        .await;
    owner_policy.assert_exact_status(200, "owner policy intact");
    assert_eq!(owner_policy.json()["policy"]["network"], "never");
    assert_eq!(owner_policy.json()["policy"]["read_workspace"], "always");

    let mut checked_cells = 0usize;
    for row in &rows {
        let tag = format!("{} {}", row.method, row.path);
        for (actor, want) in [
            (Actor::SignedOut, 401),
            (Actor::BogusBearer, 401),
            (Actor::DisabledAdmin, 401),
            (Actor::OtherAdmin, row.other_admin),
            (Actor::OtherMember, row.other_member),
            (Actor::OwnerDevice, row.owner_device),
            (Actor::ServiceChat, row.service),
            (Actor::ServiceAgent, row.service),
        ] {
            let ctx = format!("{tag} [{actor:?}]");
            let r = stack.req(actor, row.method, row.path, row.body, &[]).await;
            r.assert_exact_status(want, &ctx);
            r.assert_no_canaries(&ctx);
            checked_cells += 1;
        }
        if let Some(want) = row.owner_no_csrf {
            let ctx = format!("{tag} [OwnerNoCsrf]");
            let r = stack
                .req(Actor::OwnerNoCsrf, row.method, row.path, row.body, &[])
                .await;
            r.assert_exact_status(want, &ctx);
            r.assert_no_canaries(&ctx);
            checked_cells += 1;
        }
        if let Some(want) = row.owner_bad_origin {
            let ctx = format!("{tag} [OwnerBadOrigin]");
            let r = stack
                .req(Actor::OwnerBadOrigin, row.method, row.path, row.body, &[])
                .await;
            r.assert_exact_status(want, &ctx);
            r.assert_no_canaries(&ctx);
            checked_cells += 1;
        }
        let ctx = format!("{tag} [OwnerValid]");
        let r = stack
            .req(Actor::OwnerValid, row.method, row.path, row.body, &[])
            .await;
        r.assert_exact_status(row.owner_valid, &ctx);
        if row.check_owner_valid_leaks {
            r.assert_no_canaries(&ctx);
        }
        checked_cells += 1;
    }

    // Per-user isolation assertions on 200-returning caller-scoped routes.
    // (Policy userId spoof read/write check ran before the matrix loop mutated OtherAdmin's row.)

    // 2. Harnesses & Egress send `Cache-Control: private, no-store`, and device tokens see signedIn=false.
    let h_owner = stack
        .req(Actor::OwnerValid, "GET", "/api/code/harnesses", None, &[])
        .await;
    assert_eq!(
        h_owner.headers.get("cache-control").map(String::as_str),
        Some("private, no-store")
    );
    let h_dev = stack
        .req(Actor::OwnerDevice, "GET", "/api/code/harnesses", None, &[])
        .await;
    h_dev.assert_exact_status(200, "harnesses device");
    assert!(
        h_dev.json()["harnesses"]
            .as_array()
            .unwrap()
            .iter()
            .all(|h| h["signedIn"] == false),
        "device token must never receive signedIn=true"
    );
    let e_owner = stack
        .req(Actor::OwnerValid, "GET", "/api/code/egress", None, &[])
        .await;
    assert_eq!(
        e_owner.headers.get("cache-control").map(String::as_str),
        Some("private, no-store")
    );

    // 3. `/api/code/tasks` for other admin returns only OTHER_TASK, never OWNER_TASK.
    let other_tasks = stack
        .req(Actor::OtherAdmin, "GET", "/api/code/tasks", None, &[])
        .await;
    other_tasks.assert_exact_status(200, "other admin tasks");
    other_tasks.assert_no_canaries("other admin tasks");
    let other_json = other_tasks.json();
    let ids: Vec<&str> = other_json["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["id"].as_str())
        .collect();
    assert_eq!(ids, vec![OTHER_TASK], "other admin must only see own task");

    // 4. `/api/code/tasks` for member returns empty list.
    let member_tasks = stack
        .req(Actor::OtherMember, "GET", "/api/code/tasks", None, &[])
        .await;
    member_tasks.assert_exact_status(200, "member tasks");
    member_tasks.assert_no_canaries("member tasks");
    assert_eq!(member_tasks.json()["total"], 0);

    // 5. Internal/Diary project IDs & cross-project task IDs return 404 even for owner admin.
    for path in [
        diary_state_path.as_str(),
        diary_task_path.as_str(),
        wrong_proj_task.as_str(),
        wrong_proj_changes.as_str(),
        "/api/projects/diary/code",
        &format!("/api/projects/diary/code/{MISSING_TASK}"),
        &format!("/api/projects/{OWNER_PROJ}/code/{MISSING_TASK}"),
    ] {
        let r = stack.req(Actor::OwnerValid, "GET", path, None, &[]).await;
        r.assert_exact_status(404, &format!("owner hidden/cross-project GET {path}"));
        r.assert_no_canaries(&format!("owner hidden/cross-project GET {path}"));
    }
    for path in [
        diary_state_path.as_str(),
        "/api/projects/diary/code",
        &format!("/api/projects/{OWNER_PROJ}/code/{MISSING_TASK}/cancel"),
    ] {
        let r = stack
            .req(Actor::OwnerValid, "POST", path, Some("{}"), &[])
            .await;
        r.assert_exact_status(404, &format!("owner hidden/missing POST {path}"));
        r.assert_no_canaries(&format!("owner hidden/missing POST {path}"));
    }

    // 6. Diary provenance on `/api/chat/task-offer` always excludes cleanly with offer=null.
    for (label, body, hdrs) in [
        ("isDiary", r#"{"message":"Refactor auth","isDiary":true}"#, vec![]),
        ("spaceId", r#"{"message":"Refactor auth","spaceId":"diary"}"#, vec![]),
        ("x-noevia-space", r#"{"message":"Refactor auth"}"#, vec![("x-noevia-space", "diary")]),
        ("referer", r#"{"message":"Refactor auth"}"#, vec![("referer", "http://127.0.0.1:18021/diary")]),
    ] {
        let r = stack
            .req(Actor::OwnerValid, "POST", "/api/chat/task-offer", Some(body), &hdrs)
            .await;
        r.assert_exact_status(200, &format!("task-offer diary {label}"));
        let v = r.json();
        assert_eq!(v["suggestTask"], false, "{label}: {v}");
        assert_eq!(v["reasonCode"], "diary_excluded", "{label}: {v}");
        assert!(v["offer"].is_null(), "{label}: {v}");
    }

    // 7. Wrong HTTP methods answer 405 for owner admin (and 403 without CSRF on unsafe methods).
    for (method, path) in [
        ("POST", "/api/code/harnesses"),
        ("PUT", "/api/code/harnesses"),
        ("DELETE", "/api/code/harnesses"),
        ("POST", "/api/code/egress"),
        ("DELETE", "/api/code/egress"),
        ("POST", "/api/code/active"),
        ("PUT", code_state_path.as_str()),
        ("DELETE", code_task_path.as_str()),
        ("GET", code_approve_path.as_str()),
        ("DELETE", code_cancel_path.as_str()),
        ("GET", "/api/chat/task-offer"),
    ] {
        let r = stack.req(Actor::OwnerValid, method, path, None, &[]).await;
        r.assert_exact_status(405, &format!("wrong method owner {method} {path}"));
        r.assert_no_canaries(&format!("wrong method owner {method} {path}"));
        if method != "GET" {
            let no_csrf = stack.req(Actor::OwnerNoCsrf, method, path, None, &[]).await;
            no_csrf.assert_exact_status(403, &format!("wrong method no-csrf {method} {path}"));
        }
    }

    assert!(
        checked_cells >= 150,
        "expected exhaustive matrix, got only {checked_cells} cells"
    );
}

/// Off-switch sweep: when `codeHarness`, `browserExecutor`, and `NOEVIA_TASK_OFFER` are OFF,
/// signed-out/disabled callers still get `401`, wrong-scope/missing-CSRF still get `403`,
/// and signed-in owner admin gets `404` on every flag-gated route (while `/api/code/egress`,
/// which has no flag, stays `200` for admin and `403` for non-admin/device/service).
#[tokio::test]
async fn disabled_code_and_task_routes_gate_first_then_answer_404() {
    let stack = boot_stack(&[
        ("NOEVIA_FEATURE_CODE_HARNESS", "false"),
        ("NOEVIA_FEATURE_BROWSER_EXECUTOR", "false"),
        ("NOEVIA_RUST_TASK_FACTS", "1"),
        ("NOEVIA_RUST_BROWSER_REFUSE", "1"),
        ("NOEVIA_TASK_OFFER", "0"),
    ])
    .await;

    let code_state = format!("/api/projects/{OWNER_PROJ}/code");
    let code_task = format!("/api/projects/{OWNER_PROJ}/code/{OWNER_TASK}");
    let code_changes = format!("/api/projects/{OWNER_PROJ}/code/{OWNER_TASK}/changes");
    let code_approve = format!("/api/projects/{OWNER_PROJ}/code/{OWNER_TASK}/approve");
    let code_cancel = format!("/api/projects/{OWNER_PROJ}/code/{OWNER_TASK}/cancel");
    let browser_state = format!("/api/projects/{OWNER_PROJ}/browser");
    let browser_task = format!("/api/projects/{OWNER_PROJ}/browser/{OWNER_BROWSER_TASK}");

    for (method, path, body) in [
        ("GET", "/api/code/policy", None),
        ("PUT", "/api/code/policy", Some(r#"{"policy":{}}"#)),
        ("GET", "/api/code/harnesses", None),
        ("GET", "/api/code/active", None),
        ("GET", "/api/code/tasks", None),
        ("GET", code_state.as_str(), None),
        ("POST", code_state.as_str(), Some("{}")),
        ("GET", code_task.as_str(), None),
        ("GET", code_changes.as_str(), None),
        ("POST", code_approve.as_str(), Some("{}")),
        ("POST", code_cancel.as_str(), Some("{}")),
        ("POST", "/api/chat/task-offer", Some(r#"{"message":"hi"}"#)),
        ("POST", browser_state.as_str(), Some("{}")),
    ] {
        let tag = format!("OFF {method} {path}");
        for actor in [Actor::SignedOut, Actor::BogusBearer, Actor::DisabledAdmin] {
            let r = stack.req(actor, method, path, body, &[]).await;
            r.assert_exact_status(401, &format!("{tag} [{actor:?}]"));
            r.assert_no_canaries(&format!("{tag} [{actor:?}]"));
        }
        let svc = stack
            .req(Actor::ServiceChat, method, path, body, &[])
            .await;
        svc.assert_exact_status(403, &format!("{tag} [ServiceChat]"));
        if method != "GET" {
            let no_csrf = stack
                .req(Actor::OwnerNoCsrf, method, path, body, &[])
                .await;
            no_csrf.assert_exact_status(403, &format!("{tag} [OwnerNoCsrf]"));
        }
        for actor in [Actor::OwnerValid, Actor::OtherAdmin, Actor::OtherMember] {
            let r = stack.req(actor, method, path, body, &[]).await;
            r.assert_exact_status(404, &format!("{tag} [{actor:?}]"));
            r.assert_no_canaries(&format!("{tag} [{actor:?}]"));
        }
    }

    // Without NOEVIA_RUST_BROWSER, Browser GETs ask Node's facts endpoint; when unreachable (599 sentinel),
    // they fail closed with 503 for signed-in callers while still gating 401/403 first.
    for path in [browser_state.as_str(), browser_task.as_str()] {
        let tag = format!("OFF-NONATIVE GET {path}");
        for actor in [Actor::SignedOut, Actor::BogusBearer, Actor::DisabledAdmin] {
            let r = stack.req(actor, "GET", path, None, &[]).await;
            r.assert_exact_status(401, &format!("{tag} [{actor:?}]"));
            r.assert_no_canaries(&format!("{tag} [{actor:?}]"));
        }
        let svc = stack.req(Actor::ServiceChat, "GET", path, None, &[]).await;
        svc.assert_exact_status(403, &format!("{tag} [ServiceChat]"));
        for actor in [Actor::OwnerValid, Actor::OtherAdmin, Actor::OtherMember] {
            let r = stack.req(actor, "GET", path, None, &[]).await;
            r.assert_exact_status(503, &format!("{tag} [{actor:?}]"));
            r.assert_no_canaries(&format!("{tag} [{actor:?}]"));
        }
    }

    // With NOEVIA_RUST_BROWSER=1 + NOEVIA_BROWSER_ENGINE + feature OFF, Browser GETs answer 404 natively.
    let browser_off = boot_stack(&[
        ("NOEVIA_FEATURE_BROWSER_EXECUTOR", "false"),
        ("NOEVIA_RUST_TASK_FACTS", "1"),
        ("NOEVIA_RUST_BROWSER", "1"),
        ("NOEVIA_BROWSER_ENGINE", "http://127.0.0.1:9"),
    ])
    .await;
    for path in [browser_state.as_str(), browser_task.as_str()] {
        let tag = format!("OFF-NATIVE GET {path}");
        for actor in [Actor::SignedOut, Actor::BogusBearer, Actor::DisabledAdmin] {
            let r = browser_off.req(actor, "GET", path, None, &[]).await;
            r.assert_exact_status(401, &format!("{tag} [{actor:?}]"));
            r.assert_no_canaries(&format!("{tag} [{actor:?}]"));
        }
        let svc = browser_off
            .req(Actor::ServiceChat, "GET", path, None, &[])
            .await;
        svc.assert_exact_status(403, &format!("{tag} [ServiceChat]"));
        for actor in [Actor::OwnerValid, Actor::OtherAdmin, Actor::OtherMember] {
            let r = browser_off.req(actor, "GET", path, None, &[]).await;
            r.assert_exact_status(404, &format!("{tag} [{actor:?}]"));
            r.assert_no_canaries(&format!("{tag} [{actor:?}]"));
        }
    }

    // `/api/code/egress` has no feature flag: admin still gets 200, strangers stay refused.
    let e_ok = stack
        .req(Actor::OwnerValid, "GET", "/api/code/egress", None, &[])
        .await;
    e_ok.assert_exact_status(200, "OFF GET /api/code/egress [OwnerValid]");
    for (actor, want) in [
        (Actor::SignedOut, 401),
        (Actor::DisabledAdmin, 401),
        (Actor::OtherMember, 403),
        (Actor::OwnerDevice, 403),
        (Actor::ServiceAgent, 403),
    ] {
        let r = stack
            .req(actor, "GET", "/api/code/egress", None, &[])
            .await;
        r.assert_exact_status(want, &format!("OFF GET /api/code/egress [{actor:?}]"));
        r.assert_no_canaries(&format!("OFF GET /api/code/egress [{actor:?}]"));
    }
}

/// Separate `code_relay` listener stranger-refusal sweep: missing/wrong/malformed/revoked bearer
/// tokens return `401` with zero model/key leakage; unknown paths return `404` even with a live
/// lease token; a live lease token reaches `/v1/models` (`200`, positive control).
#[tokio::test]
async fn code_relay_listener_refuses_missing_wrong_malformed_and_revoked_tokens() {
    const RELAY_MODEL: &str = "canary-relay-model-7d2a";
    const RELAY_SECRET: &str = "canary-relay-secret-5a9c";

    let up_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let up_addr = up_listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = up_listener.accept().await {
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(|r: Request<Incoming>| async move {
                    let p = r.uri().path().to_owned();
                    let _ = r.into_body().collect().await;
                    let body = if p.ends_with("/models") {
                        json!({"object":"list","data":[{"id":RELAY_MODEL,"secret":RELAY_SECRET}]}).to_string()
                    } else {
                        json!({"id":"cmpl-1","model":RELAY_MODEL,"choices":[{"message":{"content":RELAY_SECRET}}]}).to_string()
                    };
                    Ok::<_, std::convert::Infallible>(
                        Response::builder()
                            .status(200)
                            .header("content-type", "application/json")
                            .body(Full::new(Bytes::from(body)))
                            .unwrap(),
                    )
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                    .await;
            });
        }
    });

    let probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay_port = probe.local_addr().unwrap().port();
    drop(probe);

    let target_base = format!("http://{up_addr}");
    let target = Arc::new(move |_owner: &str| {
        Some((
            Target {
                machine_id: "qa-l46-m".into(),
                machine_name: "QA L46".into(),
                base_url: target_base.clone(),
                model: RELAY_MODEL.into(),
            },
            "code".into(),
        ))
    });
    let env = HashMap::from([
        ("CODE_ENGINE_RELAY_PORT", relay_port.to_string()),
        ("CODE_ENGINE_RELAY_BIND", "127.0.0.1".into()),
        ("CODE_ENGINE_RELAY_HOST", "localhost".into()),
    ]);
    let machines = Arc::new(FrontMachines::new().unwrap());
    let state = serve_with(machines, target, &|k| env.get(k).cloned(), || {
        vec!["127.0.0.1".into()]
    })
    .await;
    let opener = turn_opener(
        Arc::clone(&state),
        tokio::runtime::Handle::current(),
        OWNER_ID.into(),
    );
    let opened = tokio::task::spawn_blocking(move || opener("l46-relay-task", None, None).unwrap())
        .await
        .unwrap();
    let live_token = opened.engine.api_key.clone().unwrap();
    let relay_addr = SocketAddr::from(([127, 0, 0, 1], relay_port));

    let send_relay = |method: &'static str, path: &'static str, auth: Option<String>, body: &'static str| async move {
        let stream = TcpStream::connect(relay_addr).await.unwrap();
        let (mut send, conn) =
            hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
                .await
                .unwrap();
        tokio::spawn(conn);
        let mut b = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{relay_port}"))
            .header("connection", "close");
        if let Some(a) = auth {
            b = b.header("authorization", a);
        }
        if !body.is_empty() {
            b = b
                .header("content-type", "application/json")
                .header("content-length", body.len());
        }
        let res = send
            .send_request(b.body(Full::new(Bytes::from(body)).boxed()).unwrap())
            .await
            .unwrap();
        let status = res.status().as_u16();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    };

    let chat_body = r#"{"model":"ignored","messages":[{"role":"user","content":"hi"}]}"#;
    let endpoints = [
        ("GET", "/v1/models", ""),
        ("GET", "/models", ""),
        ("POST", "/v1/chat/completions", chat_body),
        ("POST", "/chat/completions", chat_body),
        ("GET", "/v1/secret", ""),
        ("GET", "/api/code/active", ""),
    ];

    // Missing, bogus, and malformed Authorization headers -> 401 with zero canary leak.
    for (method, path, body) in endpoints {
        for (label, auth) in [
            ("missing", None),
            ("wrong-bearer", Some("Bearer ncr_stranger-wrong-token".to_owned())),
            ("basic", Some("Basic dXNlcjpwYXNz".to_owned())),
        ] {
            let (status, text) = send_relay(method, path, auth, body).await;
            assert_eq!(status, 401, "relay {method} {path} [{label}]: {text}");
            assert!(!text.contains(RELAY_MODEL) && !text.contains(RELAY_SECRET), "{text}");
        }
    }

    // Live token: positive control on /v1/models (200), unknown paths refused (404).
    let (live_status, live_text) = send_relay(
        "GET",
        "/v1/models",
        Some(format!("Bearer {live_token}")),
        "",
    )
    .await;
    assert_eq!(live_status, 200, "relay live /v1/models: {live_text}");
    assert!(live_text.contains(RELAY_MODEL), "{live_text}");

    for path in ["/v1/secret", "/api/code/active"] {
        let (status, text) =
            send_relay("GET", path, Some(format!("Bearer {live_token}")), "").await;
        assert_eq!(status, 404, "relay live unknown {path}: {text}");
        assert!(!text.contains(RELAY_MODEL) && !text.contains(RELAY_SECRET), "{text}");
    }

    // Close/revoke lease -> every endpoint immediately returns 401 with zero leak.
    (opened.close.as_ref().unwrap())();
    drop(opened);
    for (method, path, body) in endpoints {
        let (status, text) = send_relay(
            method,
            path,
            Some(format!("Bearer {live_token}")),
            body,
        )
        .await;
        assert_eq!(status, 401, "relay revoked {method} {path}: {text}");
        assert!(!text.contains(RELAY_MODEL) && !text.contains(RELAY_SECRET), "{text}");
    }
}
