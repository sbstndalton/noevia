//! Diary S6 (`DIARY_RUST_STANDALONE`) integration tests:
//! - Strict `DIARY_RUST_STANDALONE` env parsing (exit 2 without echoing invalid ASCII / non-UTF-8).
//! - Built-in `--healthcheck` (200 pass, 401/500/unreachable fail, never echoes token).
//! - Standalone bootstrap from YAML + env with zero Python child and zero control port.
//! - All 24 Diary HTTP routes exercised end-to-end in standalone mode, verifying zero `421` declines,
//!   in-process HMAC `tenant-assertion`, `DELETE /api/internal/tenant` OFF (503) & ON (200 + 410),
//!   404 unknown paths, 405 wrong methods with `Allow`, and clean SIGTERM shutdown.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use noevia_diary::front;
use noevia_diary::standalone;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tempfile::TempDir;

const AUTH_TOKEN: &str = "s6-test-auth-token-secret";
const TENANT_KEY: &str = "s6-test-tenant-hmac-key-0123456789abcdef";
const UID_MANAGED: &str = "11111111-1111-4111-8111-111111111101";
const UID_LEGACY: &str = "11111111-1111-4111-8111-111111111102";
const UID_DELETE: &str = "11111111-1111-4111-8111-111111111103";

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_noevia-diary"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn b64url_json(v: &Value) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bytes = serde_json::to_vec(v).unwrap();
    let mut out = String::new();
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i];
        let b1 = bytes.get(i + 1).copied().unwrap_or(0);
        let b2 = bytes.get(i + 2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
        if i + 1 < bytes.len() {
            out.push(TBL[((n >> 6) & 63) as usize] as char);
        }
        if i + 2 < bytes.len() {
            out.push(TBL[(n & 63) as usize] as char);
        }
        i += 3;
    }
    out
}

fn sign_assertion(
    uid: &str,
    method: &str,
    raw_path: &str,
    query: &str,
    body_hash: &str,
    storage: &str,
    nonce: &str,
) -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let hex_nonce: String = nonce.bytes().map(|b| format!("{b:02x}")).collect();
    let hex_nonce = format!("{hex_nonce:0>32}");
    let req = tenant_assertion::Request {
        key: TENANT_KEY,
        user_id: uid,
        assertion: "",
        method,
        path: raw_path,
        query: query.as_bytes(),
        body_hash,
        storage,
        legacy_owner: "",
        blocked: "",
        now: 0.0,
    };
    tenant_assertion::sign(&req, ts, &hex_nonce[..32]).unwrap()
}

fn write_test_config_dir(dir: &Path, llm_url: &str, data_root: &Path) {
    let prompts = dir.join("prompts");
    std::fs::create_dir_all(&prompts).unwrap();
    std::fs::write(
        dir.join("config.yaml"),
        format!(
            "llm:\n  base_url: {llm_url}\n  api_key: \"\"\n  chat_model: stub-chat\n  embed_model: stub-embed\n  embed_base_url: {llm_url}\n  aux:\n    base_url: {llm_url}\n    api_key: \"\"\n    model: stub-chat\n  timeout_s: 15\n  max_retries: 1\n  max_answer_tokens: 256\ncorpus:\n  entry_layout: daily\n  entries_prefix: Entries\n  backend: local\n  root: \"\"\n  monthly_prefix: \"\"\n  month_file_template: \"{{year}}-{{month02}}.md\"\n  index_enabled: true\n  index_file: INDEX.md\nretrieval:\n  db_path: {}/index.db\n  top_k: 4\n  max_context_tokens: 2048\n  min_score: 0.1\ncontext:\n  max_today_tokens: 2048\n  max_standing_tokens: 1024\n  direct_past_days: 3\n  max_direct_past_tokens: 512\nui:\n  host: 127.0.0.1\n  port: 8010\n  auth_token: \"\"\n",
            data_root.display()
        ),
    )
    .unwrap();
    std::fs::write(
        prompts.join("system.md"),
        "You are a concise test diary companion.\nEnd with [LOG: ok] or [LOG: skip].\n",
    )
    .unwrap();
    std::fs::write(
        prompts.join("logging.md"),
        "summarise: |\n  Summarise: {user_message} / {assistant_reply}\nindex_update: |\n  Return JSON {{\"open_questions\": [], \"timeline\": []}}.\n",
    )
    .unwrap();
}

fn json_resp(v: Value) -> axum::http::Response<Body> {
    axum::http::Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&v).unwrap()))
        .unwrap()
}

async fn start_mock_llm() -> String {
    let app = Router::new()
        .route(
            "/v1/models",
            axum::routing::get(|| async {
                json_resp(json!({
                    "object": "list",
                    "data": [
                        { "id": "stub-chat" },
                        { "id": "stub-embed", "status": { "args": ["--embedding"] } }
                    ]
                }))
            }),
        )
        .route(
            "/v1/embeddings",
            axum::routing::post(|req: Request<Body>| async move {
                let bytes = req.into_body().collect().await.unwrap().to_bytes();
                let body: Value = serde_json::from_slice(&bytes).unwrap_or_default();
                let count = match body.get("input") {
                    Some(Value::Array(a)) => a.len().max(1),
                    _ => 1,
                };
                let data: Vec<Value> = (0..count)
                    .map(|i| json!({ "object": "embedding", "index": i, "embedding": [0.1, 0.2, 0.3, 0.4] }))
                    .collect();
                json_resp(json!({ "object": "list", "data": data, "model": "stub-embed" }))
            }),
        )
        .route(
            "/v1/chat/completions",
            axum::routing::post(|| async {
                json_resp(json!({
                    "id": "cmpl-s6-test",
                    "choices": [{
                        "index": 0,
                        "message": {
                            "role": "assistant",
                            "content": "Standalone Rust companion reply.\n[LOG: ok]"
                        },
                        "finish_reason": "stop"
                    }]
                }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}/v1")
}

#[allow(clippy::too_many_arguments)]
async fn send(
    f: &std::sync::Arc<front::Front>,
    method: Method,
    uri: &str,
    uid: Option<&str>,
    storage: Option<&str>,
    content_type: Option<&str>,
    body: Vec<u8>,
    nonce: &str,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let (raw_path, query) = uri.split_once('?').unwrap_or((uri, ""));
    let ct = content_type.unwrap_or("");
    let hashed = ct.is_empty()
        || ct
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case("application/json");
    let body_hash = if hashed {
        sha256_hex(&body)
    } else {
        "stream".to_string()
    };
    let mut builder = Request::builder()
        .method(method.clone())
        .uri(uri)
        .header("authorization", format!("Bearer {AUTH_TOKEN}"));
    if let Some(c) = content_type {
        builder = builder.header("content-type", c);
    }
    if let Some(s) = storage {
        builder = builder.header("x-cowork-storage", s);
    }
    if let Some(u) = uid {
        builder = builder.header("x-cowork-user-id", u);
        let assertion = sign_assertion(
            u,
            method.as_str(),
            raw_path,
            query,
            &body_hash,
            storage.unwrap_or(""),
            nonce,
        );
        builder = builder.header("x-cowork-tenant-assertion", assertion);
    }
    let req = builder.body(Body::from(body)).unwrap();
    let resp = front::public(f.clone(), req).await;
    let status = resp.status();
    assert_ne!(
        status,
        StatusCode::MISDIRECTED_REQUEST,
        "standalone mode must NEVER return 421 decline on {method} {uri}"
    );
    let headers = resp.headers().clone();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    (status, headers, bytes)
}

#[test]
fn strict_switch_cli_rejects_invalid_ascii_and_non_utf8_without_echo() {
    let canary = "super-secret-standalone-canary-999";
    let out = Command::new(bin())
        .env("DIARY_RUST_STANDALONE", canary)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("DIARY_RUST_STANDALONE"), "stderr={stderr}");
    assert!(!stderr.contains(canary), "stderr leaked secret: {stderr}");

    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        let bad = OsString::from_vec(vec![b'1', 0xff, 0xfe]);
        let out = Command::new(bin())
            .env("DIARY_RUST_STANDALONE", bad)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("DIARY_RUST_STANDALONE"), "stderr={stderr}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn healthcheck_passes_on_200_and_fails_on_401_500_unreachable_without_token_echo() {
    let secret_tok = "hc-secret-token-never-echo-777";
    let app = Router::new().route(
        "/api/health",
        axum::routing::get(move |headers: axum::http::HeaderMap| async move {
            let auth = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if auth == format!("Bearer {secret_tok}") {
                (StatusCode::OK, r#"{"ok":true}"#)
            } else if auth == "Bearer trigger-500" {
                (StatusCode::INTERNAL_SERVER_ERROR, "boom")
            } else {
                (StatusCode::UNAUTHORIZED, r#"{"error":"unauthorized"}"#)
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // 200 pass
    let ok = Command::new(bin())
        .arg("--healthcheck")
        .env("DIARY_PORT", port.to_string())
        .env("DIARY_AUTH_TOKEN", secret_tok)
        .output()
        .unwrap();
    assert_eq!(ok.status.code(), Some(0));

    // 401 fail (wrong token, must not echo token)
    let bad_tok = "wrong-token-canary-888";
    let fail_401 = Command::new(bin())
        .arg("--healthcheck")
        .env("DIARY_PORT", port.to_string())
        .env("DIARY_AUTH_TOKEN", bad_tok)
        .output()
        .unwrap();
    assert_ne!(fail_401.status.code(), Some(0));
    let stderr_401 = String::from_utf8_lossy(&fail_401.stderr);
    assert!(!stderr_401.contains(bad_tok), "leaked token: {stderr_401}");

    // 500 fail
    let fail_500 = Command::new(bin())
        .arg("--healthcheck")
        .env("DIARY_PORT", port.to_string())
        .env("DIARY_AUTH_TOKEN", "trigger-500")
        .output()
        .unwrap();
    assert_ne!(fail_500.status.code(), Some(0));

    // Unreachable port fail
    let dead_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let dead_port = dead_listener.local_addr().unwrap().port();
    drop(dead_listener);
    let fail_dead = Command::new(bin())
        .arg("--healthcheck")
        .env("DIARY_PORT", dead_port.to_string())
        .env("DIARY_AUTH_TOKEN", secret_tok)
        .output()
        .unwrap();
    assert_ne!(fail_dead.status.code(), Some(0));
    let stderr_dead = String::from_utf8_lossy(&fail_dead.stderr);
    assert!(
        !stderr_dead.contains(secret_tok),
        "leaked token: {stderr_dead}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn standalone_all_24_routes_and_guards_without_python_child() {
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let config_dir = tmp.path().join("config");
    let ext_dir = tmp.path().join("external");
    let legacy_dir = tmp.path().join("legacy-vol");
    std::fs::create_dir_all(&data_root).unwrap();
    std::fs::create_dir_all(&ext_dir).unwrap();
    std::fs::create_dir_all(legacy_dir.join("Entries/2026/March")).unwrap();
    std::fs::write(
        ext_dir.join("2026-03-05-note.md"),
        "# Note\nImported from external.\n",
    )
    .unwrap();
    std::fs::write(
        legacy_dir.join("Entries/2026/March/March 7, 2026.md"),
        "## Saturday, March 7, 2026\n\n### 09:00\n\n**Me:** Legacy volume note\n\n<!-- xid:leg-1 -->\n",
    )
    .unwrap();
    std::fs::write(legacy_dir.join("welcome.md"), "# Legacy Welcome\n").unwrap();

    let llm_url = start_mock_llm().await;
    write_test_config_dir(&config_dir, &llm_url, &data_root);

    let mut env = BTreeMap::new();
    env.insert("DIARY_AUTH_TOKEN".into(), AUTH_TOKEN.into());
    env.insert("DIARY_TENANT_KEY".into(), TENANT_KEY.into());
    env.insert(
        "DIARY_DATA_ROOT".into(),
        data_root.to_string_lossy().into_owned(),
    );
    env.insert(
        "DIARY_EXTERNAL_SOURCES".into(),
        ext_dir.to_string_lossy().into_owned(),
    );

    // Build standalone front with DIARY_RUST_TENANT_DELETE=0 (OFF) first.
    let (front_del_off, port) = standalone::build_front(&config_dir, &env, Some(0), false).unwrap();
    assert_eq!(port, 0);
    assert!(front_del_off.is_standalone());

    // 1. Auth 401 check + tenant assertion 401 check
    let unauth_req = Request::builder()
        .method(Method::GET)
        .uri("/api/health")
        .body(Body::empty())
        .unwrap();
    let unauth_resp = front::public(front_del_off.clone(), unauth_req).await;
    assert_eq!(unauth_resp.status(), StatusCode::UNAUTHORIZED);

    let bad_assert_req = Request::builder()
        .method(Method::GET)
        .uri("/api/months")
        .header("authorization", format!("Bearer {AUTH_TOKEN}"))
        .header("x-cowork-user-id", UID_MANAGED)
        .header("x-cowork-tenant-assertion", "v1.0.bad.bad")
        .body(Body::empty())
        .unwrap();
    let bad_assert_resp = front::public(front_del_off.clone(), bad_assert_req).await;
    assert_eq!(bad_assert_resp.status(), StatusCode::UNAUTHORIZED);

    // 2. GET /api/health (probe-level)
    let (st, _, body) = send(
        &front_del_off,
        Method::GET,
        "/api/health",
        None,
        None,
        None,
        vec![],
        "n1",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let health_json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(health_json["ok"], json!(true));
    assert_eq!(health_json["auth_required"], json!(true));

    // 3. GET /api/months (fresh account auto-activates managed storage!)
    let (st, _, body) = send(
        &front_del_off,
        Method::GET,
        "/api/months",
        Some(UID_MANAGED),
        None,
        None,
        vec![],
        "n2",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "months body={}",
        String::from_utf8_lossy(&body)
    );
    assert!(data_root
        .join("users")
        .join(UID_MANAGED)
        .join("managed-diary.active")
        .is_file());

    // 4. GET /api/health with managed tenant detail
    let managed_storage = b64url_json(&json!({"kind": "managed"}));
    let (st, _, body) = send(
        &front_del_off,
        Method::GET,
        "/api/health",
        Some(UID_MANAGED),
        Some(&managed_storage),
        None,
        vec![],
        "n3",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let h_tenant: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(h_tenant["ok"], json!(true));

    // 5. POST /api/directory
    let (st, _, _) = send(
        &front_del_off,
        Method::POST,
        "/api/directory",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({"path": "Notes"})).unwrap(),
        "n4",
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // 6. PUT /api/file
    let (st, _, _) = send(
        &front_del_off,
        Method::PUT,
        "/api/file",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(
            &json!({"path": "Notes/hello.md", "content": "# Hello S6\n", "version": null}),
        )
        .unwrap(),
        "n5",
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // 7. GET /api/files
    let (st, _, body) = send(
        &front_del_off,
        Method::GET,
        "/api/files?path=Notes",
        Some(UID_MANAGED),
        None,
        None,
        vec![],
        "n6",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("hello.md"));

    // 8. POST /api/file
    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/file",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({"path": "Notes/hello.md"})).unwrap(),
        "n7",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let fjson: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(fjson["content"], json!("# Hello S6\n"));

    // 9. POST /api/entries/append
    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/entries/append",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({"text": "Standalone entry text", "requestId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"})).unwrap(),
        "n8",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "append body={}",
        String::from_utf8_lossy(&body)
    );

    // 10. GET /api/day (today & month)
    let (st, _, body) = send(
        &front_del_off,
        Method::GET,
        &format!("/api/day?month={}", chrono::Local::now().format("%Y-%m")),
        Some(UID_MANAGED),
        None,
        None,
        vec![],
        "n9",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let day_json: Value = serde_json::from_slice(&body).unwrap();
    let month_log = day_json["log"].as_str().unwrap();
    assert!(month_log.contains("Standalone entry text"));
    let xid = month_log
        .split("<!-- xid:")
        .nth(1)
        .unwrap()
        .split(" -->")
        .next()
        .unwrap()
        .to_string();

    // 11. POST /api/entries/edit
    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/entries/edit",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({
            "xid": xid,
            "me": "Standalone entry edited",
            "month": chrono::Local::now().format("%Y-%m").to_string()
        }))
        .unwrap(),
        "n10",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "edit body={}",
        String::from_utf8_lossy(&body)
    );

    // 12. GET /api/external-sources
    let (st, _, body) = send(
        &front_del_off,
        Method::GET,
        "/api/external-sources",
        Some(UID_MANAGED),
        None,
        None,
        vec![],
        "n11",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ext_json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(ext_json["configured"], json!(true));
    assert_eq!(ext_json["total"], json!(1));

    // 13. POST /api/external-sources/import
    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/external-sources/import",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({
            "source_path": ext_dir.to_string_lossy(),
            "rel_path": "2026-03-05-note.md"
        }))
        .unwrap(),
        "n12",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "ext import body={}",
        String::from_utf8_lossy(&body)
    );

    // 14. GET /api/storage-status
    let (st, _, body) = send(
        &front_del_off,
        Method::GET,
        "/api/storage-status",
        Some(UID_MANAGED),
        None,
        None,
        vec![],
        "n13",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ss: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(ss["mode"], json!("managed"));

    // 15. POST /api/storage-backup (no remote destination -> returns current status 200)
    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/storage-backup",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        b"{}".to_vec(),
        "n14",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "backup body={}",
        String::from_utf8_lossy(&body)
    );

    // 16. GET /api/workspace-export (in-process ZIP, no external binary required!)
    let (st, hdrs, zip_bytes) = send(
        &front_del_off,
        Method::GET,
        "/api/workspace-export",
        Some(UID_MANAGED),
        None,
        None,
        vec![],
        "n15",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        hdrs.get("content-type").and_then(|v| v.to_str().ok()),
        Some("application/zip")
    );
    assert!(zip_bytes.starts_with(b"PK\x03\x04"));

    // 17. POST /api/workspace-ops (stat + copy + delete)
    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/workspace-ops",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({"op": "stat", "path": "Notes/hello.md"})).unwrap(),
        "n16",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "ops stat={}",
        String::from_utf8_lossy(&body)
    );
    let stat_json: Value = serde_json::from_slice(&body).unwrap();
    let ver = stat_json["version"].as_str().unwrap().to_string();

    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/workspace-ops",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({
            "op": "copy",
            "path": "Notes/hello.md",
            "destination": "Notes/hello-copy.md",
            "version": ver
        }))
        .unwrap(),
        "n17a",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "ops copy={}",
        String::from_utf8_lossy(&body)
    );

    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/workspace-ops",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({
            "op": "delete",
            "path": "Notes/hello-copy.md",
            "version": ver
        }))
        .unwrap(),
        "n17b",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "ops delete={}",
        String::from_utf8_lossy(&body)
    );

    // 18 & 19. POST + GET /api/workspace-trash (trash -> list -> restore)
    let trash_op_id = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/workspace-trash",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({
            "action": "trash",
            "id": trash_op_id,
            "path": "Notes/hello.md",
            "version": ver
        }))
        .unwrap(),
        "n18a",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "trash move={}",
        String::from_utf8_lossy(&body)
    );

    let (st, hdrs, body) = send(
        &front_del_off,
        Method::GET,
        "/api/workspace-trash",
        Some(UID_MANAGED),
        None,
        None,
        vec![],
        "n18b",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        hdrs.get("cache-control").and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let trash_json: Value = serde_json::from_slice(&body).unwrap();
    let trash_id = trash_json["records"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(trash_id, trash_op_id);

    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/workspace-trash",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({"action": "restore", "id": trash_id})).unwrap(),
        "n19",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "trash restore={}",
        String::from_utf8_lossy(&body)
    );

    // 20. POST /api/workspace-import (preview the exported ZIP)
    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/workspace-import?action=preview&name=export.zip",
        Some(UID_MANAGED),
        None,
        Some("application/zip"),
        zip_bytes,
        "n20",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "ws import preview={}",
        String::from_utf8_lossy(&body)
    );
    let preview_json: Value = serde_json::from_slice(&body).unwrap();
    assert!(preview_json["fingerprint"].as_str().is_some());

    // 21 & 22. GET + POST /api/internal/embedding
    let (st, _, body) = send(
        &front_del_off,
        Method::GET,
        "/api/internal/embedding",
        None,
        None,
        None,
        vec![],
        "n21",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "embed get={}",
        String::from_utf8_lossy(&body)
    );

    let (st, _, _) = send(
        &front_del_off,
        Method::POST,
        "/api/internal/embedding",
        None,
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({"action": "reindex"})).unwrap(),
        "n22",
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // 23. POST /v1/chat/completions (managed exchange + 400 validation)
    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/v1/chat/completions",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({
            "messages": [{"role": "user", "content": "Hello standalone diary!"}]
        }))
        .unwrap(),
        "n23",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "chat body={}",
        String::from_utf8_lossy(&body)
    );
    let chat_json: Value = serde_json::from_slice(&body).unwrap();
    assert!(chat_json["choices"][0]["message"]["content"]
        .as_str()
        .unwrap()
        .contains("Standalone Rust companion reply"));

    let (st, _, _) = send(
        &front_del_off,
        Method::POST,
        "/v1/chat/completions",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({"messages": []})).unwrap(),
        "n23b",
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 24. POST /api/local-exchange
    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/local-exchange",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({
            "message": "Quick local thought",
            "files": {"welcome.md": "# Welcome\n"}
        }))
        .unwrap(),
        "n24",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "local-exchange={}",
        String::from_utf8_lossy(&body)
    );
    let lx: Value = serde_json::from_slice(&body).unwrap();
    assert!(lx["reply"]
        .as_str()
        .unwrap()
        .contains("Standalone Rust companion reply"));

    // 25. POST /api/storage-import (legacy local corpus -> managed activation!)
    let legacy_corpus = data_root.join("users").join(UID_LEGACY).join("corpus");
    std::fs::create_dir_all(legacy_corpus.join("Entries/2026/March")).unwrap();
    std::fs::write(
        legacy_corpus.join("Entries/2026/March/March 7, 2026.md"),
        "## Saturday, March 7, 2026\n\n### 09:00\n\n**Me:** Pre-import note\n\n<!-- xid:imp-1 -->\n",
    )
    .unwrap();
    // First confirm non-managed tenant gets 409 (not 421) on workspace-trash
    let (st, _, _) = send(
        &front_del_off,
        Method::GET,
        "/api/workspace-trash",
        Some(UID_LEGACY),
        None,
        None,
        vec![],
        "n25a",
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/storage-import",
        Some(UID_LEGACY),
        None,
        Some("application/json"),
        b"{}".to_vec(),
        "n25b",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "storage-import preview={}",
        String::from_utf8_lossy(&body)
    );
    let si_prev: Value = serde_json::from_slice(&body).unwrap();
    let fp = si_prev["fingerprint"].as_str().unwrap().to_string();

    let (st, _, body) = send(
        &front_del_off,
        Method::POST,
        "/api/storage-import",
        Some(UID_LEGACY),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({"fingerprint": fp})).unwrap(),
        "n25c",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "storage-import apply={}",
        String::from_utf8_lossy(&body)
    );
    let si_apply: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(si_apply["imported"], json!(true));
    assert_eq!(si_apply["fileCount"], json!(1));

    // Subsequent managed read on newly imported tenant works immediately (managed-index.db created!)
    let (st, _, body) = send(
        &front_del_off,
        Method::GET,
        "/api/months",
        Some(UID_LEGACY),
        None,
        None,
        vec![],
        "n25d",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "post-import months={}",
        String::from_utf8_lossy(&body)
    );

    // 26. DELETE /api/internal/tenant with DIARY_RUST_TENANT_DELETE=0 -> 503 (never deletes, never 421)
    let (st, _, _) = send(
        &front_del_off,
        Method::DELETE,
        "/api/internal/tenant",
        Some(UID_MANAGED),
        None,
        None,
        vec![],
        "n26",
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert!(data_root.join("users").join(UID_MANAGED).is_dir());

    // 27. 404 unknown route, 405 wrong method, 422 malformed JSON body
    let (st, _, _) = send(
        &front_del_off,
        Method::GET,
        "/api/unknown-route",
        None,
        None,
        None,
        vec![],
        "n27a",
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, hdrs, _) = send(
        &front_del_off,
        Method::POST,
        "/api/health",
        None,
        None,
        None,
        vec![],
        "n27b",
    )
    .await;
    assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(hdrs.get("allow").and_then(|v| v.to_str().ok()), Some("GET"));
    let (st, _, _) = send(
        &front_del_off,
        Method::POST,
        "/api/file",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        b"not-json".to_vec(),
        "n27c",
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    // 28. DELETE /api/internal/tenant with DIARY_RUST_TENANT_DELETE=1 -> 200 + 410 tombstone (no Python child!)
    let (front_del_on, _) = standalone::build_front(&config_dir, &env, Some(0), true).unwrap();
    let (st, _, _) = send(
        &front_del_on,
        Method::GET,
        "/api/months",
        Some(UID_DELETE),
        None,
        None,
        vec![],
        "n28a",
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(data_root.join("users").join(UID_DELETE).is_dir());

    let (st, _, body) = send(
        &front_del_on,
        Method::DELETE,
        "/api/internal/tenant",
        Some(UID_DELETE),
        None,
        None,
        vec![],
        "n28b",
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "delete={}",
        String::from_utf8_lossy(&body)
    );
    assert!(!data_root.join("users").join(UID_DELETE).exists());

    // Subsequent request hits durable 24h tombstone -> 410 Gone
    let (st, _, _) = send(
        &front_del_on,
        Method::GET,
        "/api/months",
        Some(UID_DELETE),
        None,
        None,
        vec![],
        "n28c",
    )
    .await;
    assert_eq!(st, StatusCode::GONE);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn standalone_binary_starts_passes_healthcheck_and_exits_cleanly_on_sigterm() {
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let config_dir = tmp.path().join("config");
    std::fs::create_dir_all(&data_root).unwrap();
    let llm_url = start_mock_llm().await;
    write_test_config_dir(&config_dir, &llm_url, &data_root);

    // Pick a free ephemeral port
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);

    let mut child = Command::new(bin())
        .args([
            "--standalone",
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
        ])
        .current_dir(tmp.path())
        .env("DIARY_RUST_STANDALONE", "1")
        .env("DIARY_AUTH_TOKEN", AUTH_TOKEN)
        .env("DIARY_DATA_ROOT", &data_root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // Poll healthcheck up to 5s (should be <200ms)
    let mut ready = false;
    for _ in 0..50 {
        let hc = Command::new(bin())
            .arg("--healthcheck")
            .env("DIARY_PORT", port.to_string())
            .env("DIARY_AUTH_TOKEN", AUTH_TOKEN)
            .output()
            .unwrap();
        if hc.status.code() == Some(0) {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        ready,
        "standalone binary did not pass --healthcheck within 2.5s"
    );

    // Send SIGTERM and verify clean exit 0
    let pid = nix::unistd::Pid::from_raw(child.id() as i32);
    nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM).unwrap();
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(0), "expected clean SIGTERM exit 0");
}
