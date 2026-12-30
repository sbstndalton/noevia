//! `POST /api/chat/task-offer` through the real HTTP front (Part 8).
//! Synthetic accounts and prompts only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use noevia_server::{
    config::Config,
    serve::{serve, Limits},
    App,
};
use serde_json::{json, Value};
use server_store::rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, net::SocketAddr, path::Path, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
};

const USER_TRY_NEW: &str = "11111111-1111-4111-8111-111111111111";
const USER_OTHER: &str = "22222222-2222-4222-8222-222222222222";
const COOKIE_TRY_NEW: &str = "cowork_session=qa-offer-a; cowork_csrf=csrf";
const COOKIE_OTHER: &str = "cowork_session=qa-offer-b; cowork_csrf=csrf";
const DAY: i64 = 86_400_000;
const PATH: &str = "/api/chat/task-offer";

fn hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

struct Reply {
    status: u16,
    body: String,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

async fn send(
    addr: SocketAddr,
    method: &str,
    target: &str,
    headers: &[String],
    body: &str,
) -> Reply {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let mut head = format!("{method} {target} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    for h in headers {
        head.push_str(h);
        head.push_str("\r\n");
    }
    head.push_str(&format!(
        "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    ));
    s.write_all(head.as_bytes()).await.unwrap();
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), s.read_to_end(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let (h, b) = text.split_once("\r\n\r\n").unwrap();
    Reply {
        status: h.split_whitespace().nth(1).unwrap().parse().unwrap(),
        body: b.to_string(),
    }
}

fn authed_headers(addr: SocketAddr, cookie: &str) -> Vec<String> {
    vec![
        format!("Cookie: {cookie}"),
        "X-CSRF-Token: csrf".into(),
        format!("Origin: http://{addr}"),
    ]
}

fn seed(dir: &Path) {
    let db = Connection::open(dir.join("cowork.db")).unwrap();
    db.execute_batch(include_str!(
        "../../../crates/server-store/tests/fixtures/node-schema.sql"
    ))
    .unwrap();
    let now = noevia_server::identity::now_ms();
    for (user, token) in [(USER_TRY_NEW, "qa-offer-a"), (USER_OTHER, "qa-offer-b")] {
        db.execute(
            "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) VALUES(?1,?1,?1,'Synthetic QA','member','x',?1,1,1)",
            [user],
        )
        .unwrap();
        db.execute(
            "INSERT INTO sessions VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1')",
            (hex(token), user, hex("csrf"), now, now + DAY),
        )
        .unwrap();
    }

    // Seed a chat store entry inside a Diary project to verify chatId provenance lookup.
    let user_dir = dir.join("users").join(USER_TRY_NEW);
    std::fs::create_dir_all(&user_dir).unwrap();
    let projects = json!([
        {
            "id": "cowork-diary-extras",
            "name": "Diary extras",
            "chats": [{"id": "chat-in-diary-project", "title": "Entry"}]
        },
        {
            "id": "proj-normal",
            "name": "Engine",
            "chats": [{"id": "chat-in-normal-project", "title": "Work"}]
        }
    ]);
    std::fs::write(user_dir.join("projects.json"), projects.to_string()).unwrap();
    let free = json!([
        {"id": "free-diary-chat", "spaceId": "journal-personal", "title": "Note"}
    ]);
    std::fs::write(user_dir.join("free-chats.json"), free.to_string()).unwrap();
}

async fn start(dir: &Path, switch_on: bool, try_new_accounts: &str) -> (SocketAddr, oneshot::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mut env: HashMap<&str, String> = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".into()),
        ("UI_DATA_DIR", dir.display().to_string()),
        ("TRUST_PROXY", "true".into()),
        ("PUBLIC_ORIGIN", format!("http://{addr}")),
        ("MODEL_MANAGER_BASE_URL", "http://127.0.0.1:9".into()),
        ("NOEVIA_TRY_NEW_ACCOUNTS", try_new_accounts.to_owned()),
    ]);
    if switch_on {
        env.insert("NOEVIA_TASK_OFFER", "1".into());
    }
    let app = App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    let (stop, rx) = oneshot::channel();
    tokio::spawn(serve(listener, app, Limits::default(), async {
        let _ = rx.await;
    }));
    (addr, stop)
}

#[tokio::test]
async fn off_switch_and_non_try_new_user_return_404() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());

    // Switch OFF even for a try_new account -> 404.
    let (addr, stop) = start(tmp.path(), false, USER_TRY_NEW).await;
    let body = json!({"message": "Refactor a.rs and b.rs"}).to_string();
    let r = send(addr, "POST", PATH, &authed_headers(addr, COOKIE_TRY_NEW), &body).await;
    assert_eq!(r.status, 404, "{}", r.body);
    let _ = stop.send(());

    // Switch ON, user NOT in try_new -> 404.
    let (addr, stop) = start(tmp.path(), true, USER_TRY_NEW).await;
    let r = send(addr, "POST", PATH, &authed_headers(addr, COOKIE_OTHER), &body).await;
    assert_eq!(r.status, 404, "{}", r.body);
    let _ = stop.send(());
}

#[tokio::test]
async fn auth_csrf_and_method_gates_hold() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    let (addr, stop) = start(tmp.path(), true, USER_TRY_NEW).await;
    let body = json!({"message": "Hello"}).to_string();

    // Signed out -> 401.
    let r = send(addr, "POST", PATH, &[], &body).await;
    assert_eq!(r.status, 401, "{}", r.body);

    // Missing CSRF -> 403.
    let no_csrf = vec![
        format!("Cookie: {COOKIE_TRY_NEW}"),
        format!("Origin: http://{addr}"),
    ];
    let r = send(addr, "POST", PATH, &no_csrf, &body).await;
    assert_eq!(r.status, 403, "{}", r.body);

    // GET when enabled for try_new user -> 405.
    let r = send(addr, "GET", PATH, &authed_headers(addr, COOKIE_TRY_NEW), "").await;
    assert_eq!(r.status, 405, "{}", r.body);

    let _ = stop.send(());
}

#[tokio::test]
async fn diary_provenance_excluded_across_all_surfaces() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    let (addr, stop) = start(tmp.path(), true, USER_TRY_NEW).await;
    let refactor = "Refactor auth.rs, session.rs, and routes.rs and then add integration tests";

    // isDiary: true
    let r = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_TRY_NEW),
        &json!({"message": refactor, "isDiary": true, "override": "plan"}).to_string(),
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["reasonCode"], "diary_excluded");
    assert_eq!(r.json()["suggestTask"], false);
    assert_eq!(r.json()["offer"], Value::Null);

    // spaceId starts with diary / journal
    for space in ["diary-main", "Diary", "journal-2026"] {
        let r = send(
            addr,
            "POST",
            PATH,
            &authed_headers(addr, COOKIE_TRY_NEW),
            &json!({"message": refactor, "spaceId": space}).to_string(),
        )
        .await;
        assert_eq!(r.status, 200);
        assert_eq!(r.json()["reasonCode"], "diary_excluded", "{space}");
    }

    // x-noevia-space header
    let mut hdrs = authed_headers(addr, COOKIE_TRY_NEW);
    hdrs.push("X-Noevia-Space: diary-private".into());
    let r = send(
        addr,
        "POST",
        PATH,
        &hdrs,
        &json!({"message": refactor}).to_string(),
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["reasonCode"], "diary_excluded");

    // Referer containing #/diary or /diary
    for referer in [format!("http://{addr}/#/diary"), format!("http://{addr}/diary/today")] {
        let mut hdrs = authed_headers(addr, COOKIE_TRY_NEW);
        hdrs.push(format!("Referer: {referer}"));
        let r = send(
            addr,
            "POST",
            PATH,
            &hdrs,
            &json!({"message": refactor}).to_string(),
        )
        .await;
        assert_eq!(r.status, 200);
        assert_eq!(r.json()["reasonCode"], "diary_excluded", "{referer}");
    }

    // chatId resolving to a Diary project or journal free chat in the user's store
    for chat_id in ["chat-in-diary-project", "free-diary-chat"] {
        let r = send(
            addr,
            "POST",
            PATH,
            &authed_headers(addr, COOKIE_TRY_NEW),
            &json!({"message": refactor, "chatId": chat_id}).to_string(),
        )
        .await;
        assert_eq!(r.status, 200);
        assert_eq!(r.json()["reasonCode"], "diary_excluded", "{chat_id}");
    }

    let _ = stop.send(());
}

#[tokio::test]
async fn offers_multi_step_work_skips_greeting_and_honors_overrides() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    let (addr, stop) = start(tmp.path(), true, USER_TRY_NEW).await;

    // Multi-file code refactor -> 200 with offer and Plan first, zero side effects.
    let refactor = "Refactor auth.rs and session.rs to share token checks and then add tests";
    let r = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_TRY_NEW),
        &json!({"message": refactor, "chatId": "chat-in-normal-project"}).to_string(),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let j = r.json();
    assert_eq!(j["suggestTask"], true);
    assert_eq!(j["shouldPlan"], true);
    assert_eq!(j["reasonCode"], "code_build_scope");
    assert_eq!(j["readOnlyPlanCeiling"], true);
    assert_eq!(j["offer"]["helpers"], "code");
    assert_eq!(j["offer"]["actions"], json!(["start", "plan_first", "just_talking"]));
    assert!(j["offer"]["title"].as_str().unwrap().len() <= 80);

    // Ensure no task store file was created by the offer call.
    let user_dir = tmp.path().join("users").join(USER_TRY_NEW);
    assert!(!user_dir.join("tasks.json").exists());

    // Research comparison -> 200 with research offer and Plan first.
    let r = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_TRY_NEW),
        &json!({"message": "Compare three embedding models for latency and recall across docs"}).to_string(),
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["suggestTask"], true);
    assert_eq!(r.json()["shouldPlan"], true);
    assert_eq!(r.json()["offer"]["helpers"], "research");

    // Short greeting -> no offer.
    let r = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_TRY_NEW),
        &json!({"message": "Hi there!"}).to_string(),
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["suggestTask"], false);
    assert_eq!(r.json()["shouldPlan"], false);
    assert_eq!(r.json()["offer"], Value::Null);

    // Thread overrides: dismissed, direct, plan.
    for (ov, suggest, plan, reason) in [
        ("dismissed", false, false, "thread_dismissed"),
        ("direct", false, false, "thread_override_direct"),
        ("plan", true, true, "thread_override_plan"),
    ] {
        let r = send(
            addr,
            "POST",
            PATH,
            &authed_headers(addr, COOKIE_TRY_NEW),
            &json!({"message": refactor, "override": ov}).to_string(),
        )
        .await;
        assert_eq!(r.status, 200, "{ov}");
        assert_eq!(r.json()["suggestTask"], suggest, "{ov}");
        assert_eq!(r.json()["shouldPlan"], plan, "{ov}");
        assert_eq!(r.json()["reasonCode"], reason, "{ov}");
    }

    let _ = stop.send(());
}

#[tokio::test]
async fn rate_limit_and_body_cap_are_enforced() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    let (addr, stop) = start(tmp.path(), true, USER_TRY_NEW).await;

    // Oversized body (> 32 KiB) -> 413.
    let huge = json!({"message": "a".repeat(33 * 1024)}).to_string();
    let r = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_TRY_NEW),
        &huge,
    )
    .await;
    assert_eq!(r.status, 413, "{}", r.body);

    // Invalid override -> 400.
    let r = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_TRY_NEW),
        &json!({"message": "hi", "override": "bogus"}).to_string(),
    )
    .await;
    assert_eq!(r.status, 400, "{}", r.body);

    // 30/min per-user rate limit: we already used 2 above; hit until 429.
    let ok_body = json!({"message": "Hi!"}).to_string();
    let mut saw_429 = false;
    for _ in 0..32 {
        let r = send(
            addr,
            "POST",
            PATH,
            &authed_headers(addr, COOKIE_TRY_NEW),
            &ok_body,
        )
        .await;
        if r.status == 429 {
            assert_eq!(r.json(), json!({"offer": null, "reason": "rate-limited"}));
            saw_429 = true;
            break;
        }
        assert_eq!(r.status, 200, "{}", r.body);
    }
    assert!(saw_429, "expected 429 after 30 requests/min");

    let _ = stop.send(());
}
