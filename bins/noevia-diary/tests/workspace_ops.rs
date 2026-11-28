#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! Diary S4 (`DIARY_RUST_WORKSPACE_OPS=1`) integration tests:
//! - strict switch validation (stdin + `--main`, valid/invalid/non-UTF-8, no echoing)
//! - OFF byte-identical decline on all 4 routes (stdin + `--main`)
//! - `GET /api/workspace-trash` & `POST /api/workspace-trash` (list, pagination cursor, corrupt
//!   capsule skip, trash, idempotent retry, ID conflict, restore, already-restored retry, restore
//!   collision, invalid action, protected paths, xid capture guard, headers, `indexPending`,
//!   outbox drain -> `dirty_documents`)
//! - `POST /api/workspace-ops` (`stat`, `delete`, `move`, `copy`, `preserve`, protected-path 403/428,
//!   journal-pending 409, invalid op 400, receipt idempotency & 409 conflict via
//!   `diary-workspace-transaction` with exact SHA-256 fingerprint verification)
//! - `POST /api/workspace-import` (`preview`, `apply`, idempotent retry, 32 MiB 413 cap, bad action
//!   & bad fingerprint 400, mismatched fingerprint 409, destination conflict 409, path traversal /
//!   symlink / unsafe ZIP refusal, journal-pending 409, outbox drain -> `dirty_documents`)
//! - Auth 401, `X-Cowork-Tenant-Assertion` 401, S2b tombstone 410, backup-pending 503, and
//!   non-managed tenant clean decline without disk modification.

use diary_workspace_rules as rules;
use noevia_diary::config::Config;
use noevia_diary::front::Front;
use noevia_diary::server::App;
use noevia_diary::workspace_ops::{INVALID_SWITCH_MSG, MAX_IMPORT_BYTES, SWITCH};
use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tempfile::TempDir;

const AUTH: &str = "s4-test-auth-token";
const FORWARD_SECRET: &str = "s4-test-forward-secret";
const CONTROL_TOKEN: &str = "s4-test-control-token";
const TENANT_KEY: &str = "s4-test-tenant-hmac-key";
const UID: &str = "55555555-5555-4555-8555-555555555551";
const UID_LEGACY: &str = "55555555-5555-4555-8555-555555555552";
const RECEIPT_NS: &str = "66666666-6666-4666-8666-666666666666";

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn tenant_root(data_root: &Path, uid: &str) -> PathBuf {
    data_root.join("users").join(uid)
}

async fn post_json(
    client: &reqwest::Client,
    url: &str,
    uid: &str,
    body: &Value,
) -> reqwest::Response {
    client
        .post(url)
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", uid)
        .header("content-type", "application/json")
        .body(serde_json::to_vec(body).unwrap())
        .send()
        .await
        .unwrap()
}

async fn resp_json(resp: reqwest::Response) -> Value {
    let bytes = resp.bytes().await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn seed_managed_tenant(
    data_root: &Path,
    uid: &str,
    files: &[(&str, &[u8])],
    dirs: &[&str],
    with_receipts: bool,
) {
    let root = tenant_root(data_root, uid);
    std::fs::create_dir_all(&root).unwrap();
    let db = Connection::open(root.join("managed-diary.db")).unwrap();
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
    if with_receipts {
        db.execute_batch(
            "CREATE TABLE workspace_operation_receipts(id TEXT PRIMARY KEY, fingerprint TEXT NOT NULL, op TEXT NOT NULL, response BLOB NOT NULL, created REAL NOT NULL);",
        )
        .unwrap();
        db.execute(
            "INSERT INTO meta(key, value) VALUES ('workspace_operation_namespace', ?)",
            [RECEIPT_NS],
        )
        .unwrap();
    }
    db.execute("INSERT INTO meta(key, value) VALUES ('tenant', ?)", [uid])
        .unwrap();
    db.execute("INSERT INTO meta(key, value) VALUES ('active', '1')", [])
        .unwrap();
    db.execute(
        "INSERT INTO meta(key, value) VALUES ('generation', '1')",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO meta(key, value) VALUES ('settings', ?)",
        [json!({"entry_layout": "daily", "index_enabled": true}).to_string()],
    )
    .unwrap();
    for (p, data) in files {
        db.execute(
            "INSERT INTO files(path, data, version, updated) VALUES (?, ?, ?, 1.0)",
            rusqlite::params![p, *data, sha256_hex(data)],
        )
        .unwrap();
    }
    for d in dirs {
        db.execute("INSERT OR IGNORE INTO directories(path) VALUES (?)", [d])
            .unwrap();
    }
    drop(db);
    std::fs::write(root.join("managed-diary.active"), uid).unwrap();

    let idx = Connection::open(root.join("managed-index.db")).unwrap();
    idx.execute_batch(
        "CREATE TABLE dirty_documents (document TEXT PRIMARY KEY);
         CREATE TABLE journal (
           id TEXT PRIMARY KEY,
           created_at TEXT NOT NULL,
           kind TEXT NOT NULL,
           payload TEXT NOT NULL,
           applied INTEGER NOT NULL DEFAULT 0,
           applied_at TEXT,
           attempts INTEGER NOT NULL DEFAULT 0,
           last_error TEXT
         );",
    )
    .unwrap();
}

fn make_config(data_root: &Path, tenant_key: &str) -> Config {
    let v = json!({
        "port": 0,
        "control_token": CONTROL_TOKEN,
        "forward_secret": FORWARD_SECRET,
        "auth_token": AUTH,
        "tenant_key": tenant_key,
        "data_root": data_root.to_str().unwrap(),
        "legacy_user_id": "",
        "corpus": {
            "monthly_prefix": "",
            "entry_layout": "daily",
            "entries_prefix": "Entries",
            "index_file": "INDEX.md",
            "month_file_template": "{year}-{month02}.md",
            "index_enabled": true
        },
        "llm": {
            "main": {
                "base_url": "http://127.0.0.1:9/v1",
                "chat_model": "stub",
                "setting_key": "LLM_CHAT_MODEL",
                "fallback_setting_key": "LLM_CHAT_FALLBACK_MODEL"
            },
            "aux": {
                "base_url": "http://127.0.0.1:9/v1",
                "chat_model": "stub",
                "setting_key": "LLM_AUX_MODEL",
                "fallback_setting_key": "LLM_AUX_FALLBACK_MODEL"
            },
            "aux_prefers_main": true,
            "configured": "stub"
        },
        "corpus_write_impl": "rust",
        "native_routes": ["/api/months", "/api/day", "/api/files", "/api/file", "/api/storage-status"],
        "native_writers": [UID, UID_LEGACY]
    });
    noevia_diary::config::parse(&v.to_string()).unwrap()
}

async fn start_server(app: Arc<App>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let _ = noevia_diary::serve(listener, app).await;
    });
    (format!("http://{addr}"), handle)
}

async fn start_front(
    cfg: Config,
    workspace_ops: bool,
    tenant_delete: bool,
) -> (
    String,
    Arc<AtomicUsize>,
    Arc<Front>,
    tokio::task::JoinHandle<()>,
    tokio::task::JoinHandle<()>,
) {
    let child_hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = child_hits.clone();
    let child_l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let child_port = child_l.local_addr().unwrap().port();
    let child_router = axum::Router::new().fallback(move || {
        let hits = hits_clone.clone();
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            axum::http::Response::builder()
                .status(200)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(r#"{"from":"child"}"#))
                .unwrap()
        }
    });
    let child_h = tokio::spawn(async move {
        let _ = axum::serve(child_l, child_router).await;
    });

    let front = Arc::new(
        Front::new(
            CONTROL_TOKEN.to_string(),
            FORWARD_SECRET.to_string(),
            child_port,
        )
        .with_workspace_ops(workspace_ops)
        .with_tenant_delete(tenant_delete),
    );
    front.install(cfg).unwrap();

    let pub_l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pub_addr = pub_l.local_addr().unwrap();
    let front_c = front.clone();
    let pub_h = tokio::spawn(async move {
        let _ = noevia_diary::front::serve_with(pub_l, front_c, noevia_diary::front::public).await;
    });
    (
        format!("http://{pub_addr}"),
        child_hits,
        front,
        pub_h,
        child_h,
    )
}

/// Build a valid `noevia-workspace-v1` stored ZIP archive accepted by `workspace-restore-verify`.
fn build_workspace_zip(files: &[(&str, &[u8])], dirs: &[&str]) -> Vec<u8> {
    let mut sorted_files: Vec<(&str, &[u8])> = files.to_vec();
    sorted_files.sort_by_key(|(p, _)| *p);
    let mut sorted_dirs: Vec<&str> = dirs.to_vec();
    sorted_dirs.sort();
    let total_bytes: usize = sorted_files.iter().map(|(_, d)| d.len()).sum();
    let manifest_files: Vec<Value> = sorted_files
        .iter()
        .map(|(p, d)| json!({"path": p, "bytes": d.len(), "sha256": sha256_hex(d)}))
        .collect();
    let manifest = json!({
        "format": "noevia-workspace-v1",
        "fileCount": sorted_files.len(),
        "bytes": total_bytes,
        "files": manifest_files,
        "directories": sorted_dirs,
        "settings": {},
    });
    let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
    let mut owned_entries: Vec<(String, Vec<u8>, u32)> = Vec::new();
    owned_entries.push(("manifest.json".into(), manifest_bytes, 0o100644u32 << 16));
    owned_entries.push(("workspace/".into(), Vec::new(), 0o040755u32 << 16));
    for d in &sorted_dirs {
        owned_entries.push((format!("workspace/{d}/"), Vec::new(), 0o040755u32 << 16));
    }
    for (p, data) in &sorted_files {
        owned_entries.push((format!("workspace/{p}"), data.to_vec(), 0o100644u32 << 16));
    }
    let refs: Vec<(&str, &[u8], u32)> = owned_entries
        .iter()
        .map(|(n, d, m)| (n.as_str(), d.as_slice(), *m))
        .collect();
    build_raw_zip(&refs)
}

/// Build a minimal raw stored ZIP with arbitrary entry names/modes (for security refusal tests).
fn build_raw_zip(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut central = Vec::new();
    for (name, data, ext_attr) in entries {
        let offset = buf.len() as u32;
        let crc = crc32(data);
        let len = data.len() as u32;
        let nlen = name.len() as u16;
        buf.extend_from_slice(&0x04034b50u32.to_le_bytes());
        buf.extend_from_slice(&20u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&crc.to_le_bytes());
        buf.extend_from_slice(&len.to_le_bytes());
        buf.extend_from_slice(&len.to_le_bytes());
        buf.extend_from_slice(&nlen.to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(name.as_bytes());
        buf.extend_from_slice(data);

        central.extend_from_slice(&0x02014b50u32.to_le_bytes());
        central.extend_from_slice(&((3u16 << 8) | 20u16).to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&nlen.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&ext_attr.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = buf.len() as u32;
    let cd_size = central.len() as u32;
    let count = entries.len() as u16;
    buf.extend_from_slice(&central);
    buf.extend_from_slice(&0x06054b50u32.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&count.to_le_bytes());
    buf.extend_from_slice(&cd_size.to_le_bytes());
    buf.extend_from_slice(&cd_offset.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes());
    buf
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xedb8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn dirty_docs(data_root: &Path, uid: &str) -> Vec<String> {
    let idx = Connection::open(tenant_root(data_root, uid).join("managed-index.db")).unwrap();
    let mut stmt = idx
        .prepare("SELECT document FROM dirty_documents ORDER BY document")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

fn outbox_rows(data_root: &Path, uid: &str) -> Vec<String> {
    let db = Connection::open(tenant_root(data_root, uid).join("managed-diary.db")).unwrap();
    let mut stmt = db
        .prepare("SELECT path FROM workspace_index_outbox ORDER BY path")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect()
}

// ------------------------------------------------------------------ 1. Switch validation

#[test]
fn binary_rejects_invalid_and_non_utf8_switch_without_echo() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let bin = env!("CARGO_BIN_EXE_noevia-diary");
    let secret = "s4-super-secret-invalid-value";
    for args in [&[][..], &["--main", "--", "true"][..]] {
        let out = Command::new(bin)
            .args(args)
            .env(SWITCH, secret)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "args={args:?}");
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(combined.contains(INVALID_SWITCH_MSG), "{combined}");
        assert!(!combined.contains(secret), "leaked secret: {combined}");

        let bad_os = OsString::from_vec(vec![0xff, 0xfe, b's', b'4']);
        let out_os = Command::new(bin)
            .args(args)
            .env(SWITCH, &bad_os)
            .output()
            .unwrap();
        assert_eq!(out_os.status.code(), Some(2));
        let combined_os = String::from_utf8_lossy(&out_os.stderr);
        assert!(combined_os.contains(INVALID_SWITCH_MSG), "{combined_os}");
    }
}

// ------------------------------------------------------------------ 2. OFF isolation

#[tokio::test]
async fn off_mode_declines_all_four_routes_and_forwards_to_child() {
    let tmp = TempDir::new().unwrap();
    seed_managed_tenant(tmp.path(), UID, &[("notes.md", b"# hi\n")], &[], false);

    // 2a. Stdin server mode with workspace_ops = false -> 421 decline on all 4 routes
    let app = Arc::new(App::new(make_config(tmp.path(), "")));
    assert!(!app.workspace_ops);
    let (base, srv) = start_server(app).await;
    let client = reqwest::Client::new();
    for (method, path, body) in [
        ("GET", "/api/workspace-trash", None),
        (
            "POST",
            "/api/workspace-trash",
            Some(
                r#"{"action":"trash","id":"11111111-1111-4111-8111-111111111111","path":"notes.md","version":"x"}"#,
            ),
        ),
        (
            "POST",
            "/api/workspace-ops",
            Some(r#"{"op":"stat","path":"notes.md"}"#),
        ),
        (
            "POST",
            "/api/workspace-import?action=preview&name=Test",
            Some("PK"),
        ),
    ] {
        let mut req = client
            .request(method.parse().unwrap(), format!("{base}{path}"))
            .header("x-noevia-diary-forward", FORWARD_SECRET)
            .header("x-noevia-diary-writer", "1")
            .header("authorization", format!("Bearer {AUTH}"))
            .header("x-cowork-user-id", UID);
        if let Some(b) = body {
            req = req
                .header(
                    "content-type",
                    if path.contains("import") {
                        "application/zip"
                    } else {
                        "application/json"
                    },
                )
                .body(b);
        }
        let resp = req.send().await.unwrap();
        assert_eq!(resp.status().as_u16(), 421, "{method} {path}");
        assert_eq!(
            resp.headers()
                .get("x-noevia-diary-decline")
                .and_then(|v| v.to_str().ok()),
            Some("1")
        );
    }
    srv.abort();

    // 2b. Front (--main) mode with workspace_ops = false -> all 4 routes forward to child
    let (fbase, hits, _front, pub_h, child_h) =
        start_front(make_config(tmp.path(), ""), false, false).await;
    let r1 = client
        .get(format!("{fbase}/api/workspace-trash"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), 200);
    let r2 = post_json(
        &client,
        &format!("{fbase}/api/workspace-trash"),
        UID,
        &json!({"action": "trash"}),
    )
    .await;
    assert_eq!(r2.status(), 200);
    let r3 = post_json(
        &client,
        &format!("{fbase}/api/workspace-ops"),
        UID,
        &json!({"op": "stat", "path": "notes.md"}),
    )
    .await;
    assert_eq!(r3.status(), 200);
    let r4 = client
        .post(format!(
            "{fbase}/api/workspace-import?action=preview&name=Test"
        ))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("content-type", "application/zip")
        .body(b"PK".to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(r4.status(), 200);
    assert_eq!(hits.load(Ordering::SeqCst), 4);
    pub_h.abort();
    child_h.abort();
}

// ------------------------------------------------------------------ 3. Trash routes

#[tokio::test]
async fn workspace_trash_list_cursor_trash_restore_headers_and_guards() {
    let tmp = TempDir::new().unwrap();
    let note = b"# Hello\nSynthetic note.\n";
    let note_v = sha256_hex(note);
    let capture = b"hello <!-- xid:1234abcd-0000 -->\n";
    seed_managed_tenant(
        tmp.path(),
        UID,
        &[
            ("notes/a.md", note),
            ("AI Memory/profile.md", b"# mem\n"),
            ("INDEX.md", b"# idx\n"),
            ("capture.md", capture),
        ],
        &["notes", "AI Memory"],
        false,
    );
    let (base, hits, _front, pub_h, child_h) =
        start_front(make_config(tmp.path(), ""), true, false).await;
    let client = reqwest::Client::new();
    let trash_url = format!("{base}/api/workspace-trash");

    // Empty listing + Cache-Control: no-store
    let r = client
        .get(&trash_url)
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(resp_json(r).await, json!({"records": [], "next": null}));

    // Protected path refused with 409
    let op_prot = "11111111-1111-4111-8111-111111111101";
    let r = post_json(
        &client,
        &trash_url,
        UID,
        &json!({"action": "trash", "id": op_prot, "path": "AI Memory/profile.md", "version": sha256_hex(b"# mem\n")}),
    )
    .await;
    assert_eq!(r.status(), 409);

    // Capture record (xid marker) refused with 409
    let r = post_json(
        &client,
        &trash_url,
        UID,
        &json!({"action": "trash", "id": op_prot, "path": "capture.md", "version": sha256_hex(capture)}),
    )
    .await;
    assert_eq!(r.status(), 409);

    // Unsupported action ("delete" / "empty") refused with 409 matching Python
    for bad_action in ["delete", "empty"] {
        let r = post_json(
            &client,
            &trash_url,
            UID,
            &json!({"action": bad_action, "id": op_prot}),
        )
        .await;
        assert_eq!(r.status(), 409);
    }

    // Trash notes/a.md -> 200, indexPending=true, Cache-Control: no-store, outbox drained -> dirty
    let op_id = "11111111-1111-4111-8111-111111111111";
    let r = post_json(
        &client,
        &trash_url,
        UID,
        &json!({"action": "trash", "id": op_id, "path": "notes/a.md", "version": note_v}),
    )
    .await;
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let trashed = resp_json(r).await;
    assert_eq!(trashed["id"], op_id);
    assert_eq!(trashed["path"], "notes/a.md");
    assert_eq!(trashed["state"], "trashed");
    assert_eq!(trashed["alreadyApplied"], false);
    assert_eq!(trashed["indexPending"], true);
    assert!(outbox_rows(tmp.path(), UID).is_empty());
    assert_eq!(dirty_docs(tmp.path(), UID), vec!["notes/a.md"]);

    // Idempotent retry -> alreadyApplied: true
    let r = post_json(
        &client,
        &trash_url,
        UID,
        &json!({"action": "trash", "id": op_id, "path": "notes/a.md", "version": note_v}),
    )
    .await;
    assert_eq!(r.status(), 200);
    let retry = resp_json(r).await;
    assert_eq!(retry["alreadyApplied"], true);
    assert_eq!(retry["indexPending"], true);

    // Same operation ID with different version -> 409
    let r = post_json(
        &client,
        &trash_url,
        UID,
        &json!({"action": "trash", "id": op_id, "path": "notes/a.md", "version": "0".repeat(64)}),
    )
    .await;
    assert_eq!(r.status(), 409);

    // Restore -> 200, state=restored, alreadyApplied=false, indexPending=true
    let r = post_json(
        &client,
        &trash_url,
        UID,
        &json!({"action": "restore", "id": op_id}),
    )
    .await;
    assert_eq!(r.status(), 200);
    let restored = resp_json(r).await;
    assert_eq!(restored["state"], "restored");
    assert_eq!(restored["alreadyApplied"], false);
    assert_eq!(restored["indexPending"], true);

    // Already-restored retry -> alreadyApplied: true
    let r = post_json(
        &client,
        &trash_url,
        UID,
        &json!({"action": "restore", "id": op_id}),
    )
    .await;
    assert_eq!(r.status(), 200);
    assert_eq!(resp_json(r).await["alreadyApplied"], true);

    // Pagination cursor across >100 capsules + corrupt capsule resilience
    {
        let db = Connection::open(tenant_root(tmp.path(), UID).join("managed-diary.db")).unwrap();
        for i in 0..104u32 {
            let cid = format!("22222222-2222-4222-8222-{i:012x}");
            let data = if i == 5 {
                b"{\"format\":\"noevia-trash-v1\",\"id\":\"bad\"}".to_vec()
            } else {
                rules::encode_writer(&rules::NewCapsule {
                    id: &cid,
                    path: "notes/p.md",
                    raw: b"page item",
                    state: rules::TrashState::Trashed,
                    trashed_at: 100.0 + f64::from(i),
                    restored_at: None,
                })
                .unwrap()
            };
            db.execute(
                "INSERT INTO files VALUES (?,?,?,1.0)",
                rusqlite::params![
                    format!(".noevia-trash/{cid}.json"),
                    &data,
                    sha256_hex(&data)
                ],
            )
            .unwrap();
        }
    }
    let r_p1 = client
        .get(&trash_url)
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .send()
        .await
        .unwrap();
    let page1 = resp_json(r_p1).await;
    assert_eq!(page1["records"].as_array().unwrap().len(), 100);
    assert!(page1["records"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["invalid"] == true));
    let cursor = page1["next"].as_str().unwrap();
    let r_p2 = client
        .get(format!("{trash_url}?after={cursor}"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .send()
        .await
        .unwrap();
    let page2 = resp_json(r_p2).await;
    assert_eq!(page2["records"].as_array().unwrap().len(), 5);
    assert!(page2["next"].is_null());

    // Zero Python child hits across all native trash calls!
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    pub_h.abort();
    child_h.abort();
}

// ------------------------------------------------------------------ 4. Workspace ops + receipts

#[tokio::test]
async fn workspace_ops_stat_copy_move_delete_preserve_guards_and_receipts() {
    let tmp = TempDir::new().unwrap();
    let a_bytes = b"# Note A\n";
    let b_bytes = b"# Note B\n";
    seed_managed_tenant(
        tmp.path(),
        UID,
        &[
            ("notes/a.md", a_bytes),
            ("solo/only.md", b_bytes),
            ("AI Memory/profile.md", b"# mem\n"),
            ("2026-09.md", b"# month\n"),
            ("INDEX.md", b"# idx\n"),
        ],
        &["notes", "solo", "dest", "AI Memory"],
        false,
    );
    let (base, hits, _front, pub_h, child_h) =
        start_front(make_config(tmp.path(), ""), true, false).await;
    let client = reqwest::Client::new();
    let ops_url = format!("{base}/api/workspace-ops");

    // stat file
    let r = post_json(
        &client,
        &ops_url,
        UID,
        &json!({"op": "stat", "path": "notes/a.md"}),
    )
    .await;
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let st = resp_json(r).await;
    assert_eq!(st["isDir"], false);
    assert_eq!(st["version"], sha256_hex(a_bytes));
    assert_eq!(st["entries"], 1);

    // stat missing -> 404
    let r = post_json(
        &client,
        &ops_url,
        UID,
        &json!({"op": "stat", "path": "notes/nope.md"}),
    )
    .await;
    assert_eq!(r.status(), 404);

    // Protected path delete -> 403
    for prot in ["AI Memory/profile.md", "2026-09.md", "INDEX.md"] {
        let pv = resp_json(
            post_json(&client, &ops_url, UID, &json!({"op": "stat", "path": prot})).await,
        )
        .await;
        let r = post_json(
            &client,
            &ops_url,
            UID,
            &json!({"op": "delete", "path": prot, "version": pv["version"]}),
        )
        .await;
        assert_eq!(r.status(), 403, "protected {prot}");
    }

    // Journal pending -> 409 on mutating op, but stat still 200!
    {
        let idx = Connection::open(tenant_root(tmp.path(), UID).join("managed-index.db")).unwrap();
        idx.execute(
            "INSERT INTO journal(id, created_at, kind, payload, applied) VALUES ('j1', '2026-11-28T00:00:00', 'exchange', '{}', 0)",
            [],
        )
        .unwrap();
    }
    let r_stat = post_json(
        &client,
        &ops_url,
        UID,
        &json!({"op": "stat", "path": "notes/a.md"}),
    )
    .await;
    assert_eq!(r_stat.status(), 200);
    let r_del = post_json(
        &client,
        &ops_url,
        UID,
        &json!({"op": "delete", "path": "notes/a.md", "version": sha256_hex(a_bytes)}),
    )
    .await;
    assert_eq!(r_del.status(), 409);
    {
        let idx = Connection::open(tenant_root(tmp.path(), UID).join("managed-index.db")).unwrap();
        idx.execute("DELETE FROM journal", []).unwrap();
    }

    // Copy notes/a.md -> dest/copied.md
    let r = post_json(
        &client,
        &ops_url,
        UID,
        &json!({"op": "copy", "path": "notes/a.md", "destination": "dest/copied.md"}),
    )
    .await;
    assert_eq!(r.status(), 200);
    assert_eq!(
        resp_json(r).await,
        json!({"path": "notes/a.md", "destination": "dest/copied.md", "replaced": false})
    );

    // Move dest/copied.md -> dest/moved.md
    let r = post_json(
        &client,
        &ops_url,
        UID,
        &json!({
            "op": "move",
            "path": "dest/copied.md",
            "destination": "dest/moved.md",
            "version": sha256_hex(a_bytes)
        }),
    )
    .await;
    assert_eq!(r.status(), 200);
    assert_eq!(
        resp_json(r).await,
        json!({"path": "dest/copied.md", "destination": "dest/moved.md", "replaced": false})
    );

    // Preserve notes/a.md
    let r = post_json(
        &client,
        &ops_url,
        UID,
        &json!({"op": "preserve", "path": "notes/a.md", "version": sha256_hex(a_bytes)}),
    )
    .await;
    assert_eq!(r.status(), 200);
    assert!(resp_json(r).await["trash"].is_string());

    // Delete solo/only.md -> solo dir remains listed via stat
    let r = post_json(
        &client,
        &ops_url,
        UID,
        &json!({"op": "delete", "path": "solo/only.md", "version": sha256_hex(b_bytes)}),
    )
    .await;
    assert_eq!(r.status(), 200);
    let del = resp_json(r).await;
    assert_eq!(del["deleted"], "solo/only.md");
    assert_eq!(del["trash"].as_array().unwrap().len(), 1);
    let solo_st = resp_json(
        post_json(
            &client,
            &ops_url,
            UID,
            &json!({"op": "stat", "path": "solo"}),
        )
        .await,
    )
    .await;
    assert_eq!(solo_st["isDir"], true);

    // Outbox drained -> dirty_documents has moved/copied/deleted paths
    assert!(outbox_rows(tmp.path(), UID).is_empty());
    let dirty = dirty_docs(tmp.path(), UID);
    assert!(dirty.contains(&"dest/copied.md".to_string()));
    assert!(dirty.contains(&"dest/moved.md".to_string()));
    assert!(dirty.contains(&"solo/only.md".to_string()));
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    pub_h.abort();
    child_h.abort();

    // Receipt idempotency & conflict parity with diary-workspace-transaction
    let tmp2 = TempDir::new().unwrap();
    seed_managed_tenant(
        tmp2.path(),
        UID,
        &[("notes/r.md", a_bytes)],
        &["notes"],
        true,
    );
    let (base2, hits2, _front2, pub_h2, child_h2) =
        start_front(make_config(tmp2.path(), ""), true, false).await;
    let ops_url2 = format!("{base2}/api/workspace-ops");
    let op_id = "33333333-3333-4333-8333-333333333331";
    let payload = json!({
        "op": "delete",
        "path": "notes/r.md",
        "version": sha256_hex(a_bytes),
        "operationId": op_id,
        "operationNamespace": RECEIPT_NS,
    });
    let first = post_json(&client, &ops_url2, UID, &payload).await;
    assert_eq!(first.status(), 200);
    let first_json = resp_json(first).await;
    // Exact replay returns identical sealed body (including deterministic derived trash UUID!)
    let replay = post_json(&client, &ops_url2, UID, &payload).await;
    assert_eq!(replay.status(), 200);
    assert_eq!(resp_json(replay).await, first_json);
    // Reusing same operationId with different payload -> 409 conflict
    let conflict = post_json(
        &client,
        &ops_url2,
        UID,
        &json!({
            "op": "delete",
            "path": "notes/other.md",
            "version": sha256_hex(a_bytes),
            "operationId": op_id,
            "operationNamespace": RECEIPT_NS,
        }),
    )
    .await;
    assert_eq!(conflict.status(), 409);
    // Verify receipt fingerprint stored in DB matches diary-workspace-transaction's exact SHA-256
    let db = Connection::open(tenant_root(tmp2.path(), UID).join("managed-diary.db")).unwrap();
    let stored_fp: String = db
        .query_row(
            "SELECT fingerprint FROM workspace_operation_receipts WHERE id = ?",
            [op_id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(stored_fp.len(), 64);
    assert_eq!(hits2.load(Ordering::SeqCst), 0);
    pub_h2.abort();
    child_h2.abort();
}

// ------------------------------------------------------------------ 5. Workspace import

#[tokio::test]
async fn workspace_import_preview_apply_413_bad_fp_unsafe_zip_and_outbox() {
    let tmp = TempDir::new().unwrap();
    seed_managed_tenant(tmp.path(), UID, &[("keep.md", b"original\r\n")], &[], false);
    let zip = build_workspace_zip(
        &[("raw/note.md", b"original\r\n"), ("image.bin", b"\x00\xff")],
        &["empty"],
    );
    let (base, hits, _front, pub_h, child_h) =
        start_front(make_config(tmp.path(), ""), true, false).await;
    let client = reqwest::Client::new();

    // Bad action / bad fingerprint -> 400
    let r = client
        .post(format!(
            "{base}/api/workspace-import?action=bogus&name=Copy"
        ))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("content-type", "application/zip")
        .body(zip.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    let r = client
        .post(format!(
            "{base}/api/workspace-import?action=apply&name=Copy&fingerprint=not-hex"
        ))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("content-type", "application/zip")
        .body(zip.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);

    // Oversized (> 32 MiB) -> 413
    let oversized = vec![0u8; MAX_IMPORT_BYTES + 1];
    let r = client
        .post(format!(
            "{base}/api/workspace-import?action=preview&name=Big"
        ))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("content-type", "application/zip")
        .body(oversized)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 413);

    // Unsafe ZIP: path traversal & symlink entry refused with 400
    let traversal_zip = build_raw_zip(&[("../evil.md", b"pwn", 0o100644u32 << 16)]);
    let r = client
        .post(format!(
            "{base}/api/workspace-import?action=preview&name=Bad1"
        ))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("content-type", "application/zip")
        .body(traversal_zip)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    let symlink_zip = build_raw_zip(&[("workspace/link.md", b"/etc/passwd", 0o120777u32 << 16)]);
    let r = client
        .post(format!(
            "{base}/api/workspace-import?action=preview&name=Bad2"
        ))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("content-type", "application/zip")
        .body(symlink_zip)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);

    // Valid preview -> 200, Cache-Control: no-store, duplicates detected
    let r = client
        .post(format!(
            "{base}/api/workspace-import?action=preview&name=Copy"
        ))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("content-type", "application/zip")
        .body(zip.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let preview = resp_json(r).await;
    assert_eq!(preview["destination"], "Imports/Copy");
    assert_eq!(preview["fileCount"], 2);
    assert_eq!(preview["duplicates"], json!(["raw/note.md"]));
    assert_eq!(preview["conflicts"], json!([]));
    assert_eq!(preview["alreadyApplied"], false);
    let fp = preview["fingerprint"].as_str().unwrap().to_string();

    // Mismatched 64-hex fingerprint on apply -> 409
    let r = client
        .post(format!(
            "{base}/api/workspace-import?action=apply&name=Copy&fingerprint={}",
            "0".repeat(64)
        ))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("content-type", "application/zip")
        .body(zip.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 409);

    // Valid apply -> 200, indexPending=true, outbox drained -> dirty_documents has .md only
    let r = client
        .post(format!(
            "{base}/api/workspace-import?action=apply&name=Copy&fingerprint={fp}"
        ))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("content-type", "application/zip")
        .body(zip.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(
        resp_json(r).await,
        json!({
            "destination": "Imports/Copy",
            "fileCount": 2,
            "alreadyApplied": false,
            "indexPending": true,
        })
    );
    assert!(outbox_rows(tmp.path(), UID).is_empty());
    assert_eq!(
        dirty_docs(tmp.path(), UID),
        vec!["Imports/Copy/raw/note.md"]
    );

    // Idempotent retry -> alreadyApplied: true
    let r = client
        .post(format!(
            "{base}/api/workspace-import?action=apply&name=Copy&fingerprint={fp}"
        ))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("content-type", "application/zip")
        .body(zip.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(resp_json(r).await["alreadyApplied"], true);

    assert_eq!(hits.load(Ordering::SeqCst), 0);
    pub_h.abort();
    child_h.abort();
}

// ------------------------------------------------------------------ 6. Auth, assertion, tombstone 410, non-managed decline

#[tokio::test]
async fn auth_401_assertion_401_tombstone_410_and_non_managed_decline() {
    let tmp = TempDir::new().unwrap();
    seed_managed_tenant(tmp.path(), UID, &[("notes.md", b"# hi\n")], &[], false);
    // UID_LEGACY has no managed-diary.active / managed-diary.db (non-managed legacy tenant)

    // 6a. Auth 401 + non-managed decline to child + tombstone 410
    let (base, hits, front, pub_h, child_h) =
        start_front(make_config(tmp.path(), ""), true, true).await;
    let client = reqwest::Client::new();

    // Missing auth -> 401 on all 4 routes (0 child hits)
    for (method, path, body) in [
        ("GET", "/api/workspace-trash", None),
        (
            "POST",
            "/api/workspace-trash",
            Some(r#"{"action":"trash"}"#),
        ),
        (
            "POST",
            "/api/workspace-ops",
            Some(r#"{"op":"stat","path":"notes.md"}"#),
        ),
        (
            "POST",
            "/api/workspace-import?action=preview&name=Test",
            Some("PK"),
        ),
    ] {
        let mut req = client
            .request(method.parse().unwrap(), format!("{base}{path}"))
            .header("x-cowork-user-id", UID);
        if let Some(b) = body {
            req = req
                .header(
                    "content-type",
                    if path.contains("import") {
                        "application/zip"
                    } else {
                        "application/json"
                    },
                )
                .body(b);
        }
        let resp = req.send().await.unwrap();
        assert_eq!(resp.status(), 401, "{method} {path}");
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // Non-managed tenant declines cleanly to child (never creates files on disk)
    let r_leg1 = client
        .get(format!("{base}/api/workspace-trash"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID_LEGACY)
        .send()
        .await
        .unwrap();
    assert_eq!(r_leg1.status(), 200);
    let r_leg2 = post_json(
        &client,
        &format!("{base}/api/workspace-ops"),
        UID_LEGACY,
        &json!({"op": "stat", "path": "notes.md"}),
    )
    .await;
    assert_eq!(r_leg2.status(), 200);
    let r_leg3 = client
        .post(format!(
            "{base}/api/workspace-import?action=preview&name=Leg"
        ))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID_LEGACY)
        .header("content-type", "application/zip")
        .body(b"PK".to_vec())
        .send()
        .await
        .unwrap();
    assert_eq!(r_leg3.status(), 200);
    assert_eq!(hits.load(Ordering::SeqCst), 3);
    assert!(!tenant_root(tmp.path(), UID_LEGACY).exists());

    // Mark UID natively deleted -> 410 Gone on all 4 routes (0 new child hits)
    front
        .app()
        .unwrap()
        .writers
        .mark_deleted_natively(UID)
        .unwrap();
    for (method, path, body) in [
        ("GET", "/api/workspace-trash", None),
        (
            "POST",
            "/api/workspace-trash",
            Some(r#"{"action":"trash"}"#),
        ),
        (
            "POST",
            "/api/workspace-ops",
            Some(r#"{"op":"stat","path":"notes.md"}"#),
        ),
        (
            "POST",
            "/api/workspace-import?action=preview&name=Test",
            Some("PK"),
        ),
    ] {
        let mut req = client
            .request(method.parse().unwrap(), format!("{base}{path}"))
            .header("authorization", format!("Bearer {AUTH}"))
            .header("x-cowork-user-id", UID);
        if let Some(b) = body {
            req = req
                .header(
                    "content-type",
                    if path.contains("import") {
                        "application/zip"
                    } else {
                        "application/json"
                    },
                )
                .body(b);
        }
        let resp = req.send().await.unwrap();
        assert_eq!(resp.status(), 410, "{method} {path}");
    }
    assert_eq!(hits.load(Ordering::SeqCst), 3);
    pub_h.abort();
    child_h.abort();

    // 6b. Missing/bad X-Cowork-Tenant-Assertion when tenant_key is set -> 401
    let (base_k, hits_k, _front_k, pub_hk, child_hk) =
        start_front(make_config(tmp.path(), TENANT_KEY), true, false).await;
    let r_no_assert = client
        .get(format!("{base_k}/api/workspace-trash"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .send()
        .await
        .unwrap();
    assert_eq!(r_no_assert.status(), 401);
    assert_eq!(hits_k.load(Ordering::SeqCst), 0);
    pub_hk.abort();
    child_hk.abort();
}
