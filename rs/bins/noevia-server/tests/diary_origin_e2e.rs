//! End-to-end HTTP integration tests for Option A separate-origin Diary (`NOEVIA_DIARY_ORIGIN`).
//!
//! Drives the real `noevia_server::serve::serve` HTTP/1.1 accept loop and full router
//! (`handle_request` -> `code_net` / `service_scope_pre` / `diary_origin` / `account_routes` /
//! `diary_routes` / `admin_user_routes`) strictly against synthetic temporary directories,
//! synthetic domains (`*.example.test` / `*.example.org`), and loopback sockets.
//! Zero real Diary contents or host directories are ever touched or read.

use base64::engine::general_purpose::STANDARD as B64_STANDARD;
use base64::Engine as _;
use noevia_server::config::Config;
use noevia_server::diary_origin::{
    diary_listener_router, DiaryOriginPolicy, DIARY_CSRF_COOKIE, DIARY_HANDOVER_HEADER,
    DIARY_HANDOVER_HEADER_VALUE, DIARY_HANDOVER_MINT_PATH, DIARY_HANDOVER_PATH,
    DIARY_HANDOVER_SCRIPT, DIARY_LOCK_PATH, DIARY_VAULT_COOKIE, MAX_TICKETS_PER_USER,
    MAX_VAULT_SESSIONS_PER_USER,
};
use noevia_server::serve::{serve, serve_router, Limits};
use noevia_server::App;
use server_store::rusqlite::Connection;
use sha2::{Digest as _, Sha256};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const SCHEMA: &str = include_str!("../../../crates/server-store/tests/fixtures/node-schema.sql");
const PUB_ORIGIN: &str = "https://app.example.test";
const PUB_HOST: &str = "app.example.test";
const DIARY_ORIGIN: &str = "https://diary.example.test";
const DIARY_HOST: &str = "diary.example.test";
const NEXT_ORIGIN: &str = "https://next.example.test";
const EVIL_ORIGIN: &str = "https://evil.example.org";
const START_ID: &str = "22222222222222222222222222222222";
const ADMIN_ID: &str = "11111111-1111-4111-8111-111111111111";
const MEMBER_ID: &str = "22222222-2222-4222-8222-222222222222";
const DELETE_ID: &str = "33333333-3333-4333-8333-333333333333";
const SYNTH_DIARY_BEARER: &str = "synthetic-diary-sidecar-bearer-token";
const SYNTH_DIARY_KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

struct HttpReply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl HttpReply {
    fn header_values(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .collect()
    }

    fn first_header(&self, name: &str) -> Option<&str> {
        self.header_values(name).into_iter().next()
    }

    fn has_cors_headers(&self) -> bool {
        self.headers
            .iter()
            .any(|(k, _)| k.to_ascii_lowercase().starts_with("access-control-"))
    }
}

struct Harness {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
    app: Arc<App>,
    addr: SocketAddr,
}

async fn start_diary_stub() -> TestResult<String> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let body = r#"{"files":[]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    Ok(base)
}

async fn start_harness(diary_origin_env: Option<&str>) -> TestResult<Harness> {
    let diary_base = start_diary_stub().await?;
    let dir = tempfile::tempdir()?;
    let data_dir = dir.path().to_path_buf();
    let db = Connection::open(server_store::db_path(&data_dir))?;
    db.execute_batch(SCHEMA)?;
    let _ = db.execute("ALTER TABLE sessions ADD COLUMN reauth_at INTEGER", []);
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS diary_connectors(id TEXT PRIMARY KEY,user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,name TEXT NOT NULL,token_hash TEXT NOT NULL,created_at INTEGER NOT NULL);",
    )?;
    let now = noevia_server::identity::now_ms();
    db.execute(
        "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at,credential_epoch)
         VALUES(?1,'admin','admin','Admin','admin','unused','wa-admin',?2,?2,1)",
        (ADMIN_ID, now),
    )?;
    db.execute(
        "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at,credential_epoch)
         VALUES(?1,'member','member','Member','member','unused','wa-member',?2,?2,1)",
        (MEMBER_ID, now),
    )?;
    db.execute(
        "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at,credential_epoch)
         VALUES(?1,'todelete','todelete','ToDelete','member','unused','wa-delete',?2,?2,1)",
        (DELETE_ID, now),
    )?;
    for uid in [ADMIN_ID, MEMBER_ID, DELETE_ID] {
        db.execute(
            "INSERT INTO user_features(user_id,diary_enabled,onboarded,updated_at) VALUES(?1,1,1,?2)",
            (uid, now),
        )?;
        std::fs::create_dir_all(data_dir.join("users").join(uid))?;
    }
    let _ = db.execute(
        "INSERT INTO settings(key,value) VALUES('public_origin',?1)",
        [PUB_ORIGIN],
    );
    drop(db);

    let dist_diary = data_dir.join("dist").join("diary");
    std::fs::create_dir_all(&dist_diary)?;
    std::fs::write(
        dist_diary.join("index.html"),
        "<!doctype html><title>Synthetic Diary</title><body>synthetic</body>",
    )?;
    std::fs::write(
        data_dir.join("dist").join("index.html"),
        "<!doctype html><title>Synthetic App</title><body>synthetic</body>",
    )?;
    for (name, body) in [
        ("v2-boot.js", "// synthetic boot\n"),
        ("layout-mode.js", "// synthetic layout\n"),
        ("viewport.js", "// synthetic viewport\n"),
        ("v2-boot.js.map", "{}"),
        ("unknown.js", "// synthetic unknown\n"),
    ] {
        std::fs::write(data_dir.join("dist").join(name), body)?;
    }

    let mut env: HashMap<&str, String> = HashMap::new();
    env.insert("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".into());
    env.insert("UI_PORT", "1".into());
    env.insert("UI_DATA_DIR", data_dir.display().to_string());
    env.insert(
        "NOEVIA_WEB_DIST",
        data_dir.join("dist").display().to_string(),
    );
    env.insert("PUBLIC_ORIGIN", PUB_ORIGIN.into());
    env.insert("NOEVIA_START_ID", START_ID.into());
    env.insert("DIARY_BASE_URL", diary_base);
    env.insert("DIARY_AUTH_TOKEN", SYNTH_DIARY_BEARER.into());
    env.insert("DIARY_TENANT_KEY", SYNTH_DIARY_KEY.into());
    if let Some(val) = diary_origin_env {
        env.insert("NOEVIA_DIARY_ORIGIN", val.into());
    }
    let cfg = Config::from_lookup(|k| env.get(k).cloned())
        .map_err(|msg| std::io::Error::new(std::io::ErrorKind::InvalidInput, msg))?;
    let app = App::new(cfg);
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(serve(
        listener,
        Arc::clone(&app),
        Limits::default(),
        std::future::pending(),
    ));
    Ok(Harness {
        _dir: dir,
        data_dir,
        app,
        addr,
    })
}

fn insert_session(
    data_dir: &std::path::Path,
    user_id: &str,
    raw_sess: &str,
    raw_csrf: &str,
    reauth_at_ms: Option<i64>,
) -> TestResult<()> {
    let db = Connection::open(server_store::db_path(data_dir))?;
    let now = noevia_server::identity::now_ms();
    db.execute(
        "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip,reauth_at)
         VALUES(?1,?2,?3,?4,?4,?5,'qa','127.0.0.1',?6)",
        (
            server_auth::js::digest(raw_sess),
            user_id,
            server_auth::js::digest(raw_csrf),
            now,
            now + 3_600_000,
            reauth_at_ms,
        ),
    )?;
    Ok(())
}

async fn raw_http(
    addr: SocketAddr,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    body: &str,
) -> TestResult<HttpReply> {
    let mut stream = TcpStream::connect(addr).await?;
    let mut req = format!("{method} {target} HTTP/1.1\r\nconnection: close\r\n");
    for (k, v) in headers {
        req.push_str(k);
        req.push_str(": ");
        req.push_str(v);
        req.push_str("\r\n");
    }
    if !body.is_empty() || matches!(method, "POST" | "PUT" | "PATCH" | "DELETE") {
        req.push_str(&format!("content-length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    req.push_str(body);
    stream.write_all(req.as_bytes()).await?;
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await?;
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, raw_body) = text
        .split_once("\r\n\r\n")
        .ok_or("malformed HTTP response: missing header terminator")?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or("missing HTTP status line")?;
    let status_str = status_line
        .split_whitespace()
        .nth(1)
        .ok_or("missing status code")?;
    let status = status_str.parse::<u16>()?;
    let mut parsed_headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            parsed_headers.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    Ok(HttpReply {
        status,
        headers: parsed_headers,
        body: raw_body.to_owned(),
    })
}

fn cookie_value_from_set_cookies(reply: &HttpReply, name: &str) -> Option<(String, String)> {
    let prefix = format!("{name}=");
    for raw in reply.header_values("set-cookie") {
        let first = raw.split(';').next()?.trim();
        if let Some(val) = first.strip_prefix(&prefix) {
            return Some((val.to_owned(), raw.to_owned()));
        }
    }
    None
}

fn assert_isolated_diary_api_headers(reply: &HttpReply, ctx: &str) -> TestResult<()> {
    const EXPECTED_API_CSP: &str = "default-src 'none'; script-src 'none'; style-src 'none'; img-src 'none'; connect-src 'none'; frame-src 'none'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'; form-action 'none'";
    let csps = reply.header_values("content-security-policy");
    if csps.len() != 1 {
        return Err(format!("{ctx}: expected exactly 1 CSP header, got {csps:?}").into());
    }
    if csps.first().copied() != Some(EXPECTED_API_CSP) {
        return Err(format!("{ctx}: unexpected CSP header: {csps:?}").into());
    }
    if reply.first_header("x-frame-options") != Some("DENY") {
        return Err(format!("{ctx}: expected X-Frame-Options: DENY").into());
    }
    if reply.first_header("cache-control") != Some("no-store") {
        return Err(format!("{ctx}: expected Cache-Control: no-store").into());
    }
    if reply.first_header("x-content-type-options") != Some("nosniff") {
        return Err(format!("{ctx}: expected nosniff").into());
    }
    if reply.first_header("referrer-policy") != Some("no-referrer") {
        return Err(format!("{ctx}: expected no-referrer").into());
    }
    if reply.has_cors_headers() {
        return Err(format!("{ctx}: unexpected CORS headers: {:?}", reply.headers).into());
    }
    Ok(())
}

async fn mint_and_exchange(
    h: &Harness,
    sess: &str,
    csrf: &str,
) -> TestResult<(String, String, String)> {
    let cookie = format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}");
    let mint = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_MINT_PATH,
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-csrf-token", csrf),
            ("cookie", &cookie),
        ],
        r#"{"targetPath":"/diary"}"#,
    )
    .await?;
    if mint.status != 200 {
        return Err(format!("mint failed: {} {}", mint.status, mint.body).into());
    }
    let parsed: serde_json::Value = serde_json::from_str(&mint.body)?;
    let handover_url = parsed
        .get("handoverUrl")
        .and_then(serde_json::Value::as_str)
        .ok_or("missing handoverUrl")?;
    let expected_prefix = format!("{DIARY_ORIGIN}{DIARY_HANDOVER_PATH}#");
    let ticket = handover_url
        .strip_prefix(&expected_prefix)
        .ok_or("unexpected handoverUrl prefix")?
        .to_owned();

    let ex_body = serde_json::json!({ "ticket": ticket }).to_string();
    let ex = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_PATH,
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-site"),
            ("content-type", "application/json"),
            (DIARY_HANDOVER_HEADER, DIARY_HANDOVER_HEADER_VALUE),
        ],
        &ex_body,
    )
    .await?;
    if ex.status != 200 {
        return Err(format!("exchange failed: {} {}", ex.status, ex.body).into());
    }
    let (vault_tok, vault_hdr) = cookie_value_from_set_cookies(&ex, DIARY_VAULT_COOKIE)
        .ok_or("missing __Host-noevia_diary_vault cookie")?;
    let (diary_csrf, csrf_hdr) = cookie_value_from_set_cookies(&ex, DIARY_CSRF_COOKIE)
        .ok_or("missing __Host-noevia_diary_csrf cookie")?;
    for (label, raw) in [("vault", &vault_hdr), ("csrf", &csrf_hdr)] {
        let lower = raw.to_ascii_lowercase();
        if lower.contains("domain=")
            || !lower.contains("secure")
            || !lower.contains("path=/")
            || !lower.contains("samesite=lax")
        {
            return Err(format!("{label} cookie attributes violated: {raw}").into());
        }
    }
    if !vault_hdr.to_ascii_lowercase().contains("httponly") {
        return Err(format!("vault cookie must be HttpOnly: {vault_hdr}").into());
    }
    if csrf_hdr.to_ascii_lowercase().contains("httponly") {
        return Err(format!("csrf cookie must be readable by JS: {csrf_hdr}").into());
    }
    Ok((ticket, vault_tok, diary_csrf))
}

#[tokio::test]
async fn default_off_leaves_public_diary_and_handover_untouched() -> TestResult {
    let empty_lookup = |k: &str| match k {
        "PUBLIC_ORIGIN" => Some(PUB_ORIGIN.to_owned()),
        "NOEVIA_DIARY_ORIGIN" => Some(String::new()),
        _ => None,
    };
    assert_eq!(DiaryOriginPolicy::from_lookup(&empty_lookup), Ok(None));

    let h = start_harness(None).await?;
    assert!(h.app.config.diary_origin.is_none());

    let sess = "off-sess-token";
    let csrf = "off-csrf-token";
    insert_session(
        &h.data_dir,
        ADMIN_ID,
        sess,
        csrf,
        Some(noevia_server::identity::now_ms()),
    )?;
    let cookie = format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}");

    // Public-origin /api/diary/context works normally when OFF.
    let ctx = raw_http(
        h.addr,
        "GET",
        "/api/diary/context",
        &[
            ("host", PUB_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &cookie),
        ],
        "",
    )
    .await?;
    if ctx.status == 404 && ctx.body.contains("\"code\":\"not_found\"") {
        return Err(format!(
            "OFF mode wrongly refused /api/diary/context: {} {}",
            ctx.status, ctx.body
        )
        .into());
    }

    // Handover mint does NOT activate or insert any tickets when OFF.
    let _ = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_MINT_PATH,
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", csrf),
            ("cookie", &cookie),
        ],
        r#"{"targetPath":"/diary"}"#,
    )
    .await?;
    assert_eq!(h.app.diary_vault_handover.counts(), (0, 0));

    // /diary/_handover does NOT return handover bootstrap HTML when OFF.
    let ho = raw_http(h.addr, "GET", DIARY_HANDOVER_PATH, &[("host", PUB_HOST)], "").await?;
    assert!(
        !ho.body.contains("x-noevia-diary-handover"),
        "OFF mode leaked handover HTML: {}",
        ho.body
    );
    Ok(())
}

#[tokio::test]
async fn full_option_a_lifecycle_headers_cookies_and_connector() -> TestResult {
    let h = start_harness(Some(DIARY_ORIGIN)).await?;
    assert!(h.app.config.diary_origin.is_some());

    let sess = "e2e-admin-sess";
    let csrf = "e2e-admin-csrf";
    let now = noevia_server::identity::now_ms();
    insert_session(&h.data_dir, ADMIN_ID, sess, csrf, Some(now))?;
    let pub_cookie = format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}");

    // 1. Public-origin /api/diary/* refusal across canonical and obfuscated paths.
    for target in [
        "/api/diary/context",
        "/api/diary/files",
        "/api/diary/storage-status",
        "/api/diary-connector",
        "/api/profile/diary-connectors",
        "/api//diary/context",
        "/api/%64iary/context",
        "/api;x=1/diary/context",
    ] {
        let r = raw_http(
            h.addr,
            "GET",
            target,
            &[("host", PUB_HOST), ("cookie", &pub_cookie)],
            "",
        )
        .await?;
        assert_eq!(r.status, 404, "public {target}: {}", r.body);
        assert_eq!(r.first_header("cache-control"), Some("no-store"));
        assert_eq!(r.first_header("x-content-type-options"), Some("nosniff"));
        assert_eq!(r.first_header("referrer-policy"), Some("no-referrer"));
        assert!(r.first_header("set-cookie").is_none());
    }

    // Missing Host fails closed with 400 + frame-ancestors 'none' + no-store.
    let no_host = raw_http(h.addr, "GET", "/api/auth/session", &[], "").await?;
    assert_eq!(no_host.status, 400);
    assert_eq!(no_host.first_header("cache-control"), Some("no-store"));
    assert_eq!(no_host.first_header("x-frame-options"), Some("DENY"));

    // Non-Diary route stays alive on public_origin and is 404 on diary_origin.
    let pub_sess = raw_http(
        h.addr,
        "GET",
        "/api/auth/session",
        &[
            ("host", PUB_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &pub_cookie),
        ],
        "",
    )
    .await?;
    assert_eq!(pub_sess.status, 200, "public session: {}", pub_sess.body);

    let diary_non_diary = raw_http(
        h.addr,
        "GET",
        "/api/auth/session",
        &[("host", DIARY_HOST), ("sec-fetch-site", "same-origin")],
        "",
    )
    .await?;
    assert_eq!(diary_non_diary.status, 404);
    assert_isolated_diary_api_headers(&diary_non_diary, "diary non-diary 404")?;

    // 2. Mint is refused on diary_origin and refused for spoofed public origins.
    let mint_on_diary = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_MINT_PATH,
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
        ],
        r#"{"targetPath":"/diary"}"#,
    )
    .await?;
    assert_eq!(mint_on_diary.status, 404);

    for bad_origin in [DIARY_ORIGIN, NEXT_ORIGIN, EVIL_ORIGIN] {
        let spoof = raw_http(
            h.addr,
            "POST",
            DIARY_HANDOVER_MINT_PATH,
            &[
                ("host", PUB_HOST),
                ("origin", bad_origin),
                ("sec-fetch-site", "same-origin"),
                ("x-csrf-token", csrf),
                ("cookie", &pub_cookie),
            ],
            r#"{"targetPath":"/diary"}"#,
        )
        .await?;
        assert_eq!(spoof.status, 403, "mint spoof origin {bad_origin}");
    }

    // 3. GET /diary/_handover emits single hashed CSP with frame-ancestors=PUBLIC_ORIGIN, no XFO.
    let ho_page = raw_http(
        h.addr,
        "GET",
        DIARY_HANDOVER_PATH,
        &[("host", DIARY_HOST)],
        "",
    )
    .await?;
    assert_eq!(ho_page.status, 200);
    let expected_hash = B64_STANDARD.encode(Sha256::digest(DIARY_HANDOVER_SCRIPT.as_bytes()));
    let ho_csps = ho_page.header_values("content-security-policy");
    assert_eq!(ho_csps.len(), 1);
    let ho_csp = ho_csps.first().copied().unwrap_or("");
    assert!(ho_csp.contains(&format!("'sha256-{expected_hash}'")));
    assert!(ho_csp.contains(&format!("frame-ancestors {PUB_ORIGIN}")));
    assert!(ho_page.first_header("x-frame-options").is_none());
    assert_eq!(ho_page.first_header("cache-control"), Some("no-store"));
    assert_eq!(ho_page.first_header("referrer-policy"), Some("no-referrer"));
    assert!(!ho_page.has_cors_headers());

    // 4. Full mint -> cross-origin blocked (ticket unburned) -> valid exchange -> replay blocked.
    let (ticket, vault_tok, diary_csrf) = mint_and_exchange(&h, sess, csrf).await?;
    let replay = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_PATH,
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-site"),
            ("content-type", "application/json"),
            (DIARY_HANDOVER_HEADER, DIARY_HANDOVER_HEADER_VALUE),
        ],
        &serde_json::json!({ "ticket": ticket }).to_string(),
    )
    .await?;
    assert_eq!(replay.status, 401);
    assert!(replay.first_header("set-cookie").is_none());
    assert_isolated_diary_api_headers(&replay, "replay 401")?;

    // 5. Diary page load inside PUBLIC_ORIGIN iframe.
    let diary_page = raw_http(
        h.addr,
        "GET",
        "/diary",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-site"),
            ("sec-fetch-dest", "iframe"),
        ],
        "",
    )
    .await?;
    assert_eq!(diary_page.status, 200, "diary page: {}", diary_page.body);
    let page_csps = diary_page.header_values("content-security-policy");
    assert_eq!(page_csps.len(), 1);
    assert!(page_csps
        .first()
        .is_some_and(|c| c.contains(&format!("frame-ancestors {PUB_ORIGIN}"))));
    assert!(diary_page.first_header("x-frame-options").is_none());
    assert_eq!(diary_page.first_header("cache-control"), Some("no-store"));
    assert!(!diary_page.has_cors_headers());

    // 6. Diary API: no cookie -> 401; valid vault -> 200; conflicting creds -> 401/403.
    let bare = raw_http(
        h.addr,
        "GET",
        "/api/diary/context",
        &[("host", DIARY_HOST), ("sec-fetch-site", "same-origin")],
        "",
    )
    .await?;
    assert_eq!(bare.status, 401);
    assert_isolated_diary_api_headers(&bare, "bare 401")?;

    let vault_cookie = format!("{DIARY_VAULT_COOKIE}={vault_tok}");
    let vault_and_csrf =
        format!("{DIARY_VAULT_COOKIE}={vault_tok}; {DIARY_CSRF_COOKIE}={diary_csrf}");

    let get_ctx = raw_http(
        h.addr,
        "GET",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &vault_cookie),
        ],
        "",
    )
    .await?;
    assert_eq!(get_ctx.status, 200, "GET context: {}", get_ctx.body);
    assert_isolated_diary_api_headers(&get_ctx, "GET context 200")?;

    // Conflicting credentials beside vault cookie are rejected.
    let svc_tok = raw_http(
        h.addr,
        "GET",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("authorization", "Bearer nvs_fake"),
            ("cookie", &vault_cookie),
        ],
        "",
    )
    .await?;
    assert_eq!(svc_tok.status, 403);

    for (hdr_k, hdr_v) in [
        ("authorization", "Bearer other-token"),
        ("cookie", &format!("{vault_cookie}; __Host-noevia_session={sess}")),
        ("cookie", &format!("{vault_cookie}; cowork_session=legacy")),
    ] {
        let mut hdrs = vec![("host", DIARY_HOST), ("sec-fetch-site", "same-origin")];
        if hdr_k == "authorization" {
            hdrs.push(("cookie", &vault_cookie));
        }
        hdrs.push((hdr_k, hdr_v));
        let r = raw_http(h.addr, "GET", "/api/diary/context", &hdrs, "").await?;
        assert_eq!(r.status, 401, "anti-confusion {hdr_k}={hdr_v}");
    }

    // Valid mutation with exact Origin + Sec-Fetch-Site: same-origin + double-submit CSRF.
    let post_ctx = raw_http(
        h.addr,
        "POST",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", &diary_csrf),
            ("cookie", &vault_and_csrf),
        ],
        "",
    )
    .await?;
    assert_eq!(post_ctx.status, 200, "POST context: {}", post_ctx.body);
    assert_isolated_diary_api_headers(&post_ctx, "POST context 200")?;

    // Spoofed origins & bad CSRF fail closed with 403.
    for bad_origin in [PUB_ORIGIN, NEXT_ORIGIN, EVIL_ORIGIN, "null"] {
        let r = raw_http(
            h.addr,
            "POST",
            "/api/diary/context",
            &[
                ("host", DIARY_HOST),
                ("origin", bad_origin),
                ("sec-fetch-site", "same-origin"),
                ("x-csrf-token", &diary_csrf),
                ("cookie", &vault_and_csrf),
            ],
            "",
        )
        .await?;
        assert_eq!(r.status, 403, "spoofed mutation origin {bad_origin}");
        assert_isolated_diary_api_headers(&r, "spoofed 403")?;
    }

    let bad_csrf = raw_http(
        h.addr,
        "POST",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", "wrong-csrf"),
            ("cookie", &vault_and_csrf),
        ],
        "",
    )
    .await?;
    assert_eq!(bad_csrf.status, 403);

    // Zero ADDITIONAL_TRUSTED_ORIGINS widening: diary_origin cannot mutate public_origin.
    let cross_logout = raw_http(
        h.addr,
        "POST",
        "/api/auth/logout",
        &[
            ("host", PUB_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", csrf),
            ("cookie", &pub_cookie),
        ],
        "{}",
    )
    .await?;
    assert_eq!(cross_logout.status, 403);

    // 7. Connector credential lifecycle + strict non-browser enforcement.
    let make_conn = raw_http(
        h.addr,
        "POST",
        "/api/profile/diary-connectors",
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-csrf-token", &diary_csrf),
            ("cookie", &vault_and_csrf),
        ],
        r#"{"name":"e2e-synthetic"}"#,
    )
    .await?;
    assert_eq!(make_conn.status, 201, "create connector: {}", make_conn.body);
    let made: serde_json::Value = serde_json::from_str(&make_conn.body)?;
    let conn_id = made
        .get("id")
        .and_then(serde_json::Value::as_str)
        .ok_or("missing connector id")?;
    let list_conn = raw_http(
        h.addr,
        "GET",
        "/api/profile/diary-connectors",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &vault_cookie),
        ],
        "",
    )
    .await?;
    assert_eq!(list_conn.status, 200);
    assert!(list_conn.body.contains(conn_id));

    let conn_get = raw_http(
        h.addr,
        "GET",
        "/api/diary-connector",
        &[("host", DIARY_HOST)],
        "",
    )
    .await?;
    assert_eq!(conn_get.status, 405);

    for bad_origin in [PUB_ORIGIN, DIARY_ORIGIN, EVIL_ORIGIN, ""] {
        let r = raw_http(
            h.addr,
            "POST",
            "/api/diary-connector",
            &[("host", DIARY_HOST), ("origin", bad_origin)],
            "{}",
        )
        .await?;
        assert_eq!(r.status, 403, "connector origin={bad_origin:?}");
        assert_isolated_diary_api_headers(&r, "connector origin 403")?;
    }

    let conn_dup = raw_http(
        h.addr,
        "POST",
        "/api/diary-connector",
        &[
            ("host", DIARY_HOST),
            ("origin", ""),
            ("origin", EVIL_ORIGIN),
        ],
        "{}",
    )
    .await?;
    assert_eq!(conn_dup.status, 403);

    let conn_sfs = raw_http(
        h.addr,
        "POST",
        "/api/diary-connector",
        &[("host", DIARY_HOST), ("sec-fetch-site", "same-origin")],
        "{}",
    )
    .await?;
    assert_eq!(conn_sfs.status, 403);

    // Non-browser request without Origin/Sec-Fetch-Site passes origin gate (reaches auth -> 401/503).
    let conn_no_origin = raw_http(
        h.addr,
        "POST",
        "/api/diary-connector",
        &[
            ("host", DIARY_HOST),
            ("authorization", "Bearer invalid-synthetic-connector"),
            ("content-type", "application/json"),
        ],
        r#"{"action":"list"}"#,
    )
    .await?;
    assert!(
        matches!(conn_no_origin.status, 401 | 503),
        "expected non-browser connector auth/unavailable response, got {} {}",
        conn_no_origin.status,
        conn_no_origin.body
    );
    assert_isolated_diary_api_headers(&conn_no_origin, "connector non-browser")?;

    let del_conn = raw_http(
        h.addr,
        "DELETE",
        &format!("/api/profile/diary-connectors/{conn_id}"),
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", &diary_csrf),
            ("cookie", &vault_and_csrf),
        ],
        "",
    )
    .await?;
    assert_eq!(del_conn.status, 200);
    assert!(del_conn.body.contains("\"revoked\":true"));

    Ok(())
}

#[tokio::test]
async fn revocation_logout_dead_ticket_feature_disable_admin_disable_and_delete() -> TestResult {
    let h = start_harness(Some(DIARY_ORIGIN)).await?;
    let now = noevia_server::identity::now_ms();

    // A. Logout revokes active vault session immediately.
    let (s_out, c_out) = ("rev-logout-sess", "rev-logout-csrf");
    insert_session(&h.data_dir, ADMIN_ID, s_out, c_out, Some(now))?;
    let (_, vault_out, _) = mint_and_exchange(&h, s_out, c_out).await?;
    let logout = raw_http(
        h.addr,
        "POST",
        "/api/auth/logout",
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", c_out),
            (
                "cookie",
                &format!("__Host-noevia_session={s_out}; __Host-noevia_csrf={c_out}"),
            ),
        ],
        "{}",
    )
    .await?;
    assert_eq!(logout.status, 200, "logout: {}", logout.body);
    assert_eq!(h.app.diary_vault_handover.counts(), (0, 0));
    let after_logout = raw_http(
        h.addr,
        "GET",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &format!("{DIARY_VAULT_COOKIE}={vault_out}")),
        ],
        "",
    )
    .await?;
    assert_eq!(after_logout.status, 401);

    // B. Stage 5 Gap A: dead parent session during 15s ticket TTL -> exchange 401, ZERO cookies.
    let (s_dead, c_dead) = ("rev-dead-sess", "rev-dead-csrf");
    insert_session(&h.data_dir, ADMIN_ID, s_dead, c_dead, Some(now))?;
    let mint = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_MINT_PATH,
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-csrf-token", c_dead),
            (
                "cookie",
                &format!("__Host-noevia_session={s_dead}; __Host-noevia_csrf={c_dead}"),
            ),
        ],
        r#"{"targetPath":"/diary"}"#,
    )
    .await?;
    assert_eq!(mint.status, 200);
    let parsed: serde_json::Value = serde_json::from_str(&mint.body)?;
    let ticket_dead = parsed
        .get("handoverUrl")
        .and_then(serde_json::Value::as_str)
        .and_then(|u| u.strip_prefix(&format!("{DIARY_ORIGIN}{DIARY_HANDOVER_PATH}#")))
        .ok_or("missing ticket_dead")?
        .to_owned();
    let db = Connection::open(server_store::db_path(&h.data_dir))?;
    db.execute(
        "DELETE FROM sessions WHERE id_hash=?1",
        [server_auth::js::digest(s_dead)],
    )?;
    drop(db);
    let ex_dead = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_PATH,
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-site"),
            ("content-type", "application/json"),
            (DIARY_HANDOVER_HEADER, DIARY_HANDOVER_HEADER_VALUE),
        ],
        &serde_json::json!({ "ticket": ticket_dead }).to_string(),
    )
    .await?;
    assert_eq!(ex_dead.status, 401);
    assert!(ex_dead.first_header("set-cookie").is_none());
    assert_eq!(h.app.diary_vault_handover.counts(), (0, 0));

    // C. Stage 5/6 Gap B: PUT /api/profile/features {"diaryEnabled":false} purges active vault,
    // blocks re-minting a handover ticket, blocks connectors(), and blocks /api/diary-connector.
    let (s_feat, c_feat) = ("rev-feat-sess", "rev-feat-csrf");
    insert_session(&h.data_dir, MEMBER_ID, s_feat, c_feat, Some(now))?;
    let (_, vault_feat, csrf_feat) = mint_and_exchange(&h, s_feat, c_feat).await?;
    assert_eq!(h.app.diary_vault_handover.counts(), (0, 1));
    let mk_conn = raw_http(
        h.addr,
        "POST",
        "/api/profile/diary-connectors",
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-csrf-token", &csrf_feat),
            (
                "cookie",
                &format!("{DIARY_VAULT_COOKIE}={vault_feat}; {DIARY_CSRF_COOKIE}={csrf_feat}"),
            ),
        ],
        r#"{"name":"member-disable-check"}"#,
    )
    .await?;
    assert_eq!(mk_conn.status, 201, "mk_conn: {}", mk_conn.body);
    let mk_json: serde_json::Value = serde_json::from_str(&mk_conn.body)?;
    let mem_conn_tok = mk_json
        .get("token")
        .and_then(serde_json::Value::as_str)
        .ok_or("missing member connector token")?
        .to_owned();

    // Sanity: before diaryEnabled=false, the connector token passes auth and reaches the stub (200).
    let conn_before = raw_http(
        h.addr,
        "POST",
        "/api/diary-connector",
        &[
            ("host", DIARY_HOST),
            ("authorization", &format!("Bearer {mem_conn_tok}")),
            ("content-type", "application/json"),
        ],
        r#"{"action":"list","path":"Notes"}"#,
    )
    .await?;
    assert_eq!(
        conn_before.status, 200,
        "connector before disable: {} {}",
        conn_before.status, conn_before.body
    );

    let feat_off = raw_http(
        h.addr,
        "PUT",
        "/api/profile/features",
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-csrf-token", c_feat),
            (
                "cookie",
                &format!("__Host-noevia_session={s_feat}; __Host-noevia_csrf={c_feat}"),
            ),
        ],
        r#"{"diaryEnabled":false}"#,
    )
    .await?;
    assert_eq!(feat_off.status, 200, "feat off: {}", feat_off.body);
    assert_eq!(h.app.diary_vault_handover.counts(), (0, 0));
    let after_feat = raw_http(
        h.addr,
        "GET",
        "/api/profile/diary-connectors",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &format!("{DIARY_VAULT_COOKIE}={vault_feat}")),
        ],
        "",
    )
    .await?;
    assert_eq!(after_feat.status, 401);

    // Stage 6: re-minting a handover ticket while diaryEnabled=false is refused (403 diary_disabled).
    let remint_denied = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_MINT_PATH,
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-csrf-token", c_feat),
            (
                "cookie",
                &format!("__Host-noevia_session={s_feat}; __Host-noevia_csrf={c_feat}"),
            ),
        ],
        r#"{"targetPath":"/diary"}"#,
    )
    .await?;
    assert_eq!(
        remint_denied.status, 403,
        "remint while diary disabled: {} {}",
        remint_denied.status, remint_denied.body
    );
    assert!(remint_denied.body.contains("diary_disabled"));

    // Stage 6: hitting /api/diary-connector after diaryEnabled=false is refused (401).
    let conn_after = raw_http(
        h.addr,
        "POST",
        "/api/diary-connector",
        &[
            ("host", DIARY_HOST),
            ("authorization", &format!("Bearer {mem_conn_tok}")),
            ("content-type", "application/json"),
        ],
        r#"{"action":"list","path":"Notes"}"#,
    )
    .await?;
    assert_eq!(
        conn_after.status, 401,
        "connector after disable: {} {}",
        conn_after.status, conn_after.body
    );

    // Re-enable Diary for MEMBER_ID so Step D tests admin user disable directly.
    let feat_on = raw_http(
        h.addr,
        "PUT",
        "/api/profile/features",
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-csrf-token", c_feat),
            (
                "cookie",
                &format!("__Host-noevia_session={s_feat}; __Host-noevia_csrf={c_feat}"),
            ),
        ],
        r#"{"diaryEnabled":true}"#,
    )
    .await?;
    assert_eq!(feat_on.status, 200, "feat on: {}", feat_on.body);

    // D. Admin disabling user revokes target user's active vault immediately.
    let (s_adm, c_adm) = ("rev-adm-sess", "rev-adm-csrf");
    insert_session(&h.data_dir, ADMIN_ID, s_adm, c_adm, Some(now))?;
    let (_, vault_mem, _) = mint_and_exchange(&h, s_feat, c_feat).await?;
    assert_eq!(h.app.diary_vault_handover.counts(), (0, 1));
    let disable = raw_http(
        h.addr,
        "PUT",
        &format!("/api/admin/users/{MEMBER_ID}/disabled"),
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-csrf-token", c_adm),
            (
                "cookie",
                &format!("__Host-noevia_session={s_adm}; __Host-noevia_csrf={c_adm}"),
            ),
        ],
        r#"{"disabled":true}"#,
    )
    .await?;
    assert_eq!(disable.status, 200, "disable: {}", disable.body);
    assert_eq!(h.app.diary_vault_handover.counts(), (0, 0));
    let after_disable = raw_http(
        h.addr,
        "GET",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &format!("{DIARY_VAULT_COOKIE}={vault_mem}")),
        ],
        "",
    )
    .await?;
    assert_eq!(after_disable.status, 401);

    // E. Stage 6 Gap C: REAL HTTP DELETE /api/admin/users/{id} purges BOTH active vault AND
    // pending handover ticket immediately and blocks subsequent vault use & ticket exchange.
    let (s_del, c_del) = ("rev-del-sess", "rev-del-csrf");
    insert_session(&h.data_dir, DELETE_ID, s_del, c_del, Some(now))?;
    let (_, vault_del, _) = mint_and_exchange(&h, s_del, c_del).await?;
    let del_mint = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_MINT_PATH,
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-csrf-token", c_del),
            (
                "cookie",
                &format!("__Host-noevia_session={s_del}; __Host-noevia_csrf={c_del}"),
            ),
        ],
        r#"{"targetPath":"/diary"}"#,
    )
    .await?;
    assert_eq!(del_mint.status, 200, "del_mint: {}", del_mint.body);
    let del_parsed: serde_json::Value = serde_json::from_str(&del_mint.body)?;
    let pending_ticket_del = del_parsed
        .get("handoverUrl")
        .and_then(serde_json::Value::as_str)
        .and_then(|u| u.strip_prefix(&format!("{DIARY_ORIGIN}{DIARY_HANDOVER_PATH}#")))
        .ok_or("missing pending_ticket_del")?
        .to_owned();
    assert_eq!(h.app.diary_vault_handover.counts(), (1, 1));

    let del_user = raw_http(
        h.addr,
        "DELETE",
        &format!("/api/admin/users/{DELETE_ID}"),
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-csrf-token", c_adm),
            (
                "cookie",
                &format!("__Host-noevia_session={s_adm}; __Host-noevia_csrf={c_adm}"),
            ),
        ],
        r#"{"username":"todelete"}"#,
    )
    .await?;
    assert_eq!(del_user.status, 200, "DELETE user: {}", del_user.body);
    assert_eq!(h.app.diary_vault_handover.counts(), (0, 0));

    let after_del_vault = raw_http(
        h.addr,
        "GET",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &format!("{DIARY_VAULT_COOKIE}={vault_del}")),
        ],
        "",
    )
    .await?;
    assert_eq!(after_del_vault.status, 401);

    let after_del_ticket = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_PATH,
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-site"),
            ("content-type", "application/json"),
            (DIARY_HANDOVER_HEADER, DIARY_HANDOVER_HEADER_VALUE),
        ],
        &serde_json::json!({ "ticket": pending_ticket_del }).to_string(),
    )
    .await?;
    assert_eq!(after_del_ticket.status, 401);
    assert!(after_del_ticket.first_header("set-cookie").is_none());

    // F. Stage 6: diary_routes::connectors() refuses disabled-Diary users with 404 when Option A
    // (NOEVIA_DIARY_ORIGIN) is ON, and preserves legacy/Node parity when OFF.
    let db_on = Connection::open(server_store::db_path(&h.data_dir))?;
    db_on.execute(
        "UPDATE user_features SET diary_enabled=0 WHERE user_id=?1",
        [ADMIN_ID],
    )?;
    drop(db_on);
    let mut adm_csrf_hash = [0u8; 32];
    adm_csrf_hash.copy_from_slice(Sha256::digest(c_adm.as_bytes()).as_slice());
    let on_vault = noevia_server::diary_routes::VerifiedVaultAuth {
        user_id: ADMIN_ID.to_owned(),
        session_id_hash_hex: server_auth::js::digest(s_adm),
        credential_epoch: 1,
        diary_origin: DIARY_ORIGIN.to_owned(),
        csrf_hash: adm_csrf_hash,
    };
    let on_conn = noevia_server::serve::Conn {
        peer: "127.0.0.1:1".parse()?,
        local: Some("127.0.0.1:8021".parse()?),
    };
    let on_get_req = axum::http::Request::builder()
        .method("GET")
        .uri("/api/profile/diary-connectors")
        .header("host", DIARY_HOST)
        .header("sec-fetch-site", "same-origin")
        .body(axum::body::Body::empty())?;
    let on_get_res = noevia_server::diary_routes::serve_with_vault(
        &h.app,
        on_conn,
        on_get_req,
        "/api/profile/diary-connectors".to_owned(),
        Some(on_vault.clone()),
    )
    .await;
    assert_eq!(on_get_res.status().as_u16(), 404);
    let on_get_body = axum::body::to_bytes(on_get_res.into_body(), 4096).await?;
    assert!(
        std::str::from_utf8(&on_get_body)?.contains("Diary add-on is disabled"),
        "Option A ON GET connectors() body: {:?}",
        on_get_body
    );
    let on_post_req = axum::http::Request::builder()
        .method("POST")
        .uri("/api/profile/diary-connectors")
        .header("host", DIARY_HOST)
        .header("origin", DIARY_ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .header("x-csrf-token", c_adm)
        .header("cookie", format!("{DIARY_CSRF_COOKIE}={c_adm}"))
        .body(axum::body::Body::empty())?;
    let on_post_res = noevia_server::diary_routes::serve_with_vault(
        &h.app,
        on_conn,
        on_post_req,
        "/api/profile/diary-connectors".to_owned(),
        Some(on_vault),
    )
    .await;
    assert_eq!(on_post_res.status().as_u16(), 404);
    let on_post_body = axum::body::to_bytes(on_post_res.into_body(), 4096).await?;
    assert!(
        std::str::from_utf8(&on_post_body)?.contains("Diary add-on is disabled"),
        "Option A ON POST connectors() body: {:?}",
        on_post_body
    );

    let h_off = start_harness(None).await?;
    let (s_off, c_off) = ("off-disabled-sess", "off-disabled-csrf");
    insert_session(&h_off.data_dir, MEMBER_ID, s_off, c_off, Some(now))?;
    let db_off = Connection::open(server_store::db_path(&h_off.data_dir))?;
    db_off.execute(
        "UPDATE user_features SET diary_enabled=0 WHERE user_id=?1",
        [MEMBER_ID],
    )?;
    drop(db_off);
    let off_cookie = format!("__Host-noevia_session={s_off}; __Host-noevia_csrf={c_off}");
    let off_conn_list = raw_http(
        h_off.addr,
        "GET",
        "/api/profile/diary-connectors",
        &[
            ("host", PUB_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &off_cookie),
        ],
        "",
    )
    .await?;
    assert_eq!(
        off_conn_list.status, 200,
        "OFF mode GET connectors() when diary_enabled=0: {} {}",
        off_conn_list.status, off_conn_list.body
    );
    assert_eq!(off_conn_list.body, r#"{"connectors":[]}"#);
    let off_conn_empty_post = raw_http(
        h_off.addr,
        "POST",
        "/api/profile/diary-connectors",
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", c_off),
            ("cookie", &off_cookie),
        ],
        "",
    )
    .await?;
    assert_eq!(
        off_conn_empty_post.status, 400,
        "OFF mode empty POST connectors() when diary_enabled=0: {} {}",
        off_conn_empty_post.status, off_conn_empty_post.body
    );
    assert!(
        off_conn_empty_post
            .body
            .contains("Connector name required (maximum 80 characters)"),
        "OFF mode empty POST body: {}",
        off_conn_empty_post.body
    );
    let off_conn_bad_del = raw_http(
        h_off.addr,
        "DELETE",
        "/api/profile/diary-connectors/grid-x",
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", c_off),
            ("cookie", &off_cookie),
        ],
        "",
    )
    .await?;
    assert_eq!(
        off_conn_bad_del.status, 404,
        "OFF mode DELETE connectors/grid-x when diary_enabled=0: {} {}",
        off_conn_bad_del.status, off_conn_bad_del.body
    );
    assert_eq!(off_conn_bad_del.body, r#"{"error":"not found"}"#);

    Ok(())
}

#[tokio::test]
async fn e2e_rs1_per_user_cap_and_rate_limit_isolate_other_user() -> TestResult<()> {
    let h = start_harness(Some(DIARY_ORIGIN)).await?;
    let now = noevia_server::identity::now_ms();
    let (s_adm, c_adm) = ("rs1-adm-sess", "rs1-adm-csrf");
    let (s_mem, c_mem) = ("rs1-mem-sess", "rs1-mem-csrf");
    let (s_del, c_del) = ("rs1-del-sess", "rs1-del-csrf");
    insert_session(&h.data_dir, ADMIN_ID, s_adm, c_adm, Some(now))?;
    insert_session(&h.data_dir, MEMBER_ID, s_mem, c_mem, Some(now))?;
    insert_session(&h.data_dir, DELETE_ID, s_del, c_del, Some(now))?;

    // 1. ADMIN_ID fills per-user pending ticket cap (8) -> 9th mint returns 429 capacity_exceeded.
    let adm_cookie = format!("__Host-noevia_session={s_adm}; __Host-noevia_csrf={c_adm}");
    for i in 0..MAX_TICKETS_PER_USER {
        let mint = raw_http(
            h.addr,
            "POST",
            DIARY_HANDOVER_MINT_PATH,
            &[
                ("host", PUB_HOST),
                ("origin", PUB_ORIGIN),
                ("sec-fetch-site", "same-origin"),
                ("content-type", "application/json"),
                ("x-csrf-token", c_adm),
                ("cookie", &adm_cookie),
            ],
            r#"{"targetPath":"/diary"}"#,
        )
        .await?;
        assert_eq!(mint.status, 200, "admin mint #{i}: {}", mint.body);
    }
    let adm_overflow = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_MINT_PATH,
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-csrf-token", c_adm),
            ("cookie", &adm_cookie),
        ],
        r#"{"targetPath":"/diary"}"#,
    )
    .await?;
    assert_eq!(adm_overflow.status, 429, "overflow: {}", adm_overflow.body);
    assert!(adm_overflow.body.contains("capacity_exceeded"));

    // 2. MEMBER_ID is completely unaffected and fills per-user active vault cap (8).
    let mut mem_vaults = Vec::with_capacity(MAX_VAULT_SESSIONS_PER_USER);
    for i in 0..MAX_VAULT_SESSIONS_PER_USER {
        let (_, v, _) = mint_and_exchange(&h, s_mem, c_mem).await?;
        assert!(!v.is_empty(), "member vault #{i}");
        mem_vaults.push(v);
    }
    // 9th mint succeeds, 9th exchange fails closed with 429 (leaving ticket unburned).
    let mem_cookie = format!("__Host-noevia_session={s_mem}; __Host-noevia_csrf={c_mem}");
    let m9 = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_MINT_PATH,
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-csrf-token", c_mem),
            ("cookie", &mem_cookie),
        ],
        r#"{"targetPath":"/diary"}"#,
    )
    .await?;
    assert_eq!(m9.status, 200, "member mint #9: {}", m9.body);
    let m9_json: serde_json::Value = serde_json::from_str(&m9.body)?;
    let t9 = m9_json
        .get("handoverUrl")
        .and_then(serde_json::Value::as_str)
        .and_then(|u| u.strip_prefix(&format!("{DIARY_ORIGIN}{DIARY_HANDOVER_PATH}#")))
        .ok_or("missing t9")?
        .to_owned();
    let ex9 = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_PATH,
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-site"),
            ("content-type", "application/json"),
            (DIARY_HANDOVER_HEADER, DIARY_HANDOVER_HEADER_VALUE),
        ],
        &serde_json::json!({ "ticket": t9 }).to_string(),
    )
    .await?;
    assert_eq!(ex9.status, 429, "member exchange #9: {}", ex9.body);
    assert!(ex9.body.contains("capacity_exceeded"));
    assert!(ex9.first_header("set-cookie").is_none());

    // 3. DELETE_ID can still mint, exchange, and hit /api/diary/context cleanly.
    let (_, del_vault, _) = mint_and_exchange(&h, s_del, c_del).await?;
    let del_ctx = raw_http(
        h.addr,
        "GET",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &format!("{DIARY_VAULT_COOKIE}={del_vault}")),
        ],
        "",
    )
    .await?;
    assert_eq!(del_ctx.status, 200, "other user ctx: {}", del_ctx.body);
    Ok(())
}

#[tokio::test]
async fn e2e_rs2_http_diary_lock_invalidates_all_user_vaults_and_tickets() -> TestResult<()> {
    let h = start_harness(Some(DIARY_ORIGIN)).await?;
    let now = noevia_server::identity::now_ms();
    let (s_mem, c_mem) = ("rs2-mem-sess", "rs2-mem-csrf");
    let (s_adm, c_adm) = ("rs2-adm-sess", "rs2-adm-csrf");
    insert_session(&h.data_dir, MEMBER_ID, s_mem, c_mem, Some(now))?;
    insert_session(&h.data_dir, ADMIN_ID, s_adm, c_adm, Some(now))?;

    // MEMBER opens 2 active vaults + 1 pending handover ticket.
    let (_, vault_a, csrf_a) = mint_and_exchange(&h, s_mem, c_mem).await?;
    let (_, vault_b, _) = mint_and_exchange(&h, s_mem, c_mem).await?;
    let mem_mint = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_MINT_PATH,
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            ("x-csrf-token", c_mem),
            (
                "cookie",
                &format!("__Host-noevia_session={s_mem}; __Host-noevia_csrf={c_mem}"),
            ),
        ],
        r#"{"targetPath":"/diary"}"#,
    )
    .await?;
    assert_eq!(mem_mint.status, 200, "mem pending mint: {}", mem_mint.body);
    let mem_ticket = serde_json::from_str::<serde_json::Value>(&mem_mint.body)?
        .get("handoverUrl")
        .and_then(serde_json::Value::as_str)
        .and_then(|u| u.strip_prefix(&format!("{DIARY_ORIGIN}{DIARY_HANDOVER_PATH}#")))
        .ok_or("missing mem_ticket")?
        .to_owned();

    // ADMIN opens 1 active vault that must NOT be affected when MEMBER locks.
    let (_, adm_vault, _) = mint_and_exchange(&h, s_adm, c_adm).await?;

    // 1. public_origin refuses /api/diary/lock with 404 no-store and strict CSP (RS-5).
    let pub_lock = raw_http(
        h.addr,
        "POST",
        DIARY_LOCK_PATH,
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
        ],
        "",
    )
    .await?;
    assert_eq!(pub_lock.status, 404);
    assert_eq!(pub_lock.first_header("cache-control"), Some("no-store"));
    assert_eq!(
        pub_lock.first_header("content-security-policy"),
        Some("default-src 'none'; frame-ancestors 'none'")
    );

    // 2. Wrong method on diary_origin returns 405.
    let get_lock = raw_http(
        h.addr,
        "GET",
        DIARY_LOCK_PATH,
        &[("host", DIARY_HOST), ("sec-fetch-site", "same-origin")],
        "",
    )
    .await?;
    assert_eq!(get_lock.status, 405);
    assert_isolated_diary_api_headers(&get_lock, "GET /api/diary/lock")?;

    // 3. Forged origin, bad Sec-Fetch-Site, bad CSRF, and conflicting session cookie are refused
    // without revoking MEMBER's vaults.
    let good_cookie = format!("{DIARY_VAULT_COOKIE}={vault_a}; {DIARY_CSRF_COOKIE}={csrf_a}");
    for (label, hdrs, want) in [
        (
            "bad-origin",
            vec![
                ("host", DIARY_HOST),
                ("origin", EVIL_ORIGIN),
                ("sec-fetch-site", "same-origin"),
                ("x-csrf-token", csrf_a.as_str()),
                ("cookie", good_cookie.as_str()),
            ],
            403u16,
        ),
        (
            "bad-sfs",
            vec![
                ("host", DIARY_HOST),
                ("origin", DIARY_ORIGIN),
                ("sec-fetch-site", "cross-site"),
                ("x-csrf-token", csrf_a.as_str()),
                ("cookie", good_cookie.as_str()),
            ],
            403u16,
        ),
        (
            "bad-csrf",
            vec![
                ("host", DIARY_HOST),
                ("origin", DIARY_ORIGIN),
                ("sec-fetch-site", "same-origin"),
                ("x-csrf-token", "wrong-csrf"),
                ("cookie", good_cookie.as_str()),
            ],
            403u16,
        ),
        (
            "conflicting-auth-hdr",
            vec![
                ("host", DIARY_HOST),
                ("origin", DIARY_ORIGIN),
                ("sec-fetch-site", "same-origin"),
                ("authorization", "Basic c3ludGhldGljOnRva2Vu"),
                ("x-csrf-token", csrf_a.as_str()),
                ("cookie", good_cookie.as_str()),
            ],
            401u16,
        ),
    ] {
        let r = raw_http(h.addr, "POST", DIARY_LOCK_PATH, &hdrs, "").await?;
        assert_eq!(r.status, want, "{label}: {} {}", r.status, r.body);
        assert_isolated_diary_api_headers(&r, label)?;
    }
    // Service-token Authorization header (`Bearer nvs_...`) is stopped even earlier by
    // `identity::service_scope_pre` with 403 forbidden.
    let nvs_hdr = raw_http(
        h.addr,
        "POST",
        DIARY_LOCK_PATH,
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("authorization", "Bearer nvs_fake"),
            ("x-csrf-token", csrf_a.as_str()),
            ("cookie", good_cookie.as_str()),
        ],
        "",
    )
    .await?;
    assert_eq!(nvs_hdr.status, 403, "conflicting-nvs-hdr: {} {}", nvs_hdr.status, nvs_hdr.body);
    let mixed_cookie = format!(
        "{DIARY_VAULT_COOKIE}={vault_a}; {DIARY_CSRF_COOKIE}={csrf_a}; __Host-noevia_session={s_mem}"
    );
    let mixed = raw_http(
        h.addr,
        "POST",
        DIARY_LOCK_PATH,
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", csrf_a.as_str()),
            ("cookie", mixed_cookie.as_str()),
        ],
        "",
    )
    .await?;
    assert_eq!(mixed.status, 401, "mixed cookie: {}", mixed.body);

    // Vault A still works after all rejected lock attempts.
    let still_ok = raw_http(
        h.addr,
        "GET",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &format!("{DIARY_VAULT_COOKIE}={vault_a}")),
        ],
        "",
    )
    .await?;
    assert_eq!(still_ok.status, 200);

    // 4. Valid POST /api/diary/lock clears cookies, invalidates BOTH vaults + pending ticket for
    // MEMBER, and leaves ADMIN untouched.
    let lock = raw_http(
        h.addr,
        "POST",
        DIARY_LOCK_PATH,
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", csrf_a.as_str()),
            ("cookie", good_cookie.as_str()),
        ],
        "",
    )
    .await?;
    assert_eq!(lock.status, 200, "lock: {}", lock.body);
    assert!(lock.body.contains("\"locked\":true"));
    assert_isolated_diary_api_headers(&lock, "POST /api/diary/lock")?;
    let (clr_v, clr_v_raw) =
        cookie_value_from_set_cookies(&lock, DIARY_VAULT_COOKIE).ok_or("missing vault clear")?;
    let (clr_c, clr_c_raw) =
        cookie_value_from_set_cookies(&lock, DIARY_CSRF_COOKIE).ok_or("missing csrf clear")?;
    assert!(clr_v.is_empty() && clr_v_raw.contains("Max-Age=0") && clr_v_raw.contains("HttpOnly"));
    assert!(clr_c.is_empty() && clr_c_raw.contains("Max-Age=0") && !clr_c_raw.contains("HttpOnly"));
    assert!(!clr_v_raw.to_ascii_lowercase().contains("domain="));
    assert!(!clr_c_raw.to_ascii_lowercase().contains("domain="));

    for (label, tok) in [("vault_a", vault_a), ("vault_b", vault_b)] {
        let after = raw_http(
            h.addr,
            "GET",
            "/api/diary/context",
            &[
                ("host", DIARY_HOST),
                ("sec-fetch-site", "same-origin"),
                ("cookie", &format!("{DIARY_VAULT_COOKIE}={tok}")),
            ],
            "",
        )
        .await?;
        assert_eq!(after.status, 401, "{label} should be revoked");
    }
    let after_ticket = raw_http(
        h.addr,
        "POST",
        DIARY_HANDOVER_PATH,
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-site"),
            ("content-type", "application/json"),
            (DIARY_HANDOVER_HEADER, DIARY_HANDOVER_HEADER_VALUE),
        ],
        &serde_json::json!({ "ticket": mem_ticket }).to_string(),
    )
    .await?;
    assert_eq!(after_ticket.status, 401);
    assert!(after_ticket.first_header("set-cookie").is_none());

    // ADMIN's vault remains active.
    let adm_ctx = raw_http(
        h.addr,
        "GET",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &format!("{DIARY_VAULT_COOKIE}={adm_vault}")),
        ],
        "",
    )
    .await?;
    assert_eq!(adm_ctx.status, 200);
    Ok(())
}

fn assert_strict_listener_404(reply: &HttpReply, label: &str) {
    assert_eq!(reply.status, 404, "{label}: status={} body={}", reply.status, reply.body);
    let csps = reply.header_values("content-security-policy");
    assert_eq!(csps.len(), 1, "{label}: expected single CSP header, got {csps:?}");
    let csp = csps.first().copied().unwrap_or("");
    assert!(
        csp.contains("default-src 'none'") && csp.contains("frame-ancestors 'none'"),
        "{label}: unexpected CSP {csp:?}"
    );
    assert_eq!(
        reply.first_header("x-frame-options"),
        Some("DENY"),
        "{label}: missing X-Frame-Options: DENY"
    );
    assert_eq!(
        reply.first_header("cache-control"),
        Some("no-store"),
        "{label}: missing Cache-Control: no-store"
    );
    assert!(!reply.has_cors_headers(), "{label}: unexpected CORS headers");
}

async fn start_dual_listener_harness() -> TestResult<(Harness, SocketAddr)> {
    let diary_base = start_diary_stub().await?;
    let dir = tempfile::tempdir()?;
    let data_dir = dir.path().to_path_buf();
    let db = Connection::open(server_store::db_path(&data_dir))?;
    db.execute_batch(SCHEMA)?;
    let _ = db.execute("ALTER TABLE sessions ADD COLUMN reauth_at INTEGER", []);
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS diary_connectors(id TEXT PRIMARY KEY,user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,name TEXT NOT NULL,token_hash TEXT NOT NULL,created_at INTEGER NOT NULL);",
    )?;
    let now = noevia_server::identity::now_ms();
    db.execute(
        "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at,credential_epoch)
         VALUES(?1,'admin','admin','Admin','admin','unused','wa-admin',?2,?2,1)",
        (ADMIN_ID, now),
    )?;
    db.execute(
        "INSERT INTO user_features(user_id,diary_enabled,onboarded,updated_at) VALUES(?1,1,1,?2)",
        (ADMIN_ID, now),
    )?;
    std::fs::create_dir_all(data_dir.join("users").join(ADMIN_ID))?;
    let _ = db.execute(
        "INSERT INTO settings(key,value) VALUES('public_origin',?1)",
        [PUB_ORIGIN],
    );
    drop(db);

    let dist_diary = data_dir.join("dist").join("diary");
    std::fs::create_dir_all(&dist_diary)?;
    std::fs::write(
        dist_diary.join("index.html"),
        "<!doctype html><title>Synthetic Diary</title><body>synthetic</body>",
    )?;
    std::fs::write(
        data_dir.join("dist").join("index.html"),
        "<!doctype html><title>Synthetic App</title><body>synthetic</body>",
    )?;
    for (name, body) in [
        ("v2-boot.js", "// synthetic boot\n"),
        ("layout-mode.js", "// synthetic layout\n"),
        ("viewport.js", "// synthetic viewport\n"),
        ("v2-boot.js.map", "{}"),
        ("unknown.js", "// synthetic unknown\n"),
    ] {
        std::fs::write(data_dir.join("dist").join(name), body)?;
    }

    let main_listener = TcpListener::bind("127.0.0.1:0").await?;
    let main_addr = main_listener.local_addr()?;
    let diary_listener = TcpListener::bind("127.0.0.1:0").await?;
    let diary_addr = diary_listener.local_addr()?;

    let mut env: HashMap<&str, String> = HashMap::new();
    env.insert("NOEVIA_LEGACY_UPSTREAM", "http://127.0.0.1:9".into());
    env.insert("UI_PORT", main_addr.port().to_string());
    env.insert("UI_DATA_DIR", data_dir.display().to_string());
    env.insert(
        "NOEVIA_WEB_DIST",
        data_dir.join("dist").display().to_string(),
    );
    env.insert("PUBLIC_ORIGIN", PUB_ORIGIN.into());
    env.insert("NOEVIA_DIARY_ORIGIN", DIARY_ORIGIN.into());
    env.insert("NOEVIA_DIARY_LISTEN", diary_addr.to_string());
    env.insert("NOEVIA_START_ID", START_ID.into());
    env.insert("DIARY_BASE_URL", diary_base);
    env.insert("DIARY_AUTH_TOKEN", SYNTH_DIARY_BEARER.into());
    env.insert("DIARY_TENANT_KEY", SYNTH_DIARY_KEY.into());

    let cfg = Config::from_lookup(|k| env.get(k).cloned())
        .map_err(|msg| std::io::Error::new(std::io::ErrorKind::InvalidInput, msg))?;
    assert_eq!(cfg.diary_listen, Some(diary_addr));
    let app = App::new(cfg);

    tokio::spawn(serve(
        main_listener,
        Arc::clone(&app),
        Limits::default(),
        std::future::pending(),
    ));
    tokio::spawn(serve_router(
        diary_listener,
        diary_listener_router(Arc::clone(&app)),
        Limits::default(),
        std::future::pending(),
    ));

    Ok((
        Harness {
            _dir: dir,
            data_dir,
            app,
            addr: main_addr,
        },
        diary_addr,
    ))
}

#[tokio::test]
async fn dedicated_diary_listener_isolates_ports_and_shares_handover_store() -> TestResult {
    let (h, diary_addr) = start_dual_listener_harness().await?;
    let main_addr = h.addr;

    let sess = "dual-admin-sess";
    let csrf = "dual-admin-csrf";
    let now = noevia_server::identity::now_ms();
    insert_session(&h.data_dir, ADMIN_ID, sess, csrf, Some(now))?;
    let pub_cookie = format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}");

    // 1. Public-origin HTML shell on listener A includes exact single frame-src for diary_origin.
    let pub_html = raw_http(
        main_addr,
        "GET",
        "/",
        &[("host", PUB_HOST), ("accept", "text/html")],
        "",
    )
    .await?;
    assert_eq!(pub_html.status, 200);
    let pub_csps = pub_html.header_values("content-security-policy");
    assert_eq!(pub_csps.len(), 1, "expected single CSP on public HTML: {pub_csps:?}");
    let expected_csp = format!("{}; frame-src 'self' {DIARY_ORIGIN}", noevia_server::reply::CSP);
    let pub_csp = pub_csps.first().copied().unwrap_or("");
    assert_eq!(pub_csp, expected_csp);
    assert!(!pub_csp.contains('*'));

    // 2. Listener A refuses Host == diary_origin with strict 404 (physical port separation).
    for path in ["/diary", DIARY_HANDOVER_PATH, "/api/diary/context"] {
        let refused = raw_http(
            main_addr,
            "GET",
            path,
            &[("host", DIARY_HOST), ("sec-fetch-site", "same-origin")],
            "",
        )
        .await?;
        assert_strict_listener_404(&refused, &format!("main listener diary host {path}"));
    }

    // 3. Listener B refuses public_origin, handover mint, /t3/*, /api/auth/*, unknown host,
    //    missing/duplicate Host, and unknown paths with strict 404.
    let refuse_cases = vec![
        ("public host root", "GET", "/", vec![("host", PUB_HOST)], ""),
        (
            "public host api health",
            "GET",
            "/api/health",
            vec![("host", PUB_HOST)],
            "",
        ),
        (
            "public host handover mint",
            "POST",
            DIARY_HANDOVER_MINT_PATH,
            vec![
                ("host", PUB_HOST),
                ("origin", PUB_ORIGIN),
                ("sec-fetch-site", "same-origin"),
                ("cookie", &pub_cookie),
            ],
            r#"{"targetPath":"/diary"}"#,
        ),
        (
            "diary host handover mint",
            "POST",
            DIARY_HANDOVER_MINT_PATH,
            vec![
                ("host", DIARY_HOST),
                ("origin", DIARY_ORIGIN),
                ("sec-fetch-site", "same-origin"),
            ],
            r#"{"targetPath":"/diary"}"#,
        ),
        (
            "diary host handover mint subpath",
            "POST",
            "/api/diary/handover/extra",
            vec![
                ("host", DIARY_HOST),
                ("origin", DIARY_ORIGIN),
                ("sec-fetch-site", "same-origin"),
            ],
            "{}",
        ),
        (
            "diary host /t3/*",
            "GET",
            "/t3/health",
            vec![("host", DIARY_HOST), ("sec-fetch-site", "same-origin")],
            "",
        ),
        (
            "diary host /api/auth/*",
            "GET",
            "/api/auth/me",
            vec![("host", DIARY_HOST), ("sec-fetch-site", "same-origin")],
            "",
        ),
        (
            "diary host unknown path",
            "GET",
            "/does-not-exist",
            vec![("host", DIARY_HOST), ("sec-fetch-site", "same-origin")],
            "",
        ),
        (
            "unknown host",
            "GET",
            "/api/diary/context",
            vec![("host", "evil.example.org"), ("sec-fetch-site", "same-origin")],
            "",
        ),
        (
            "missing host",
            "GET",
            "/api/diary/context",
            vec![("sec-fetch-site", "same-origin")],
            "",
        ),
        (
            "duplicate host",
            "GET",
            "/api/diary/context",
            vec![
                ("host", DIARY_HOST),
                ("host", DIARY_HOST),
                ("sec-fetch-site", "same-origin"),
            ],
            "",
        ),
    ];
    for (label, method, path, headers, body) in refuse_cases {
        let r = raw_http(diary_addr, method, path, &headers, body).await?;
        assert_strict_listener_404(&r, label);
    }

    // 4. Mint ticket on listener A (`public_origin`), exchange on listener B (`diary_origin`).
    let mint = raw_http(
        main_addr,
        "POST",
        DIARY_HANDOVER_MINT_PATH,
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", csrf),
            ("content-type", "application/json"),
            ("cookie", &pub_cookie),
        ],
        r#"{"targetPath":"/diary"}"#,
    )
    .await?;
    assert_eq!(mint.status, 200, "mint body={}", mint.body);
    let mint_json: serde_json::Value = serde_json::from_str(&mint.body)?;
    let ticket = mint_json
        .get("handoverUrl")
        .and_then(serde_json::Value::as_str)
        .and_then(|u| u.strip_prefix(&format!("{DIARY_ORIGIN}{DIARY_HANDOVER_PATH}#")))
        .ok_or("missing handoverUrl fragment ticket")?
        .to_owned();

    let exch = raw_http(
        diary_addr,
        "POST",
        DIARY_HANDOVER_PATH,
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            (DIARY_HANDOVER_HEADER, DIARY_HANDOVER_HEADER_VALUE),
        ],
        &serde_json::json!({ "ticket": ticket }).to_string(),
    )
    .await?;
    assert_eq!(exch.status, 200, "exchange body={}", exch.body);
    let (vault_tok, _) =
        cookie_value_from_set_cookies(&exch, DIARY_VAULT_COOKIE).ok_or("missing vault cookie")?;
    let (diary_csrf, _) =
        cookie_value_from_set_cookies(&exch, DIARY_CSRF_COOKIE).ok_or("missing csrf cookie")?;

    // 5. Diary mount & Diary API work on listener B using the shared handover store.
    let page = raw_http(
        diary_addr,
        "GET",
        "/diary",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-site"),
            ("sec-fetch-dest", "iframe"),
        ],
        "",
    )
    .await?;
    assert_eq!(page.status, 200);
    assert!(
        page.first_header("content-security-policy")
            .is_some_and(|c| c.contains(&format!("frame-ancestors {PUB_ORIGIN}")))
    );

    let ctx = raw_http(
        diary_addr,
        "GET",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &format!("{DIARY_VAULT_COOKIE}={vault_tok}")),
        ],
        "",
    )
    .await?;
    assert_eq!(ctx.status, 200, "ctx body={}", ctx.body);
    assert_isolated_diary_api_headers(&ctx, "listener B GET /api/diary/context")?;

    // 5b. Exact 3 lockstep root boot scripts load on listener B while .map and other root JS 404.
    for target in ["/v2-boot.js", "/layout-mode.js", "/viewport.js?v=3"] {
        let js = raw_http(
            diary_addr,
            "GET",
            target,
            &[("host", DIARY_HOST), ("sec-fetch-site", "same-origin")],
            "",
        )
        .await?;
        assert_eq!(js.status, 200, "{target} status={} body={}", js.status, js.body);
        assert_eq!(
            js.first_header("x-frame-options"),
            Some("DENY"),
            "{target}: missing X-Frame-Options: DENY"
        );
    }
    for denied in ["/v2-boot.js.map", "/unknown.js", "/v2-boot.js/extra"] {
        let r = raw_http(
            diary_addr,
            "GET",
            denied,
            &[("host", DIARY_HOST), ("sec-fetch-site", "same-origin")],
            "",
        )
        .await?;
        assert_strict_listener_404(&r, &format!("listener B denied root asset {denied}"));
    }

    // 6. POST /api/diary/lock on listener B revokes the vault session immediately.
    let lock = raw_http(
        diary_addr,
        "POST",
        DIARY_LOCK_PATH,
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", &diary_csrf),
            (
                "cookie",
                &format!("{DIARY_VAULT_COOKIE}={vault_tok}; {DIARY_CSRF_COOKIE}={diary_csrf}"),
            ),
        ],
        "",
    )
    .await?;
    assert_eq!(lock.status, 200, "lock body={}", lock.body);

    let after_lock = raw_http(
        diary_addr,
        "GET",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &format!("{DIARY_VAULT_COOKIE}={vault_tok}")),
        ],
        "",
    )
    .await?;
    assert_eq!(after_lock.status, 401);

    // 7. Mint + exchange a second vault session, then log out on listener A -> instant 401 on listener B.
    let (_, vault_tok_2, _) =
        mint_and_exchange_split(main_addr, diary_addr, &pub_cookie, csrf).await?;
    let before_logout = raw_http(
        diary_addr,
        "GET",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &format!("{DIARY_VAULT_COOKIE}={vault_tok_2}")),
        ],
        "",
    )
    .await?;
    assert_eq!(before_logout.status, 200);

    let logout = raw_http(
        main_addr,
        "POST",
        "/api/auth/logout",
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", csrf),
            ("cookie", &pub_cookie),
        ],
        "",
    )
    .await?;
    assert_eq!(logout.status, 200, "logout body={}", logout.body);

    let after_logout = raw_http(
        diary_addr,
        "GET",
        "/api/diary/context",
        &[
            ("host", DIARY_HOST),
            ("sec-fetch-site", "same-origin"),
            ("cookie", &format!("{DIARY_VAULT_COOKIE}={vault_tok_2}")),
        ],
        "",
    )
    .await?;
    assert_eq!(after_logout.status, 401);
    Ok(())
}

async fn mint_and_exchange_split(
    main_addr: SocketAddr,
    diary_addr: SocketAddr,
    pub_cookie: &str,
    pub_csrf: &str,
) -> TestResult<(String, String, String)> {
    let mint = raw_http(
        main_addr,
        "POST",
        DIARY_HANDOVER_MINT_PATH,
        &[
            ("host", PUB_HOST),
            ("origin", PUB_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("x-csrf-token", pub_csrf),
            ("content-type", "application/json"),
            ("cookie", pub_cookie),
        ],
        r#"{"targetPath":"/diary"}"#,
    )
    .await?;
    if mint.status != 200 {
        return Err(format!("mint failed: {} {}", mint.status, mint.body).into());
    }
    let mint_json: serde_json::Value = serde_json::from_str(&mint.body)?;
    let ticket = mint_json
        .get("handoverUrl")
        .and_then(serde_json::Value::as_str)
        .and_then(|u| u.strip_prefix(&format!("{DIARY_ORIGIN}{DIARY_HANDOVER_PATH}#")))
        .ok_or("missing handoverUrl fragment ticket")?
        .to_owned();
    let exch = raw_http(
        diary_addr,
        "POST",
        DIARY_HANDOVER_PATH,
        &[
            ("host", DIARY_HOST),
            ("origin", DIARY_ORIGIN),
            ("sec-fetch-site", "same-origin"),
            ("content-type", "application/json"),
            (DIARY_HANDOVER_HEADER, DIARY_HANDOVER_HEADER_VALUE),
        ],
        &serde_json::json!({ "ticket": ticket }).to_string(),
    )
    .await?;
    if exch.status != 200 {
        return Err(format!("exchange failed: {} {}", exch.status, exch.body).into());
    }
    let (vault_tok, _) =
        cookie_value_from_set_cookies(&exch, DIARY_VAULT_COOKIE).ok_or("missing vault cookie")?;
    let (diary_csrf, _) =
        cookie_value_from_set_cookies(&exch, DIARY_CSRF_COOKIE).ok_or("missing csrf cookie")?;
    Ok((ticket, vault_tok, diary_csrf))
}

#[tokio::test]
async fn public_html_frame_src_follows_diary_origin_flag() -> TestResult {
    // OFF: public_origin HTML CSP matches reply::CSP byte-for-byte (no frame-src).
    let off = start_harness(None).await?;
    let off_html = raw_http(
        off.addr,
        "GET",
        "/",
        &[("host", PUB_HOST), ("accept", "text/html")],
        "",
    )
    .await?;
    assert_eq!(off_html.status, 200);
    let off_csps = off_html.header_values("content-security-policy");
    assert_eq!(off_csps.len(), 1);
    let off_csp = off_csps.first().copied().unwrap_or("");
    assert_eq!(off_csp, noevia_server::reply::CSP);
    assert!(!off_csp.contains("frame-src"));

    // ON (single-listener mode): public_origin HTML CSP appends exact frame-src.
    let on = start_harness(Some(DIARY_ORIGIN)).await?;
    let on_html = raw_http(
        on.addr,
        "GET",
        "/",
        &[("host", PUB_HOST), ("accept", "text/html")],
        "",
    )
    .await?;
    assert_eq!(on_html.status, 200);
    let on_csps = on_html.header_values("content-security-policy");
    assert_eq!(on_csps.len(), 1);
    let on_csp = on_csps.first().copied().unwrap_or("");
    assert_eq!(
        on_csp,
        format!("{}; frame-src 'self' {DIARY_ORIGIN}", noevia_server::reply::CSP)
    );
    assert!(!on_csp.contains('*'));
    Ok(())
}
