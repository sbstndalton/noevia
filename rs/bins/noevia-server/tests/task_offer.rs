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
use std::{
    collections::{BTreeMap, HashMap},
    net::SocketAddr,
    path::Path,
    time::Duration,
};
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

async fn send_bytes(
    addr: SocketAddr,
    method: &str,
    target: &str,
    headers: &[(&str, &[u8])],
    body: &[u8],
) -> Reply {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let mut head =
        format!("{method} {target} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n").into_bytes();
    for (name, val) in headers {
        head.extend_from_slice(name.as_bytes());
        head.extend_from_slice(b": ");
        head.extend_from_slice(val);
        head.extend_from_slice(b"\r\n");
    }
    head.extend_from_slice(
        format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        )
        .as_bytes(),
    );
    head.extend_from_slice(body);
    s.write_all(&head).await.unwrap();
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

async fn send(
    addr: SocketAddr,
    method: &str,
    target: &str,
    headers: &[String],
    body: &str,
) -> Reply {
    let mut raw: Vec<(String, Vec<u8>)> = Vec::with_capacity(headers.len());
    for h in headers {
        let (k, v) = h.split_once(": ").unwrap();
        raw.push((k.to_owned(), v.as_bytes().to_vec()));
    }
    let borrowed: Vec<(&str, &[u8])> = raw
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    send_bytes(addr, method, target, &borrowed, body.as_bytes()).await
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
        std::fs::create_dir_all(dir.join("users").join(user)).unwrap();
    }

    let user_dir = dir.join("users").join(USER_TRY_NEW);
    // Real server shape: {"projects": [...]}.
    let projects = json!({
        "projects": [
            {
                "id": "cowork-diary-extras",
                "name": "Extras",
                "chats": [{"id": "chat-in-diary-project", "title": "Entry"}]
            },
            {
                "id": "proj-normal",
                "name": "Engine",
                "chats": [{"id": "chat-in-normal-project", "title": "Work"}]
            }
        ]
    });
    std::fs::write(user_dir.join("projects.json"), projects.to_string()).unwrap();

    // 1. Transcript holds a Diary tool call, no sticky mark.
    let transcript = json!({
        "history": [
            {
                "role": "assistant",
                "toolCalls": [{"name": "diary_read", "args": {}}]
            }
        ]
    });
    std::fs::write(
        user_dir.join("history-chat-diary-transcript.json"),
        transcript.to_string(),
    )
    .unwrap();

    // 2. Archive holds a Diary tool call, clean history, no sticky mark.
    std::fs::write(
        user_dir.join("history-chat-diary-archive.json"),
        json!({"history": [{"role": "user", "content": "hi"}]}).to_string(),
    )
    .unwrap();
    let archive_line = json!({
        "role": "assistant",
        "tool_calls": [{"function": {"name": "noevia_diary_search"}}]
    })
    .to_string();
    std::fs::write(
        user_dir.join("history-chat-diary-archive.archive.jsonl"),
        format!("{archive_line}\n"),
    )
    .unwrap();

    // 3. Sticky mark present, clean history.
    let mark_dir = user_dir.join("diary-touched");
    std::fs::create_dir_all(&mark_dir).unwrap();
    std::fs::write(
        user_dir.join("history-chat-diary-marked.json"),
        json!({"history": [{"role": "user", "content": "hi"}]}).to_string(),
    )
    .unwrap();
    std::fs::write(mark_dir.join(hex("chat-diary-marked")), b"").unwrap();

    // 5. Broken transcript.
    std::fs::write(
        user_dir.join("history-chat-broken-transcript.json"),
        b"{not json",
    )
    .unwrap();
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                let rel = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                out.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

async fn start(
    dir: &Path,
    switch_on: bool,
    try_new_accounts: &str,
) -> (SocketAddr, oneshot::Sender<()>) {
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
async fn off_switch_gates_signed_out_401_and_signed_in_404() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    let (addr, stop) = start(tmp.path(), false, USER_TRY_NEW).await;
    let body = json!({"message": "Refactor a.rs and b.rs"}).to_string();

    // Switch OFF: signed out -> 401.
    let r = send(addr, "POST", PATH, &[], &body).await;
    assert_eq!(r.status, 401, "{}", r.body);

    // Switch OFF: signed in -> 404 for both GET and POST even for try_new user.
    let r = send(addr, "GET", PATH, &authed_headers(addr, COOKIE_TRY_NEW), "").await;
    assert_eq!(r.status, 404, "{}", r.body);
    let r = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_TRY_NEW),
        &body,
    )
    .await;
    assert_eq!(r.status, 404, "{}", r.body);
    let _ = stop.send(());

    // Switch ON, user NOT in try_new -> 404.
    let (addr, stop) = start(tmp.path(), true, USER_TRY_NEW).await;
    let r = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_OTHER),
        &body,
    )
    .await;
    assert_eq!(r.status, 404, "{}", r.body);
    let _ = stop.send(());
}

#[tokio::test]
async fn auth_csrf_and_method_gates_hold() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    let (addr, stop) = start(tmp.path(), true, USER_TRY_NEW).await;
    let body = json!({"message": "Hello"}).to_string();

    let r = send(addr, "POST", PATH, &[], &body).await;
    assert_eq!(r.status, 401, "{}", r.body);

    let no_csrf = vec![
        format!("Cookie: {COOKIE_TRY_NEW}"),
        format!("Origin: http://{addr}"),
    ];
    let r = send(addr, "POST", PATH, &no_csrf, &body).await;
    assert_eq!(r.status, 403, "{}", r.body);

    let r = send(addr, "GET", PATH, &authed_headers(addr, COOKIE_TRY_NEW), "").await;
    assert_eq!(r.status, 405, "{}", r.body);

    let _ = stop.send(());
}

#[tokio::test]
async fn diary_provenance_excluded_across_all_surfaces_including_history_and_corrupt_files() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    let (addr, stop) = start(tmp.path(), true, USER_TRY_NEW).await;
    let refactor = "Refactor auth.rs, session.rs, and routes.rs and then add integration tests";

    // Explicit flags, projectId, diaryJournal, spaceId (every case paired with override: "plan").
    for payload in [
        json!({"message": refactor, "isDiary": true, "override": "plan"}),
        json!({"message": refactor, "diaryTainted": true, "override": "plan"}),
        json!({"message": refactor, "diaryJournal": true, "override": "plan"}),
        json!({"message": refactor, "diaryJournal": "2026-12-30", "override": "plan"}),
        json!({"message": refactor, "projectId": "cowork-diary-extras", "override": "plan"}),
        json!({"message": refactor, "projectId": "cowork-diary-extras", "chatId": "unsaved-chat", "override": "plan"}),
        json!({"message": refactor, "spaceId": "diary-main", "override": "plan"}),
        json!({"message": refactor, "spaceId": "Diary", "override": "plan"}),
        json!({"message": refactor, "spaceId": "journal-2026", "override": "plan"}),
        json!({"message": refactor, "chatId": "chat-diary-transcript", "override": "plan"}),
        json!({"message": refactor, "chatId": "chat-diary-archive", "override": "plan"}),
        json!({"message": refactor, "chatId": "chat-diary-marked", "override": "plan"}),
        json!({"message": refactor, "chatId": "chat-in-diary-project", "override": "plan"}),
        json!({"message": refactor, "chatId": "chat-broken-transcript", "override": "plan"}),
    ] {
        let r = send(
            addr,
            "POST",
            PATH,
            &authed_headers(addr, COOKIE_TRY_NEW),
            &payload.to_string(),
        )
        .await;
        assert_eq!(r.status, 200, "{payload}: {}", r.body);
        assert_eq!(r.json()["reasonCode"], "diary_excluded", "{payload}");
        assert_eq!(r.json()["suggestTask"], false, "{payload}");
        assert_eq!(r.json()["offer"], Value::Null, "{payload}");
    }

    // Duplicate x-noevia-space header with Diary second.
    let origin = format!("http://{addr}");
    let dup_hdrs = [
        ("Cookie", COOKIE_TRY_NEW.as_bytes()),
        ("X-CSRF-Token", b"csrf"),
        ("Origin", origin.as_bytes()),
        ("X-Noevia-Space", b"normal"),
        ("X-Noevia-Space", b"diary-private"),
    ];
    let r = send_bytes(
        addr,
        "POST",
        PATH,
        &dup_hdrs,
        json!({"message": refactor, "override": "plan"})
            .to_string()
            .as_bytes(),
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["reasonCode"], "diary_excluded");

    // Full-width "ＤＩＡＲＹ" raw header bytes (non-ASCII -> fails closed as Diary).
    let fw_hdrs = [
        ("Cookie", COOKIE_TRY_NEW.as_bytes()),
        ("X-CSRF-Token", b"csrf"),
        ("Origin", origin.as_bytes()),
        ("X-Noevia-Space", "ＤＩＡＲＹ".as_bytes()),
    ];
    let r = send_bytes(
        addr,
        "POST",
        PATH,
        &fw_hdrs,
        json!({"message": refactor, "override": "plan"})
            .to_string()
            .as_bytes(),
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["reasonCode"], "diary_excluded");

    // Control: ordinary project chat that merely mentions "diary" is NOT excluded.
    let r = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_TRY_NEW),
        &json!({
            "message": "Refactor diary_helper.rs and diary_index.rs and then add tests",
            "chatId": "chat-in-normal-project",
            "projectId": "proj-normal"
        })
        .to_string(),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_eq!(r.json()["suggestTask"], true);
    assert_eq!(r.json()["shouldPlan"], true);
    assert_eq!(r.json()["reasonCode"], "code_build_scope");

    // Corrupt projects.json fails closed as Diary.
    let user_dir = tmp.path().join("users").join(USER_TRY_NEW);
    std::fs::write(user_dir.join("projects.json"), b"{corrupt").unwrap();
    let r = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_TRY_NEW),
        &json!({"message": refactor, "chatId": "chat-in-normal-project", "override": "plan"})
            .to_string(),
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["reasonCode"], "diary_excluded");

    // Corrupt free-chats.json fails closed as Diary (restore valid projects.json first).
    std::fs::write(
        user_dir.join("projects.json"),
        json!({"projects": [{"id": "proj-normal", "chats": [{"id": "chat-in-normal-project"}]}]})
            .to_string(),
    )
    .unwrap();
    std::fs::write(user_dir.join("free-chats.json"), b"{corrupt").unwrap();
    let r = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_TRY_NEW),
        &json!({"message": refactor, "chatId": "chat-in-normal-project", "override": "plan"})
            .to_string(),
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["reasonCode"], "diary_excluded");

    let _ = stop.send(());
}

#[tokio::test]
async fn offers_match_shared_evaluator_and_leave_data_dir_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    let users_dir = tmp.path().join("users");
    let before = snapshot_tree(&users_dir);
    let (addr, stop) = start(tmp.path(), true, USER_TRY_NEW).await;

    let refactor = "Refactor auth.rs and session.rs to share token checks and then add tests";
    let r = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_TRY_NEW),
        &json!({"message": refactor, "chatId": "chat-in-normal-project", "projectId": "proj-normal"}).to_string(),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let j = r.json();
    assert_eq!(j["suggestTask"], true);
    assert_eq!(j["shouldPlan"], true);
    assert_eq!(j["reasonCode"], "code_build_scope");
    assert_eq!(j["readOnlyPlanCeiling"], true);
    assert_eq!(j["offer"]["helpers"], "code");
    assert_eq!(
        j["offer"]["actions"],
        json!(["start", "plan_first", "just_talking"])
    );

    // Same text through shared autorouter functions produces the same answer.
    let features = autorouter::decider::extract_features(refactor);
    let mut rf = features.clone();
    rf.has_diary_mention = false;
    let cat = autorouter::task_offer::fallback_category(&autorouter::types::RouteRequest {
        features: rf,
        ..autorouter::types::RouteRequest::default()
    });
    let direct_sig =
        autorouter::task_offer::evaluate_task_offer(&autorouter::task_offer::TaskOfferInput {
            message: refactor,
            is_diary: false,
            category: cat,
            features: &features,
            override_mode: autorouter::task_offer::TaskOfferOverride::Auto,
        });
    assert_eq!(j["suggestTask"], direct_sig.suggest_task);
    assert_eq!(j["shouldPlan"], direct_sig.should_plan);
    assert_eq!(j["reasonCode"], direct_sig.reason_code.as_str());

    // Research comparison -> research offer, plan first.
    let r = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_TRY_NEW),
        &json!({"message": "Compare three embedding models for latency and recall across docs"})
            .to_string(),
    )
    .await;
    assert_eq!(r.status, 200);
    assert_eq!(r.json()["suggestTask"], true);
    assert_eq!(r.json()["shouldPlan"], true);
    assert_eq!(r.json()["offer"]["helpers"], "research");

    // Non-work messages do not offer tasks.
    for msg in [
        "Hi there!",
        "Tell me a joke",
        "Who was the first person on the moon?",
    ] {
        let r = send(
            addr,
            "POST",
            PATH,
            &authed_headers(addr, COOKIE_TRY_NEW),
            &json!({"message": msg}).to_string(),
        )
        .await;
        assert_eq!(r.status, 200, "{msg}");
        assert_eq!(r.json()["suggestTask"], false, "{msg}");
        assert_eq!(r.json()["offer"], Value::Null, "{msg}");
    }

    // Account users/ directory is completely unchanged after clean offers.
    let after = snapshot_tree(&users_dir);
    assert_eq!(after, before);

    let _ = stop.send(());
}

#[tokio::test]
async fn malformed_inputs_body_bounds_and_per_user_rate_limit() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    let both = format!("{USER_TRY_NEW},{USER_OTHER}");
    let (addr, stop) = start(tmp.path(), true, &both).await;
    let origin = format!("http://{addr}");

    // Bad JSON, bad UTF-8, lone surrogate, wrong types -> 400, server stays healthy.
    let bad_bodies: &[&[u8]] = &[
        b"{bad",
        b"{\"message\":\"a\xffb\"}",
        br#"{"message":"\ud800"}"#,
        br#"{"message":5}"#,
        br#"{"message":"hi","isDiary":"true"}"#,
        br#"{"message":"hi","spaceId":7}"#,
        br#"{"message":"hi","override":"bogus"}"#,
    ];
    let hdrs = [
        ("Cookie", COOKIE_TRY_NEW.as_bytes()),
        ("X-CSRF-Token", b"csrf"),
        ("Origin", origin.as_bytes()),
    ];
    for raw in bad_bodies {
        let r = send_bytes(addr, "POST", PATH, &hdrs, raw).await;
        assert_eq!(r.status, 400, "{:?}: {}", raw, r.body);
    }

    // Exact 32 KiB body accepted; 32 KiB + 1 -> 413.
    let prefix = br#"{"message":""#;
    let suffix = br#""}"#;
    let exact_len = 32 * 1024 - prefix.len() - suffix.len();
    let mut exact = Vec::with_capacity(32 * 1024);
    exact.extend_from_slice(prefix);
    exact.extend(std::iter::repeat_n(b'a', exact_len));
    exact.extend_from_slice(suffix);
    assert_eq!(exact.len(), 32 * 1024);
    let r = send_bytes(addr, "POST", PATH, &hdrs, &exact).await;
    assert_eq!(r.status, 200, "{}", r.body);

    let mut over = exact;
    over.insert(prefix.len(), b'a');
    assert_eq!(over.len(), 32 * 1024 + 1);
    let r = send_bytes(addr, "POST", PATH, &hdrs, &over).await;
    assert_eq!(r.status, 413, "{}", r.body);

    // Exhaust USER_TRY_NEW's 30/min limit -> 429; USER_OTHER is NOT limited.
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

    let other = send(
        addr,
        "POST",
        PATH,
        &authed_headers(addr, COOKIE_OTHER),
        &ok_body,
    )
    .await;
    assert_eq!(other.status, 200, "{}", other.body);

    let _ = stop.send(());
}

// ── L29: Restart survival & concurrent duplicate-approve idempotency probes ──

const USER_ADMIN: &str = "33333333-3333-4333-8333-333333333333";
const COOKIE_ADMIN: &str = "cowork_session=qa-offer-admin; cowork_csrf=csrf";

fn seed_admin_for_code_tasks(dir: &Path) {
    let db = Connection::open(dir.join("cowork.db")).unwrap();
    let now = noevia_server::identity::now_ms();
    db.execute(
        "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) VALUES(?1,'qa-admin','qa-admin','Synthetic Admin','admin','x',?1,1,1)",
        [USER_ADMIN],
    )
    .unwrap();
    db.execute(
        "INSERT INTO sessions VALUES(?1,?2,?3,?4,?4,?5,'ua','127.0.0.1')",
        (
            hex("qa-offer-admin"),
            USER_ADMIN,
            hex("csrf"),
            now,
            now + DAY,
        ),
    )
    .unwrap();
    let admin_dir = dir.join("users").join(USER_ADMIN);
    std::fs::create_dir_all(&admin_dir).unwrap();
    let projects = json!({
        "projects": [
            {
                "id": "proj-normal",
                "name": "Engine",
                "chats": []
            }
        ]
    });
    std::fs::write(admin_dir.join("projects.json"), projects.to_string()).unwrap();
}

fn code_store(user_dir: &Path) -> server_projects::task_store::Store {
    server_projects::task_store::Store::new(
        user_dir,
        server_projects::task_store::Options {
            kinds: Some(vec!["code".into()]),
            durable: false,
            retain_ms: 30.0 * 86_400_000.0,
            max_jobs: 500,
        },
    )
}

fn append_job_event(user_dir: &Path, task_id: &str, kind: &str, data: Value) {
    let store = code_store(user_dir);
    let jv = js_json::wtf16::parse(&data.to_string()).unwrap();
    store.append(task_id, kind, jv).unwrap();
}

fn create_code_job(user_dir: &Path, project_id: &str) -> String {
    let caps = vec!["read_repository".to_owned(), "edit_file".to_owned()];
    code_store(user_dir)
        .create(server_projects::task_store::NewJob {
            kind: "code",
            project_id: Some(project_id),
            parent_id: None,
            capabilities: &caps,
        })
        .unwrap()
}

fn journal_event_kinds(user_dir: &Path, task_id: &str) -> Vec<String> {
    let raw = std::fs::read_to_string(user_dir.join("jobs").join(format!("{task_id}.jsonl")))
        .unwrap();
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            v["type"].as_str().unwrap().to_owned()
        })
        .collect()
}

fn review_request_payload(approval_id: &str) -> Value {
    json!({
        "action": "review_change",
        "title": "Accept finished change",
        "arguments": {
            "branch": "code/qa-l29",
            "baseSha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "headSha": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "files": ["src/qa.rs"]
        },
        "parked": {
            "id": approval_id,
            "kind": "review",
            "failed": null,
            "cause": null,
            "reviewed": true,
            "verdict": "approve",
            "headSha": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "result": {"summary": "qa synthetic patch"}
        }
    })
}

async fn start_with_code(dir: &Path) -> (SocketAddr, oneshot::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let env: HashMap<&str, String> = HashMap::from([
        ("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".into()),
        ("UI_DATA_DIR", dir.display().to_string()),
        ("TRUST_PROXY", "true".into()),
        ("PUBLIC_ORIGIN", format!("http://{addr}")),
        ("MODEL_MANAGER_BASE_URL", "http://127.0.0.1:9".into()),
        ("NOEVIA_TRY_NEW_ACCOUNTS", USER_TRY_NEW.to_owned()),
        ("NOEVIA_TASK_OFFER", "1".into()),
        ("NOEVIA_FEATURE_CODE_HARNESS", "true".into()),
        ("PATH", std::env::var("PATH").unwrap_or_default()),
    ]);
    let app = App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    noevia_server::before_serving(&app).await;
    let (stop, rx) = oneshot::channel();
    tokio::spawn(serve(listener, app, Limits::default(), async {
        let _ = rx.await;
    }));
    (addr, stop)
}

#[tokio::test]
async fn task_offer_is_stateless_across_restart_and_concurrent_repeats() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    let users_dir = tmp.path().join("users");
    let before = snapshot_tree(&users_dir);

    let payload = json!({
        "message": "Refactor auth.rs and session.rs to share token checks and then add tests",
        "chatId": "chat-in-normal-project",
        "projectId": "proj-normal"
    })
    .to_string();

    // Server instance 1: concurrent duplicate offer requests return identical JSON with no writes.
    let (addr1, stop1) = start(tmp.path(), true, USER_TRY_NEW).await;
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(8));
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let b = std::sync::Arc::clone(&barrier);
        let p = payload.clone();
        tasks.push(tokio::spawn(async move {
            b.wait().await;
            send(
                addr1,
                "POST",
                PATH,
                &authed_headers(addr1, COOKIE_TRY_NEW),
                &p,
            )
            .await
        }));
    }
    let mut replies = Vec::new();
    for t in tasks {
        replies.push(t.await.unwrap());
    }
    let first = replies[0].json();
    assert_eq!(replies[0].status, 200, "{}", replies[0].body);
    assert_eq!(first["suggestTask"], true);
    for r in &replies[1..] {
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.json(), first);
    }

    // Offers-only invariant: there is no /approve mutation route under /api/chat/task-offer
    // (exact-path dispatch only; falls through to unreachable legacy upstream -> 502).
    assert!(
        noevia_server::routes::dispatch("POST", "/api/chat/task-offer/approve").is_none(),
        "/api/chat/task-offer/approve must not be routed natively"
    );
    let no_approve = send(
        addr1,
        "POST",
        "/api/chat/task-offer/approve",
        &authed_headers(addr1, COOKIE_TRY_NEW),
        "{}",
    )
    .await;
    assert_eq!(no_approve.status, 502, "{}", no_approve.body);
    let _ = stop1.send(());

    // Server instance 2 (full restart over the same UI_DATA_DIR): identical offer and sticky Diary mark survives.
    let (addr2, stop2) = start(tmp.path(), true, USER_TRY_NEW).await;
    let after_restart = send(
        addr2,
        "POST",
        PATH,
        &authed_headers(addr2, COOKIE_TRY_NEW),
        &payload,
    )
    .await;
    assert_eq!(after_restart.status, 200, "{}", after_restart.body);
    assert_eq!(after_restart.json(), first);

    let diary_after_restart = send(
        addr2,
        "POST",
        PATH,
        &authed_headers(addr2, COOKIE_TRY_NEW),
        &json!({
            "message": "Refactor auth.rs and session.rs and then add tests",
            "chatId": "chat-diary-marked",
            "override": "plan"
        })
        .to_string(),
    )
    .await;
    assert_eq!(diary_after_restart.status, 200);
    assert_eq!(diary_after_restart.json()["reasonCode"], "diary_excluded");
    assert_eq!(diary_after_restart.json()["offer"], Value::Null);
    let _ = stop2.send(());

    assert_eq!(snapshot_tree(&users_dir), before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn code_task_review_survives_restart_and_concurrent_approve_is_once() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    seed_admin_for_code_tasks(tmp.path());
    let admin_dir = tmp.path().join("users").join(USER_ADMIN);

    let approval_id = "1111aaaa-1111-4111-8111-111111111111";
    let half_approval_id = "2222bbbb-2222-4222-8222-222222222222";

    // 1. Pending review card waiting for human approval.
    let task_review = create_code_job(&admin_dir, "proj-normal");
    append_job_event(&admin_dir, &task_review, "job.started", json!({"request": "qa"}));
    append_job_event(
        &admin_dir,
        &task_review,
        "approval.requested",
        review_request_payload(approval_id),
    );

    // 2. Half-committed review card: approval.decided persisted before crash, job.completed missing.
    let task_half_commit = create_code_job(&admin_dir, "proj-normal");
    append_job_event(
        &admin_dir,
        &task_half_commit,
        "job.started",
        json!({"request": "qa half"}),
    );
    append_job_event(
        &admin_dir,
        &task_half_commit,
        "approval.requested",
        review_request_payload(half_approval_id),
    );
    append_job_event(
        &admin_dir,
        &task_half_commit,
        "approval.decided",
        json!({"decision": "approve", "action": "review_change"}),
    );

    // 3. Control task: non-parked running job left by a crashed process MUST become interrupted.
    let task_running_crash = create_code_job(&admin_dir, "proj-normal");
    append_job_event(
        &admin_dir,
        &task_running_crash,
        "job.started",
        json!({"request": "qa crashed"}),
    );

    // Server boot #1: read state before restart.
    let (addr1, stop1) = start_with_code(tmp.path()).await;
    let r = send(
        addr1,
        "GET",
        &format!("/api/projects/proj-normal/code/{task_review}"),
        &authed_headers(addr1, COOKIE_ADMIN),
        "",
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let view_before = r.json();
    assert_eq!(view_before["status"], "waiting_approval", "{view_before}");
    assert_eq!(view_before["holds"], false, "{view_before}");
    assert_eq!(view_before["approval"]["id"], approval_id, "{view_before}");
    assert_eq!(
        view_before["approval"].get("parked"),
        None,
        "internal parked note must not leak"
    );

    // Non-parked control task was recovered as interrupted by store.recover().
    let crashed = send(
        addr1,
        "GET",
        &format!("/api/projects/proj-normal/code/{task_running_crash}"),
        &authed_headers(addr1, COOKIE_ADMIN),
        "",
    )
    .await;
    assert_eq!(crashed.status, 200, "{}", crashed.body);
    assert_eq!(
        crashed.json()["status"],
        "interrupted",
        "non-parked running task must recover as interrupted: {}",
        crashed.body
    );

    // Half-committed task finished closing on restart recovery without duplicating approval.decided.
    let half = send(
        addr1,
        "GET",
        &format!("/api/projects/proj-normal/code/{task_half_commit}"),
        &authed_headers(addr1, COOKIE_ADMIN),
        "",
    )
    .await;
    assert_eq!(half.status, 200, "{}", half.body);
    assert_eq!(half.json()["status"], "completed", "{}", half.body);
    assert_eq!(
        half.json()["result"]["review"]["accepted"],
        true,
        "{}",
        half.body
    );
    let half_kinds = journal_event_kinds(&admin_dir, &task_half_commit);
    assert_eq!(
        half_kinds.iter().filter(|k| *k == "approval.decided").count(),
        1,
        "half-commit recovery must not duplicate approval.decided: {half_kinds:?}"
    );
    assert_eq!(
        half_kinds.iter().filter(|k| *k == "job.completed").count(),
        1,
        "half-commit recovery must write exactly one job.completed: {half_kinds:?}"
    );
    let _ = stop1.send(());

    // Server boot #2 (full restart over the same UI_DATA_DIR): pending card is intact.
    let (addr2, stop2) = start_with_code(tmp.path()).await;
    let r = send(
        addr2,
        "GET",
        &format!("/api/projects/proj-normal/code/{task_review}"),
        &authed_headers(addr2, COOKIE_ADMIN),
        "",
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let view_after = r.json();
    assert_eq!(view_after["status"], "waiting_approval", "{view_after}");
    assert_eq!(
        view_after["approval"], view_before["approval"],
        "approval card must survive full server restart unchanged"
    );

    // Fire 8 concurrent POST .../approve calls for the same approvalId behind a barrier.
    let approve_path = format!("/api/projects/proj-normal/code/{task_review}/approve");
    let approve_body = json!({"decision": "approve", "approvalId": approval_id}).to_string();
    let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(8));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let b = std::sync::Arc::clone(&barrier);
        let p = approve_path.clone();
        let body = approve_body.clone();
        handles.push(tokio::spawn(async move {
            b.wait().await;
            send(addr2, "POST", &p, &authed_headers(addr2, COOKIE_ADMIN), &body).await
        }));
    }
    let mut ok_count = 0usize;
    let mut conflict_count = 0usize;
    for h in handles {
        let reply = h.await.unwrap();
        match reply.status {
            200 => {
                assert_eq!(reply.json(), json!({"ok": true}), "{}", reply.body);
                ok_count += 1;
            }
            409 => {
                assert_eq!(reply.json()["code"], "answered", "{}", reply.body);
                conflict_count += 1;
            }
            other => panic!("unexpected approve status {other}: {}", reply.body),
        }
    }
    assert_eq!(ok_count, 1, "exactly one concurrent approve must succeed");
    assert_eq!(
        conflict_count, 7,
        "all 7 duplicate concurrent approves must return 409 answered"
    );

    let kinds = journal_event_kinds(&admin_dir, &task_review);
    assert_eq!(
        kinds.iter().filter(|k| *k == "approval.decided").count(),
        1,
        "concurrent approve must append exactly one approval.decided: {kinds:?}"
    );
    assert_eq!(
        kinds.iter().filter(|k| *k == "job.completed").count(),
        1,
        "concurrent approve must append exactly one job.completed: {kinds:?}"
    );
    let _ = stop2.send(());

    // Server boot #3 (full restart after approval): completed state persists and repeat approve is 409.
    let (addr3, stop3) = start_with_code(tmp.path()).await;
    let done = send(
        addr3,
        "GET",
        &format!("/api/projects/proj-normal/code/{task_review}"),
        &authed_headers(addr3, COOKIE_ADMIN),
        "",
    )
    .await;
    assert_eq!(done.status, 200, "{}", done.body);
    let done_json = done.json();
    assert_eq!(done_json["status"], "completed", "{done_json}");
    assert_eq!(done_json["approval"], Value::Null, "{done_json}");
    assert_eq!(done_json["result"]["review"]["accepted"], true, "{done_json}");

    let repeat = send(
        addr3,
        "POST",
        &approve_path,
        &authed_headers(addr3, COOKIE_ADMIN),
        &approve_body,
    )
    .await;
    assert_eq!(repeat.status, 409, "{}", repeat.body);
    assert_eq!(repeat.json()["code"], "answered", "{}", repeat.body);
    let _ = stop3.send(());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn code_task_asleep_survives_restart_without_interrupting_or_corrupting() {
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    seed_admin_for_code_tasks(tmp.path());
    let admin_dir = tmp.path().join("users").join(USER_ADMIN);

    let asleep_approval_id = "3333cccc-3333-4333-8333-333333333333";
    let task_asleep = create_code_job(&admin_dir, "proj-normal");
    append_job_event(
        &admin_dir,
        &task_asleep,
        "job.started",
        json!({"request": "qa asleep"}),
    );
    append_job_event(
        &admin_dir,
        &task_asleep,
        "approval.requested",
        json!({
            "action": "edit_file",
            "title": "Edit src/qa.rs",
            "asleep": true,
            "parked": {
                "id": asleep_approval_id,
                "kind": "asleep",
                "standing": [],
                "canStand": false,
                "soFar": {},
                "prompt": "edit qa.js",
                "domains": [],
                "harness": "synthetic",
                "model": null,
                "promptPreparation": "direct",
                "timeZone": null,
                "review": false,
                "guarded": false
            }
        }),
    );

    let kinds_before = journal_event_kinds(&admin_dir, &task_asleep);

    // Server boot #1 -> restart -> Server boot #2: asleep card remains intact and un-interrupted.
    let (addr1, stop1) = start_with_code(tmp.path()).await;
    let r1 = send(
        addr1,
        "GET",
        &format!("/api/projects/proj-normal/code/{task_asleep}"),
        &authed_headers(addr1, COOKIE_ADMIN),
        "",
    )
    .await;
    assert_eq!(r1.status, 200, "{}", r1.body);
    let v1 = r1.json();
    assert_eq!(v1["status"], "waiting_approval", "{v1}");
    assert_eq!(v1["holds"], false, "{v1}");
    assert_eq!(v1["approval"]["asleep"], true, "{v1}");
    assert_eq!(v1["approval"]["id"], asleep_approval_id, "{v1}");
    assert_eq!(v1["approval"].get("parked"), None);
    let _ = stop1.send(());

    let (addr2, stop2) = start_with_code(tmp.path()).await;
    let r2 = send(
        addr2,
        "GET",
        &format!("/api/projects/proj-normal/code/{task_asleep}"),
        &authed_headers(addr2, COOKIE_ADMIN),
        "",
    )
    .await;
    assert_eq!(r2.status, 200, "{}", r2.body);
    assert_eq!(r2.json()["status"], "waiting_approval", "{}", r2.body);
    assert_eq!(r2.json()["approval"], v1["approval"]);
    assert_eq!(
        journal_event_kinds(&admin_dir, &task_asleep),
        kinds_before,
        "restart must not mutate or append spurious events to an asleep task journal"
    );
    let _ = stop2.send(());
}
