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

// ------------------------------------------------------------------ child processes (#3579)

/// Closes every descriptor but stdio, then `exec`s the arguments (same pid). The test process
/// can hold the build host's cargo slot lock on an inherited descriptor without CLOEXEC, and a
/// `noevia-diary` server that outlived a killed test kept that slot for days
/// (sbstndalton/noevia#3579). `unsafe` (a `pre_exec` hook) is forbidden in this workspace.
const CLOSE_FDS_THEN_EXEC: &str = r#"for fd in /proc/$$/fd/*; do fd=${fd##*/}; case $fd in 0|1|2) ;; *) eval "exec $fd>&-" ;; esac; done; exec "$@""#;
/// The longest a `--healthcheck` run may take before the test gives up on it (its own timeout is
/// `standalone::HEALTHCHECK_TIMEOUT`).
const PROBE_LIMIT: Duration = Duration::from_secs(10);
/// The longest a server may take to exit (a refusal, or a SIGTERM).
const EXIT_LIMIT: Duration = Duration::from_secs(60);

/// `program` with no inherited descriptor beyond stdio.
fn isolated(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new("bash");
    c.args(["-c", CLOSE_FDS_THEN_EXEC, "noevia-diary"])
        .arg(program);
    c
}

/// `noevia-diary` with no inherited descriptor beyond stdio.
fn diary() -> Command {
    isolated(bin())
}

/// The descriptors `ls /proc/self/fd` sees when started with fd 9 open without CLOEXEC (as the
/// build host's cargo slot lock is), through `isolated` or directly.
fn descriptors_with_fd9_open(through_isolated: bool, lock: &Path) -> Vec<String> {
    let mut c = Command::new("bash");
    c.args(["-c", r#"exec 9>"$1"; shift; exec "$@""#, "bash"])
        .arg(lock);
    if through_isolated {
        c.args(["bash", "-c", CLOSE_FDS_THEN_EXEC, "noevia-diary"]);
    }
    let out = c.args(["ls", "/proc/self/fd"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// sbstndalton/noevia#3579: a server child started by these tests no longer inherits the build
/// host's cargo slot lock (fd 9, no CLOEXEC); without `isolated` it would.
#[test]
fn spawned_children_inherit_no_descriptor_beyond_stdio() {
    let tmp = TempDir::new().unwrap();
    let lock = tmp.path().join("slot.lock");
    assert!(
        descriptors_with_fd9_open(false, &lock).contains(&"9".to_string()),
        "control: fd 9 is inherited without isolated"
    );
    let fds = descriptors_with_fd9_open(true, &lock);
    // 0-2 and the directory `ls` itself opens.
    assert!(
        fds.iter()
            .all(|fd| ["0", "1", "2", "3"].contains(&fd.as_str())),
        "{fds:?}"
    );
}

/// A spawned `noevia-diary` server: killed and reaped when dropped (a failed assertion never leaves
/// it running), and every wait on it bounded.
struct Server(std::process::Child);

impl Server {
    fn spawn(cmd: &mut Command) -> Self {
        Server(cmd.spawn().unwrap())
    }

    /// Its exit status within `limit`, polled without blocking the test's runtime (a
    /// current-thread test serves its mock model engine there); None while it still runs.
    async fn exit_within(&mut self, limit: Duration) -> Option<std::process::ExitStatus> {
        let deadline = std::time::Instant::now() + limit;
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                return Some(status);
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// SIGTERM, then its exit code within [`EXIT_LIMIT`] (None: still running, or killed).
    async fn terminate(&mut self) -> Option<i32> {
        let pid = nix::unistd::Pid::from_raw(self.0.id() as i32);
        nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM).unwrap();
        self.exit_within(EXIT_LIMIT).await.and_then(|s| s.code())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

/// One `noevia-diary --healthcheck` run against `port`, awaited rather than blocking the runtime
/// (the mock engine keeps answering meanwhile) and killed past [`PROBE_LIMIT`]: its exit code.
async fn healthcheck_probe(port: u16) -> Option<i32> {
    let mut cmd = diary();
    cmd.arg("--healthcheck")
        .env("DIARY_PORT", port.to_string())
        .env("DIARY_AUTH_TOKEN", AUTH_TOKEN)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut cmd = tokio::process::Command::from(cmd);
    cmd.kill_on_drop(true);
    let child = cmd.spawn().unwrap();
    match tokio::time::timeout(PROBE_LIMIT, child.wait_with_output()).await {
        Ok(Ok(out)) => out.status.code(),
        _ => None,
    }
}

/// Probes until `--healthcheck` passes or `limit` runs out.
async fn healthy_within(port: u16, limit: Duration) -> bool {
    let deadline = std::time::Instant::now() + limit;
    while std::time::Instant::now() < deadline {
        if healthcheck_probe(port).await == Some(0) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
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
    // Records are listed by id; earlier steps may have trashed other files (random ids).
    let trash_id = trash_json["records"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["id"].as_str())
        .find(|id| *id == trash_op_id)
        .expect("trashed record listed")
        .to_string();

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

    let mut child = Server::spawn(
        diary()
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
            .stderr(Stdio::null()),
    );

    // Should pass in well under a second; bounded so a failure fails fast.
    assert!(
        healthy_within(port, Duration::from_secs(30)).await,
        "standalone binary did not pass --healthcheck within 30s"
    );

    // Send SIGTERM and verify clean exit 0
    assert_eq!(
        child.terminate().await,
        Some(0),
        "expected clean SIGTERM exit 0"
    );
}

/// sbstndalton/noevia#3579: a model engine that accepts connections and never answers (loading,
/// wedged) must not make the diary fail its own health check. The chat and aux clients sit on
/// two such engines; `/api/health` used to wait a listing timeout for each, past the
/// `--healthcheck` probe's timeout, so the probe failed on every attempt.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn standalone_healthcheck_passes_while_the_model_engines_do_not_answer() {
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let config_dir = tmp.path().join("config");
    std::fs::create_dir_all(&data_root).unwrap();
    let llm_url = start_mock_llm().await;
    write_test_config_dir(&config_dir, &llm_url, &data_root);
    // Bound and never accepted: the kernel completes the connection, nothing ever answers.
    let chat_engine = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let aux_engine = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let cfg_path = config_dir.join("config.yaml");
    let cfg = std::fs::read_to_string(&cfg_path).unwrap();
    let cfg = cfg
        .replacen(
            &format!("llm:\n  base_url: {llm_url}\n"),
            &format!(
                "llm:\n  base_url: http://{}/v1\n",
                chat_engine.local_addr().unwrap()
            ),
            1,
        )
        .replacen(
            &format!("aux:\n    base_url: {llm_url}\n"),
            &format!(
                "aux:\n    base_url: http://{}/v1\n",
                aux_engine.local_addr().unwrap()
            ),
            1,
        );
    assert_eq!(
        cfg.matches(&llm_url).count(),
        1,
        "only the embedder stays: {cfg}"
    );
    std::fs::write(&cfg_path, cfg).unwrap();
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);
    let log = tmp.path().join("stalled.log");
    let mut child = Server::spawn(
        diary()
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
            .env_remove("DIARY_LEGACY_USER_ID")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log).unwrap()),
    );
    let mut listening = false;
    for _ in 0..600 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            listening = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let text = || std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        listening,
        "standalone binary did not listen; log: {}",
        text()
    );
    // Listening: the first probe already has to pass, and so does a second one.
    for attempt in 1..=2 {
        assert_eq!(
            healthcheck_probe(port).await,
            Some(0),
            "--healthcheck attempt {attempt} failed while the engines stall; log: {}",
            text()
        );
    }
    assert_eq!(child.terminate().await, Some(0), "log: {}", text());
    drop((chat_engine, aux_engine));
}

// ------------------------------------------------------------------ #3378 pre-flip-ON residuals

const UID_OWNER: &str = "22222222-2222-4222-8222-222222222201";
const UID_OWNER_LEGACY: &str = "22222222-2222-4222-8222-222222222202";
const UID_MALFORMED: &str = "22222222-2222-4222-8222-222222222203";
const UID_FTP: &str = "22222222-2222-4222-8222-222222222204";
const UID_EMPTY_DESC: &str = "22222222-2222-4222-8222-222222222205";
const UID_LOCAL_DESC: &str = "22222222-2222-4222-8222-222222222206";
const UID_UNKNOWN_PATH: &str = "22222222-2222-4222-8222-222222222207";
const UID_BACKUP: &str = "22222222-2222-4222-8222-222222222208";
const UID_NONOBJ: &str = "22222222-2222-4222-8222-222222222209";

fn nonce() -> String {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    format!(
        "x3378-{}",
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    )
}

/// A request with exactly the given headers (no bearer token or assertion added).
async fn send_raw(
    f: &std::sync::Arc<front::Front>,
    method: Method,
    uri: &str,
    headers: &[(&str, &str)],
    body: Vec<u8>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method.clone()).uri(uri);
    for (k, v) in headers {
        builder = builder.header(*k, *v);
    }
    let resp = front::public(f.clone(), builder.body(Body::from(body)).unwrap()).await;
    let status = resp.status();
    assert_ne!(
        status,
        StatusCode::MISDIRECTED_REQUEST,
        "421 on {method} {uri}"
    );
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn bearer() -> String {
    format!("Bearer {AUTH_TOKEN}")
}

fn base_env(data_root: &Path, ext: &str) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("DIARY_AUTH_TOKEN".into(), AUTH_TOKEN.into());
    env.insert(
        "DIARY_DATA_ROOT".into(),
        data_root.to_string_lossy().into_owned(),
    );
    env.insert("DIARY_EXTERNAL_SOURCES".into(), ext.into());
    env
}

fn user_root(data_root: &Path, uid: &str) -> PathBuf {
    data_root.join("users").join(uid)
}

fn active(data_root: &Path, uid: &str) -> bool {
    user_root(data_root, uid)
        .join("managed-diary.active")
        .is_file()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn standalone_legacy_user_and_tenant_key_never_500_or_421() {
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let config_dir = tmp.path().join("config");
    let ext_dir = tmp.path().join("external");
    std::fs::create_dir_all(&data_root).unwrap();
    std::fs::create_dir_all(&ext_dir).unwrap();
    let llm_url = start_mock_llm().await;
    write_test_config_dir(&config_dir, &llm_url, &data_root);
    let ext = ext_dir.to_string_lossy().into_owned();

    // The owner's diary is app-managed first (fresh activation, no legacy mapping yet).
    let plain = base_env(&data_root, &ext);
    let (f_plain, _) = standalone::build_front(&config_dir, &plain, Some(0), false).unwrap();
    let (st, _, _) = send(
        &f_plain,
        Method::GET,
        "/api/months",
        Some(UID_OWNER),
        None,
        None,
        vec![],
        &nonce(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(active(&data_root, UID_OWNER));

    // Production shape: DIARY_LEGACY_USER_ID + DIARY_TENANT_KEY.
    let mut prod = plain.clone();
    prod.insert("DIARY_TENANT_KEY".into(), TENANT_KEY.into());
    prod.insert("DIARY_LEGACY_USER_ID".into(), UID_OWNER.into());
    let (f, _) = standalone::build_front(&config_dir, &prod, Some(0), false).unwrap();
    let auth = bearer();
    let json_ct = ("content-type", "application/json");

    // Missing X-Cowork-User-ID: the unasserted legacy fallback is 401 on every tenant route.
    let append = serde_json::to_vec(&json!({
        "text": "legacy client note",
        "requestId": "cccccccc-cccc-4ccc-8ccc-cccccccccccc"
    }))
    .unwrap();
    let put = serde_json::to_vec(&json!({"path": "Notes/x.md", "content": "x", "version": null}))
        .unwrap();
    let import =
        serde_json::to_vec(&json!({"source_path": "/nonexistent/a.md", "rel_path": "a.md"}))
            .unwrap();
    let cases: Vec<(Method, &str, Vec<u8>)> = vec![
        (Method::GET, "/api/months", vec![]),
        (Method::GET, "/api/day?month=2026-03", vec![]),
        (Method::GET, "/api/files", vec![]),
        (Method::GET, "/api/storage-status", vec![]),
        (Method::GET, "/api/external-sources", vec![]),
        (Method::GET, "/api/workspace-trash", vec![]),
        (Method::GET, "/api/workspace-export", vec![]),
        (
            Method::POST,
            "/api/file",
            serde_json::to_vec(&json!({"path": "x.md"})).unwrap(),
        ),
        (Method::PUT, "/api/file", put.clone()),
        (
            Method::POST,
            "/api/directory",
            serde_json::to_vec(&json!({"path": "D"})).unwrap(),
        ),
        (Method::POST, "/api/entries/append", append.clone()),
        (Method::POST, "/api/external-sources/import", import.clone()),
        (
            Method::POST,
            "/v1/chat/completions",
            serde_json::to_vec(&json!({"messages": [{"role": "user", "content": "hi"}]})).unwrap(),
        ),
    ];
    for (m, uri, body) in &cases {
        let (st, v) = send_raw(
            &f,
            m.clone(),
            uri,
            &[("authorization", &auth), json_ct],
            body.clone(),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{m} {uri}: {v}");
        assert_eq!(v["detail"], json!("tenant assertion required"), "{m} {uri}");
    }
    // ... and without the bearer token, the route's own 401 comes first.
    let (st, v) = send_raw(&f, Method::GET, "/api/months", &[], vec![]).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(v, json!({"error": "unauthorized"}));
    let (st, v) = send_raw(&f, Method::GET, "/api/files", &[], vec![]).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(v, json!({"detail": "unauthorized"}));
    // Liveness probe without a tenant stays 200.
    let (st, _) = send_raw(
        &f,
        Method::GET,
        "/api/health",
        &[("authorization", &auth)],
        vec![],
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // A valid assertion for the legacy owner is served.
    let (st, _, body) = send(
        &f,
        Method::GET,
        "/api/months",
        Some(UID_OWNER),
        None,
        None,
        vec![],
        &nonce(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let (st, _, body) = send(
        &f,
        Method::POST,
        "/api/entries/append",
        Some(UID_OWNER),
        None,
        Some("application/json"),
        append.clone(),
        &nonce(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));

    // DIARY_TENANT_KEY unset: the header-less request IS the legacy owner (served, not 500).
    let mut open = plain.clone();
    open.insert("DIARY_LEGACY_USER_ID".into(), UID_OWNER.into());
    let (f_open, _) = standalone::build_front(&config_dir, &open, Some(0), false).unwrap();
    let (st, v) = send_raw(
        &f_open,
        Method::GET,
        "/api/months",
        &[("authorization", &auth)],
        vec![],
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = send_raw(
        &f_open,
        Method::GET,
        "/api/files",
        &[("authorization", &auth)],
        vec![],
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = send_raw(
        &f_open,
        Method::POST,
        "/api/entries/append",
        &[("authorization", &auth), json_ct],
        append.clone(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = send_raw(
        &f_open,
        Method::GET,
        "/api/workspace-trash",
        &[("authorization", &auth)],
        vec![],
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");

    // A legacy owner whose deployment corpus is not app-managed: a fixed 503, no state built.
    let mut legacy_unmanaged = prod.clone();
    legacy_unmanaged.insert("DIARY_LEGACY_USER_ID".into(), UID_OWNER_LEGACY.into());
    let (f_lu, _) =
        standalone::build_front(&config_dir, &legacy_unmanaged, Some(0), false).unwrap();
    for (m, uri, body, ct) in [
        (Method::GET, "/api/months", vec![], None),
        (Method::GET, "/api/files", vec![], None),
        (
            Method::PUT,
            "/api/file",
            put.clone(),
            Some("application/json"),
        ),
    ] {
        let (st, _, body) = send(
            &f_lu,
            m.clone(),
            uri,
            Some(UID_OWNER_LEGACY),
            None,
            ct,
            body,
            &nonce(),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::SERVICE_UNAVAILABLE,
            "{m} {uri}: {}",
            String::from_utf8_lossy(&body)
        );
    }
    assert!(!user_root(&data_root, UID_OWNER_LEGACY)
        .join("index.db")
        .exists());
    assert!(!active(&data_root, UID_OWNER_LEGACY));
    // Header-less + key: still 401 first.
    let (st, v) = send_raw(
        &f_lu,
        Method::GET,
        "/api/months",
        &[("authorization", &auth)],
        vec![],
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{v}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn standalone_storage_header_edge_cases_and_activation_parity() {
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let config_dir = tmp.path().join("config");
    let ext_dir = tmp.path().join("external");
    std::fs::create_dir_all(&data_root).unwrap();
    std::fs::create_dir_all(&ext_dir).unwrap();
    let llm_url = start_mock_llm().await;
    write_test_config_dir(&config_dir, &llm_url, &data_root);
    let mut env = base_env(&data_root, &ext_dir.to_string_lossy());
    env.insert("DIARY_TENANT_KEY".into(), TENANT_KEY.into());
    env.insert("DIARY_LEGACY_USER_ID".into(), UID_OWNER.into());
    let (f, _) = standalone::build_front(&config_dir, &env, Some(0), false).unwrap();

    // Malformed X-Cowork-Storage (not base64url / not JSON / JSON but not an object): 400 and
    // never an activation, on read, write and workspace routes alike.
    let not_b64 = "%%%not-base64%%%";
    let not_json = b64url_json(&json!("x")).replace("Ig", "!!");
    let non_object = b64url_json(&json!([1, 2, 3]));
    for (uid, storage) in [
        (UID_MALFORMED, not_b64),
        (UID_MALFORMED, not_json.as_str()),
        (UID_NONOBJ, non_object.as_str()),
    ] {
        for (m, uri, body, ct) in [
            (Method::GET, "/api/months", vec![], None),
            (Method::GET, "/api/files", vec![], None),
            (Method::GET, "/api/storage-status", vec![], None),
            (Method::GET, "/api/workspace-trash", vec![], None),
            (
                Method::PUT,
                "/api/file",
                serde_json::to_vec(&json!({"path": "a.md", "content": "a", "version": null}))
                    .unwrap(),
                Some("application/json"),
            ),
            (
                Method::POST,
                "/api/entries/append",
                serde_json::to_vec(&json!({
                    "text": "x",
                    "requestId": "dddddddd-dddd-4ddd-8ddd-dddddddddddd"
                }))
                .unwrap(),
                Some("application/json"),
            ),
        ] {
            let (st, _, b) = send(
                &f,
                m.clone(),
                uri,
                Some(uid),
                Some(storage),
                ct,
                body,
                &nonce(),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::BAD_REQUEST,
                "{m} {uri} storage={storage}: {}",
                String::from_utf8_lossy(&b)
            );
            let v: Value = serde_json::from_slice(&b).unwrap();
            assert_eq!(v["detail"], json!("invalid storage descriptor"));
        }
        assert!(
            !active(&data_root, uid),
            "malformed storage activated {uid}"
        );
        assert!(!user_root(&data_root, uid).join("index.db").exists());
    }
    // Malformed storage without credentials: auth first (401).
    let (st, _) = send_raw(
        &f,
        Method::GET,
        "/api/months",
        &[("x-cowork-storage", not_b64)],
        vec![],
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Unknown storage kind: Python never auto-activates it and serves the tenant's local corpus.
    let ftp = b64url_json(&json!({"kind": "ftp"}));
    let (st, _, b) = send(
        &f,
        Method::GET,
        "/api/months",
        Some(UID_FTP),
        Some(&ftp),
        None,
        vec![],
        &nonce(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    assert!(!active(&data_root, UID_FTP));
    let managed_kind = b64url_json(&json!({"kind": "managed"}));
    let (st, _, _) = send(
        &f,
        Method::GET,
        "/api/months",
        Some(UID_FTP),
        Some(&managed_kind),
        None,
        vec![],
        &nonce(),
    )
    .await;
    assert_ne!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!active(&data_root, UID_FTP));

    // `{}` and `{"kind":"local"}` are fresh local accounts: activated.
    for (uid, desc) in [
        (UID_EMPTY_DESC, json!({})),
        (UID_LOCAL_DESC, json!({"kind": "local"})),
    ] {
        let s = b64url_json(&desc);
        let (st, _, b) = send(
            &f,
            Method::GET,
            "/api/months",
            Some(uid),
            Some(&s),
            None,
            vec![],
            &nonce(),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "{desc}: {}",
            String::from_utf8_lossy(&b)
        );
        assert!(active(&data_root, uid), "{desc} did not activate");
    }

    // Unknown paths and wrong methods never build tenant state.
    for (m, uri) in [
        (Method::GET, "/api/does-not-exist"),
        (Method::POST, "/api/nope"),
        (Method::DELETE, "/api/months"),
        (Method::POST, "/api/health"),
    ] {
        let (st, _, _) = send(
            &f,
            m.clone(),
            uri,
            Some(UID_UNKNOWN_PATH),
            None,
            None,
            vec![],
            &nonce(),
        )
        .await;
        assert!(
            st == StatusCode::NOT_FOUND || st == StatusCode::METHOD_NOT_ALLOWED,
            "{m} {uri}: {st}"
        );
    }
    assert!(!user_root(&data_root, UID_UNKNOWN_PATH).exists());

    // Storage backup never initializes an empty diary (Python's backup route).
    let (st, _, b) = send(
        &f,
        Method::POST,
        "/api/storage-backup",
        Some(UID_BACKUP),
        None,
        Some("application/json"),
        b"{}".to_vec(),
        &nonce(),
    )
    .await;
    assert_ne!(
        st,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        String::from_utf8_lossy(&b)
    );
    assert!(!active(&data_root, UID_BACKUP));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn standalone_unresolvable_external_sources_answer_503_after_auth() {
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let config_dir = tmp.path().join("config");
    std::fs::create_dir_all(&data_root).unwrap();
    let llm_url = start_mock_llm().await;
    write_test_config_dir(&config_dir, &llm_url, &data_root);
    let mut env = base_env(&data_root, "~no-such-user-s6-3378/notes");
    env.insert("DIARY_TENANT_KEY".into(), TENANT_KEY.into());
    env.insert("DIARY_LEGACY_USER_ID".into(), UID_OWNER.into());
    let (f, _) = standalone::build_front(&config_dir, &env, Some(0), false).unwrap();

    let (st, _, b) = send(
        &f,
        Method::GET,
        "/api/external-sources",
        Some(UID_MANAGED),
        None,
        None,
        vec![],
        &nonce(),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        String::from_utf8_lossy(&b)
    );
    let v: Value = serde_json::from_slice(&b).unwrap();
    assert!(v["detail"].as_str().unwrap().contains("External"));
    let (st, _, b) = send(
        &f,
        Method::POST,
        "/api/external-sources/import",
        Some(UID_MANAGED),
        None,
        Some("application/json"),
        serde_json::to_vec(&json!({"source_path": "/nonexistent/a.md", "rel_path": "a.md"}))
            .unwrap(),
        &nonce(),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        String::from_utf8_lossy(&b)
    );
    // Auth, then tenant checks, before the 503.
    let (st, v) = send_raw(&f, Method::GET, "/api/external-sources", &[], vec![]).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{v}");
    let auth = bearer();
    let (st, v) = send_raw(
        &f,
        Method::GET,
        "/api/external-sources",
        &[("authorization", &auth)],
        vec![],
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{v}");
    assert_eq!(v["detail"], json!("tenant assertion required"));
    let (st, v) = send_raw(
        &f,
        Method::GET,
        "/api/external-sources",
        &[("authorization", &auth), ("x-cowork-user-id", "not-a-uuid")],
        vec![],
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{v}");

    // `~` without HOME resolves through the passwd entry of this process's uid (Python's
    // `pwd.getpwuid(os.getuid())`): scanned when that entry exists, else the same 503.
    let env_home = base_env(&data_root, "~/s6-3378-missing");
    let (f_home, _) = standalone::build_front(&config_dir, &env_home, Some(0), false).unwrap();
    let (st, _, b) = send(
        &f_home,
        Method::GET,
        "/api/external-sources",
        Some(UID_MANAGED),
        None,
        None,
        vec![],
        &nonce(),
    )
    .await;
    let v: Value = serde_json::from_slice(&b).unwrap();
    if passwd_has_own_uid() {
        assert_eq!(st, StatusCode::OK, "{v}");
        assert_eq!(v["configured"], json!(true), "{v}");
        assert_eq!(v["sources"][0]["exists"], json!(false), "{v}");
    } else {
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{v}");
    }
}

fn passwd_has_own_uid() -> bool {
    use std::os::unix::fs::MetadataExt;
    let uid = std::fs::metadata("/proc/self").map(|m| m.uid()).ok();
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    passwd.lines().any(|l| {
        let f: Vec<&str> = l.split(':').collect();
        f.len() >= 7 && f[2].parse::<u32>().ok() == uid
    })
}

fn write_yaml_ui(dir: &Path, port: u16, token: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("config.yaml"),
        format!("ui:\n  host: 127.0.0.1\n  port: {port}\n  auth_token: \"{token}\"\n"),
    )
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn healthcheck_reads_yaml_port_and_token_like_standalone() {
    let yaml_tok = "yaml-hc-secret-token-never-echo-3378";
    let app = Router::new().route(
        "/api/health",
        axum::routing::get(move |headers: axum::http::HeaderMap| async move {
            let auth = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            if auth == format!("Bearer {yaml_tok}") {
                (StatusCode::OK, r#"{"ok":true}"#)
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
    let tmp = TempDir::new().unwrap();

    // <cwd>/config/config.yaml (the --standalone default), no DIARY_PORT / DIARY_AUTH_TOKEN.
    write_yaml_ui(&tmp.path().join("config"), port, yaml_tok);
    let out = Command::new(bin())
        .arg("--healthcheck")
        .current_dir(tmp.path())
        .env_remove("DIARY_PORT")
        .env_remove("DIARY_AUTH_TOKEN")
        .env_remove("DIARY_CONFIG")
        .env_remove("DIARY_CONFIG_PATH")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // DIARY_CONFIG_PATH alias.
    let other = tmp.path().join("other");
    write_yaml_ui(&other, port, yaml_tok);
    let out = Command::new(bin())
        .arg("--healthcheck")
        .current_dir(&other)
        .env_remove("DIARY_PORT")
        .env_remove("DIARY_AUTH_TOKEN")
        .env_remove("DIARY_CONFIG")
        .env("DIARY_CONFIG_PATH", other.join("config.yaml"))
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Env wins over YAML (as for --standalone): a wrong env token fails without echoing either.
    let bad = "env-token-canary-3378";
    let out = Command::new(bin())
        .arg("--healthcheck")
        .current_dir(tmp.path())
        .env_remove("DIARY_PORT")
        .env("DIARY_AUTH_TOKEN", bad)
        .env_remove("DIARY_CONFIG")
        .env_remove("DIARY_CONFIG_PATH")
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains(bad) && !stderr.contains(yaml_tok),
        "{stderr}"
    );

    // A wrong YAML token fails without echo; a dead env port overrides the YAML port.
    let wrong = tmp.path().join("wrong");
    write_yaml_ui(&wrong.join("config"), port, "yaml-wrong-canary-3378");
    let out = Command::new(bin())
        .arg("--healthcheck")
        .current_dir(&wrong)
        .env_remove("DIARY_PORT")
        .env_remove("DIARY_AUTH_TOKEN")
        .env_remove("DIARY_CONFIG")
        .env_remove("DIARY_CONFIG_PATH")
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("yaml-wrong-canary-3378"));
    let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_port = dead.local_addr().unwrap().port();
    drop(dead);
    let out = Command::new(bin())
        .arg("--healthcheck")
        .current_dir(tmp.path())
        .env("DIARY_PORT", dead_port.to_string())
        .env_remove("DIARY_AUTH_TOKEN")
        .env_remove("DIARY_CONFIG")
        .env_remove("DIARY_CONFIG_PATH")
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains(yaml_tok), "{stderr}");

    // Unit view of the same resolution.
    let mut env = BTreeMap::new();
    let cfg = tmp.path().join("config");
    assert_eq!(
        standalone::healthcheck_target(&cfg, &env).unwrap(),
        (port, Some(yaml_tok.to_string()))
    );
    env.insert("DIARY_PORT".to_string(), "9123".to_string());
    env.insert("DIARY_AUTH_TOKEN".to_string(), " envtok ".to_string());
    assert_eq!(
        standalone::healthcheck_target(&cfg, &env).unwrap(),
        (9123, Some("envtok".to_string()))
    );
    env.insert("DIARY_PORT".to_string(), "secret-port-canary".to_string());
    let err = standalone::healthcheck_target(&cfg, &env).unwrap_err();
    assert!(!err.contains("secret-port-canary"));
    let empty = tmp.path().join("no-config-here");
    assert_eq!(
        standalone::healthcheck_target(&empty, &BTreeMap::new()).unwrap(),
        (8010, None)
    );
}

/// sbstndalton/noevia#3483, the real binary on loopback: a legacy owner signalled per request
/// (the legacy-owner request header: the web's migration.json owners; DIARY_LEGACY_USER_ID naming an unmanaged
/// tenant refuses startup since #3515) is answered 503 and only the first is logged; nothing in the
/// log names the account. Synthetic data only.
#[tokio::test]
async fn standalone_binary_logs_the_legacy_owner_at_startup_and_its_first_503() {
    use std::io::{Read, Write};
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let config_dir = tmp.path().join("config");
    std::fs::create_dir_all(&data_root).unwrap();
    let llm_url = start_mock_llm().await;
    write_test_config_dir(&config_dir, &llm_url, &data_root);
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = probe.local_addr().unwrap().port();
    drop(probe);
    let log = tmp.path().join("stderr.log");
    let mut child = Server::spawn(
        diary()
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
            .env_remove("DIARY_LEGACY_USER_ID")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log).unwrap()),
    );
    let get = |path: &str| -> u16 {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {AUTH_TOKEN}\r\nX-Cowork-User-ID: {UID_OWNER_LEGACY}\r\nX-Cowork-Legacy-Owner: 1\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out.split_whitespace().nth(1).unwrap().parse().unwrap()
    };
    let mut ready = false;
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "standalone binary did not listen");
    for path in ["/api/months", "/api/storage-status", "/api/months"] {
        assert_eq!(get(path), 503, "{path}");
    }
    assert_eq!(child.terminate().await, Some(0));
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(
        text.contains("legacy Diary owners (WebDAV storage, no app-managed marker) are not served"),
        "{text}"
    );
    assert_eq!(
        text.matches(standalone::LEGACY_OWNER_REFUSED_LOG).count(),
        1,
        "{text}"
    );
    assert!(!text.contains(UID_OWNER_LEGACY), "{text}");
    assert!(!user_root(&data_root, UID_OWNER_LEGACY)
        .join("index.db")
        .exists());
}

/// sbstndalton/noevia#3515, the real binary on loopback: the standalone Diary image starts
/// `noevia-diary --standalone` whatever the release kit's switch says, so the binary itself refuses
/// to start (exit 2, one log line, no account id, nothing listening, nothing written) while
/// DIARY_LEGACY_USER_ID names a tenant that is not on app-managed storage. A failed start is what the
/// release kit's health wait sees, so the release rolls back instead of serving that owner 503s.
/// Once the tenant is app-managed the same binary starts and serves. Synthetic data only.
#[tokio::test]
async fn standalone_binary_refuses_to_start_while_the_legacy_owner_is_not_app_managed() {
    let tmp = TempDir::new().unwrap();
    let data_root = tmp.path().join("data");
    let config_dir = tmp.path().join("config");
    std::fs::create_dir_all(&data_root).unwrap();
    let llm_url = start_mock_llm().await;
    write_test_config_dir(&config_dir, &llm_url, &data_root);
    let start = |port: u16, log: &std::path::Path, legacy: &str| {
        Server::spawn(
            diary()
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
                .env("DIARY_LEGACY_USER_ID", legacy)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(std::fs::File::create(log).unwrap()),
        )
    };
    let free_port = || {
        let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        probe.local_addr().unwrap().port()
    };

    // 1. Unmanaged legacy owner (any case; no tenant directory at all, then a WebDAV-era one
    //    with an index but no app-managed marker): refused, exit 2, never listening.
    for (i, with_dir) in [false, true].into_iter().enumerate() {
        if with_dir {
            let root = user_root(&data_root, UID_OWNER_LEGACY);
            std::fs::create_dir_all(root.join("corpus")).unwrap();
            std::fs::write(root.join("corpus").join("2026-01.md"), "qa synthetic\n").unwrap();
        }
        let port = free_port();
        let log = tmp.path().join(format!("refused-{i}.log"));
        let mut child = start(port, &log, &UID_OWNER_LEGACY.to_ascii_uppercase());
        // Generous: under a loaded parallel test run the binary can take seconds to load its config.
        let code = child.exit_within(EXIT_LIMIT).await.map(|st| st.code());
        if code.is_none() {
            let listening = std::net::TcpStream::connect(("127.0.0.1", port)).is_ok();
            drop(child);
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            assert!(
                code.is_some(),
                "standalone binary kept running with an unmanaged legacy owner (listening: {listening}); log: {text}"
            );
        }
        assert_eq!(code, Some(Some(2)), "exit code");
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
        let text = std::fs::read_to_string(&log).unwrap();
        assert_eq!(
            text.matches(standalone::LEGACY_OWNER_STARTUP_REFUSED)
                .count(),
            1,
            "{text}"
        );
        assert!(
            !text.to_ascii_lowercase().contains(UID_OWNER_LEGACY),
            "{text}"
        );
        assert!(!text.contains("standalone listening"), "{text}");
        assert!(!user_root(&data_root, UID_OWNER_LEGACY)
            .join("index.db")
            .exists());
        assert!(!active(&data_root, UID_OWNER_LEGACY));
    }

    // 2. The same owner once app-managed: the binary starts, answers its health check and exits
    //    cleanly on SIGTERM.
    std::fs::write(
        user_root(&data_root, UID_OWNER_LEGACY).join("managed-diary.active"),
        UID_OWNER_LEGACY,
    )
    .unwrap();
    let port = free_port();
    let log = tmp.path().join("managed.log");
    let mut child = start(port, &log, UID_OWNER_LEGACY);
    // Probes are awaited, not run blocking: this current-thread test serves the mock engine the
    // diary's /api/health lists, and a blocked runtime stalled it past the probe's timeout on
    // every attempt (sbstndalton/noevia#3579). Bounded, so a failure fails fast.
    let ready = healthy_within(port, Duration::from_secs(60)).await;
    let code = child.terminate().await;
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(ready, "managed legacy owner: did not start; log: {text}");
    assert_eq!(code, Some(0));
    assert!(!text.contains("refusing to start"), "{text}");
}
