//! Diary S2 contract, security, two-tenant isolation, idempotency, backup-effect,
//! concurrent-fence, forward-drain, and partial-failure tests for `DELETE /api/internal/tenant`
//! and `DIARY_RUST_WRITES=*`. Synthetic tenants and synthetic data only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use axum::body::Body;
use axum::http::{Request, Response};
use noevia_diary::front::{self, Front};
use serde_json::Value;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const KEY: &str = "synthetic-s2-tenant-key";
const TOKEN: &str = "synthetic-s2-service-token";
const CTL: &str = "synthetic-s2-control-token";
const SECRET: &str = "synthetic-s2-parent-secret";
const TENANT_A: &str = "11111111-1111-4111-8111-111111111111";
const TENANT_B: &str = "22222222-2222-4222-8222-222222222222";
const TENANT_GHOST: &str = "33333333-3333-4333-8333-333333333333";

fn seed_managed_tenant(root: &Path, uid: &str, files: &[(&str, &str)]) {
    let t = root.join("users").join(uid);
    std::fs::create_dir_all(&t).unwrap();
    let db = rusqlite::Connection::open(t.join("managed-diary.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE files(path TEXT PRIMARY KEY, data BLOB NOT NULL, version TEXT NOT NULL, updated REAL NOT NULL);
         CREATE TABLE directories(path TEXT PRIMARY KEY);
         CREATE TABLE workspace_imports(fingerprint TEXT PRIMARY KEY, destination TEXT NOT NULL);
         CREATE TABLE workspace_index_outbox(path TEXT PRIMARY KEY);
         CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE backups(destination TEXT PRIMARY KEY, generation INTEGER NOT NULL DEFAULT -1,
             last_success REAL, retry_at REAL NOT NULL DEFAULT 0, failures INTEGER NOT NULL DEFAULT 0, error TEXT);",
    )
    .unwrap();
    for (k, v) in [
        ("tenant", uid),
        ("active", "1"),
        ("generation", "1"),
        ("settings", "{}"),
    ] {
        db.execute("INSERT INTO meta VALUES (?,?)", [k, v]).unwrap();
    }
    for (p, d) in files {
        db.execute(
            "INSERT INTO files VALUES (?,?,'v1',1.0)",
            rusqlite::params![p, d.as_bytes()],
        )
        .unwrap();
    }
    let idx = rusqlite::Connection::open(t.join("managed-index.db")).unwrap();
    idx.execute_batch(
        "CREATE TABLE dirty_documents (document TEXT PRIMARY KEY);
         CREATE TABLE journal (id TEXT PRIMARY KEY, created_at TEXT NOT NULL, kind TEXT NOT NULL, payload TEXT NOT NULL,
             applied INTEGER NOT NULL DEFAULT 0, applied_at TEXT, attempts INTEGER NOT NULL DEFAULT 0, last_error TEXT);",
    )
    .unwrap();
    std::fs::write(t.join("managed-diary.active"), uid).unwrap();
}

fn child_config_with_opts(
    root: &Path,
    key: &str,
    writers: &[&str],
    index_enabled: bool,
    ext_sources: Option<&[&str]>,
) -> String {
    let mut cfg = serde_json::json!({
        "native_writers": writers,
        "port": 0,
        "control_token": CTL,
        "forward_secret": SECRET,
        "auth_token": TOKEN,
        "tenant_key": key,
        "data_root": root.to_str().unwrap(),
        "legacy_user_id": "",
        "corpus_write_impl": "rust",
        "native_routes": ["/api/health", "/api/months", "/api/files", "/api/file", "/api/day", "/api/storage-status"],
        "corpus": {
            "entry_layout": "daily",
            "entries_prefix": "Entries",
            "index_enabled": index_enabled,
            "month_file_template": "{year}-{month02}.md",
            "monthly_prefix": "",
            "index_file": "INDEX.md"
        },
        "llm": {
            "main": {
                "base_url": "http://127.0.0.1:9/v1",
                "chat_model": "chat-a",
                "setting_key": "LLM_CHAT_MODEL",
                "fallback_setting_key": "LLM_CHAT_FALLBACK_MODEL"
            },
            "aux": {
                "base_url": "http://127.0.0.1:9/v1",
                "chat_model": "aux-a",
                "setting_key": "LLM_AUX_MODEL",
                "fallback_setting_key": "LLM_AUX_FALLBACK_MODEL"
            },
            "aux_prefers_main": true,
            "configured": "chat-a"
        }
    });
    if let Some(sources) = ext_sources {
        cfg["external_sources"] = serde_json::json!(sources);
    }
    cfg.to_string()
}

#[derive(Clone, Debug)]
struct Seen {
    method: String,
    target: String,
}

type Log = Arc<Mutex<Vec<Seen>>>;
type EvictLog = Arc<Mutex<Vec<String>>>;

fn handle_stub_evict(req: &Request<Body>, evicted: &EvictLog) -> Option<Response<Body>> {
    if req.method() == axum::http::Method::POST && req.uri().path() == "/internal/tenant/evict" {
        let secret_ok = req
            .headers()
            .get(front::PARENT_HEADER)
            .is_some_and(|v| v.as_bytes() == SECRET.as_bytes());
        let evict_ok = req
            .headers()
            .get(noevia_diary::tenant_delete::EVICT_HEADER)
            .is_some_and(|v| v.as_bytes() == b"1");
        if !secret_ok || !evict_ok {
            return Some(
                Response::builder()
                    .status(401)
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"detail":"invalid tenant assertion"}"#))
                    .unwrap(),
            );
        }
        let q = req.uri().query().unwrap_or("");
        let uid = q
            .split('&')
            .find_map(|kv| kv.strip_prefix("tenant="))
            .unwrap_or("")
            .to_ascii_lowercase();
        evicted.lock().unwrap().push(uid);
        return Some(
            Response::builder()
                .status(200)
                .header("content-type", "application/json")
                .body(Body::from(r#"{"ok":true}"#))
                .unwrap(),
        );
    }
    None
}

async fn stub_child_with_evict() -> (u16, Log, EvictLog) {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let evicted: EvictLog = Arc::new(Mutex::new(Vec::new()));
    let l2 = log.clone();
    let e2 = evicted.clone();
    let router = axum::Router::new().fallback(move |req: Request<Body>| {
        let log = l2.clone();
        let evicted = e2.clone();
        async move {
            if let Some(resp) = handle_stub_evict(&req, &evicted) {
                return resp;
            }
            if req.uri().path() == "/api/internal/embedding"
                && req
                    .headers()
                    .get("x-cowork-user-id")
                    .is_some_and(|v| !v.is_empty())
            {
                return Response::builder()
                    .status(400)
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"error":"service-wide endpoint: no tenant"}"#,
                    ))
                    .unwrap();
            }
            log.lock().unwrap().push(Seen {
                method: req.method().to_string(),
                target: req.uri().to_string(),
            });
            Response::builder()
                .status(207)
                .header("content-type", "application/json")
                .header("x-noevia-diary-recovered", "1")
                .body(Body::from(r#"{"from":"child"}"#))
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (port, log, evicted)
}

async fn stub_child() -> (u16, Log) {
    let (port, log, _evicted) = stub_child_with_evict().await;
    (port, log)
}

async fn setup_front_opts(
    root: &Path,
    key: &str,
    writers: &[&str],
    tenant_delete: bool,
    index_enabled: bool,
    ext_sources: Option<&[&str]>,
) -> (Arc<Front>, Log) {
    let (port, log) = stub_child().await;
    let f = Arc::new(
        Front::new(CTL.into(), SECRET.into(), port)
            .with_tenant_delete(tenant_delete)
            .with_write_wait(Duration::from_millis(250)),
    );
    let cfg = noevia_diary::config::parse(&child_config_with_opts(
        root,
        key,
        writers,
        index_enabled,
        ext_sources,
    ))
    .unwrap();
    f.install(cfg).unwrap();
    (f, log)
}

async fn setup_front(
    root: &Path,
    key: &str,
    writers: &[&str],
    tenant_delete: bool,
) -> (Arc<Front>, Log) {
    setup_front_opts(root, key, writers, tenant_delete, false, None).await
}

fn signed_assertion(
    key: &str,
    uid: &str,
    method: &str,
    path: &str,
    body: &[u8],
    nonce: &str,
) -> String {
    let hash = noevia_diary::assertion::sha256_hex(body);
    let req = tenant_assertion::Request {
        key,
        user_id: uid,
        assertion: "",
        method,
        path,
        query: b"",
        body_hash: &hash,
        storage: "",
        legacy_owner: "",
        blocked: "",
        now: 0.0,
    };
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let hex_nonce: String = nonce
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let hex_nonce = format!("{hex_nonce:0>32}");
    tenant_assertion::sign(&req, ts, &hex_nonce[..32]).unwrap()
}

async fn send(
    f: &Arc<Front>,
    method: &str,
    path: &str,
    auth: Option<&str>,
    uid: Option<&str>,
    assertion: Option<&str>,
    body: &[u8],
) -> (u16, Value) {
    let mut b = Request::builder().method(method).uri(path);
    if let Some(tok) = auth {
        b = b.header("authorization", format!("Bearer {tok}"));
    }
    if let Some(u) = uid {
        b = b.header("x-cowork-user-id", u);
    }
    if let Some(a) = assertion {
        b = b.header("x-cowork-tenant-assertion", a);
    }
    if !body.is_empty() {
        b = b.header("content-type", "application/json");
    }
    let req = b.body(Body::from(body.to_vec())).unwrap();
    let resp = front::public(f.clone(), req).await;
    let status = resp.status().as_u16();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let val = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, val)
}

fn db_file_paths(root: &Path, uid: &str) -> Vec<(String, String)> {
    let db =
        rusqlite::Connection::open(root.join("users").join(uid).join("managed-diary.db")).unwrap();
    let mut stmt = db
        .prepare("SELECT path, CAST(data AS TEXT) FROM files ORDER BY path")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn process_refuses_invalid_switch_without_echoing_value() {
    let bin = env!("CARGO_BIN_EXE_noevia-diary");
    let secret_bad = "do-not-echo-this-invalid-switch-value";
    for args in [vec![], vec!["--main", "--", "true"]] {
        let out = std::process::Command::new(bin)
            .args(&args)
            .env("DIARY_RUST_TENANT_DELETE", secret_bad)
            .output()
            .unwrap();
        assert!(
            !out.status.success(),
            "must exit non-zero on invalid switch (args={args:?})"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("DIARY_RUST_TENANT_DELETE"),
            "stderr should name the switch: {stderr}"
        );
        assert!(
            !stderr.contains(secret_bad),
            "stderr must NOT echo the invalid value: {stderr}"
        );
    }
}

#[tokio::test]
async fn switch_off_forwards_delete_byte_identically_to_child() {
    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);
    let (f, log) = setup_front(dir.path(), "", &["*"], false).await;

    let (status, body) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(status, 207);
    assert_eq!(body, serde_json::json!({"from": "child"}));
    assert_eq!(log.lock().unwrap().len(), 1);
    assert_eq!(log.lock().unwrap()[0].method, "DELETE");
    assert_eq!(log.lock().unwrap()[0].target, "/api/internal/tenant");
    assert!(dir.path().join("users").join(TENANT_A).exists());
}

#[tokio::test]
async fn non_writer_tenant_declines_delete_to_child_even_when_switch_on() {
    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);
    seed_managed_tenant(dir.path(), TENANT_B, &[("context.md", "synthetic b")]);
    // Only TENANT_A is a native writer; TENANT_B is governed by Python's locks.
    let (f, log) = setup_front(dir.path(), "", &[TENANT_A], true).await;

    let (status, body) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_B),
        None,
        b"",
    )
    .await;
    assert_eq!(status, 207);
    assert_eq!(body, serde_json::json!({"from": "child"}));
    assert_eq!(log.lock().unwrap().len(), 1);
    assert!(dir.path().join("users").join(TENANT_B).exists());

    // Meanwhile TENANT_A IS deleted natively.
    let (status, body) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body, serde_json::json!({"ok": true}));
    assert!(!dir.path().join("users").join(TENANT_A).exists());
    assert!(dir.path().join("users").join(TENANT_B).exists());
}

#[tokio::test]
async fn auth_and_tenant_isolation_on_every_write_and_delete_route() {
    let dir = tempfile::tempdir().unwrap();
    let ext_dir = dir.path().join("ext");
    std::fs::create_dir_all(&ext_dir).unwrap();
    std::fs::write(ext_dir.join("note.md"), b"synthetic external").unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);
    seed_managed_tenant(dir.path(), TENANT_B, &[("context.md", "synthetic b")]);
    // Seed a pending backup intent on TENANT_B to also prove unauthenticated writes get 401 (never 503).
    {
        let db = rusqlite::Connection::open(
            dir.path()
                .join("users")
                .join(TENANT_B)
                .join("managed-diary.db"),
        )
        .unwrap();
        db.execute(
            "INSERT INTO meta(key, value) VALUES ('backup_effect_pending', 'tok-unauth')",
            [],
        )
        .unwrap();
    }
    let ext_str = ext_dir.to_str().unwrap();
    let (f, log) = setup_front_opts(dir.path(), KEY, &["*"], true, false, Some(&[ext_str])).await;

    // 1. DELETE without assertion -> 401
    let (s, _) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(s, 401);
    assert!(dir.path().join("users").join(TENANT_A).exists());

    // 2. DELETE with wrong bearer token even with valid assertion -> 401 {"error":"unauthorized"}
    let a1 = signed_assertion(
        KEY,
        TENANT_A,
        "DELETE",
        "/api/internal/tenant",
        b"",
        "n0000001",
    );
    let (s, body) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some("wrong-token"),
        Some(TENANT_A),
        Some(&a1),
        b"",
    )
    .await;
    assert_eq!(s, 401);
    assert_eq!(body, serde_json::json!({"error": "unauthorized"}));
    assert!(dir.path().join("users").join(TENANT_A).exists());

    // 3. DELETE with missing user id -> 400 {"error":"invalid user"}
    let (s, body) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        None,
        None,
        b"",
    )
    .await;
    assert_eq!(s, 400);
    assert_eq!(body, serde_json::json!({"error": "invalid user"}));

    // 4. DELETE with path-traversal user id -> 400/401, never touches disk
    let a_bad_uid = signed_assertion(
        KEY,
        "../other",
        "DELETE",
        "/api/internal/tenant",
        b"",
        "n0000002",
    );
    let (s, _) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some("../other"),
        Some(&a_bad_uid),
        b"",
    )
    .await;
    assert!(s == 400 || s == 401);

    // 5. DELETE with Tenant A's assertion targeting Tenant B -> 401 (cross-tenant blocked!)
    let a_for_a = signed_assertion(
        KEY,
        TENANT_A,
        "DELETE",
        "/api/internal/tenant",
        b"",
        "n0000003",
    );
    let (s, _) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_B),
        Some(&a_for_a),
        b"",
    )
    .await;
    assert_eq!(s, 401);
    assert!(dir.path().join("users").join(TENANT_B).exists());

    // 6. EVERY write route must reject:
    //    (a) cross-tenant assertion (Tenant A's signature against Tenant B -> 401)
    //    (b) bad bearer token even with valid assertion and pending backup intent (-> 401, never 503!)
    let write_cases: &[(&str, &str, &[u8])] = &[
        (
            "PUT",
            "/api/file",
            br#"{"path":"context.md","content":"hijack","version":null}"#,
        ),
        ("POST", "/api/directory", br#"{"path":"HijackDir"}"#),
        (
            "POST",
            "/api/entries/append",
            br#"{"text":"hijack entry","requestId":"bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"}"#,
        ),
        (
            "POST",
            "/api/entries/edit",
            br#"{"xid":"11111111","me":"hijack edit","assistant":""}"#,
        ),
        (
            "POST",
            "/api/external-sources/import",
            br#"{"source_path":"/tmp/ext","rel_path":"note.md"}"#,
        ),
        ("POST", "/api/storage-backup", b"{}"),
    ];
    for (i, (method, path, body)) in write_cases.iter().enumerate() {
        let a_cross = signed_assertion(KEY, TENANT_A, method, path, body, &format!("xc{i:06}"));
        let (s, _) = send(
            &f,
            method,
            path,
            Some(TOKEN),
            Some(TENANT_B),
            Some(&a_cross),
            body,
        )
        .await;
        assert_eq!(
            s, 401,
            "cross-tenant assertion must be rejected on {method} {path}"
        );

        let a_valid_b = signed_assertion(KEY, TENANT_B, method, path, body, &format!("bt{i:06}"));
        let (s, _) = send(
            &f,
            method,
            path,
            Some("wrong-token"),
            Some(TENANT_B),
            Some(&a_valid_b),
            body,
        )
        .await;
        assert_eq!(
            s, 401,
            "wrong bearer token must return 401 (never 503 backup leak) on {method} {path}"
        );
    }

    // Tenant B content completely untouched; child saw 0 requests.
    assert_eq!(
        db_file_paths(dir.path(), TENANT_B),
        vec![("context.md".to_string(), "synthetic b".to_string())]
    );
    assert!(log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn two_tenant_write_delete_isolation_health_and_idempotency() {
    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "initial a")]);
    seed_managed_tenant(dir.path(), TENANT_B, &[("context.md", "initial b")]);
    let (f, log) = setup_front(dir.path(), KEY, &["*"], true).await;

    // Seed in-memory sessions for both tenants.
    f.app().unwrap().sessions.get(TENANT_A, "sess-1");
    f.app().unwrap().sessions.get(TENANT_B, "sess-1");
    assert_eq!(f.app().unwrap().sessions.len(), 2);

    // Native writes for BOTH tenants under DIARY_RUST_WRITES=*.
    let body_a = br#"{"path":"note-a.md","content":"updated synthetic A","version":null}"#;
    let a_a = signed_assertion(KEY, TENANT_A, "PUT", "/api/file", body_a, "w0000001");
    let (s, _) = send(
        &f,
        "PUT",
        "/api/file",
        Some(TOKEN),
        Some(TENANT_A),
        Some(&a_a),
        body_a,
    )
    .await;
    assert_eq!(s, 200);

    let body_b = br#"{"path":"note-b.md","content":"updated synthetic B","version":null}"#;
    let a_b = signed_assertion(KEY, TENANT_B, "PUT", "/api/file", body_b, "w0000002");
    let (s, _) = send(
        &f,
        "PUT",
        "/api/file",
        Some(TOKEN),
        Some(TENANT_B),
        Some(&a_b),
        body_b,
    )
    .await;
    assert_eq!(s, 200);

    let dir_a = br#"{"path":"FolderA"}"#;
    let a_da = signed_assertion(KEY, TENANT_A, "POST", "/api/directory", dir_a, "w0000003");
    let (s, _) = send(
        &f,
        "POST",
        "/api/directory",
        Some(TOKEN),
        Some(TENANT_A),
        Some(&a_da),
        dir_a,
    )
    .await;
    assert_eq!(s, 200);

    let append_b =
        br#"{"text":"synthetic entry B","requestId":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"}"#;
    let a_ab = signed_assertion(
        KEY,
        TENANT_B,
        "POST",
        "/api/entries/append",
        append_b,
        "w0000004",
    );
    let (s, _) = send(
        &f,
        "POST",
        "/api/entries/append",
        Some(TOKEN),
        Some(TENANT_B),
        Some(&a_ab),
        append_b,
    )
    .await;
    assert_eq!(s, 200);

    let backup_b = b"{}";
    let a_bb = signed_assertion(
        KEY,
        TENANT_B,
        "POST",
        "/api/storage-backup",
        backup_b,
        "w0000005",
    );
    let (s, b_bk) = send(
        &f,
        "POST",
        "/api/storage-backup",
        Some(TOKEN),
        Some(TENANT_B),
        Some(&a_bb),
        backup_b,
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(b_bk["mode"], "managed");

    // Zero writes went to Python child!
    assert!(log.lock().unwrap().is_empty());

    // Snapshot Tenant B's stored files BEFORE deleting Tenant A.
    let b_before = db_file_paths(dir.path(), TENANT_B);
    assert!(b_before
        .iter()
        .any(|(p, c)| p == "note-b.md" && c == "updated synthetic B"));

    // Delete Tenant A natively.
    let a_del = signed_assertion(
        KEY,
        TENANT_A,
        "DELETE",
        "/api/internal/tenant",
        b"",
        "d0000001",
    );
    let (s, body) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        Some(&a_del),
        b"",
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(body, serde_json::json!({"ok": true}));
    assert!(
        log.lock().unwrap().is_empty(),
        "delete must be served natively"
    );

    // Tenant A's directory is gone; Tenant B's directory & rows are 100% untouched.
    assert!(!dir.path().join("users").join(TENANT_A).exists());
    assert!(dir.path().join("users").join(TENANT_B).exists());
    assert_eq!(db_file_paths(dir.path(), TENANT_B), b_before);

    // Tenant A's session evicted; Tenant B's session intact.
    assert_eq!(f.app().unwrap().sessions.len(), 1);

    // Subsequent authenticated write, read, backup, workspace-ops for deleted Tenant A -> 410 Gone
    // (never hits child, never recreates dir).
    let a_after = signed_assertion(KEY, TENANT_A, "PUT", "/api/file", body_a, "d0000002");
    let (s, body) = send(
        &f,
        "PUT",
        "/api/file",
        Some(TOKEN),
        Some(TENANT_A),
        Some(&a_after),
        body_a,
    )
    .await;
    assert_eq!(s, 410);
    assert_eq!(body, serde_json::json!({"detail": "tenant deleted"}));
    assert!(!dir.path().join("users").join(TENANT_A).exists());

    let a_read = signed_assertion(KEY, TENANT_A, "GET", "/api/files", b"", "d0000003");
    let (s, body) = send(
        &f,
        "GET",
        "/api/files",
        Some(TOKEN),
        Some(TENANT_A),
        Some(&a_read),
        b"",
    )
    .await;
    assert_eq!(s, 410);
    assert_eq!(body, serde_json::json!({"detail": "tenant deleted"}));

    let a_bk = signed_assertion(
        KEY,
        TENANT_A,
        "POST",
        "/api/storage-backup",
        b"{}",
        "d0000003b",
    );
    let (s, body) = send(
        &f,
        "POST",
        "/api/storage-backup",
        Some(TOKEN),
        Some(TENANT_A),
        Some(&a_bk),
        b"{}",
    )
    .await;
    assert_eq!(s, 410);
    assert_eq!(body, serde_json::json!({"detail": "tenant deleted"}));

    // GET /api/health for deleted Tenant A -> 200 probe-level health WITHOUT tenant detail,
    // NEVER forwarded to child, NEVER recreates dir!
    let a_hlth = signed_assertion(KEY, TENANT_A, "GET", "/api/health", b"", "d0000003c");
    let (s, body) = send(
        &f,
        "GET",
        "/api/health",
        Some(TOKEN),
        Some(TENANT_A),
        Some(&a_hlth),
        b"",
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(body["ok"], true);
    assert!(body.get("retrieval").is_none());
    assert!(!dir.path().join("users").join(TENANT_A).exists());
    assert!(
        log.lock().unwrap().is_empty(),
        "tombstoned tenant must never reach child"
    );

    // Unauthenticated requests for deleted Tenant A -> route-accurate 401 (never leaks tombstone).
    let a_unauth_files = signed_assertion(KEY, TENANT_A, "GET", "/api/files", b"", "d0000004");
    let (s, body) = send(
        &f,
        "GET",
        "/api/files",
        Some("wrong"),
        Some(TENANT_A),
        Some(&a_unauth_files),
        b"",
    )
    .await;
    assert_eq!(s, 401);
    assert_eq!(body, serde_json::json!({"detail": "unauthorized"}));

    let chat_body = br#"{"messages":[{"role":"user","content":"hi"}]}"#;
    let a_unauth_chat = signed_assertion(
        KEY,
        TENANT_A,
        "POST",
        "/v1/chat/completions",
        chat_body,
        "d0000004b",
    );
    let (s, body) = send(
        &f,
        "POST",
        "/v1/chat/completions",
        Some("wrong"),
        Some(TENANT_A),
        Some(&a_unauth_chat),
        chat_body,
    )
    .await;
    assert_eq!(s, 401);
    assert_eq!(
        body,
        serde_json::json!({"error": {"message": "unauthorized", "type": "auth_error"}})
    );

    // Tenant B continues writing natively after Tenant A's deletion.
    let body_b2 = br#"{"path":"note-b2.md","content":"still alive B","version":null}"#;
    let a_b2 = signed_assertion(KEY, TENANT_B, "PUT", "/api/file", body_b2, "d0000005");
    let (s, _) = send(
        &f,
        "PUT",
        "/api/file",
        Some(TOKEN),
        Some(TENANT_B),
        Some(&a_b2),
        body_b2,
    )
    .await;
    assert_eq!(s, 200);
    assert!(db_file_paths(dir.path(), TENANT_B)
        .iter()
        .any(|(p, c)| p == "note-b2.md" && c == "still alive B"));

    // Idempotent repeat DELETE on Tenant A -> 200 {"ok":true}.
    let a_del2 = signed_assertion(
        KEY,
        TENANT_A,
        "DELETE",
        "/api/internal/tenant",
        b"",
        "d0000006",
    );
    let (s, body) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        Some(&a_del2),
        b"",
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(body, serde_json::json!({"ok": true}));

    // Idempotent DELETE on a never-existent UUID -> 200 {"ok":true}.
    let a_ghost = signed_assertion(
        KEY,
        TENANT_GHOST,
        "DELETE",
        "/api/internal/tenant",
        b"",
        "d0000007",
    );
    let (s, body) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_GHOST),
        Some(&a_ghost),
        b"",
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(body, serde_json::json!({"ok": true}));
    assert!(!dir.path().join("users").join(TENANT_GHOST).exists());
}

#[tokio::test]
async fn delete_succeeds_even_with_diary_index_enabled_true() {
    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);
    let (f, log) = setup_front_opts(dir.path(), "", &["*"], true, true, None).await;

    let (s, body) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(body, serde_json::json!({"ok": true}));
    assert!(!dir.path().join("users").join(TENANT_A).exists());
    assert!(log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn backup_effect_pending_pauses_delete_without_tombstoning() {
    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);
    {
        let db = rusqlite::Connection::open(
            dir.path()
                .join("users")
                .join(TENANT_A)
                .join("managed-diary.db"),
        )
        .unwrap();
        db.execute(
            "INSERT INTO meta(key, value) VALUES ('backup_effect_pending', 'tok-1')",
            [],
        )
        .unwrap();
    }
    let (f, _) = setup_front(dir.path(), "", &["*"], true).await;

    let (s, body) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(s, 503);
    assert!(body["detail"]
        .as_str()
        .unwrap_or("")
        .contains("backup settlement is uncertain"));
    assert!(dir.path().join("users").join(TENANT_A).exists());
    assert!(!f.app().unwrap().writers.is_deleted_natively(TENANT_A));

    // Clear intent -> delete now succeeds.
    {
        let db = rusqlite::Connection::open(
            dir.path()
                .join("users")
                .join(TENANT_A)
                .join("managed-diary.db"),
        )
        .unwrap();
        db.execute("DELETE FROM meta WHERE key = 'backup_effect_pending'", [])
            .unwrap();
    }

    let (s, body) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(body, serde_json::json!({"ok": true}));
    assert!(!dir.path().join("users").join(TENANT_A).exists());
}

#[tokio::test]
async fn concurrent_write_lease_blocks_delete_until_released_or_busy() {
    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);
    let (f, _) = setup_front(dir.path(), "", &["*"], true).await;

    // 1. Hold writer lease past write_wait (250ms) -> delete returns 503 Busy without tombstoning.
    let lease = f
        .app()
        .unwrap()
        .writers
        .lease_acquire(TENANT_A, Duration::from_secs(1))
        .unwrap();
    let (s, _) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(s, 503);
    assert!(dir.path().join("users").join(TENANT_A).exists());
    assert!(!f.app().unwrap().writers.is_deleted_natively(TENANT_A));
    f.app().unwrap().writers.lease_release(lease);

    // 2. Hold writer lease briefly (60ms) -> delete waits, then succeeds cleanly.
    let lease2 = f
        .app()
        .unwrap()
        .writers
        .lease_acquire(TENANT_A, Duration::from_secs(1))
        .unwrap();
    let app2 = f.app().unwrap().clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(60)).await;
        app2.writers.lease_release(lease2);
    });
    let (s, body) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(body, serde_json::json!({"ok": true}));
    assert!(!dir.path().join("users").join(TENANT_A).exists());
}

#[tokio::test]
async fn in_flight_child_forward_drains_before_delete_without_deadlock() {
    // Prove that a forwarded request in flight to the Python child (e.g. POST /api/workspace-ops
    // that acquires a Rust writer lease and touches users/<uid>) completes BEFORE native delete
    // removes users/<uid>, without deadlocking on the writer slot, and leaves ZERO resurrected files.
    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);
    let root_for_child = dir.path().to_path_buf();
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let entered2 = entered.clone();
    let release2 = release.clone();
    let front_slot: Arc<Mutex<Option<Arc<Front>>>> = Arc::new(Mutex::new(None));
    let front_slot2 = front_slot.clone();

    let evicted: EvictLog = Arc::new(Mutex::new(Vec::new()));
    let evicted2 = evicted.clone();
    let router = axum::Router::new().fallback(move |req: Request<Body>| {
        let entered = entered2.clone();
        let release = release2.clone();
        let root = root_for_child.clone();
        let front_slot = front_slot2.clone();
        let evicted = evicted2.clone();
        async move {
            if let Some(resp) = handle_stub_evict(&req, &evicted) {
                return resp;
            }
            entered.notify_one();
            release.notified().await;
            // Simulate Python acquiring a writer lease and writing a file inside users/<TENANT_A>
            // while DELETE is already waiting to drain this forward!
            let f = front_slot.lock().unwrap().clone().unwrap();
            let lease = f
                .app()
                .unwrap()
                .writers
                .lease_acquire(TENANT_A, Duration::from_millis(500))
                .expect(
                    "in-flight child must NOT deadlock acquiring writer lease while delete drains",
                );
            std::fs::write(root.join("users").join(TENANT_A).join("late.tmp"), b"late").unwrap();
            f.app().unwrap().writers.lease_release(lease);
            Response::builder()
                .status(200)
                .header("content-type", "application/json")
                .body(Body::from(r#"{"ok":true}"#))
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });

    let f = Arc::new(
        Front::new(CTL.into(), SECRET.into(), port)
            .with_tenant_delete(true)
            .with_write_wait(Duration::from_secs(2)),
    );
    let cfg =
        noevia_diary::config::parse(&child_config_with_opts(dir.path(), "", &["*"], false, None))
            .unwrap();
    f.install(cfg).unwrap();
    *front_slot.lock().unwrap() = Some(f.clone());

    // Start an in-flight forwarded request (POST /api/workspace-ops is Python-forwarded).
    let f_fwd = f.clone();
    let fwd_task = tokio::spawn(async move {
        send(
            &f_fwd,
            "POST",
            "/api/workspace-ops",
            Some(TOKEN),
            Some(TENANT_A),
            None,
            b"{}",
        )
        .await
    });
    entered.notified().await;

    // Start native DELETE while the child forward is in flight.
    let f_del = f.clone();
    let del_task = tokio::spawn(async move {
        send(
            &f_del,
            "DELETE",
            "/api/internal/tenant",
            Some(TOKEN),
            Some(TENANT_A),
            None,
            b"",
        )
        .await
    });

    // Give DELETE a moment to enter drain; start a second forwarded request that must wait and get 410.
    tokio::time::sleep(Duration::from_millis(40)).await;
    let f_after = f.clone();
    let after_task = tokio::spawn(async move {
        send(
            &f_after,
            "GET",
            "/api/workspace-trash",
            Some(TOKEN),
            Some(TENANT_A),
            None,
            b"",
        )
        .await
    });

    // Now let the in-flight child request acquire its lease, write late.tmp, and return.
    tokio::time::sleep(Duration::from_millis(30)).await;
    release.notify_one();

    let (s_fwd, _) = fwd_task.await.unwrap();
    let (s_del, body_del) = del_task.await.unwrap();
    let (s_after, body_after) = after_task.await.unwrap();

    assert_eq!(s_fwd, 200);
    assert_eq!(s_del, 200);
    assert_eq!(body_del, serde_json::json!({"ok": true}));
    assert_eq!(s_after, 410);
    assert_eq!(body_after, serde_json::json!({"detail": "tenant deleted"}));
    // Directory (including late.tmp written by the drained child!) must be completely gone!
    assert!(!dir.path().join("users").join(TENANT_A).exists());
}

#[cfg(unix)]
#[tokio::test]
async fn partial_failure_keeps_tombstone_and_allows_idempotent_retry() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);
    let tenant_dir = dir.path().join("users").join(TENANT_A);
    let locked_sub = tenant_dir.join("locked-sub");
    std::fs::create_dir_all(&locked_sub).unwrap();
    std::fs::write(locked_sub.join("file.txt"), b"synthetic").unwrap();
    std::fs::set_permissions(&locked_sub, std::fs::Permissions::from_mode(0o500)).unwrap();

    let (f, _) = setup_front(dir.path(), "", &["*"], true).await;
    let (s, _) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;

    let _ = std::fs::set_permissions(&locked_sub, std::fs::Permissions::from_mode(0o700));

    if s == 500 {
        let (s_read, body_read) = send(
            &f,
            "GET",
            "/api/files",
            Some(TOKEN),
            Some(TENANT_A),
            None,
            b"",
        )
        .await;
        assert_eq!(s_read, 410);
        assert_eq!(body_read, serde_json::json!({"detail": "tenant deleted"}));

        let (s_retry, body_retry) = send(
            &f,
            "DELETE",
            "/api/internal/tenant",
            Some(TOKEN),
            Some(TENANT_A),
            None,
            b"",
        )
        .await;
        assert_eq!(s_retry, 200);
        assert_eq!(body_retry, serde_json::json!({"ok": true}));
        assert!(!tenant_dir.exists());
    } else {
        assert_eq!(s, 200);
        assert!(!tenant_dir.exists());
    }
}

// ------------------------------------------------------------------ S2b blocker & residual tests

#[tokio::test]
async fn streaming_chat_response_body_drains_before_native_delete_and_early_drop_unblocks() {
    use http_body_util::BodyExt;

    // Part A: streaming SSE POST /v1/chat/completions holds ForwardGuard until body EOF.
    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);
    let root_for_child = dir.path().to_path_buf();
    let stream_started = Arc::new(tokio::sync::Notify::new());
    let stream_finish = Arc::new(tokio::sync::Notify::new());
    let stream_started2 = stream_started.clone();
    let stream_finish2 = stream_finish.clone();
    let front_slot: Arc<Mutex<Option<Arc<Front>>>> = Arc::new(Mutex::new(None));
    let front_slot2 = front_slot.clone();
    let evicted: EvictLog = Arc::new(Mutex::new(Vec::new()));
    let evicted2 = evicted.clone();

    let router = axum::Router::new().fallback(move |req: Request<Body>| {
        let stream_started = stream_started2.clone();
        let stream_finish = stream_finish2.clone();
        let root = root_for_child.clone();
        let front_slot = front_slot2.clone();
        let evicted = evicted2.clone();
        async move {
            if let Some(resp) = handle_stub_evict(&req, &evicted) {
                return resp;
            }
            let (tx, mut rx) =
                tokio::sync::mpsc::channel::<Result<axum::body::Bytes, std::io::Error>>(4);
            // Send first SSE chunk immediately so headers arrive at front::forward right away!
            let _ = tx
                .send(Ok(axum::body::Bytes::from_static(
                    b"data: {\"type\":\"status\"}\n\n",
                )))
                .await;
            tokio::spawn(async move {
                stream_started.notify_one();
                stream_finish.notified().await;
                // Simulate Python exchange_stream running _recover_state/_run_exchange AFTER 200
                // headers were sent, while DELETE is waiting to drain the stream!
                let f = front_slot.lock().unwrap().clone().unwrap();
                let lease = f
                    .app()
                    .unwrap()
                    .writers
                    .lease_acquire(TENANT_A, Duration::from_millis(500))
                    .expect("streaming child must acquire lease while DELETE drains stream");
                std::fs::write(
                    root.join("users").join(TENANT_A).join("streamed.tmp"),
                    b"from-sse",
                )
                .unwrap();
                f.app().unwrap().writers.lease_release(lease);
                let _ = tx
                    .send(Ok(axum::body::Bytes::from_static(
                        b"data: {\"type\":\"done\"}\n\n",
                    )))
                    .await;
                // Dropping tx closes the stream (EOF).
            });
            let stream = futures_util::stream::poll_fn(move |cx| rx.poll_recv(cx));
            Response::builder()
                .status(200)
                .header("content-type", "text/event-stream")
                .body(Body::from_stream(stream))
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });

    let f = Arc::new(
        Front::new(CTL.into(), SECRET.into(), port)
            .with_tenant_delete(true)
            .with_write_wait(Duration::from_secs(2)),
    );
    let cfg =
        noevia_diary::config::parse(&child_config_with_opts(dir.path(), "", &["*"], false, None))
            .unwrap();
    f.install(cfg).unwrap();
    *front_slot.lock().unwrap() = Some(f.clone());

    // Start streaming chat request and receive 200 headers + first chunk, keeping body open.
    let req = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("x-cowork-user-id", TENANT_A)
        .header("content-type", "application/json")
        .body(Body::from(
            br#"{"stream":true,"diary_events":true,"messages":[{"role":"user","content":"hi"}]}"#
                .to_vec(),
        ))
        .unwrap();
    let resp = front::public(f.clone(), req).await;
    assert_eq!(resp.status().as_u16(), 200);
    let mut body = resp.into_body();
    let first = body.frame().await.unwrap().unwrap().into_data().unwrap();
    assert!(std::str::from_utf8(&first).unwrap().contains("status"));
    stream_started.notified().await;

    // Now start native DELETE while the response stream is still open!
    let f_del = f.clone();
    let mut del_task = tokio::spawn(async move {
        send(
            &f_del,
            "DELETE",
            "/api/internal/tenant",
            Some(TOKEN),
            Some(TENANT_A),
            None,
            b"",
        )
        .await
    });

    // DELETE MUST stay blocked while the response body stream is open!
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(
        !del_task.is_finished(),
        "DELETE must NOT complete while streaming response body is still open"
    );
    assert!(
        dir.path().join("users").join(TENANT_A).exists(),
        "users/<uid> must NOT be removed while stream is still open"
    );
    assert!(
        evicted.lock().unwrap().is_empty(),
        "child must NOT be evicted while stream is still open"
    );

    // Let the stream write streamed.tmp and reach EOF.
    stream_finish.notify_one();
    let second = body.frame().await.unwrap().unwrap().into_data().unwrap();
    assert!(std::str::from_utf8(&second).unwrap().contains("done"));
    assert!(body.frame().await.is_none(), "body should reach EOF");

    // Now DELETE must drain, evict child, remove users/<uid> (including streamed.tmp!), and succeed.
    let (s_del, body_del) = (&mut del_task).await.unwrap();
    assert_eq!(s_del, 200);
    assert_eq!(body_del, serde_json::json!({"ok": true}));
    assert_eq!(evicted.lock().unwrap().as_slice(), &[TENANT_A.to_string()]);
    assert!(!dir.path().join("users").join(TENANT_A).exists());

    // Part B: early client disconnect (dropping body before EOF) releases ForwardGuard so DELETE unblocks.
    seed_managed_tenant(dir.path(), TENANT_B, &[("context.md", "synthetic b")]);
    let req_b = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("x-cowork-user-id", TENANT_B)
        .header("content-type", "application/json")
        .body(Body::from(
            br#"{"stream":true,"diary_events":true,"messages":[{"role":"user","content":"hi"}]}"#
                .to_vec(),
        ))
        .unwrap();
    let resp_b = front::public(f.clone(), req_b).await;
    assert_eq!(resp_b.status().as_u16(), 200);
    let mut body_b = resp_b.into_body();
    let _ = body_b.frame().await.unwrap().unwrap();
    let f_del_b = f.clone();
    let del_b = tokio::spawn(async move {
        send(
            &f_del_b,
            "DELETE",
            "/api/internal/tenant",
            Some(TOKEN),
            Some(TENANT_B),
            None,
            b"",
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(!del_b.is_finished());
    drop(body_b);
    let (s_b, v_b) = del_b.await.unwrap();
    assert_eq!(s_b, 200);
    assert_eq!(v_b, serde_json::json!({"ok": true}));
    assert!(!dir.path().join("users").join(TENANT_B).exists());
}

#[tokio::test]
async fn lease_refused_after_delete_including_queued_waiter_and_child_evict_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);
    let fail_evict = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let fail_evict2 = fail_evict.clone();
    let evicted: EvictLog = Arc::new(Mutex::new(Vec::new()));
    let evicted2 = evicted.clone();

    let router = axum::Router::new().fallback(move |req: Request<Body>| {
        let fail_evict = fail_evict2.clone();
        let evicted = evicted2.clone();
        async move {
            if req.method() == axum::http::Method::POST
                && req.uri().path() == "/internal/tenant/evict"
            {
                if fail_evict.load(std::sync::atomic::Ordering::SeqCst) {
                    return Response::builder()
                        .status(500)
                        .body(Body::from(r#"{"error":"evict failed"}"#))
                        .unwrap();
                }
                return handle_stub_evict(&req, &evicted).unwrap();
            }
            Response::builder()
                .status(207)
                .body(Body::from(r#"{"from":"child"}"#))
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });

    let f = Arc::new(
        Front::new(CTL.into(), SECRET.into(), port)
            .with_tenant_delete(true)
            .with_write_wait(Duration::from_secs(2)),
    );
    let cfg =
        noevia_diary::config::parse(&child_config_with_opts(dir.path(), "", &["*"], false, None))
            .unwrap();
    f.install(cfg).unwrap();

    // 1. When child eviction returns 500, DELETE fails closed with 500, keeps tombstone,
    // refuses /internal/lease with 410, and does NOT unlink users/<uid> yet.
    let (s, v) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(s, 500);
    assert_eq!(
        v,
        serde_json::json!({"error": "tenant deletion incomplete"})
    );
    assert!(
        dir.path().join("users").join(TENANT_A).exists(),
        "must not unlink if child eviction failed"
    );

    // Tombstone is active -> public reads return 410 and POST /internal/lease returns 410!
    let (sr, vr) = send(
        &f,
        "GET",
        "/api/files",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(sr, 410);
    assert_eq!(vr, serde_json::json!({"detail": "tenant deleted"}));

    let lease_req = Request::builder()
        .method("POST")
        .uri(format!(
            "/internal/lease?tenant={TENANT_A}&wait_ms=100&holder=h1"
        ))
        .header(noevia_diary::server::CONTROL_HEADER, CTL)
        .body(Body::empty())
        .unwrap();
    let lease_resp = front::control(f.clone(), lease_req).await;
    assert_eq!(
        lease_resp.status().as_u16(),
        410,
        "POST /internal/lease must refuse natively deleted tenant with 410"
    );

    // 2. Child eviction recovers -> idempotent retry succeeds and removes users/<uid>.
    fail_evict.store(false, std::sync::atomic::Ordering::SeqCst);
    let (s2, v2) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(s2, 200);
    assert_eq!(v2, serde_json::json!({"ok": true}));
    assert_eq!(evicted.lock().unwrap().as_slice(), &[TENANT_A.to_string()]);
    assert!(!dir.path().join("users").join(TENANT_A).exists());

    // 3. Queued lease_acquire_for waiting behind an active delete lock MUST wake up and see Refused::Fenced!
    let writers = &f.app().unwrap().writers;
    let slot = writers
        .acquire_delete_lock(TENANT_B, Some(Duration::from_secs(1)))
        .unwrap();
    let app_w = f.app().unwrap().clone();
    let queued = tokio::task::spawn_blocking(move || {
        app_w
            .writers
            .lease_acquire_for(TENANT_B, Duration::from_secs(2), "bg-reindex")
    });
    tokio::time::sleep(Duration::from_millis(40)).await;
    writers.mark_deleted_natively(TENANT_B).unwrap();
    drop(slot);
    let res = queued.await.unwrap();
    assert_eq!(
        res,
        Err(noevia_diary::write::Refused::Fenced),
        "queued background lease waiter must be refused after delete marks tombstone"
    );
}

#[tokio::test]
async fn tombstone_survives_restart_prunes_expired_and_persists_partial_failure() {
    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);
    seed_managed_tenant(dir.path(), TENANT_B, &[("context.md", "synthetic b")]);

    // 1. Delete Tenant A in first process incarnation.
    {
        let (f, _) = setup_front(dir.path(), "", &["*"], true).await;
        let (s, v) = send(
            &f,
            "DELETE",
            "/api/internal/tenant",
            Some(TOKEN),
            Some(TENANT_A),
            None,
            b"",
        )
        .await;
        assert_eq!(s, 200);
        assert_eq!(v, serde_json::json!({"ok": true}));
    }
    let db_path = dir
        .path()
        .join(noevia_diary::tenant_delete::TOMBSTONE_DB_FILE);
    assert!(
        db_path.is_file(),
        "tombstone DB must be persisted under data_root"
    );

    // Seed an expired tombstone (>24h old) for TENANT_B into the DB directly to verify pruning on startup.
    let expired_uid = "55555555-5555-4555-8555-555555555555";
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let past = noevia_diary::write::now_epoch() - 60.0;
        conn.execute(
            "INSERT OR REPLACE INTO tenant_tombstones (uid, expires_at) VALUES (?1, ?2)",
            rusqlite::params![expired_uid, past],
        )
        .unwrap();
    }

    // 2. Restart with DIARY_RUST_TENANT_DELETE=1: TENANT_A still 410 + lease 410; expired_uid pruned!
    {
        let (f2, log2) = setup_front(dir.path(), "", &["*"], true).await;
        let (s, v) = send(
            &f2,
            "GET",
            "/api/files",
            Some(TOKEN),
            Some(TENANT_A),
            None,
            b"",
        )
        .await;
        assert_eq!(s, 410);
        assert_eq!(v, serde_json::json!({"detail": "tenant deleted"}));
        assert!(!dir.path().join("users").join(TENANT_A).exists());
        assert!(log2.lock().unwrap().is_empty());

        assert_eq!(
            f2.app()
                .unwrap()
                .writers
                .lease_acquire(TENANT_A, Duration::from_millis(50)),
            Err(noevia_diary::write::Refused::Fenced)
        );
        assert!(!f2.app().unwrap().writers.is_deleted_natively(expired_uid));
        assert!(!f2.app().unwrap().writers.is_fenced(expired_uid));

        // Verify expired row was pruned from SQLite too.
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM tenant_tombstones WHERE uid = ?1",
                [expired_uid],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            count, 0,
            "expired tombstone must be pruned from SQLite on startup"
        );
    }

    // 3. Restart with DIARY_RUST_TENANT_DELETE=0 (OFF): persisted tombstones stay enforced
    // (#3351 keep-tombstone rule) so half-deleted tenants never become reachable again, while
    // untouched tenants still forward untouched to the child.
    {
        let (f_off, log_off) = setup_front(dir.path(), "", &["*"], false).await;
        assert!(f_off.app().unwrap().writers.is_deleted_natively(TENANT_A));
        let (s, v) = send(
            &f_off,
            "GET",
            "/api/workspace-trash",
            Some(TOKEN),
            Some(TENANT_A),
            None,
            b"",
        )
        .await;
        assert_eq!(
            s, 410,
            "persisted tombstone must stay enforced even when switch is OFF (#3351)"
        );
        assert_eq!(v, serde_json::json!({"detail": "tenant deleted"}));
        assert!(log_off.lock().unwrap().is_empty());

        // Unauthenticated request for tombstoned tenant still gets 401 (never leaks deletion).
        let (s_u, _) = send(
            &f_off,
            "GET",
            "/api/workspace-trash",
            None,
            Some(TENANT_A),
            None,
            b"",
        )
        .await;
        assert_eq!(s_u, 401);

        // Health probe still returns 200 without recreating users/<TENANT_A>.
        let (s_h, v_h) = send(
            &f_off,
            "GET",
            "/api/health",
            Some(TOKEN),
            Some(TENANT_A),
            None,
            b"",
        )
        .await;
        assert_eq!(s_h, 200);
        assert_eq!(v_h["ok"], true);
        assert!(!dir.path().join("users").join(TENANT_A).exists());

        // Background lease acquisition is still refused with Fenced (410).
        assert_eq!(
            f_off
                .app()
                .unwrap()
                .writers
                .lease_acquire(TENANT_A, Duration::from_millis(50)),
            Err(noevia_diary::write::Refused::Fenced)
        );

        // Untouched tenant (TENANT_B) still forwards untouched when switch is OFF.
        let (s_b, _) = send(
            &f_off,
            "GET",
            "/api/workspace-trash",
            Some(TOKEN),
            Some(TENANT_B),
            None,
            b"",
        )
        .await;
        assert_eq!(s_b, 207, "untouched tenant must forward untouched when OFF");
        assert_eq!(log_off.lock().unwrap().len(), 1);
    }

    // 4. Unix non-root partial-failure 500 survives restart and allows idempotent retry after chmod!
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tenant_dir = dir.path().join("users").join(TENANT_B);
        let locked_sub = tenant_dir.join("locked-sub");
        std::fs::create_dir_all(&locked_sub).unwrap();
        std::fs::write(locked_sub.join("file.txt"), b"synthetic").unwrap();
        std::fs::set_permissions(&locked_sub, std::fs::Permissions::from_mode(0o500)).unwrap();

        let status = {
            let (f, _) = setup_front(dir.path(), "", &["*"], true).await;
            let (s, _) = send(
                &f,
                "DELETE",
                "/api/internal/tenant",
                Some(TOKEN),
                Some(TENANT_B),
                None,
                b"",
            )
            .await;
            s
        };
        let _ = std::fs::set_permissions(&locked_sub, std::fs::Permissions::from_mode(0o700));
        if status == 500 {
            // Even if DIARY_RUST_TENANT_DELETE is turned OFF after a partial-failure 500, the
            // half-deleted tenant stays unreachable (410 on reads/writes/leases, #3351).
            {
                let (f_off_partial, log_off_partial) =
                    setup_front(dir.path(), "", &["*"], false).await;
                let (sr_off, vr_off) = send(
                    &f_off_partial,
                    "GET",
                    "/api/files",
                    Some(TOKEN),
                    Some(TENANT_B),
                    None,
                    b"",
                )
                .await;
                assert_eq!(sr_off, 410);
                assert_eq!(vr_off, serde_json::json!({"detail": "tenant deleted"}));
                assert!(log_off_partial.lock().unwrap().is_empty());
                assert_eq!(
                    f_off_partial
                        .app()
                        .unwrap()
                        .writers
                        .lease_acquire(TENANT_B, Duration::from_millis(50)),
                    Err(noevia_diary::write::Refused::Fenced)
                );
            }

            let (f_restarted, _) = setup_front(dir.path(), "", &["*"], true).await;
            let (sr, vr) = send(
                &f_restarted,
                "GET",
                "/api/files",
                Some(TOKEN),
                Some(TENANT_B),
                None,
                b"",
            )
            .await;
            assert_eq!(sr, 410);
            assert_eq!(vr, serde_json::json!({"detail": "tenant deleted"}));
            assert_eq!(
                f_restarted
                    .app()
                    .unwrap()
                    .writers
                    .lease_acquire(TENANT_B, Duration::from_millis(50)),
                Err(noevia_diary::write::Refused::Fenced)
            );
            let (s_retry, v_retry) = send(
                &f_restarted,
                "DELETE",
                "/api/internal/tenant",
                Some(TOKEN),
                Some(TENANT_B),
                None,
                b"",
            )
            .await;
            assert_eq!(s_retry, 200);
            assert_eq!(v_retry, serde_json::json!({"ok": true}));
            assert!(!tenant_dir.exists());
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn symlink_at_tenant_root_and_symlink_inside_do_not_touch_other_tenant() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_B, &[("context.md", "keep tenant b")]);
    let b_dir = dir.path().join("users").join(TENANT_B);
    let b_sentinel = b_dir.join("sentinel.txt");
    std::fs::write(&b_sentinel, b"do not delete").unwrap();

    // Case 1: users/<TENANT_A> itself is a symlink pointing to users/<TENANT_B>.
    let a_link = dir.path().join("users").join(TENANT_A);
    symlink(&b_dir, &a_link).unwrap();

    // Case 2: users/<TENANT_C> is a real dir containing symlinks to users/<TENANT_B> and its file.
    let tenant_c = "66666666-6666-4666-8666-666666666666";
    let c_dir = dir.path().join("users").join(tenant_c);
    std::fs::create_dir_all(&c_dir).unwrap();
    symlink(&b_dir, c_dir.join("escape-dir")).unwrap();
    symlink(&b_sentinel, c_dir.join("escape-file")).unwrap();

    let (f, _) = setup_front(dir.path(), "", &["*"], true).await;

    let (sa, va) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(sa, 200);
    assert_eq!(va, serde_json::json!({"ok": true}));
    assert!(std::fs::symlink_metadata(&a_link).is_err());
    assert!(b_dir.is_dir());
    assert_eq!(std::fs::read(&b_sentinel).unwrap(), b"do not delete");

    let (sc, vc) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(tenant_c),
        None,
        b"",
    )
    .await;
    assert_eq!(sc, 200);
    assert_eq!(vc, serde_json::json!({"ok": true}));
    assert!(!c_dir.exists());
    assert!(b_dir.is_dir());
    assert_eq!(std::fs::read(&b_sentinel).unwrap(), b"do not delete");
    assert_eq!(
        db_file_paths(dir.path(), TENANT_B),
        vec![("context.md".to_string(), "keep tenant b".to_string())]
    );
}

#[cfg(unix)]
#[test]
fn process_refuses_non_utf8_switch_os_string_without_echoing() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let bin = env!("CARGO_BIN_EXE_noevia-diary");
    let bad = OsString::from_vec(vec![b'1', 0xff, 0xfe, b'X']);
    for args in [vec![], vec!["--main", "--", "true"]] {
        let out = std::process::Command::new(bin)
            .args(&args)
            .env("DIARY_RUST_TENANT_DELETE", &bad)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("invalid DIARY_RUST_TENANT_DELETE value"));
        assert!(!out.stderr.windows(2).any(|w| w == [0xff, 0xfe]));
    }
}

#[tokio::test]
async fn residuals_auth_before_gate_models_none_health_legacy_user_and_embedding_400() {
    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);

    // Build a config with:
    // - legacy_user_id = TENANT_A (Residual 3)
    // - https:// LLM base_url so app.models is None (Residual 2)
    let (port, log, _evicted) = stub_child_with_evict().await;
    let f = Arc::new(
        Front::new(CTL.into(), SECRET.into(), port)
            .with_tenant_delete(true)
            .with_write_wait(Duration::from_millis(250)),
    );
    let mut cfg_val: Value =
        serde_json::from_str(&child_config_with_opts(dir.path(), "", &["*"], false, None)).unwrap();
    cfg_val["legacy_user_id"] = serde_json::json!(TENANT_A);
    cfg_val["llm"]["main"]["base_url"] = serde_json::json!("https://example.invalid/v1");
    cfg_val["llm"]["aux"]["base_url"] = serde_json::json!("https://example.invalid/v1");
    let cfg = noevia_diary::config::parse(&cfg_val.to_string()).unwrap();
    f.install(cfg).unwrap();
    assert!(
        f.app().unwrap().models.is_none(),
        "app.models must be None for Residual 2 test"
    );

    // Residual 1: While DeleteGate is held for TENANT_A, an unauthenticated request to a forwarded
    // route MUST get 401 immediately (NOT 503 Busy!).
    let gate_guard = noevia_diary::tenant_delete::DeleteGate::begin_delete(
        &f,
        TENANT_A,
        Some(Duration::from_secs(1)),
    )
    .await
    .unwrap();
    let t0 = std::time::Instant::now();
    let (s_unauth, v_unauth) = send(
        &f,
        "GET",
        "/api/workspace-trash",
        None,
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(
        s_unauth, 401,
        "unauthenticated forward during delete must return 401, not 503"
    );
    assert_eq!(v_unauth, serde_json::json!({"detail": "unauthorized"}));
    assert!(
        t0.elapsed() < Duration::from_millis(150),
        "unauthenticated request must not block waiting on DeleteGate"
    );
    drop(gate_guard);

    // Delete TENANT_A natively.
    let (s_del, v_del) = send(
        &f,
        "DELETE",
        "/api/internal/tenant",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(s_del, 200);
    assert_eq!(v_del, serde_json::json!({"ok": true}));

    // Residual 2: Tombstoned GET /api/health when app.models is None MUST return 200 (never 500)
    // and must NOT recreate users/<TENANT_A>.
    let (s_health, v_health) = send(
        &f,
        "GET",
        "/api/health",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(
        s_health, 200,
        "tombstoned GET /api/health with models=None must not 500"
    );
    assert_eq!(v_health["ok"], true);
    assert_eq!(v_health["auth_required"], true);
    assert!(!dir.path().join("users").join(TENANT_A).exists());

    // Residual 3: Headerless request (no X-Cowork-User-ID) resolves DIARY_LEGACY_USER_ID (TENANT_A)
    // and hits the tombstone (410 on data routes, 200 probe-only on /api/health)!
    let (s_leg, v_leg) = send(&f, "GET", "/api/files", Some(TOKEN), None, None, b"").await;
    assert_eq!(
        s_leg, 410,
        "headerless request for tombstoned DIARY_LEGACY_USER_ID must return 410"
    );
    assert_eq!(v_leg, serde_json::json!({"detail": "tenant deleted"}));
    let (s_leg_h, v_leg_h) = send(&f, "GET", "/api/health", Some(TOKEN), None, None, b"").await;
    assert_eq!(s_leg_h, 200);
    assert_eq!(v_leg_h["ok"], true);
    assert!(!dir.path().join("users").join(TENANT_A).exists());

    // Residual 4: /api/internal/embedding with a tombstoned X-Cowork-User-ID returns Python's 400
    // service-wide response (NOT 410), and headerless GET /api/internal/embedding still works even
    // when DIARY_LEGACY_USER_ID is tombstoned!
    let (s_emb_get, v_emb_get) = send(
        &f,
        "GET",
        "/api/internal/embedding",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(s_emb_get, 400);
    assert_eq!(
        v_emb_get,
        serde_json::json!({"error": "service-wide endpoint: no tenant"})
    );
    let (s_emb_post, v_emb_post) = send(
        &f,
        "POST",
        "/api/internal/embedding",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        br#"{"action":"reindex"}"#,
    )
    .await;
    assert_eq!(s_emb_post, 400);
    assert_eq!(
        v_emb_post,
        serde_json::json!({"error": "service-wide endpoint: no tenant"})
    );
    let (s_emb_ok, _) = send(
        &f,
        "GET",
        "/api/internal/embedding",
        Some(TOKEN),
        None,
        None,
        b"",
    )
    .await;
    assert_eq!(
        s_emb_ok, 207,
        "headerless GET /api/internal/embedding must bypass legacy tombstone"
    );
    assert!(!log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn mid_stream_disconnect_closes_upstream_releases_guard_and_keeps_tombstone() {
    use http_body_util::BodyExt;

    // #3349: When a client disconnects mid-stream during native tenant delete, GuardedBody
    // explicitly closes the upstream child stream first, releases ForwardGuard so DELETE unblocks,
    // keeps the 24h tombstone active, and refuses any late lease from the orphaned child handler.
    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);
    let stream_started = Arc::new(tokio::sync::Notify::new());
    let upstream_closed = Arc::new(tokio::sync::Notify::new());
    let stream_started2 = stream_started.clone();
    let upstream_closed2 = upstream_closed.clone();
    let evicted: EvictLog = Arc::new(Mutex::new(Vec::new()));
    let evicted2 = evicted.clone();

    let router = axum::Router::new().fallback(move |req: Request<Body>| {
        let stream_started = stream_started2.clone();
        let upstream_closed = upstream_closed2.clone();
        let evicted = evicted2.clone();
        async move {
            if let Some(resp) = handle_stub_evict(&req, &evicted) {
                return resp;
            }
            let (tx, mut rx) =
                tokio::sync::mpsc::channel::<Result<axum::body::Bytes, std::io::Error>>(1);
            let _ = tx
                .send(Ok(axum::body::Bytes::from_static(
                    b"data: {\"type\":\"status\"}\n\n",
                )))
                .await;
            tokio::spawn(async move {
                stream_started.notify_one();
                // Wait for the client/GuardedBody drop to close the upstream response stream.
                tx.closed().await;
                upstream_closed.notify_one();
            });
            let stream = futures_util::stream::poll_fn(move |cx| rx.poll_recv(cx));
            Response::builder()
                .status(200)
                .header("content-type", "text/event-stream")
                .body(Body::from_stream(stream))
                .unwrap()
        }
    });
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });

    let f = Arc::new(
        Front::new(CTL.into(), SECRET.into(), port)
            .with_tenant_delete(true)
            .with_write_wait(Duration::from_secs(2)),
    );
    let cfg =
        noevia_diary::config::parse(&child_config_with_opts(dir.path(), "", &["*"], false, None))
            .unwrap();
    f.install(cfg).unwrap();

    let req = Request::builder()
        .method("POST")
        .uri("/v1/chat/completions")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("x-cowork-user-id", TENANT_A)
        .header("content-type", "application/json")
        .body(Body::from(
            br#"{"stream":true,"messages":[{"role":"user","content":"hi"}]}"#.to_vec(),
        ))
        .unwrap();
    let resp = front::public(f.clone(), req).await;
    assert_eq!(resp.status().as_u16(), 200);
    let mut body = resp.into_body();
    let _ = body.frame().await.unwrap().unwrap();
    stream_started.notified().await;

    let f_del = f.clone();
    let del_task = tokio::spawn(async move {
        send(
            &f_del,
            "DELETE",
            "/api/internal/tenant",
            Some(TOKEN),
            Some(TENANT_A),
            None,
            b"",
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(!del_task.is_finished());

    // Client disconnects mid-stream -> GuardedBody explicitly closes upstream stream & drops guard.
    drop(body);
    tokio::time::timeout(Duration::from_secs(2), upstream_closed.notified())
        .await
        .expect("upstream child stream must close promptly on client disconnect");

    let (s_del, v_del) = del_task.await.unwrap();
    assert_eq!(s_del, 200);
    assert_eq!(v_del, serde_json::json!({"ok": true}));
    assert_eq!(evicted.lock().unwrap().as_slice(), &[TENANT_A.to_string()]);
    assert!(!dir.path().join("users").join(TENANT_A).exists());

    // Tombstone remains active and refuses both public reads and late child lease acquisition.
    assert!(f.app().unwrap().writers.is_deleted_natively(TENANT_A));
    let (s_read, v_read) = send(
        &f,
        "GET",
        "/api/files",
        Some(TOKEN),
        Some(TENANT_A),
        None,
        b"",
    )
    .await;
    assert_eq!(s_read, 410);
    assert_eq!(v_read, serde_json::json!({"detail": "tenant deleted"}));

    let lease_req = Request::builder()
        .method("POST")
        .uri(format!(
            "/internal/lease?tenant={TENANT_A}&wait_ms=100&holder=orphaned-sse"
        ))
        .header(noevia_diary::server::CONTROL_HEADER, CTL)
        .body(Body::empty())
        .unwrap();
    let lease_resp = front::control(f.clone(), lease_req).await;
    assert_eq!(lease_resp.status().as_u16(), 410);
    assert!(!dir.path().join("users").join(TENANT_A).exists());
}

#[tokio::test]
async fn mixed_case_uid_tombstone_and_delete_gate_normalize_internally() {
    // #3353: Writers maps and DeleteGate normalize mixed-case UIDs internally without relying on
    // callers to lowercase first.
    let dir = tempfile::tempdir().unwrap();
    let (f, _) = setup_front(dir.path(), "", &["*"], true).await;
    let upper = TENANT_A.to_ascii_uppercase();
    let mixed = "11111111-1111-4111-8111-111111111111".to_string();
    let upper_b = "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE";
    let lower_b = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

    // DeleteGate blocks lowercase forward while uppercase delete is active.
    let gate_guard = noevia_diary::tenant_delete::DeleteGate::begin_delete(
        &f,
        upper_b,
        Some(Duration::from_secs(1)),
    )
    .await
    .unwrap();
    let busy = noevia_diary::tenant_delete::DeleteGate::enter_forward(
        &f,
        lower_b,
        &f.app().unwrap().writers,
        Some(Duration::from_millis(30)),
    )
    .await;
    assert!(matches!(
        busy,
        noevia_diary::tenant_delete::ForwardSlot::Busy
    ));
    drop(gate_guard);

    // Mark tombstone with uppercase UID; verify lowercase and mixed-case lookups + lease refusal.
    f.app()
        .unwrap()
        .writers
        .mark_deleted_natively(upper_b)
        .unwrap();
    assert!(f.app().unwrap().writers.is_deleted_natively(lower_b));
    assert!(f.app().unwrap().writers.is_fenced(lower_b));
    assert_eq!(
        f.app()
            .unwrap()
            .writers
            .lease_acquire(lower_b, Duration::from_millis(20)),
        Err(noevia_diary::write::Refused::Fenced)
    );
    let slot = noevia_diary::tenant_delete::DeleteGate::enter_forward(
        &f,
        lower_b,
        &f.app().unwrap().writers,
        Some(Duration::from_millis(20)),
    )
    .await;
    assert!(matches!(
        slot,
        noevia_diary::tenant_delete::ForwardSlot::Deleted
    ));

    // Confirm uppercase header on HTTP request hits lowercase-normalized tombstone.
    f.app()
        .unwrap()
        .writers
        .mark_deleted_natively(&upper)
        .unwrap();
    let (s, v) = send(
        &f,
        "GET",
        "/api/files",
        Some(TOKEN),
        Some(&mixed),
        None,
        b"",
    )
    .await;
    assert_eq!(s, 410);
    assert_eq!(v, serde_json::json!({"detail": "tenant deleted"}));
}

#[tokio::test]
async fn unauth_unknown_path_and_wrong_method_parity_across_switch_states() {
    // #3354: Unauthenticated requests to an unknown path or wrong HTTP method carrying a UUID
    // header must NOT be hijacked into 401 when DIARY_RUST_TENANT_DELETE=1 — they must match OFF
    // mode / Python / S6 standalone parity (forwarding to child for 404/405), both before and
    // after tenant deletion, while known routes still authenticate before DeleteGate (#3340).
    let dir = tempfile::tempdir().unwrap();
    seed_managed_tenant(dir.path(), TENANT_A, &[("context.md", "synthetic a")]);

    for tenant_delete in [false, true] {
        let (f, log) = setup_front(dir.path(), "", &["*"], tenant_delete).await;

        // Unknown path + UUID header + no auth -> bypasses auth/DeleteGate, reaches child (207 stub).
        let (s_unk, _) = send(
            &f,
            "GET",
            "/api/does-not-exist",
            None,
            Some(TENANT_A),
            None,
            b"",
        )
        .await;
        assert_eq!(
            s_unk, 207,
            "unauth unknown path with UUID header must match OFF/Python parity (switch={tenant_delete})"
        );

        // Wrong method on known path + UUID header + no auth -> reaches child (207 stub, Python 405).
        let (s_405, _) = send(&f, "POST", "/api/health", None, Some(TENANT_A), None, b"").await;
        assert_eq!(
            s_405, 207,
            "unauth wrong method with UUID header must match OFF/Python parity (switch={tenant_delete})"
        );
        assert_eq!(log.lock().unwrap().len(), 2);

        if tenant_delete {
            // Known route with UUID header + no auth while DeleteGate is held still returns 401 (#3340).
            let gate = noevia_diary::tenant_delete::DeleteGate::begin_delete(
                &f,
                TENANT_A,
                Some(Duration::from_secs(1)),
            )
            .await
            .unwrap();
            let (s_known, v_known) = send(
                &f,
                "GET",
                "/api/workspace-trash",
                None,
                Some(TENANT_A),
                None,
                b"",
            )
            .await;
            assert_eq!(s_known, 401);
            assert_eq!(v_known, serde_json::json!({"detail": "unauthorized"}));
            drop(gate);

            // Even after TENANT_A is deleted/tombstoned, an unknown path still forwards (404 parity)
            // and never leaks deletion state or returns 401/410.
            let (s_del, _) = send(
                &f,
                "DELETE",
                "/api/internal/tenant",
                Some(TOKEN),
                Some(TENANT_A),
                None,
                b"",
            )
            .await;
            assert_eq!(s_del, 200);
            let before = log.lock().unwrap().len();
            let (s_unk_del, _) = send(
                &f,
                "GET",
                "/api/does-not-exist",
                None,
                Some(TENANT_A),
                None,
                b"",
            )
            .await;
            assert_eq!(s_unk_del, 207);
            assert_eq!(log.lock().unwrap().len(), before + 1);
        }
    }
}
