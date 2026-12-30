//! HTTP integration tests for `POST /api/draw/blocks` (Part 7 server side).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use axum::body::Body;
use axum::http::Request;
use http_body_util::BodyExt;
use noevia_server::config::Config;
use noevia_server::draw_blocks::{self, user_cache_dir};
use noevia_server::serve::{serve, Limits};
use serde_json::{json, Value};
use server_store::rusqlite::Connection;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Notify;

const SCHEMA: &str = include_str!("../../../crates/server-store/tests/fixtures/node-schema.sql");
const CODE: &str = "synthetic-draw-blocks-code";
const ORIGIN: &str = "http://127.0.0.1:18021";
const START: &str = "0123456789abcdef0123456789abcdef";
const STORE_TOKEN: &str = "synthetic-store-token-draw-blocks";
const PATH: &str = "/api/draw/blocks";

const VALID_BLOCKS: &str = r#"{"name":"A little snail","turn":"sway","parts":[{"s":"ball","at":[0,0,0],"size":[3,3,2]},{"s":"tube","from":[-4,-2,0],"to":[4,-2,0],"r":[1,0.8]}]}"#;
const ONE_PART_BLOCKS: &str =
    r#"{"name":"Half drawing","turn":"sway","parts":[{"s":"ball","at":[0,0,0],"size":[2,2,2]}]}"#;
const OUTLINE_WITH_FILL: &str = r#"{"name":"A rough fox","parts":[{"p":[[-30,20],[0,-25],[30,20]],"curve":true,"close":true,"fill":0.9,"solid":true},{"o":[0,-30,12,10],"fill":0.6,"solid":true}]}"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum MockMode {
    OkBlocks,
    OkBlocksRedirectedModel,
    OkOutline,
    Garbage,
    OnePart,
    ModelsError,
    UnloadedOnly,
    SlowOk,
    SlowTimeout,
}

struct MockEngine {
    addr: SocketAddr,
    mode: Arc<Mutex<MockMode>>,
    completions: Arc<Mutex<Vec<(String, String, Value)>>>,
    models_hits: Arc<Mutex<usize>>,
    slow_done: Arc<Notify>,
}

async fn read_http_request(c: &mut TcpStream) -> Option<(String, String, String, String)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        let n = c.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let content_len = head
        .lines()
        .find_map(|l| {
            l.to_ascii_lowercase()
                .strip_prefix("content-length:")
                .and_then(|v| v.trim().parse::<usize>().ok())
        })
        .unwrap_or(0);
    let mut body = buf[head_end..].to_vec();
    while body.len() < content_len {
        let n = c.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    let first_line = head.lines().next().unwrap_or_default();
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let body_str = String::from_utf8_lossy(&body[..body.len().min(content_len)]).into_owned();
    Some((method, path, head, body_str))
}

async fn spawn_mock_engine(model_ids: Vec<&'static str>) -> MockEngine {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mode = Arc::new(Mutex::new(MockMode::OkBlocks));
    let completions = Arc::new(Mutex::new(Vec::new()));
    let models_hits = Arc::new(Mutex::new(0usize));
    let slow_done = Arc::new(Notify::new());
    let (m, comp, mh, sd) = (
        Arc::clone(&mode),
        Arc::clone(&completions),
        Arc::clone(&models_hits),
        Arc::clone(&slow_done),
    );
    tokio::spawn(async move {
        while let Ok((mut c, _)) = listener.accept().await {
            let (m, comp, mh, sd) = (
                Arc::clone(&m),
                Arc::clone(&comp),
                Arc::clone(&mh),
                Arc::clone(&sd),
            );
            let ids = model_ids.clone();
            tokio::spawn(async move {
                let Some((method, path, head, body)) = read_http_request(&mut c).await else {
                    return;
                };
                if method == "GET" && (path == "/models" || path == "/v1/models") {
                    *mh.lock().unwrap() += 1;
                    let cur = *m.lock().unwrap();
                    if cur == MockMode::ModelsError {
                        let _ = c
                            .write_all(b"HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                            .await;
                        return;
                    }
                    let status_val = if cur == MockMode::UnloadedOnly {
                        "unloaded"
                    } else {
                        "loaded"
                    };
                    let data: Vec<Value> = ids
                        .iter()
                        .map(|id| {
                            json!({
                                "id": id,
                                "status": { "value": status_val, "args": [] }
                            })
                        })
                        .collect();
                    let text = json!({"object": "list", "data": data}).to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                        text.len()
                    );
                    let _ = c.write_all(resp.as_bytes()).await;
                    return;
                }
                if method == "POST" && path.starts_with("/v1/chat/completions") {
                    let req_json: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    let class_hdr = head
                        .lines()
                        .find_map(|l| {
                            let low = l.to_ascii_lowercase();
                            low.strip_prefix("x-noevia-class:")
                                .map(|v| v.trim().to_owned())
                        })
                        .unwrap_or_default();
                    comp.lock()
                        .unwrap()
                        .push((path.clone(), class_hdr, req_json.clone()));
                    let cur = *m.lock().unwrap();
                    if cur == MockMode::SlowOk {
                        tokio::time::sleep(Duration::from_millis(120)).await;
                    } else if cur == MockMode::SlowTimeout {
                        tokio::time::sleep(Duration::from_millis(1200)).await;
                        sd.notify_waiters();
                    }
                    let content = match cur {
                        MockMode::OkBlocks
                        | MockMode::OkBlocksRedirectedModel
                        | MockMode::SlowOk
                        | MockMode::SlowTimeout => VALID_BLOCKS,
                        MockMode::OkOutline => OUTLINE_WITH_FILL,
                        MockMode::Garbage => "not json at all {broken",
                        MockMode::OnePart => ONE_PART_BLOCKS,
                        MockMode::ModelsError | MockMode::UnloadedOnly => "",
                    };
                    let reply_model = if cur == MockMode::OkBlocksRedirectedModel {
                        "actual-served-model".to_owned()
                    } else {
                        req_json
                            .get("model")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                            .to_owned()
                    };
                    let text = json!({
                        "model": reply_model,
                        "choices": [{
                            "message": { "role": "assistant", "content": content }
                        }]
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                        text.len()
                    );
                    let _ = c.write_all(resp.as_bytes()).await;
                    return;
                }
                let _ = c
                    .write_all(
                        b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                    )
                    .await;
            });
        }
    });
    MockEngine {
        addr,
        mode,
        completions,
        models_hits,
        slow_done,
    }
}

fn create_synthetic_library(root: &Path) {
    let tiny_dir = root.join("Language models").join("tiny-test-1b");
    let big_dir = root.join("Language models").join("big-test-8b");
    std::fs::create_dir_all(&tiny_dir).unwrap();
    std::fs::create_dir_all(&big_dir).unwrap();
    std::fs::write(tiny_dir.join("tiny-test-1b.gguf"), vec![0u8; 256]).unwrap();
    std::fs::write(big_dir.join("big-test-8b.gguf"), vec![0u8; 4096]).unwrap();
}

struct Front {
    dir: tempfile::TempDir,
    app: Arc<noevia_server::App>,
    addr: SocketAddr,
    jar: String,
    csrf: String,
    user: String,
    engine: MockEngine,
}

async fn boot(draw_switch: Option<&str>, enroll_owner: bool, use_library: bool) -> Front {
    boot_opts(draw_switch, enroll_owner, use_library, false).await
}

async fn boot_opts(
    draw_switch: Option<&str>,
    enroll_owner: bool,
    use_library: bool,
    agents_on: bool,
) -> Front {
    let engine = spawn_mock_engine(vec!["big-test-8b", "tiny-test-1b"]).await;
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let models_root = data.join("models");
    if use_library {
        create_synthetic_library(&models_root);
    }
    let db = Connection::open(server_store::db_path(&data)).unwrap();
    db.execute_batch(SCHEMA).unwrap();
    db.execute(
        "INSERT INTO settings VALUES('setup_code_hash', ?1)",
        [server_auth::js::digest(CODE)],
    )
    .unwrap();
    let mut env: HashMap<&str, String> = HashMap::new();
    env.insert("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".to_string());
    env.insert("UI_PORT", "1".into());
    env.insert("UI_DATA_DIR", data.display().to_string());
    env.insert("NOEVIA_WEB_DIST", data.join("dist").display().to_string());
    env.insert("PUBLIC_ORIGIN", ORIGIN.into());
    env.insert("NOEVIA_START_ID", START.into());
    env.insert("NOEVIA_PROJECT_STORE_TOKEN", STORE_TOKEN.into());
    env.insert("MODEL_MANAGER_KIND", "llamacpp".into());
    env.insert("INFERENCE_BASE_URL", format!("http://{}", engine.addr));
    if use_library {
        env.insert("LLAMACPP_MODELS_PATH", models_root.display().to_string());
    }
    if let Some(sw) = draw_switch {
        env.insert(draw_blocks::SWITCH, sw.into());
    }
    if agents_on {
        env.insert("NOEVIA_AGENTS_FEED", "1".into());
    }

    let setup_app = noevia_server::App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    let setup_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let setup_addr = setup_listener.local_addr().unwrap();
    tokio::spawn(serve(
        setup_listener,
        setup_app,
        Limits::default(),
        std::future::pending(),
    ));
    let setup_body = format!(
        r#"{{"setupCode":"{CODE}","username":"owner","password":"synthetic draw blocks pass","diaryEnabled":false}}"#
    );
    let mut s = TcpStream::connect(setup_addr).await.unwrap();
    let req = format!(
        "POST /api/setup/complete HTTP/1.1\r\nhost: front.test\r\nconnection: close\r\norigin: {ORIGIN}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{setup_body}",
        setup_body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("HTTP/1.1 201"), "{text}");
    let cookies: Vec<String> = text
        .lines()
        .filter_map(|l| {
            l.strip_prefix("set-cookie: ")
                .map(|v| v.split(';').next().unwrap().to_string())
        })
        .collect();
    let csrf = cookies[1].split_once('=').unwrap().1.to_string();
    let jar = cookies.join("; ");
    let user: String = db
        .query_row("SELECT id FROM users", [], |r| r.get(0))
        .unwrap();

    let user_dir = server_projects::store::user_dir(&data, &user).unwrap();
    std::fs::create_dir_all(&user_dir).unwrap();

    if enroll_owner {
        env.insert(noevia_server::try_new::ACCOUNTS_ENV, user.clone());
    }
    let app = noevia_server::App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    app.config.maint.adopt_last_loaded("big-test-8b");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve(
        listener,
        Arc::clone(&app),
        Limits::default(),
        std::future::pending(),
    ));
    Front {
        dir,
        app,
        addr,
        jar,
        csrf,
        user,
        engine,
    }
}

async fn send(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, String) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nhost: front.test\r\nconnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n",
        body.len()
    )
    .into_bytes();
    for (k, v) in headers {
        req.extend_from_slice(format!("{k}: {v}\r\n").as_bytes());
    }
    req.extend_from_slice(b"\r\n");
    req.extend_from_slice(body.as_bytes());
    s.write_all(&req).await.unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.unwrap();
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let body_text = text
        .split_once("\r\n\r\n")
        .map(|(_, b)| b)
        .unwrap_or("")
        .to_owned();
    (status, body_text)
}

fn cache_file_count(front: &Front) -> usize {
    let Some(dir) = user_cache_dir(front.dir.path(), &front.user) else {
        return 0;
    };
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_string_lossy().ends_with(".json"))
                .count()
        })
        .unwrap_or(0)
}

#[tokio::test]
async fn switch_off_and_not_in_try_new_return_404() {
    let off = boot(Some("0"), true, true).await;
    let hdrs = [
        ("cookie", off.jar.as_str()),
        ("x-csrf-token", off.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    let (st_post, _) = send(
        off.addr,
        "POST",
        PATH,
        &hdrs,
        r#"{"words":"a snail","spaceId":"free"}"#,
    )
    .await;
    let (st_get, _) = send(off.addr, "GET", PATH, &hdrs, "").await;
    assert_eq!(st_post, 404);
    assert_eq!(st_get, 404);

    let unenrolled = boot(Some("1"), false, true).await;
    let hdrs2 = [
        ("cookie", unenrolled.jar.as_str()),
        ("x-csrf-token", unenrolled.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    let (st2, _) = send(
        unenrolled.addr,
        "POST",
        PATH,
        &hdrs2,
        r#"{"words":"a snail","spaceId":"free"}"#,
    )
    .await;
    assert_eq!(st2, 404);
    assert!(unenrolled.engine.completions.lock().unwrap().is_empty());
}

#[tokio::test]
async fn auth_csrf_method_mandatory_space_id_and_body_cap() {
    let f = boot(Some("1"), true, true).await;
    let (unauth, _) = send(
        f.addr,
        "POST",
        PATH,
        &[("origin", ORIGIN)],
        r#"{"words":"a cat","spaceId":"free"}"#,
    )
    .await;
    assert_eq!(unauth, 401);

    let (no_csrf, _) = send(
        f.addr,
        "POST",
        PATH,
        &[("cookie", f.jar.as_str()), ("origin", ORIGIN)],
        r#"{"words":"a cat","spaceId":"free"}"#,
    )
    .await;
    assert_eq!(no_csrf, 403);

    let (get_st, _) = send(f.addr, "GET", PATH, &[("cookie", f.jar.as_str())], "").await;
    assert_eq!(get_st, 405);

    let hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    let (no_space, _) = send(f.addr, "POST", PATH, &hdrs, r#"{"words":"a cat"}"#).await;
    assert_eq!(no_space, 400);
    let (extra, _) = send(
        f.addr,
        "POST",
        PATH,
        &hdrs,
        r#"{"words":"a cat","spaceId":"free","extra":1}"#,
    )
    .await;
    assert_eq!(extra, 400);
    let big = format!(
        r#"{{"words":"{}","spaceId":"free"}}"#,
        "x".repeat(draw_blocks::MAX_BODY_BYTES + 1)
    );
    let (too_big, _) = send(f.addr, "POST", PATH, &hdrs, &big).await;
    assert_eq!(too_big, 413);
}

#[tokio::test]
async fn ordinary_stored_chat_and_project_succeed_positive_control() {
    let f = boot(Some("1"), true, true).await;
    let user_dir = server_projects::store::user_dir(f.dir.path(), &f.user).unwrap();
    std::fs::write(
        user_dir.join("projects.json"),
        r#"{"projects":[{"id":"p-normal","spaceId":"work","chats":[{"id":"c-proj"}]}]}"#,
    )
    .unwrap();
    std::fs::write(
        user_dir.join("free-chats.json"),
        r#"[{"id":"c-normal","spaceId":"free"}]"#,
    )
    .unwrap();
    // Clean transcript file for c-normal so chat_graph::used_diary returns false.
    let history = json!({"history":[{"role":"user","content":"hello"}]}).to_string();
    std::fs::write(user_dir.join("history-c-normal.json"), history).unwrap();

    let hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    let (st1, body1) = send(
        f.addr,
        "POST",
        PATH,
        &hdrs,
        r#"{"words":"a lantern","spaceId":"free","chatId":"c-normal"}"#,
    )
    .await;
    assert_eq!(st1, 200, "{body1}");
    assert_eq!(
        serde_json::from_str::<Value>(&body1).unwrap()["ok"],
        json!(true)
    );

    let (st2, body2) = send(
        f.addr,
        "POST",
        PATH,
        &hdrs,
        r#"{"words":"a compass","spaceId":"work","projectId":"p-normal"}"#,
    )
    .await;
    assert_eq!(st2, 200, "{body2}");
    assert_eq!(
        serde_json::from_str::<Value>(&body2).unwrap()["ok"],
        json!(true)
    );
}

#[tokio::test]
async fn diary_provenance_and_corrupt_files_fail_closed_with_zero_calls() {
    let f = boot(Some("1"), true, true).await;
    let user_dir = server_projects::store::user_dir(f.dir.path(), &f.user).unwrap();
    std::fs::write(
        user_dir.join("projects.json"),
        r#"{"projects":[{"id":"p-diary","spaceId":"diary"}]}"#,
    )
    .unwrap();
    std::fs::write(
        user_dir.join("free-chats.json"),
        r#"[{"id":"chat-99","spaceId":"diary-notes"}]"#,
    )
    .unwrap();

    let base_hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    let cases: Vec<(Vec<(&str, &str)>, &str)> = vec![
        (vec![], r#"{"words":"a flower","spaceId":"diary"}"#),
        (
            vec![],
            r#"{"words":"a flower","spaceId":"diary-2026-12-30"}"#,
        ),
        (
            vec![],
            r#"{"words":"a flower","spaceId":"free","isDiary":true}"#,
        ),
        (
            vec![],
            r#"{"words":"a flower","spaceId":"free","diaryJournal":true}"#,
        ),
        (
            vec![],
            r#"{"words":"a flower","spaceId":"free","projectId":"cowork-diary-1"}"#,
        ),
        (
            vec![],
            r#"{"words":"a flower","spaceId":"free","projectId":"cowork-chat-context-diary-1"}"#,
        ),
        (
            vec![],
            r#"{"words":"a flower","spaceId":"free","projectId":"p-diary"}"#,
        ),
        (
            vec![("x-noevia-space", "diary")],
            r#"{"words":"a flower","spaceId":"free"}"#,
        ),
        (
            vec![("x-noevia-space", "free"), ("x-noevia-space", "diary")],
            r#"{"words":"a flower","spaceId":"free"}"#,
        ),
        (
            vec![("referer", "http://127.0.0.1:18021/#/diary")],
            r#"{"words":"a flower","spaceId":"free"}"#,
        ),
        (
            vec![],
            r#"{"words":"a flower","spaceId":"free","chatId":"chat-99"}"#,
        ),
    ];
    for (extra, body) in cases {
        let mut hdrs = base_hdrs.to_vec();
        hdrs.extend(extra);
        let (st, text) = send(f.addr, "POST", PATH, &hdrs, body).await;
        assert_eq!(st, 200, "{body}: {text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            v,
            json!({"ok": false, "reason": "diary", "drawing": null}),
            "{body}"
        );
    }

    assert_eq!(*f.engine.models_hits.lock().unwrap(), 0);
    assert!(f.engine.completions.lock().unwrap().is_empty());
    assert_eq!(cache_file_count(&f), 0);
}

#[tokio::test]
async fn corrupt_chat_and_project_files_fail_closed_as_diary() {
    let f = boot(Some("1"), true, true).await;
    let user_dir = server_projects::store::user_dir(f.dir.path(), &f.user).unwrap();
    let base_hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];

    std::fs::write(user_dir.join("free-chats.json"), b"{corrupt").unwrap();
    let (st_c, text_c) = send(
        f.addr,
        "POST",
        PATH,
        &base_hdrs,
        r#"{"words":"a flower","spaceId":"free","chatId":"chat-1"}"#,
    )
    .await;
    assert_eq!(st_c, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&text_c).unwrap(),
        json!({"ok": false, "reason": "diary", "drawing": null})
    );

    std::fs::write(user_dir.join("projects.json"), b"{corrupt").unwrap();
    let (st_p, text_p) = send(
        f.addr,
        "POST",
        PATH,
        &base_hdrs,
        r#"{"words":"a flower","spaceId":"free","projectId":"p-unknown"}"#,
    )
    .await;
    assert_eq!(st_p, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&text_p).unwrap(),
        json!({"ok": false, "reason": "diary", "drawing": null})
    );

    assert_eq!(*f.engine.models_hits.lock().unwrap(), 0);
    assert!(f.engine.completions.lock().unwrap().is_empty());
    assert_eq!(cache_file_count(&f), 0);
}

#[tokio::test]
async fn tiny_happy_path_autoload_false_background_class_and_cache() {
    let f = boot(Some("1"), true, true).await;
    let hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    let (st1, body1) = send(
        f.addr,
        "POST",
        PATH,
        &hdrs,
        r#"{"words":"my diary lock","spaceId":"free"}"#,
    )
    .await;
    assert_eq!(st1, 200, "{body1}");
    let v1: Value = serde_json::from_str(&body1).unwrap();
    assert_eq!(v1["ok"], json!(true));
    assert_eq!(v1["mode"], json!("tiny"));
    assert_eq!(v1["cached"], json!(false));
    assert_eq!(v1["model"], json!("tiny-test-1b"));

    let sent = f.engine.completions.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "/v1/chat/completions?autoload=false");
    assert_eq!(sent[0].1, "background");
    assert_eq!(sent[0].2["model"], json!("tiny-test-1b"));
    assert_eq!(sent[0].2["response_format"]["type"], json!("json_schema"));
    assert_eq!(
        sent[0].2["response_format"]["json_schema"]["strict"],
        json!(true)
    );
    assert_eq!(
        sent[0].2["chat_template_kwargs"]["enable_thinking"],
        json!(false)
    );
    assert_eq!(sent[0].2["cache_prompt"], json!(false));

    let (st2, body2) = send(
        f.addr,
        "POST",
        PATH,
        &hdrs,
        r#"{"words":"  MY   DIARY  LOCK ","spaceId":"free"}"#,
    )
    .await;
    assert_eq!(st2, 200, "{body2}");
    let v2: Value = serde_json::from_str(&body2).unwrap();
    assert_eq!(v2["ok"], json!(true));
    assert_eq!(v2["cached"], json!(true));
    assert_eq!(f.engine.completions.lock().unwrap().len(), 1);
    assert_eq!(cache_file_count(&f), 1);

    let (st_d, body_d) = send(
        f.addr,
        "POST",
        PATH,
        &hdrs,
        r#"{"words":"my diary lock","spaceId":"diary"}"#,
    )
    .await;
    assert_eq!(st_d, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&body_d).unwrap(),
        json!({"ok": false, "reason": "diary", "drawing": null})
    );
}

#[tokio::test]
async fn concurrent_duplicate_requests_coalesce_to_one_model_call() {
    let f = boot(Some("1"), true, true).await;
    *f.engine.mode.lock().unwrap() = MockMode::SlowOk;
    let body = r#"{"words":"a shared kite","spaceId":"free"}"#;
    let hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    let (a, b) = tokio::join!(
        send(f.addr, "POST", PATH, &hdrs, body),
        send(f.addr, "POST", PATH, &hdrs, body),
    );
    assert_eq!(a.0, 200, "{}", a.1);
    assert_eq!(b.0, 200, "{}", b.1);
    let va: Value = serde_json::from_str(&a.1).unwrap();
    let vb: Value = serde_json::from_str(&b.1).unwrap();
    assert_eq!(va["ok"], json!(true));
    assert_eq!(vb["ok"], json!(true));
    assert_eq!(va["drawing"], vb["drawing"]);
    assert_eq!(f.engine.completions.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn reports_actual_model_returned_by_engine() {
    let f = boot(Some("1"), true, true).await;
    *f.engine.mode.lock().unwrap() = MockMode::OkBlocksRedirectedModel;
    let hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    let (st, text) = send(
        f.addr,
        "POST",
        PATH,
        &hdrs,
        r#"{"words":"a snail","spaceId":"free"}"#,
    )
    .await;
    assert_eq!(st, 200, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["ok"], json!(true));
    assert_eq!(v["model"], json!("actual-served-model"));
}

#[tokio::test]
async fn novie_mode_uses_loaded_preferred_model_open_strokes_and_schema() {
    let f = boot(Some("1"), true, true).await;
    *f.engine.mode.lock().unwrap() = MockMode::OkOutline;
    let hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    let (st, text) = send(
        f.addr,
        "POST",
        PATH,
        &hdrs,
        r#"{"words":"a quiet fox","mode":"novie","spaceId":"free"}"#,
    )
    .await;
    assert_eq!(st, 200, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["ok"], json!(true));
    assert_eq!(v["mode"], json!("novie"));
    assert_eq!(v["model"], json!("big-test-8b"));
    for part in v["drawing"]["parts"].as_array().unwrap() {
        assert_eq!(part["close"], json!(false));
        assert_eq!(part["fill"], json!(0));
        assert_eq!(part["solid"], json!(false));
        assert!(part.get("o").is_none());
    }
    let sent = f.engine.completions.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, "/v1/chat/completions?autoload=false");
    assert_eq!(
        sent[0].2["max_tokens"],
        json!(draw_blocks::NOVIE_MAX_TOKENS)
    );
    assert_eq!(sent[0].2["response_format"]["type"], json!("json_schema"));
}

#[tokio::test]
async fn unloaded_and_engine_error_return_no_model_without_calling_completions() {
    let f = boot(Some("1"), true, true).await;
    let hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    for mode in [MockMode::UnloadedOnly, MockMode::ModelsError] {
        *f.engine.mode.lock().unwrap() = mode;
        let (st, text) = send(
            f.addr,
            "POST",
            PATH,
            &hdrs,
            r#"{"words":"a whale","spaceId":"free"}"#,
        )
        .await;
        assert_eq!(st, 200);
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"ok": false, "reason": "no-model", "drawing": null})
        );
    }
    assert!(f.engine.completions.lock().unwrap().is_empty());
    assert_eq!(cache_file_count(&f), 0);
}

#[tokio::test]
async fn bad_and_half_answers_fail_open_without_caching() {
    let f = boot(Some("1"), true, true).await;
    let hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    for (mode, words) in [
        (MockMode::Garbage, "broken drawing"),
        (MockMode::OnePart, "half drawing"),
    ] {
        *f.engine.mode.lock().unwrap() = mode;
        let body = json!({"words": words, "spaceId": "free"}).to_string();
        let (st, text) = send(f.addr, "POST", PATH, &hdrs, &body).await;
        assert_eq!(st, 200, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            v,
            json!({"ok": false, "reason": "bad-answer", "drawing": null})
        );
    }
    assert_eq!(cache_file_count(&f), 0);
}

#[tokio::test]
async fn rate_limit_returns_429_after_12_requests() {
    let f = boot(Some("1"), true, true).await;
    let hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    for i in 0..12 {
        let body = json!({"words": "", "spaceId": format!("free-{i}")}).to_string();
        let (st, _) = send(f.addr, "POST", PATH, &hdrs, &body).await;
        assert_eq!(st, 200, "req {i}");
    }
    let (st, text) = send(
        f.addr,
        "POST",
        PATH,
        &hdrs,
        r#"{"words":"","spaceId":"free"}"#,
    )
    .await;
    assert_eq!(st, 429, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        v,
        json!({"ok": false, "reason": "rate-limited", "drawing": null})
    );
}

#[tokio::test]
async fn route_level_late_answer_leaves_cache_empty_and_preserves_existing_entry() {
    let f = boot(Some("1"), true, true).await;
    let hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    // Seed one good cached entry first.
    let (st_ok, body_ok) = send(
        f.addr,
        "POST",
        PATH,
        &hdrs,
        r#"{"words":"existing boat","spaceId":"free"}"#,
    )
    .await;
    assert_eq!(st_ok, 200, "{body_ok}");
    assert_eq!(cache_file_count(&f), 1);
    let before = draw_blocks::cache_get(
        f.dir.path(),
        &f.user,
        draw_blocks::DrawMode::Tiny,
        "existing boat",
    )
    .unwrap();

    // Now invoke the real route handler with a short deadline against a delayed mock reply.
    *f.engine.mode.lock().unwrap() = MockMode::SlowTimeout;
    let req = Request::builder()
        .method("POST")
        .uri(PATH)
        .header("host", "front.test")
        .header("origin", ORIGIN)
        .header("cookie", &f.jar)
        .header("x-csrf-token", &f.csrf)
        .header("content-type", "application/json")
        .body(Body::from(
            r#"{"words":"a sleepy turtle","spaceId":"free"}"#,
        ))
        .unwrap();
    let resp = noevia_server::draw_blocks_routes::serve_with_timeout(
        &f.app,
        req,
        PATH.to_owned(),
        Some(Duration::from_millis(400)),
    )
    .await;
    assert_eq!(resp.status(), 200);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        v,
        json!({"ok": false, "reason": "timeout", "drawing": null})
    );

    // Wait past the mock upstream's delayed reply before asserting cache stayed unchanged.
    tokio::time::timeout(Duration::from_secs(4), f.engine.slow_done.notified())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(cache_file_count(&f), 1);
    assert!(draw_blocks::cache_get(
        f.dir.path(),
        &f.user,
        draw_blocks::DrawMode::Tiny,
        "a sleepy turtle",
    )
    .is_none());
    let after = draw_blocks::cache_get(
        f.dir.path(),
        &f.user,
        draw_blocks::DrawMode::Tiny,
        "existing boat",
    )
    .unwrap();
    assert_eq!(before.drawing, after.drawing);
}

#[tokio::test]
async fn with_agents_on_concurrent_drawings_and_diary_refusal_never_disturb_running_drawing() {
    let f = boot_opts(Some("1"), true, true, true).await;
    assert!(f.app.agents.is_some(), "expected app.agents to be active");
    *f.engine.mode.lock().unwrap() = MockMode::SlowOk;
    let hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];

    // (a) Duplicate concurrent words + (b) different concurrent words + (c) Diary refusal mid-flight.
    let (dup1, dup2, other, diary) = tokio::join!(
        send(
            f.addr,
            "POST",
            PATH,
            &hdrs,
            r#"{"words":"a red apple","spaceId":"free"}"#,
        ),
        send(
            f.addr,
            "POST",
            PATH,
            &hdrs,
            r#"{"words":"a red apple","spaceId":"free"}"#,
        ),
        send(
            f.addr,
            "POST",
            PATH,
            &hdrs,
            r#"{"words":"a blue pear","spaceId":"free"}"#,
        ),
        send(
            f.addr,
            "POST",
            PATH,
            &hdrs,
            r#"{"words":"secret note","spaceId":"diary"}"#,
        ),
    );
    for (label, res) in [("dup1", dup1), ("dup2", dup2), ("other", other)] {
        assert_eq!(res.0, 200, "{label}: {}", res.1);
        let v: Value = serde_json::from_str(&res.1).unwrap();
        assert_eq!(v["ok"], json!(true), "{label}: {}", res.1);
    }
    assert_eq!(diary.0, 200);
    assert_eq!(
        serde_json::from_str::<Value>(&diary.1).unwrap(),
        json!({"ok": false, "reason": "diary", "drawing": null})
    );
    // Only 2 model calls total (1 for coalesced apple, 1 for pear; 0 for diary).
    assert_eq!(f.engine.completions.lock().unwrap().len(), 2);

    // An active user chat causes draw_blocks to step aside with reason: "busy".
    let _chat_guard = f.app.agents.as_ref().unwrap().interactive_guard();
    let (st_busy, text_busy) = send(
        f.addr,
        "POST",
        PATH,
        &hdrs,
        r#"{"words":"a green leaf","spaceId":"free"}"#,
    )
    .await;
    assert_eq!(st_busy, 200, "{text_busy}");
    assert_eq!(
        serde_json::from_str::<Value>(&text_busy).unwrap(),
        json!({"ok": false, "reason": "busy", "drawing": null})
    );
}

#[tokio::test]
async fn features_advertises_draw_blocks_only_when_switch_on_and_enrolled() {
    // 1. Switch OFF + enrolled -> drawBlocks absent / not true.
    let off = boot(Some("0"), true, true).await;
    let hdrs_off = [("cookie", off.jar.as_str())];
    let (st, body) = send(off.addr, "GET", "/api/features", &hdrs_off, "").await;
    assert_eq!(st, 200, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_ne!(v["flags"]["drawBlocks"], Value::Bool(true), "{body}");

    // 2. Switch ON + NOT enrolled -> drawBlocks absent / not true.
    let unenrolled = boot(Some("1"), false, true).await;
    let hdrs_un = [("cookie", unenrolled.jar.as_str())];
    let (st, body) = send(unenrolled.addr, "GET", "/api/features", &hdrs_un, "").await;
    assert_eq!(st, 200, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_ne!(v["flags"]["drawBlocks"], Value::Bool(true), "{body}");

    // 3. Switch ON + enrolled -> drawBlocks === true.
    let on = boot(Some("1"), true, true).await;
    let hdrs_on = [("cookie", on.jar.as_str())];
    let (st, body) = send(on.addr, "GET", "/api/features", &hdrs_on, "").await;
    assert_eq!(st, 200, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["flags"]["drawBlocks"], Value::Bool(true), "{body}");
}
