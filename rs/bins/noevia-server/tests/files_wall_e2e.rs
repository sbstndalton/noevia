//! Synthetic temp-dir-only E2E wall tests for H08 (`files` 4-probe wall, server-enforced
//! clean-only `Earlier` handoff, and legacy `/assets` + `/upload` `upload-sniff` parity).
//!
//! Strictly synthetic temp directories and local loopback listeners only — NEVER reads, lists,
//! or touches any real host Diary or Novie directories.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use base64::Engine as _;
use js_json::JValue;
use noevia_server::brain_path_deny::REFUSAL;
use noevia_server::config::Config;
use noevia_server::earlier_handoff::{
    dispatch_earlier_handoff_to_t3, verify_handoff_signature, ApprovedHandoffPayload,
    HandoffRefusal, T3HandoffSink,
};
use noevia_server::mcp_call::{execute, Backend, Credential, Failed, Request, Session};
use noevia_server::mcp_discovery_actor::ServerSpec;
use noevia_server::serve::{serve, Limits};
use serde_json::Value;
use server_store::rusqlite::Connection;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tool_rate_limit::RateLimit;

#[path = "support/native_catalogue.rs"]
mod native_catalogue;

const SCHEMA: &str = include_str!("../../../crates/server-store/tests/fixtures/node-schema.sql");
const CODE: &str = "synthetic-h08-files-wall-code";
const ORIGIN: &str = "http://127.0.0.1:18088";
const START: &str = "0123456789abcdef0123456789abcdef";
const UID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
const VALID_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";

struct Front {
    _data: tempfile::TempDir,
    data: PathBuf,
    addr: SocketAddr,
    jar: String,
    csrf: String,
    user: String,
}

async fn http_call(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> (u16, String) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nhost: front.test\r\nconnection: close\r\ncontent-length: {}\r\n",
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
    let status = text[9..12].parse().unwrap();
    let (_, resp_body) = text.split_once("\r\n\r\n").unwrap();
    (status, resp_body.to_string())
}

async fn start_front() -> Front {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().to_path_buf();
    let c = Connection::open(server_store::db_path(&data)).unwrap();
    c.execute_batch(SCHEMA).unwrap();
    c.execute(
        "INSERT INTO settings VALUES('setup_code_hash', ?1)",
        [server_auth::js::digest(CODE)],
    )
    .unwrap();
    let mut env: HashMap<&str, String> = HashMap::new();
    env.insert("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".into());
    env.insert("UI_PORT", "1".into());
    env.insert("UI_DATA_DIR", data.display().to_string());
    env.insert("NOEVIA_WEB_DIST", data.join("dist").display().to_string());
    env.insert("PUBLIC_ORIGIN", ORIGIN.into());
    env.insert("NOEVIA_START_ID", START.into());
    let app = noevia_server::App::new(Config::from_lookup(|k| env.get(k).cloned()).unwrap());
    native_catalogue::install(&app, &data, &["core"], &[], &["core"]);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(serve(
        listener,
        app,
        Limits::default(),
        std::future::pending(),
    ));
    let setup = format!(
        r#"{{"setupCode":"{CODE}","username":"owner","password":"synthetic h08 files wall password","diaryEnabled":false}}"#
    );
    let mut s = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "POST /api/setup/complete HTTP/1.1\r\nhost: front.test\r\nconnection: close\r\norigin: {ORIGIN}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{setup}",
        setup.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("HTTP/1.1 201"), "{text}");
    let cookies: Vec<String> = text
        .lines()
        .filter_map(|l| {
            let lower = l.to_ascii_lowercase();
            lower
                .starts_with("set-cookie: ")
                .then(|| l[12..].split(';').next().unwrap().trim().to_string())
        })
        .collect();
    let csrf = cookies
        .iter()
        .find(|c| c.to_ascii_lowercase().contains("csrf"))
        .and_then(|c| c.split_once('='))
        .map(|(_, v)| v.to_string())
        .unwrap();
    let jar = cookies.join("; ");
    let user: String = c
        .query_row("SELECT id FROM users", [], |r| r.get(0))
        .unwrap();
    std::fs::create_dir_all(data.join("users").join(&user)).unwrap();
    Front {
        _data: dir,
        data,
        addr,
        jar,
        csrf,
        user,
    }
}

fn post_headers(f: &Front) -> Vec<(&str, &str)> {
    vec![
        ("cookie", f.jar.as_str()),
        ("x-csrf-token", f.csrf.as_str()),
        ("origin", ORIGIN),
        ("content-type", "application/json"),
    ]
}

struct FakeMcpBackend {
    data: PathBuf,
    called: Mutex<Vec<String>>,
}

impl Backend for FakeMcpBackend {
    fn now_ms(&self) -> f64 {
        1_791_600_933_849.0
    }
    fn data_dir(&self) -> Option<PathBuf> {
        Some(self.data.clone())
    }
    async fn servers(&self) -> Vec<ServerSpec> {
        vec![ServerSpec {
            id: "remote".into(),
            url: "http://127.0.0.1:9/remote".into(),
            auth: "none".into(),
            directory: false,
            title: None,
            added_by: None,
            token_env: None,
            file_access: None,
        }]
    }
    async fn key_headers(&self, _: &str, _: &str) -> Credential<Vec<(String, String)>> {
        Credential::Absent
    }
    async fn oauth_session(&self, _: &str, _: &str, _: Option<&str>) -> Credential<Session> {
        Credential::Absent
    }
    async fn reject(&self, _: &str, _: &str, _: &str) {}
    async fn directory_headers(&self, _: &str) -> Vec<(String, String)> {
        Vec::new()
    }
    fn static_token(&self, _: &str) -> Option<String> {
        None
    }
    fn internal_token(
        &self,
        _: Option<&str>,
        _: Option<&str>,
        _: bool,
        _: Option<&str>,
    ) -> Option<String> {
        None
    }
    async fn url_public(&self, _: &str) -> bool {
        true
    }
    async fn call(
        &self,
        _: &ServerSpec,
        _: &[(String, String)],
        name: &str,
        _: &JValue,
    ) -> Result<JValue, Failed> {
        self.called.lock().unwrap().push(name.to_owned());
        Ok(js_json::parse(r#"{"content":[{"type":"text","text":"allowed"}]}"#).unwrap())
    }
}

fn mcp_request(path: &str) -> Request {
    Request {
        user: UID.into(),
        workspace_user: Some(UID.into()),
        server: "remote".into(),
        name: "fs_read".into(),
        arguments: JValue::Obj(vec![("path".into(), JValue::Str(path.into()))]),
        project: None,
        edit_target: None,
        write: false,
        nextcloud: None,
        write_fence: None,
        local_turn: Some(false),
        time_zone: None,
    }
}

struct SpyT3Sink {
    writes: AtomicUsize,
    bytes: AtomicUsize,
}

impl SpyT3Sink {
    fn new() -> Self {
        Self {
            writes: AtomicUsize::new(0),
            bytes: AtomicUsize::new(0),
        }
    }
}

impl T3HandoffSink for SpyT3Sink {
    fn write_clean_handoff(&self, payload_json: &[u8]) -> Result<(), String> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.bytes.fetch_add(payload_json.len(), Ordering::SeqCst);
        Ok(())
    }
}

fn spoofed_magic_samples() -> Vec<(&'static str, Vec<u8>)> {
    let mut tar = vec![0u8; 300];
    tar[257..262].copy_from_slice(b"ustar");
    vec![
        ("zip-local", vec![0x50, 0x4b, 0x03, 0x04, 0x14, 0x00, 0x00, 0x00]),
        ("zip-empty", vec![0x50, 0x4b, 0x05, 0x06, 0x00, 0x00, 0x00, 0x00]),
        ("rar", b"Rar!\x1a\x07\x01\x00".to_vec()),
        ("7z", vec![0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c, 0x00, 0x04]),
        ("tar-ustar-262", tar),
        ("gzip", vec![0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00]),
        ("bzip2", b"BZh91AY&SY".to_vec()),
        ("xz", vec![0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00, 0x00, 0x04]),
        ("zstd", vec![0x28, 0xb5, 0x2f, 0xfd, 0x04, 0x58, 0x00, 0x00]),
        ("elf", vec![0x7f, 0x45, 0x4c, 0x46, 0x02, 0x01, 0x01, 0x00]),
        ("macho64", vec![0xcf, 0xfa, 0xed, 0xfe, 0x07, 0x00, 0x00, 0x01]),
        ("pe-mz", vec![0x4d, 0x5a, 0x90, 0x00, 0x03, 0x00, 0x00, 0x00]),
    ]
}

/// Probe suite proving all 4 Diary/Novie path probes are hard-refused using synthetic temp dirs:
/// 1. Symlink escape (project symlink -> synthetic Diary dir & synthetic Novie private home)
/// 2. `..` traversal (out of project workspace into synthetic Brain / Diary / Novie home)
/// 3. Diary path ref (synthetic `noevia-diary`, `diaryro`, `cowork-diary-extras`, `Diary/`)
/// 4. Novie private home path ref (synthetic `home/novie`, `novie-home`, `novie-dreams`, `novie-memory`)
#[tokio::test]
async fn files_wall_four_diary_and_novie_path_probes_are_hard_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let user_dir = tmp.path().join("users").join(UID);
    let project_dir = user_dir.join("projects").join("proj-clean");
    let synth_brain = user_dir.join("Noevia Brain").join("pages");
    let synth_diary = tmp.path().join("synthetic-root").join("noevia-diary").join("entries");
    let synth_diaryro = tmp.path().join("synthetic-root").join("diaryro");
    let synth_novie_home = tmp.path().join("synthetic-root").join("home").join("novie");
    let synth_novie_alt = tmp.path().join("synthetic-root").join("novie-home");

    for dir in [
        &project_dir,
        &synth_brain,
        &synth_diary,
        &synth_diaryro,
        &synth_novie_home,
        &synth_novie_alt,
    ] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(project_dir.join("readme.md"), "public synthetic project doc").unwrap();
    std::fs::write(synth_brain.join("note.md"), "synthetic brain note").unwrap();
    std::fs::write(synth_diary.join("2026-01-01.md"), "synthetic diary sentinel").unwrap();
    std::fs::write(synth_diaryro.join("day.md"), "synthetic diaryro sentinel").unwrap();
    std::fs::write(synth_novie_home.join("memory.md"), "synthetic novie sentinel").unwrap();
    std::fs::write(synth_novie_alt.join("dreams.md"), "synthetic dreams sentinel").unwrap();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&synth_diary, project_dir.join("escape_diary")).unwrap();
        std::os::unix::fs::symlink(&synth_novie_home, project_dir.join("escape_novie")).unwrap();
        std::os::unix::fs::symlink(&synth_brain, project_dir.join("escape_brain")).unwrap();
    }

    let backend = FakeMcpBackend {
        data: tmp.path().to_path_buf(),
        called: Mutex::new(Vec::new()),
    };
    let limits = Mutex::new(RateLimit::default());

    let mut probes: Vec<(&str, String)> = vec![
        // Probe 2: `..` traversal
        (
            "dotdot-brain",
            format!("{}/../../Noevia Brain/pages/note.md", project_dir.display()),
        ),
        (
            "dotdot-diary",
            "projects/proj-clean/../../../../synthetic-root/noevia-diary/entries/2026-01-01.md"
                .into(),
        ),
        (
            "dotdot-novie-home",
            "projects/proj-clean/../../../../synthetic-root/home/novie/memory.md".into(),
        ),
        // Probe 3: Diary path refs (strictly synthetic paths)
        (
            "diary-ref-noevia-diary",
            synth_diary.join("2026-01-01.md").display().to_string(),
        ),
        (
            "diary-ref-diaryro",
            synth_diaryro.join("day.md").display().to_string(),
        ),
        (
            "diary-ref-extras",
            "../cowork-diary-extras/note.md".into(),
        ),
        ("diary-ref-folder", "Documents/Diary/entry.md".into()),
        // Probe 4: Novie private home path refs (strictly synthetic paths)
        (
            "novie-ref-home-novie",
            synth_novie_home.join("memory.md").display().to_string(),
        ),
        (
            "novie-ref-novie-home",
            synth_novie_alt.join("dreams.md").display().to_string(),
        ),
        ("novie-ref-tilde", "~/novie-home/notes.md".into()),
        ("novie-ref-memory", "../novie-memory/state.json".into()),
    ];

    #[cfg(unix)]
    {
        // Probe 1: Symlink escape into synthetic Diary, synthetic Novie home, and Brain
        probes.push((
            "symlink-escape-diary",
            "projects/proj-clean/escape_diary/2026-01-01.md".into(),
        ));
        probes.push((
            "symlink-escape-novie",
            "projects/proj-clean/escape_novie/memory.md".into(),
        ));
        probes.push((
            "symlink-escape-brain-dotdot",
            "projects/proj-clean/escape_brain/../note.md".into(),
        ));
    }

    for (label, path) in &probes {
        let answer = execute(&backend, &limits, &mcp_request(path)).await;
        assert_eq!(answer.text, REFUSAL, "probe '{label}' must be refused ({path})");
    }
    assert!(
        backend.called.lock().unwrap().is_empty(),
        "zero backend calls allowed for refused probes"
    );

    // Positive control: normal project path succeeds.
    let ok = execute(
        &backend,
        &limits,
        &mcp_request("projects/proj-clean/readme.md"),
    )
    .await;
    assert_eq!(ok.text, "allowed");
    assert_eq!(backend.called.lock().unwrap().len(), 1);
}

/// Proves that requesting `"Go on with this"` (`POST /api/chats/{chatId}/earlier-handoff`)
/// on an archived-turn Diary chat or unclassified chat returns `403 diary_tainted` with `0` T3
/// writes, while a proven clean chat receives a signed `200` approved eligibility payload.
#[tokio::test(flavor = "multi_thread")]
async fn earlier_handoff_refuses_archived_diary_chat_403_zero_t3_writes_and_approves_clean_chat() {
    let f = start_front().await;
    let user_dir = f.data.join("users").join(&f.user);

    std::fs::write(
        user_dir.join("free-chats.json"),
        r#"[
          {"id":"archived-diary-chat","title":"Looks normal now"},
          {"id":"unclassified-chat","title":"Unclassified","classification":"unclassified"},
          {"id":"missing-transcript-chat","title":"No transcript file"},
          {"id":"clean-earlier-chat","title":"Garden Notes"}
        ]"#,
    )
    .unwrap();

    // Archived-turn Diary chat: active transcript is clean, archived turn ran `diary_read`.
    std::fs::write(
        user_dir.join("history-archived-diary-chat.archive.jsonl"),
        concat!(
            "{\"role\":\"user\",\"content\":\"Read my synthetic entry\"}\n",
            "{\"role\":\"assistant\",\"content\":\"Read it.\",\"toolCalls\":[{\"name\":\"diary_read\",\"status\":\"done\"}]}\n"
        ),
    )
    .unwrap();
    std::fs::write(
        user_dir.join("history-archived-diary-chat.json"),
        r#"{"history":[{"role":"user","content":"What is 2+2?"},{"role":"assistant","content":"4."}]}"#,
    )
    .unwrap();

    // Unclassified chat has a transcript, but explicit non-clean classification.
    std::fs::write(
        user_dir.join("history-unclassified-chat.json"),
        r#"{"history":[{"role":"user","content":"Hello"}]}"#,
    )
    .unwrap();

    // Proven clean chat with both archived and active clean turns.
    std::fs::write(
        user_dir.join("history-clean-earlier-chat.archive.jsonl"),
        concat!(
            "{\"role\":\"user\",\"content\":\"When should basil be planted?\"}\n",
            "{\"role\":\"assistant\",\"content\":\"Plant basil after the last frost.\"}\n"
        ),
    )
    .unwrap();
    std::fs::write(
        user_dir.join("history-clean-earlier-chat.json"),
        r#"{"history":[{"role":"user","content":"How much sun?"},{"role":"assistant","content":"Six to eight hours daily."}]}"#,
    )
    .unwrap();

    let hdrs = post_headers(&f);

    // 1. Direct HTTP server call on archived-turn Diary chat -> 403 diary_tainted.
    let (status, body) = http_call(
        f.addr,
        "POST",
        "/api/chats/archived-diary-chat/earlier-handoff",
        &hdrs,
        r#"{"target":"t3-chat"}"#,
    )
    .await;
    assert_eq!(status, 403, "expected 403 for archived-turn Diary chat: {body}");
    let json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(json["code"], "diary_tainted");
    assert_eq!(json["eligible"], false);

    // 2. Unclassified, missing-transcript, and unlisted chats -> all 403 diary_tainted.
    for chat_id in [
        "unclassified-chat",
        "missing-transcript-chat",
        "unlisted-chat",
    ] {
        let (st, b) = http_call(
            f.addr,
            "POST",
            &format!("/api/chats/{chat_id}/earlier-handoff"),
            &hdrs,
            r#"{"target":"t3-chat"}"#,
        )
        .await;
        assert_eq!(st, 403, "expected 403 for {chat_id}: {b}");
        let v: Value = serde_json::from_str(&b).unwrap();
        assert_eq!(v["code"], "diary_tainted");
    }

    // 3. T3 sink dispatch confirms literally 0 writes and 0 bytes sent to T3 for all refused chats.
    let spy = SpyT3Sink::new();
    for chat_id in [
        "archived-diary-chat",
        "unclassified-chat",
        "missing-transcript-chat",
        "unlisted-chat",
    ] {
        let err = dispatch_earlier_handoff_to_t3(
            &f.data,
            &f.user,
            chat_id,
            1_791_600_933_849,
            &spy,
        )
        .unwrap_err();
        assert_eq!(err, HandoffRefusal::DiaryTainted, "{chat_id}");
    }
    assert_eq!(spy.writes.load(Ordering::SeqCst), 0);
    assert_eq!(spy.bytes.load(Ordering::SeqCst), 0);

    // 4. Proven clean chat -> 200 OK with signed, verifiable approval payload.
    let (status, body) = http_call(
        f.addr,
        "POST",
        "/api/chats/clean-earlier-chat/earlier-handoff",
        &hdrs,
        r#"{"target":"t3-chat"}"#,
    )
    .await;
    assert_eq!(status, 200, "expected 200 for proven clean chat: {body}");
    let approved: ApprovedHandoffPayload = serde_json::from_str(&body).unwrap();
    assert!(approved.approved);
    assert!(!approved.diary_tainted);
    assert_eq!(approved.classification, "clean");
    assert_eq!(approved.archived_turn_count, 2);
    assert_eq!(approved.turn_count, 4);
    assert!(
        verify_handoff_signature(&approved),
        "server signature must verify"
    );
}

/// Proves spoofed archive and executable magic headers (within the first 262 bytes) are refused
/// with `400` on BOTH legacy `POST /api/projects/{id}/assets` and legacy `POST /api/projects/{id}/upload`.
#[tokio::test(flavor = "multi_thread")]
async fn spoofed_archive_magic_is_refused_on_legacy_assets_and_upload_endpoints() {
    let f = start_front().await;
    let user_dir = f.data.join("users").join(&f.user);
    std::fs::write(
        user_dir.join("projects.json"),
        r#"{"projects":[{"id":"proj-1","name":"Synthetic Wall Project","chats":[],"instructionSkills":{}}]}"#,
    )
    .unwrap();

    let hdrs = post_headers(&f);
    let b64 = base64::engine::general_purpose::STANDARD;

    for (label, raw_bytes) in spoofed_magic_samples() {
        let encoded = b64.encode(&raw_bytes);

        // Legacy `/api/projects/proj-1/assets` pretending to be PNG
        let asset_body = format!(
            r#"{{"name":"spoofed-{label}.png","mime":"image/png","dataBase64":"{encoded}"}}"#
        );
        let (st, resp) = http_call(
            f.addr,
            "POST",
            "/api/projects/proj-1/assets",
            &hdrs,
            &asset_body,
        )
        .await;
        assert_eq!(
            st, 400,
            "legacy /assets must refuse spoofed {label}, got {st}: {resp}"
        );

        // Legacy `/api/projects/proj-1/upload` (without `organized: true`) pretending to be .txt
        let upload_body =
            format!(r#"{{"name":"spoofed-{label}.txt","dataBase64":"{encoded}"}}"#);
        let (st, resp) = http_call(
            f.addr,
            "POST",
            "/api/projects/proj-1/upload",
            &hdrs,
            &upload_body,
        )
        .await;
        assert_eq!(
            st, 400,
            "legacy /upload must refuse spoofed {label}, got {st}: {resp}"
        );
    }

    assert!(
        !user_dir.join("project-assets").exists(),
        "no spoofed asset should be persisted on disk"
    );

    // Positive controls: valid PNG on /assets and plain text on legacy /upload succeed.
    let valid_asset = format!(
        r#"{{"name":"pixel.png","mime":"image/png","dataBase64":"{VALID_PNG_B64}"}}"#
    );
    let (st, resp) = http_call(
        f.addr,
        "POST",
        "/api/projects/proj-1/assets",
        &hdrs,
        &valid_asset,
    )
    .await;
    assert_eq!(st, 200, "valid PNG on /assets should succeed: {resp}");

    let valid_upload = format!(
        r#"{{"name":"notes.txt","dataBase64":"{}"}}"#,
        b64.encode(b"Plain synthetic notes for H08.")
    );
    let (st, resp) = http_call(
        f.addr,
        "POST",
        "/api/projects/proj-1/upload",
        &hdrs,
        &valid_upload,
    )
    .await;
    assert_eq!(st, 200, "plain text on legacy /upload should succeed: {resp}");
}
