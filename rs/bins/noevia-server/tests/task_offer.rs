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

#[tokio::test]
async fn features_advertises_task_offer_only_when_switch_on_and_enrolled() {
    // 1. Switch OFF + enrolled -> taskOffer absent / not true.
    let tmp = tempfile::tempdir().unwrap();
    seed(tmp.path());
    let (addr, stop) = start(tmp.path(), false, USER_TRY_NEW).await;
    let r = send(
        addr,
        "GET",
        "/api/features",
        &authed_headers(addr, COOKIE_TRY_NEW),
        "",
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert_ne!(r.json()["flags"]["taskOffer"], Value::Bool(true), "{}", r.body);
    let _ = stop.send(());

    // 2. Switch ON + NOT enrolled -> taskOffer absent / not true; enrolled -> true.
    let (addr, stop) = start(tmp.path(), true, USER_TRY_NEW).await;
    let r_other = send(
        addr,
        "GET",
        "/api/features",
        &authed_headers(addr, COOKIE_OTHER),
        "",
    )
    .await;
    assert_eq!(r_other.status, 200, "{}", r_other.body);
    assert_ne!(
        r_other.json()["flags"]["taskOffer"],
        Value::Bool(true),
        "{}",
        r_other.body
    );

    let r_on = send(
        addr,
        "GET",
        "/api/features",
        &authed_headers(addr, COOKIE_TRY_NEW),
        "",
    )
    .await;
    assert_eq!(r_on.status, 200, "{}", r_on.body);
    assert_eq!(
        r_on.json()["flags"]["taskOffer"],
        Value::Bool(true),
        "{}",
        r_on.body
    );
    let _ = stop.send(());
}
