//! HTTP integration tests for `POST /api/draw/blocks` (Part 7 server side).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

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
    OkOutline,
    Garbage,
    OnePart,
    SlowTimeout,
}

struct MockEngine {
    addr: SocketAddr,
    mode: Arc<Mutex<MockMode>>,
    completions: Arc<Mutex<Vec<Value>>>,
    models_hits: Arc<Mutex<usize>>,
}

async fn read_http_request(c: &mut TcpStream) -> Option<(String, String, String)> {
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
    Some((method, path, body_str))
}

async fn spawn_mock_engine(model_ids: Vec<&'static str>) -> MockEngine {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mode = Arc::new(Mutex::new(MockMode::OkBlocks));
    let completions = Arc::new(Mutex::new(Vec::new()));
    let models_hits = Arc::new(Mutex::new(0usize));
    let (m, comp, mh) = (
        Arc::clone(&mode),
        Arc::clone(&completions),
        Arc::clone(&models_hits),
    );
    tokio::spawn(async move {
        while let Ok((mut c, _)) = listener.accept().await {
            let (m, comp, mh) = (Arc::clone(&m), Arc::clone(&comp), Arc::clone(&mh));
            let ids = model_ids.clone();
            tokio::spawn(async move {
                let Some((method, path, body)) = read_http_request(&mut c).await else {
                    return;
                };
                if method == "GET" && path == "/v1/models" {
                    *mh.lock().unwrap() += 1;
                    let data: Vec<Value> = ids.iter().map(|id| json!({"id": id})).collect();
                    let text = json!({"object": "list", "data": data}).to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                        text.len()
                    );
                    let _ = c.write_all(resp.as_bytes()).await;
                    return;
                }
                if method == "POST" && path == "/v1/chat/completions" {
                    let req_json: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                    comp.lock().unwrap().push(req_json);
                    let cur = *m.lock().unwrap();
                    if cur == MockMode::SlowTimeout {
                        tokio::time::sleep(Duration::from_secs(9)).await;
                    }
                    let content = match cur {
                        MockMode::OkBlocks | MockMode::SlowTimeout => VALID_BLOCKS,
                        MockMode::OkOutline => OUTLINE_WITH_FILL,
                        MockMode::Garbage => "not json at all {broken",
                        MockMode::OnePart => ONE_PART_BLOCKS,
                    };
                    let text = json!({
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
                    .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                    .await;
            });
        }
    });
    MockEngine {
        addr,
        mode,
        completions,
        models_hits,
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
    addr: SocketAddr,
    jar: String,
    csrf: String,
    user: String,
    engine: MockEngine,
}

async fn boot(draw_switch: Option<&str>, enroll_owner: bool, use_library: bool) -> Front {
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
    // Create the owner account via setup first? We can't know its random UUID before setup unless
    // we pass a fixed list after setup OR insert it directly — so we complete setup against a
    // temporary config, read the user id, then restart the listener with try_new set accordingly!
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

    if enroll_owner {
        env.insert(noevia_server::try_new::ACCOUNTS_ENV, user.clone());
    }
    let app = noevia_server::App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve(
        listener,
        app,
        Limits::default(),
        std::future::pending(),
    ));
    Front {
        dir,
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
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).await.unwrap();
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
    let body_text = text.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("").to_owned();
    (status, body_text)
}

fn cache_file_count(front: &Front) -> usize {
    let dir = user_cache_dir(front.dir.path(), &front.user);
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
    let (st_post, _) = send(off.addr, "POST", PATH, &hdrs, r#"{"words":"a snail"}"#).await;
    let (st_get, _) = send(off.addr, "GET", PATH, &hdrs, "").await;
    assert_eq!(st_post, 404);
    assert_eq!(st_get, 404);

    let unenrolled = boot(Some("1"), false, true).await;
    let hdrs2 = [
        ("cookie", unenrolled.jar.as_str()),
        ("x-csrf-token", unenrolled.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    let (st2, _) = send(unenrolled.addr, "POST", PATH, &hdrs2, r#"{"words":"a snail"}"#).await;
    assert_eq!(st2, 404);
    assert!(unenrolled.engine.completions.lock().unwrap().is_empty());
}

#[tokio::test]
async fn auth_csrf_and_method_checks() {
    let f = boot(Some("1"), true, true).await;
    let (unauth, _) = send(f.addr, "POST", PATH, &[("origin", ORIGIN)], r#"{"words":"a cat"}"#).await;
    assert_eq!(unauth, 401);

    let (no_csrf, _) = send(
        f.addr,
        "POST",
        PATH,
        &[("cookie", f.jar.as_str()), ("origin", ORIGIN)],
        r#"{"words":"a cat"}"#,
    )
    .await;
    assert_eq!(no_csrf, 403);

    let (get_st, _) = send(
        f.addr,
        "GET",
        PATH,
        &[("cookie", f.jar.as_str())],
        "",
    )
    .await;
    assert_eq!(get_st, 405);
}

#[tokio::test]
async fn diary_provenance_refuses_with_zero_upstream_calls_and_zero_cache_writes() {
    let f = boot(Some("1"), true, true).await;
    let user_dir = server_projects::store::user_dir(f.dir.path(), &f.user).unwrap();
    std::fs::create_dir_all(&user_dir).unwrap();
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
        (vec![], r#"{"words":"a flower","spaceId":"diary-2026-12-30"}"#),
        (vec![], r#"{"words":"a flower","isDiary":true}"#),
        (vec![], r#"{"words":"a flower","diaryJournal":true}"#),
        (vec![], r#"{"words":"a flower","projectId":"cowork-diary-1"}"#),
        (vec![], r#"{"words":"a flower","projectId":"diary-project"}"#),
        (vec![("x-noevia-space", "diary")], r#"{"words":"a flower"}"#),
        (
            vec![("referer", "http://127.0.0.1:18021/#/diary")],
            r#"{"words":"a flower"}"#,
        ),
        (vec![], r#"{"words":"a flower","chatId":"chat-99"}"#),
    ];
    for (extra, body) in cases {
        let mut hdrs = base_hdrs.to_vec();
        hdrs.extend(extra);
        let (st, text) = send(f.addr, "POST", PATH, &hdrs, body).await;
        assert_eq!(st, 200, "{body}: {text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v, json!({"ok": false, "reason": "diary", "drawing": null}), "{body}");
    }
    assert_eq!(*f.engine.models_hits.lock().unwrap(), 0);
    assert!(f.engine.completions.lock().unwrap().is_empty());
    assert_eq!(cache_file_count(&f), 0);
}

#[tokio::test]
async fn tiny_happy_path_selects_smallest_model_uses_schema_and_caches() {
    let f = boot(Some("1"), true, true).await;
    let hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    let (st1, body1) = send(f.addr, "POST", PATH, &hdrs, r#"{"words":"a snail"}"#).await;
    assert_eq!(st1, 200, "{body1}");
    let v1: Value = serde_json::from_str(&body1).unwrap();
    assert_eq!(v1["ok"], json!(true));
    assert_eq!(v1["mode"], json!("tiny"));
    assert_eq!(v1["cached"], json!(false));
    assert_eq!(v1["model"], json!("tiny-test-1b"));
    assert_eq!(v1["drawing"]["name"], json!("A little snail"));

    // Verify request sent to mock engine carried exact schema + SMALL prompt.
    let sent = f.engine.completions.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["model"], json!("tiny-test-1b"));
    assert_eq!(sent[0]["response_format"]["type"], json!("json_schema"));
    assert_eq!(sent[0]["response_format"]["json_schema"]["strict"], json!(true));
    assert_eq!(sent[0]["chat_template_kwargs"]["enable_thinking"], json!(false));
    assert_eq!(sent[0]["cache_prompt"], json!(false));
    assert!(sent[0]["messages"][0]["content"]
        .as_str()
        .unwrap()
        .contains("Build this thing from 4 to 14 simple blocks."));

    // Second request with normalized equivalent words hits cache with 0 extra upstream calls.
    let (st2, body2) = send(f.addr, "POST", PATH, &hdrs, r#"{"words":"  A   SNAIL  "}"#).await;
    assert_eq!(st2, 200, "{body2}");
    let v2: Value = serde_json::from_str(&body2).unwrap();
    assert_eq!(v2["ok"], json!(true));
    assert_eq!(v2["cached"], json!(true));
    assert_eq!(v2["model"], json!("tiny-test-1b"));
    assert_eq!(f.engine.completions.lock().unwrap().len(), 1);
    assert_eq!(cache_file_count(&f), 1);
}

#[tokio::test]
async fn novie_mode_enforces_rough_outlines_and_picks_largest_model() {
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
        r#"{"words":"a quiet fox","mode":"novie"}"#,
    )
    .await;
    assert_eq!(st, 200, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["ok"], json!(true));
    assert_eq!(v["mode"], json!("novie"));
    assert_eq!(v["model"], json!("big-test-8b"));
    for part in v["drawing"]["parts"].as_array().unwrap() {
        assert_eq!(part["fill"], json!(0));
        assert_eq!(part["solid"], json!(false));
    }
    let sent = f.engine.completions.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].get("response_format").is_none());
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
        let body = json!({"words": words}).to_string();
        let (st, text) = send(f.addr, "POST", PATH, &hdrs, &body).await;
        assert_eq!(st, 200, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v, json!({"ok": false, "reason": "bad-answer", "drawing": null}));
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
    let (st, text) = send(f.addr, "POST", PATH, &hdrs, r#"{"words":""}"#).await;
    assert_eq!(st, 429, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v, json!({"ok": false, "reason": "rate-limited", "drawing": null}));
}

#[tokio::test]
async fn slow_upstream_times_out_cleanly_without_caching() {
    let f = boot(Some("1"), true, true).await;
    *f.engine.mode.lock().unwrap() = MockMode::SlowTimeout;
    let hdrs = [
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
    ];
    let (st, text) = send(f.addr, "POST", PATH, &hdrs, r#"{"words":"a sleepy turtle"}"#).await;
    assert_eq!(st, 200, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v, json!({"ok": false, "reason": "timeout", "drawing": null}));
    assert_eq!(cache_file_count(&f), 0);
}
