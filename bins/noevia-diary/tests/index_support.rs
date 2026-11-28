#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
//! Diary S3 (`DIARY_RUST_INDEX_SUPPORT=1`) integration tests:
//! - strict switch validation (stdin + `--main`, ASCII + non-UTF-8, no echoing)
//! - OFF isolation (`index_enabled=true` continues to 421-decline)
//! - ON native reads/writes/edits with `index_enabled=true` (monthly `index_month` + daily skip)
//! - standing-section reads & updates (`AnswerStore`)
//! - batched cold-open dirty marking (`mark_dirty_batch`) on 250 synthetic `.md` files
//! - `--main` Front routing (ON = 0 child hits, OFF = forwarded to child)

use chrono::Datelike;
use diary_core::assembler::Store as _;
use diary_core::pipeline::Journal as _;
use noevia_diary::answer_store::AnswerStore;
use noevia_diary::config::Config;
use noevia_diary::corpus::{self, BaseCorpus};
use noevia_diary::front::Front;
use noevia_diary::index_support::{INVALID_SWITCH_MSG, SWITCH};
use noevia_diary::managed;
use noevia_diary::recovery::{self, State};
use noevia_diary::server::App;
use noevia_diary::write::{Journal, Store, Writers};
use noevia_diary::writes::Ctx;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

const AUTH: &str = "s3-test-auth-token";
const FORWARD_SECRET: &str = "s3-test-forward-secret";
const CONTROL_TOKEN: &str = "s3-test-control-token";
const UID: &str = "33333333-3333-4333-8333-333333333333";

fn tenant_root(data_root: &Path, uid: &str) -> PathBuf {
    data_root.join("users").join(uid)
}

fn seed_managed_tenant(data_root: &Path, uid: &str, settings: Value, files: &[(&str, &str)]) {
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
        [settings.to_string()],
    )
    .unwrap();
    for (p, content) in files {
        db.execute(
            "INSERT INTO files(path, data, version, updated) VALUES (?, ?, 'v1', 1.0)",
            rusqlite::params![p, content.as_bytes()],
        )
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

fn make_config(data_root: &Path, index_enabled: bool) -> Config {
    let v = json!({
        "port": 0,
        "control_token": CONTROL_TOKEN,
        "forward_secret": FORWARD_SECRET,
        "auth_token": AUTH,
        "tenant_key": "",
        "data_root": data_root.to_str().unwrap(),
        "legacy_user_id": "",
        "corpus": {
            "monthly_prefix": "",
            "entry_layout": "monthly",
            "entries_prefix": "Entries",
            "index_file": "INDEX.md",
            "month_file_template": "{year}-{month02}.md",
            "index_enabled": index_enabled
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
        "native_writers": [UID]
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

#[test]
fn invalid_switch_refuses_startup_in_both_modes_without_echoing() {
    let bin = env!("CARGO_BIN_EXE_noevia-diary");
    for (mode, args) in [("stdin", vec![]), ("main", vec!["--main", "--", "true"])] {
        let secret = "s3-super-secret-invalid-val";
        let out = Command::new(bin)
            .args(&args)
            .env(SWITCH, secret)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{mode} mode must exit 2");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(INVALID_SWITCH_MSG),
            "{mode} stderr missing expected message: {stderr}"
        );
        assert!(
            !stderr.contains(secret),
            "{mode} stderr echoed secret value: {stderr}"
        );
    }

    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let bad = OsStr::from_bytes(b"nonutf8-secret-\xff");
        let out = Command::new(bin).env(SWITCH, bad).output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(INVALID_SWITCH_MSG));
        assert!(!stderr.contains("nonutf8-secret"));
    }
}

#[tokio::test]
async fn off_switch_preserves_421_decline_for_index_enabled_tenant() {
    let dir = TempDir::new().unwrap();
    seed_managed_tenant(
        dir.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[("2026-11.md", "# November 2026\n")],
    );
    let app = Arc::new(App::new(make_config(dir.path(), true)).with_index_support(false));
    let (base, handle) = start_server(app).await;
    let client = reqwest::Client::new();

    let resp = client
        .get(format!("{base}/api/months"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("x-noevia-diary-forward", FORWARD_SECRET)
        .header("x-noevia-diary-recovered", "1")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 421);
    assert_eq!(
        resp.headers()
            .get("x-noevia-diary-decline")
            .and_then(|v| v.to_str().ok()),
        Some("1")
    );
    handle.abort();
}

#[tokio::test]
async fn on_switch_serves_reads_and_writes_and_updates_index_md_monthly() {
    let dir = TempDir::new().unwrap();
    seed_managed_tenant(
        dir.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[],
    );
    let app = Arc::new(App::new(make_config(dir.path(), true)).with_index_support(true));
    let (base, handle) = start_server(app).await;
    let client = reqwest::Client::new();

    let now = chrono::Local::now().fixed_offset();
    let now_iso = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
    let ym = now.format("%Y-%m").to_string();
    let expected_doc = format!("{ym}.md");
    let expected_link = format!(
        "[{} {}]({expected_doc})",
        corpus::MONTHS[(now.month() - 1) as usize],
        now.year()
    );

    // 1. Append first synthetic exchange in monthly layout -> creates YYYY-MM.md + INDEX.md
    let append_body = json!({
        "requestId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa1",
        "title": "Morning check-in",
        "text": "Synthetic entry one for S3 index support.",
        "entryTime": now_iso
    });
    let resp = client
        .post(format!("{base}/api/entries/append"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("x-noevia-diary-forward", FORWARD_SECRET)
        .header("x-noevia-diary-writer", "1")
        .header("content-type", "application/json")
        .body(serde_json::to_vec(&append_body).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let body: Value = serde_json::from_slice(&resp.bytes().await.unwrap()).unwrap();
    assert_eq!(body["ok"], true);
    assert_eq!(body["queued"], false);
    assert_eq!(body["document"], expected_doc);

    // Verify INDEX.md was created and contains the month link
    let (managed, _) = managed::ready_for_write(&tenant_root(dir.path(), UID), UID, true)
        .unwrap()
        .unwrap();
    let index_text = managed
        .get_text("INDEX.md")
        .unwrap()
        .expect("INDEX.md must exist");
    assert!(
        index_text.contains(&expected_link),
        "INDEX.md missing month link: {index_text}"
    );

    // Verify journal contains applied exchange + applied index_month
    let idx = Connection::open(tenant_root(dir.path(), UID).join("managed-index.db")).unwrap();
    let rows: Vec<(String, i64)> = idx
        .prepare("SELECT kind, applied FROM journal ORDER BY rowid")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        vec![("exchange".to_string(), 1), ("index_month".to_string(), 1),]
    );

    // 2. Append second exchange in same month -> month link must NOT be duplicated
    let append_body_2 = json!({
        "requestId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa2",
        "title": "Evening check-in",
        "text": "Synthetic entry two in same month.",
        "entryTime": now_iso
    });
    let resp2 = client
        .post(format!("{base}/api/entries/append"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("x-noevia-diary-forward", FORWARD_SECRET)
        .header("x-noevia-diary-writer", "1")
        .header("content-type", "application/json")
        .body(serde_json::to_vec(&append_body_2).unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(resp2.status().as_u16(), 200);
    let index_text_2 = managed.get_text("INDEX.md").unwrap().unwrap();
    assert_eq!(
        index_text_2.matches(&expected_link).count(),
        1,
        "month link must not be duplicated: {index_text_2}"
    );

    // 3. Native GET /api/months & GET /api/day succeed with 200 (not 421)
    let months_resp = client
        .get(format!("{base}/api/months"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("x-noevia-diary-forward", FORWARD_SECRET)
        .header("x-noevia-diary-recovered", "1")
        .header("x-noevia-diary-recovered-here", "1")
        .send()
        .await
        .unwrap();
    assert_eq!(months_resp.status().as_u16(), 200);
    let months_json: Value = serde_json::from_slice(&months_resp.bytes().await.unwrap()).unwrap();
    assert_eq!(months_json["months"].as_array().unwrap().len(), 1);
    assert_eq!(months_json["months"][0]["id"], ym);

    let day_resp = client
        .get(format!("{base}/api/day?month={ym}"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("x-noevia-diary-forward", FORWARD_SECRET)
        .header("x-noevia-diary-recovered", "1")
        .header("x-noevia-diary-recovered-here", "1")
        .send()
        .await
        .unwrap();
    assert_eq!(day_resp.status().as_u16(), 200);
    let day_json: Value = serde_json::from_slice(&day_resp.bytes().await.unwrap()).unwrap();
    assert!(day_json["log"]
        .as_str()
        .unwrap()
        .contains("Synthetic entry one for S3 index support."));

    handle.abort();
}

#[tokio::test]
async fn on_switch_daily_layout_skips_index_month_enqueue() {
    let dir = TempDir::new().unwrap();
    seed_managed_tenant(
        dir.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "daily"}),
        &[],
    );
    let app = Arc::new(App::new(make_config(dir.path(), true)).with_index_support(true));
    let (base, handle) = start_server(app).await;
    let client = reqwest::Client::new();

    let resp = client
        .post(format!("{base}/api/entries/append"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("x-noevia-diary-forward", FORWARD_SECRET)
        .header("x-noevia-diary-writer", "1")
        .header("content-type", "application/json")
        .body(
            serde_json::to_vec(&json!({
                "requestId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa3",
                "title": "Daily note",
                "text": "Synthetic daily note.",
                "entryTime": chrono::Local::now().fixed_offset().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
            }))
            .unwrap(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);

    let idx = Connection::open(tenant_root(dir.path(), UID).join("managed-index.db")).unwrap();
    let kinds: Vec<String> = idx
        .prepare("SELECT kind FROM journal ORDER BY rowid")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(kinds, vec!["exchange".to_string()]);
    handle.abort();
}

#[test]
fn answer_store_standing_sections_update_and_read_with_index_support() {
    let dir = TempDir::new().unwrap();
    seed_managed_tenant(
        dir.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[],
    );
    let root = tenant_root(dir.path(), UID);
    let (reader, settings) = managed::ready_for_write(&root, UID, true).unwrap().unwrap();
    let base = BaseCorpus {
        index_enabled: json!(true),
        ..Default::default()
    };
    assert!(corpus::layout(&base, &settings).is_none());
    let layout = corpus::layout_for(&base, &settings, true).expect("S3 layout must resolve");
    assert!(layout.index_enabled);

    Writers::default()
        .with_lock(UID, |held| {
            let journal = Journal::open(&root.join("managed-index.db"), held).unwrap();
            let recovery_state = Mutex::new(State::default());
            let ctx = Ctx {
                recovery: &recovery_state,
                reader: &reader,
                store: Store::new(&root.join("managed-diary.db")),
                journal,
                layout: &layout,
                batch_dirty: true,
            };
            let mut store =
                AnswerStore::new(&ctx, chrono::NaiveTime::from_hms_opt(12, 0, 0).unwrap());
            assert!(store.index_enabled());

            // Malformed-only ops -> Ok(None), no journal row
            let none = store
                .update_standing_sections(
                    &json!([{"action": "add", "text": 42}]),
                    &json!("not-a-list"),
                    "2026-11-27",
                )
                .unwrap();
            assert!(none.is_none());

            // Valid ops (mixed with malformed op) -> sanitized, persisted to INDEX.md
            let jid = store
                .update_standing_sections(
                    &json!([
                        {"action": "add", "text": "Should we schedule a hiking trip?"},
                        {"action": "add", "text": 999}
                    ]),
                    &json!([
                        {"action": "add", "text": "Started S3 rewrite", "date": "2026-11-27"}
                    ]),
                    "2026-11-27",
                )
                .unwrap();
            assert!(jid.is_some());

            let standing = context_store_standing(&store);
            assert!(
                standing.contains("Should we schedule a hiking trip?"),
                "standing sections missing open question: {standing}"
            );
            assert!(
                standing.contains("Started S3 rewrite"),
                "standing sections missing timeline item: {standing}"
            );
        })
        .unwrap();
}

fn context_store_standing(store: &AnswerStore<'_, '_>) -> String {
    store.standing_sections_text(0).unwrap()
}

#[test]
fn batched_cold_open_recovery_marks_250_documents_and_drains_outbox() {
    let dir = TempDir::new().unwrap();
    let owned: Vec<(String, String)> = (0..250)
        .map(|i| {
            (
                format!("Entries/2026/November/doc-{i:03}.md"),
                format!("# Doc {i}\n"),
            )
        })
        .collect();
    let refs: Vec<(&str, &str)> = owned
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    seed_managed_tenant(
        dir.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "daily"}),
        &refs,
    );
    let root = tenant_root(dir.path(), UID);
    {
        let db = Connection::open(root.join("managed-diary.db")).unwrap();
        db.execute(
            "INSERT INTO workspace_index_outbox(path) VALUES ('outbox-a.md'), ('outbox-b.md')",
            [],
        )
        .unwrap();
    }

    let (reader, settings) = managed::ready_for_write(&root, UID, true).unwrap().unwrap();
    let base = BaseCorpus {
        index_enabled: json!(true),
        ..Default::default()
    };
    let layout = corpus::layout_for(&base, &settings, true).unwrap();

    Writers::default()
        .with_lock(UID, |held| {
            let journal = Journal::open(&root.join("managed-index.db"), held).unwrap();
            let recovery_state = Mutex::new(State::default());
            let ctx = Ctx {
                recovery: &recovery_state,
                reader: &reader,
                store: Store::new(&root.join("managed-diary.db")),
                journal,
                layout: &layout,
                batch_dirty: true,
            };
            recovery::recover(&ctx).unwrap();
            let dirty = ctx.journal.dirty_documents().unwrap();
            assert_eq!(
                dirty.len(),
                252,
                "250 .md files + 2 outbox paths must be dirty"
            );
            assert!(dirty.contains(&"outbox-a.md".to_string()));
            assert!(dirty.contains(&"outbox-b.md".to_string()));
        })
        .unwrap();

    let db = Connection::open(root.join("managed-diary.db")).unwrap();
    let remaining: i64 = db
        .query_row("SELECT COUNT(*) FROM workspace_index_outbox", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(remaining, 0, "outbox must be empty after recovery");
}

#[tokio::test]
async fn front_main_mode_serves_index_enabled_tenant_natively_with_zero_child_hits() {
    let dir = TempDir::new().unwrap();
    seed_managed_tenant(
        dir.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[("2026-11.md", "# November 2026\n")],
    );

    let child_hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = child_hits.clone();
    let child_router = axum::Router::new().fallback(move || {
        let hits = hits_clone.clone();
        async move {
            hits.fetch_add(1, Ordering::SeqCst);
            (
                axum::http::StatusCode::OK,
                [("x-noevia-diary-recovered", "1")],
                r#"{"months":[{"month":"2026-11"}],"source":"child"}"#,
            )
        }
    });
    let child_l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let child_port = child_l.local_addr().unwrap().port();
    let child_task = tokio::spawn(async move {
        let _ = axum::serve(child_l, child_router).await;
    });

    // Run Front with index_support = true
    let front_on = Arc::new(
        Front::new(CONTROL_TOKEN.into(), FORWARD_SECRET.into(), child_port)
            .with_index_support(true),
    );
    front_on.install(make_config(dir.path(), true)).unwrap();
    let pub_l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pub_addr = pub_l.local_addr().unwrap();
    let front_clone = front_on.clone();
    let front_task = tokio::spawn(async move {
        let router = axum::Router::new().fallback(move |req| {
            let f = front_clone.clone();
            async move { noevia_diary::front::public(f, req).await }
        });
        let _ = axum::serve(pub_l, router).await;
    });

    let client = reqwest::Client::new();
    // Native write (append) on Front with index_support=true -> 0 child hits
    let resp = client
        .post(format!("http://{pub_addr}/api/entries/append"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("content-type", "application/json")
        .body(
            serde_json::to_vec(&json!({
                "requestId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa4",
                "title": "Front S3",
                "text": "Written natively through Front with INDEX.md enabled.",
                "entryTime": chrono::Local::now().fixed_offset().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
            }))
            .unwrap(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(
        child_hits.load(Ordering::SeqCst),
        0,
        "Front with index_support=true must serve index_enabled=true write with 0 child hits"
    );

    front_task.abort();
    child_task.abort();
}

#[tokio::test]
async fn over_capacity_index_declines_append_and_import_without_quarantine() {
    let dir = TempDir::new().unwrap();
    let src_dir = TempDir::new().unwrap();
    let ext_file = src_dir.path().join("2026-11-28-note.md");
    std::fs::write(&ext_file, "External note for over-capacity decline test.\n").unwrap();

    // > 1 MiB INDEX.md exceeds diary_index_transform::MAX_INPUT_BYTES
    let huge_index = format!("## Months\n\n{}\n", "a".repeat(1_100_000));
    seed_managed_tenant(
        dir.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[("INDEX.md", &huge_index)],
    );

    let mut cfg_val: Value = serde_json::from_value(json!({
        "port": 0,
        "control_token": CONTROL_TOKEN,
        "forward_secret": FORWARD_SECRET,
        "auth_token": AUTH,
        "tenant_key": "",
        "data_root": dir.path().to_str().unwrap(),
        "legacy_user_id": "",
        "corpus": {
            "monthly_prefix": "",
            "entry_layout": "monthly",
            "entries_prefix": "Entries",
            "index_file": "INDEX.md",
            "month_file_template": "{year}-{month02}.md",
            "index_enabled": true
        },
        "llm": {
            "main": {"base_url": "http://127.0.0.1:9/v1", "chat_model": "stub", "setting_key": "LLM_CHAT_MODEL", "fallback_setting_key": "LLM_CHAT_FALLBACK_MODEL"},
            "aux": {"base_url": "http://127.0.0.1:9/v1", "chat_model": "stub", "setting_key": "LLM_AUX_MODEL", "fallback_setting_key": "LLM_AUX_FALLBACK_MODEL"},
            "aux_prefers_main": true,
            "configured": "stub"
        },
        "corpus_write_impl": "rust",
        "native_routes": ["/api/months", "/api/day", "/api/files", "/api/file", "/api/storage-status"],
        "native_writers": [UID],
        "external_sources": [src_dir.path().to_str().unwrap()]
    }))
    .unwrap();
    let _ = &mut cfg_val;
    let cfg = noevia_diary::config::parse(&cfg_val.to_string()).unwrap();
    let app = Arc::new(App::new(cfg).with_index_support(true));
    let (base, handle) = start_server(app).await;
    let client = reqwest::Client::new();

    // POST /api/entries/append must 421-decline BEFORE any mutation/enqueue
    let resp = client
        .post(format!("{base}/api/entries/append"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("x-noevia-diary-forward", FORWARD_SECRET)
        .header("x-noevia-diary-writer", "1")
        .header("content-type", "application/json")
        .body(
            serde_json::to_vec(&json!({
                "requestId": "cccccccc-cccc-4ccc-8ccc-ccccccccccc1",
                "title": "Overcap",
                "text": "Should decline to Python without quarantining.",
                "entryTime": chrono::Local::now().fixed_offset().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
            }))
            .unwrap(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status().as_u16(),
        421,
        "over-capacity append must 421-decline"
    );

    // POST /api/external-sources/import must also 421-decline BEFORE any mutation/enqueue
    let imp_resp = client
        .post(format!("{base}/api/external-sources/import"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("x-noevia-diary-forward", FORWARD_SECRET)
        .header("x-noevia-diary-writer", "1")
        .header("content-type", "application/json")
        .body(
            serde_json::to_vec(&json!({
                "source_path": src_dir.path().to_str().unwrap(),
                "rel_path": "2026-11-28-note.md"
            }))
            .unwrap(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(
        imp_resp.status().as_u16(),
        421,
        "over-capacity import must 421-decline"
    );

    // Zero journal rows, zero quarantines, INDEX.md untouched
    let idx = Connection::open(tenant_root(dir.path(), UID).join("managed-index.db")).unwrap();
    let jcount: i64 = idx
        .query_row("SELECT COUNT(*) FROM journal", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        jcount, 0,
        "declined over-capacity writes must not enqueue or quarantine"
    );

    handle.abort();
}

#[test]
fn standing_sections_declines_over_capacity_bad_ops_and_unsafe_path_without_enqueue() {
    let dir = TempDir::new().unwrap();
    let huge_index = format!("## Months\n\n{}\n", "b".repeat(1_100_000));
    seed_managed_tenant(
        dir.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[("INDEX.md", &huge_index)],
    );
    let root = tenant_root(dir.path(), UID);
    let (reader, settings) = managed::ready_for_write(&root, UID, false)
        .unwrap()
        .unwrap();
    let base = BaseCorpus {
        index_enabled: json!(true),
        ..Default::default()
    };
    let layout = corpus::layout_for(&base, &settings, true).unwrap();

    Writers::default()
        .with_lock(UID, |held| {
            let journal = Journal::open(&root.join("managed-index.db"), held).unwrap();
            let recovery_state = Mutex::new(State::default());
            let ctx = Ctx {
                recovery: &recovery_state,
                reader: &reader,
                store: Store::new(&root.join("managed-diary.db")),
                journal,
                layout: &layout,
                batch_dirty: true,
            };
            // 1. Over-capacity INDEX.md
            let r1 = noevia_diary::index_support::update_standing_sections(
                &ctx,
                &json!([{"action": "add", "text": "ok"}]),
                &json!([]),
                "2026-11-28",
            );
            assert!(r1.is_err(), "over-capacity INDEX.md must decline");
        })
        .unwrap();

    // Now test normal INDEX.md with too many ops, >64KiB field, non-string date, and unsafe path
    let dir2 = TempDir::new().unwrap();
    seed_managed_tenant(
        dir2.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[],
    );
    let root2 = tenant_root(dir2.path(), UID);
    let (reader2, settings2) = managed::ready_for_write(&root2, UID, false)
        .unwrap()
        .unwrap();
    let layout2 = corpus::layout_for(&base, &settings2, true).unwrap();

    Writers::default()
        .with_lock(UID, |held| {
            let journal = Journal::open(&root2.join("managed-index.db"), held).unwrap();
            let recovery_state = Mutex::new(State::default());
            let ctx = Ctx {
                recovery: &recovery_state,
                reader: &reader2,
                store: Store::new(&root2.join("managed-diary.db")),
                journal,
                layout: &layout2,
                batch_dirty: true,
            };
            // >1000 ops per list / >2000 total
            let many: Vec<Value> = (0..1001)
                .map(|i| json!({"action": "add", "text": format!("q{i}")}))
                .collect();
            assert!(noevia_diary::index_support::update_standing_sections(
                &ctx,
                &Value::Array(many),
                &json!([]),
                "2026-11-28",
            )
            .is_err());

            // >64 KiB field
            let big_text = "z".repeat(70_000);
            assert!(noevia_diary::index_support::update_standing_sections(
                &ctx,
                &json!([{"action": "add", "text": big_text}]),
                &json!([]),
                "2026-11-28",
            )
            .is_err());

            // non-string date
            assert!(noevia_diary::index_support::update_standing_sections(
                &ctx,
                &json!([]),
                &json!([{"action": "add", "text": "ev", "date": 20261128}]),
                "2026-11-28",
            )
            .is_err());

            // unsafe index_path
            let mut unsafe_layout = layout2.clone();
            unsafe_layout.index_file = "../escape.md".into();
            let ctx_unsafe = Ctx {
                recovery: ctx.recovery,
                reader: ctx.reader,
                store: Store::new(&root2.join("managed-diary.db")),
                journal: ctx.journal,
                layout: &unsafe_layout,
                batch_dirty: true,
            };
            assert!(!noevia_diary::index_support::can_register_month(
                &ctx_unsafe,
                "2026-11.md",
                "November 2026"
            )
            .unwrap());
            assert!(noevia_diary::index_support::update_standing_sections(
                &ctx_unsafe,
                &json!([{"action": "add", "text": "ok"}]),
                &json!([]),
                "2026-11-28",
            )
            .is_err());
        })
        .unwrap();

    for r in [&root, &root2] {
        let idx = Connection::open(r.join("managed-index.db")).unwrap();
        let jcount: i64 = idx
            .query_row("SELECT COUNT(*) FROM journal", [], |r| r.get(0))
            .unwrap();
        let dcount: i64 = idx
            .query_row("SELECT COUNT(*) FROM dirty_documents", [], |r| r.get(0))
            .unwrap();
        assert_eq!(jcount, 0, "no journal rows may be enqueued on decline");
        assert_eq!(dcount, 0, "no dirty_documents may be marked on decline");
    }
}

#[tokio::test]
async fn append_request_id_retry_repairs_missing_index_month() {
    let dir = TempDir::new().unwrap();
    let now = chrono::Local::now();
    let ym = format!("{:04}-{:02}", now.year(), now.month());
    let month_file = format!("{ym}.md");
    let req_id = "dddddddd-dddd-4ddd-8ddd-ddddddddddd1";

    // Simulate a committed exchange whose index_month link is missing from INDEX.md.
    let pre_month = format!(
        "# Month\n\n## {}\n\n### 12:00 — Retry\n\n**Me:** already committed\n\n<!-- xid:{req_id} -->\n",
        now.format("%Y-%m-%d")
    );
    seed_managed_tenant(
        dir.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[(month_file.as_str(), &pre_month)],
    );

    let app = Arc::new(App::new(make_config(dir.path(), true)).with_index_support(true));
    let (base, handle) = start_server(app).await;
    let client = reqwest::Client::new();

    let resp = client
        .post(format!("{base}/api/entries/append"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("x-noevia-diary-forward", FORWARD_SECRET)
        .header("x-noevia-diary-writer", "1")
        .header("content-type", "application/json")
        .body(
            serde_json::to_vec(&json!({
                "requestId": req_id,
                "title": "Retry",
                "text": "already committed",
                "entryTime": now.fixed_offset().to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
            }))
            .unwrap(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);

    let db = Connection::open(tenant_root(dir.path(), UID).join("managed-diary.db")).unwrap();
    let index_bytes: Vec<u8> = db
        .query_row("SELECT data FROM files WHERE path = 'INDEX.md'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let index_text = String::from_utf8(index_bytes).unwrap();
    assert!(
        index_text.contains(&format!("({month_file})")),
        "retry with same requestId must repair missing INDEX.md link: {index_text}"
    );
    handle.abort();
}

#[test]
fn log_exchange_enqueues_both_before_apply_and_survives_index_apply_error() {
    let dir = TempDir::new().unwrap();
    seed_managed_tenant(
        dir.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[],
    );
    let root = tenant_root(dir.path(), UID);

    // Inject a failure ONLY when writing INDEX.md so exchange commits while index_month fails
    // to apply; index_month must already be in the journal (applied=0) and log_exchange must
    // still return Ok(xid).
    {
        let db = Connection::open(root.join("managed-diary.db")).unwrap();
        db.execute_batch(
            "CREATE TRIGGER fail_index_write BEFORE INSERT ON files
             WHEN NEW.path = 'INDEX.md'
             BEGIN
               SELECT RAISE(ABORT, 'injected index write failure');
             END;",
        )
        .unwrap();
    }

    let (reader, settings) = managed::ready_for_write(&root, UID, false)
        .unwrap()
        .unwrap();
    let base = BaseCorpus {
        index_enabled: json!(true),
        ..Default::default()
    };
    let layout = corpus::layout_for(&base, &settings, true).unwrap();
    let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
    let now = chrono::NaiveTime::from_hms_opt(12, 0, 0).unwrap();

    Writers::default()
        .with_lock(UID, |held| {
            let journal = Journal::open(&root.join("managed-index.db"), held).unwrap();
            let recovery_state = Mutex::new(State::default());
            let ctx = Ctx {
                recovery: &recovery_state,
                reader: &reader,
                store: Store::new(&root.join("managed-diary.db")),
                journal,
                layout: &layout,
                batch_dirty: true,
            };
            let xid = noevia_diary::answer_store::log_exchange(
                &ctx,
                day,
                now,
                "Ordering",
                "user text",
                "assistant text",
            )
            .expect("post-commit index_month apply error must not fail committed exchange");
            assert!(!xid.is_empty());
        })
        .unwrap();

    let idx = Connection::open(root.join("managed-index.db")).unwrap();
    let rows: Vec<(String, i64)> = idx
        .prepare("SELECT kind, applied FROM journal ORDER BY rowid")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        vec![("exchange".to_string(), 1), ("index_month".to_string(), 0),],
        "exchange must be applied and index_month must remain pending for replay"
    );
}

#[tokio::test]
async fn external_sources_import_with_index_enabled_updates_index_md() {
    let dir = TempDir::new().unwrap();
    let src_dir = TempDir::new().unwrap();
    let ext_file = src_dir.path().join("2026-11-28-journal.md");
    std::fs::write(&ext_file, "Imported synthetic journal text.\n").unwrap();

    seed_managed_tenant(
        dir.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[],
    );
    let cfg = noevia_diary::config::parse(
        &json!({
            "port": 0,
            "control_token": CONTROL_TOKEN,
            "forward_secret": FORWARD_SECRET,
            "auth_token": AUTH,
            "tenant_key": "",
            "data_root": dir.path().to_str().unwrap(),
            "legacy_user_id": "",
            "corpus": {
                "monthly_prefix": "",
                "entry_layout": "monthly",
                "entries_prefix": "Entries",
                "index_file": "INDEX.md",
                "month_file_template": "{year}-{month02}.md",
                "index_enabled": true
            },
            "llm": {
                "main": {"base_url": "http://127.0.0.1:9/v1", "chat_model": "stub", "setting_key": "LLM_CHAT_MODEL", "fallback_setting_key": "LLM_CHAT_FALLBACK_MODEL"},
                "aux": {"base_url": "http://127.0.0.1:9/v1", "chat_model": "stub", "setting_key": "LLM_AUX_MODEL", "fallback_setting_key": "LLM_AUX_FALLBACK_MODEL"},
                "aux_prefers_main": true,
                "configured": "stub"
            },
            "corpus_write_impl": "rust",
            "native_routes": ["/api/months", "/api/day", "/api/files", "/api/file", "/api/storage-status"],
            "native_writers": [UID],
            "external_sources": [src_dir.path().to_str().unwrap()]
        })
        .to_string(),
    )
    .unwrap();
    let app = Arc::new(App::new(cfg).with_index_support(true));
    let (base, handle) = start_server(app).await;
    let client = reqwest::Client::new();

    let resp = client
        .post(format!("{base}/api/external-sources/import"))
        .header("authorization", format!("Bearer {AUTH}"))
        .header("x-cowork-user-id", UID)
        .header("x-noevia-diary-forward", FORWARD_SECRET)
        .header("x-noevia-diary-writer", "1")
        .header("content-type", "application/json")
        .body(
            serde_json::to_vec(&json!({
                "source_path": src_dir.path().to_str().unwrap(),
                "rel_path": "2026-11-28-journal.md"
            }))
            .unwrap(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let body: Value = serde_json::from_slice(&resp.bytes().await.unwrap()).unwrap();
    assert_eq!(body["imported"], true);
    assert_eq!(body["day"], "2026-11-28");

    let db = Connection::open(tenant_root(dir.path(), UID).join("managed-diary.db")).unwrap();
    let index_bytes: Vec<u8> = db
        .query_row("SELECT data FROM files WHERE path = 'INDEX.md'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let index_text = String::from_utf8(index_bytes).unwrap();
    assert!(
        index_text.contains("- [November 2026](2026-11.md)"),
        "external import with index_enabled must update INDEX.md: {index_text}"
    );

    let idx = Connection::open(tenant_root(dir.path(), UID).join("managed-index.db")).unwrap();
    let rows: Vec<(String, i64)> = idx
        .prepare("SELECT kind, applied FROM journal ORDER BY rowid")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        rows,
        vec![("exchange".to_string(), 1), ("index_month".to_string(), 1),]
    );
    handle.abort();
}

#[test]
fn mark_dirty_batch_is_single_transaction_and_rolls_back_on_error() {
    let dir = TempDir::new().unwrap();
    seed_managed_tenant(
        dir.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "daily"}),
        &[],
    );
    let root = tenant_root(dir.path(), UID);

    // Inject an error mid-batch via a BEFORE INSERT trigger; because mark_dirty_batch runs in ONE
    // SQLite transaction, earlier rows in the same batch must roll back cleanly.
    {
        let idx = Connection::open(root.join("managed-index.db")).unwrap();
        idx.execute_batch(
            "CREATE TRIGGER fail_mid_batch BEFORE INSERT ON dirty_documents
             WHEN NEW.document = 'fail-on-me.md'
             BEGIN
               SELECT RAISE(ABORT, 'injected batch failure');
             END;",
        )
        .unwrap();
    }

    Writers::default()
        .with_lock(UID, |held| {
            let journal = Journal::open(&root.join("managed-index.db"), held).unwrap();
            let docs = vec![
                "doc-1.md".to_string(),
                "doc-2.md".to_string(),
                "fail-on-me.md".to_string(),
                "doc-4.md".to_string(),
            ];
            let err = journal.mark_dirty_batch(&docs);
            assert!(err.is_err(), "injected trigger must fail mark_dirty_batch");
        })
        .unwrap();

    let idx = Connection::open(root.join("managed-index.db")).unwrap();
    let remaining: i64 = idx
        .query_row("SELECT COUNT(*) FROM dirty_documents", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        remaining, 0,
        "mark_dirty_batch must roll back all earlier inserts in the single transaction"
    );
}

#[test]
fn recovery_supported_declines_unsafe_index_path_and_mid_batch_parse_cap_crossing() {
    // 1. Unsafe index_path declines before reading/simulating.
    let dir1 = TempDir::new().unwrap();
    seed_managed_tenant(
        dir1.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[],
    );
    let root1 = tenant_root(dir1.path(), UID);
    {
        let idx = Connection::open(root1.join("managed-index.db")).unwrap();
        idx.execute(
            "INSERT INTO journal(id, created_at, kind, payload, applied) VALUES ('unsafe-m', '2026-11-28T00:00:00Z', 'index_month', ?, 0)",
            [r#"{"month": "2026-11.md", "label": "November 2026"}"#],
        )
        .unwrap();
    }
    let (reader1, settings1) = managed::ready_for_write(&root1, UID, false)
        .unwrap()
        .unwrap();
    let base = BaseCorpus {
        index_enabled: json!(true),
        ..Default::default()
    };
    let mut unsafe_layout = corpus::layout_for(&base, &settings1, true).unwrap();
    unsafe_layout.index_file = "../escape.md".into();
    Writers::default()
        .with_lock(UID, |held| {
            let journal = Journal::open(&root1.join("managed-index.db"), held).unwrap();
            let recovery_state = Mutex::new(State::default());
            let ctx = Ctx {
                recovery: &recovery_state,
                reader: &reader1,
                store: Store::new(&root1.join("managed-diary.db")),
                journal,
                layout: &unsafe_layout,
                batch_dirty: true,
            };
            assert!(
                !recovery::supported(&ctx),
                "unsafe index_path must decline in recovery::supported"
            );
        })
        .unwrap();

    // 2. Multi-row batch crossing the asymmetric 1 MiB parse cap (still well under 2 MiB render cap).
    let dir2 = TempDir::new().unwrap();
    // Build a valid INDEX.md just below MAX_INPUT_BYTES (1 MiB = 1_048_576 bytes).
    let mut index_md = String::from(
        "# Diary Index\n\n## Months\n\n- [October 2026](2026-10.md)\n\n## Open Questions\n\n",
    );
    let line = format!("- [ ] {}\n", "a".repeat(900));
    while index_md.len() + line.len() < 1_048_450 {
        index_md.push_str(&line);
    }
    assert!(
        index_md.len() < 1_048_576,
        "initial INDEX.md must parse within 1 MiB"
    );
    seed_managed_tenant(
        dir2.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[("INDEX.md", &index_md)],
    );
    let root2 = tenant_root(dir2.path(), UID);
    {
        let idx = Connection::open(root2.join("managed-index.db")).unwrap();
        // Row 1 pushes rendered INDEX.md past 1 MiB (but under 2 MiB render cap).
        let push_over = json!({
            "open_questions": [{"action": "add", "text": "b".repeat(2000)}],
            "timeline": [],
            "today": "2026-11-28"
        })
        .to_string();
        idx.execute(
            "INSERT INTO journal(id, created_at, kind, payload, applied) VALUES ('row-1', '2026-11-28T00:00:00Z', 'index_update', ?, 0)",
            [push_over],
        )
        .unwrap();
        idx.execute(
            "INSERT INTO journal(id, created_at, kind, payload, applied) VALUES ('row-2', '2026-11-28T00:00:01Z', 'index_month', ?, 0)",
            [r#"{"month": "2026-11.md", "label": "November 2026"}"#],
        )
        .unwrap();
    }
    let (reader2, settings2) = managed::ready_for_write(&root2, UID, false)
        .unwrap()
        .unwrap();
    let layout2 = corpus::layout_for(&base, &settings2, true).unwrap();
    Writers::default()
        .with_lock(UID, |held| {
            let journal = Journal::open(&root2.join("managed-index.db"), held).unwrap();
            let recovery_state = Mutex::new(State::default());
            let ctx = Ctx {
                recovery: &recovery_state,
                reader: &reader2,
                store: Store::new(&root2.join("managed-diary.db")),
                journal,
                layout: &layout2,
                batch_dirty: true,
            };
            assert!(
                !recovery::supported(&ctx),
                "multi-row batch crossing 1 MiB parse cap mid-batch must decline"
            );
        })
        .unwrap();

    // Neither row may be applied or quarantined.
    let idx = Connection::open(root2.join("managed-index.db")).unwrap();
    let pending: i64 = idx
        .query_row(
            "SELECT COUNT(*) FROM journal WHERE applied = 0 AND last_error IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        pending, 2,
        "declined rows must remain pending and unquarantined"
    );
}

#[test]
fn recovery_apply_maps_ix_error_to_infra_and_quarantines_malformed_payload() {
    let base = BaseCorpus {
        index_enabled: json!(true),
        ..Default::default()
    };
    let huge_index = "x".repeat(1_200_000);

    // 1. Over-capacity INDEX.md: test index_month and index_update in separate tenants so
    // apply_pending does not break on the first Infra error before executing the second arm.
    for (row_id, kind, payload) in [
        (
            "overcap-m",
            "index_month",
            r#"{"month": "2026-11.md", "label": "November 2026"}"#,
        ),
        (
            "overcap-u",
            "index_update",
            r#"{"open_questions": [{"action": "add", "text": "Q"}], "timeline": [], "today": "2026-11-28"}"#,
        ),
    ] {
        let dir1 = TempDir::new().unwrap();
        seed_managed_tenant(
            dir1.path(),
            UID,
            json!({"index_enabled": true, "entry_layout": "monthly"}),
            &[("INDEX.md", &huge_index)],
        );
        let root1 = tenant_root(dir1.path(), UID);
        {
            let idx = Connection::open(root1.join("managed-index.db")).unwrap();
            idx.execute(
                "INSERT INTO journal(id, created_at, kind, payload, applied) VALUES (?, '2026-11-28T00:00:00Z', ?, ?, 0)",
                [row_id, kind, payload],
            )
            .unwrap();
        }
        let (reader1, settings1) = managed::ready_for_write(&root1, UID, false)
            .unwrap()
            .unwrap();
        let layout1 = corpus::layout_for(&base, &settings1, true).unwrap();
        Writers::default()
            .with_lock(UID, |held| {
                let journal = Journal::open(&root1.join("managed-index.db"), held).unwrap();
                let recovery_state = Mutex::new(State::default());
                let ctx = Ctx {
                    recovery: &recovery_state,
                    reader: &reader1,
                    store: Store::new(&root1.join("managed-diary.db")),
                    journal,
                    layout: &layout1,
                    batch_dirty: true,
                };
                let applied = recovery::apply_pending(&ctx, 100).unwrap();
                assert_eq!(applied, 0);
            })
            .unwrap();

        let idx1 = Connection::open(root1.join("managed-index.db")).unwrap();
        let (applied, attempts, last_error): (i64, i64, Option<String>) = idx1
            .query_row(
                "SELECT applied, attempts, last_error FROM journal WHERE id = ?",
                [row_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            applied, 0,
            "over-capacity {kind} ({row_id}) must stay pending"
        );
        assert_eq!(
            attempts, 1,
            "over-capacity {kind} ({row_id}) must increment attempts"
        );
        assert!(
            last_error
                .as_deref()
                .is_some_and(|e| !e.is_empty() && !e.starts_with("quarantined:")),
            "over-capacity {kind} ({row_id}) ix::Error must record non-quarantined error: {last_error:?}"
        );
    }

    // 2. Genuinely malformed journal payload fields still map to Permanent (quarantined).
    let dir2 = TempDir::new().unwrap();
    seed_managed_tenant(
        dir2.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[],
    );
    let root2 = tenant_root(dir2.path(), UID);
    {
        let idx = Connection::open(root2.join("managed-index.db")).unwrap();
        idx.execute(
            "INSERT INTO journal(id, created_at, kind, payload, applied) VALUES ('bad-m', '2026-11-28T00:00:00Z', 'index_month', ?, 0)",
            [r#"{"month": "2026-11.md"}"#],
        )
        .unwrap();
        idx.execute(
            "INSERT INTO journal(id, created_at, kind, payload, applied) VALUES ('bad-u', '2026-11-28T00:00:01Z', 'index_update', ?, 0)",
            [r#"{"open_questions": "not-an-array", "timeline": [], "today": "2026-11-28"}"#],
        )
        .unwrap();
    }
    let (reader2, settings2) = managed::ready_for_write(&root2, UID, false)
        .unwrap()
        .unwrap();
    let layout2 = corpus::layout_for(&base, &settings2, true).unwrap();
    Writers::default()
        .with_lock(UID, |held| {
            let journal = Journal::open(&root2.join("managed-index.db"), held).unwrap();
            let recovery_state = Mutex::new(State::default());
            let ctx = Ctx {
                recovery: &recovery_state,
                reader: &reader2,
                store: Store::new(&root2.join("managed-diary.db")),
                journal,
                layout: &layout2,
                batch_dirty: true,
            };
            let applied = recovery::apply_pending(&ctx, 100).unwrap();
            assert_eq!(applied, 0);
        })
        .unwrap();

    let idx2 = Connection::open(root2.join("managed-index.db")).unwrap();
    for id in ["bad-m", "bad-u"] {
        let (applied, last_error): (i64, Option<String>) = idx2
            .query_row(
                "SELECT applied, last_error FROM journal WHERE id = ?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(applied, 1, "malformed {id} must be quarantined");
        assert!(
            last_error
                .as_deref()
                .unwrap_or("")
                .starts_with("quarantined:"),
            "malformed {id} must record quarantined error: {last_error:?}"
        );
    }
}

#[test]
fn index_update_journal_payload_matches_python_key_order_verbatim() {
    let dir = TempDir::new().unwrap();
    seed_managed_tenant(
        dir.path(),
        UID,
        json!({"index_enabled": true, "entry_layout": "monthly"}),
        &[],
    );
    let root = tenant_root(dir.path(), UID);
    let (reader, settings) = managed::ready_for_write(&root, UID, true).unwrap().unwrap();
    let base = BaseCorpus {
        index_enabled: json!(true),
        ..Default::default()
    };
    let layout = corpus::layout_for(&base, &settings, true).unwrap();

    let oq: Value = serde_json::from_str(
        r#"[{"text": "First", "action": "add"}, {"replacement": "New", "text": "Old", "action": "edit"}]"#,
    )
    .unwrap();
    let tl: Value = serde_json::from_str(
        r#"[{"text": "Event — café", "action": "add", "date": "2026-11-28"}]"#,
    )
    .unwrap();

    let jid = Writers::default()
        .with_lock(UID, |held| {
            let journal = Journal::open(&root.join("managed-index.db"), held).unwrap();
            let recovery_state = Mutex::new(State::default());
            let ctx = Ctx {
                recovery: &recovery_state,
                reader: &reader,
                store: Store::new(&root.join("managed-diary.db")),
                journal,
                layout: &layout,
                batch_dirty: true,
            };
            noevia_diary::index_support::update_standing_sections(&ctx, &oq, &tl, "2026-11-28")
                .unwrap()
                .unwrap()
        })
        .unwrap();

    let idx = Connection::open(root.join("managed-index.db")).unwrap();
    let payload: String = idx
        .query_row("SELECT payload FROM journal WHERE id = ?", [&jid], |r| {
            r.get(0)
        })
        .unwrap();
    let expected_python = r#"{"open_questions": [{"action": "add", "text": "First"}, {"action": "edit", "text": "Old", "replacement": "New"}], "timeline": [{"action": "add", "date": "2026-11-28", "text": "Event — café"}], "today": "2026-11-28"}"#;
    assert_eq!(
        payload, expected_python,
        "index_update journal payload must match Python json.dumps(payload, ensure_ascii=False) verbatim"
    );
}
