//! Diary S6 (`DIARY_RUST_STANDALONE=1`): 100% standalone native Rust `noevia-diary` server and
//! built-in `--healthcheck` probe, with zero Python/uvicorn child process and zero control port.
//!
//! Switch convention (strict):
//! - unset / `""` / `"0"` => OFF (default: byte-identical to pre-S6 behaviour).
//! - `"1"` => ON.
//! - any other value (including non-UTF-8 `OsStr`) => refuse startup with exit code 2 without
//!   echoing the invalid value.

use crate::config;
use crate::front::{self, Front};
use crate::server::{self, App};
use crate::write::{self, Journal};
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, Method, Response};
use diary_answer::search::Shared;
use diary_retrieval::index::{Options, Retriever};
use diary_retrieval::Publication;
use rusqlite::{Connection, TransactionBehavior};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Strict switch enabling standalone Rust mode (`noevia-diary --standalone`).
pub const SWITCH: &str = "DIARY_RUST_STANDALONE";

/// Static error message for any invalid `DIARY_RUST_STANDALONE` value (never echoes input).
pub const INVALID_SWITCH_MSG: &str =
    "invalid DIARY_RUST_STANDALONE value (expected unset, empty, 0, or 1)";

const DEFAULT_HOST: &str = "0.0.0.0";
const DEFAULT_PORT: u16 = 8010;
const HEALTHCHECK_TIMEOUT: Duration = Duration::from_secs(3);
const BODY_DEADLINE: Duration = Duration::from_secs(30);
const TOO_LARGE: &[u8] = br#"{"detail":"request body too large"}"#;
const BODY_TIMEOUT: &[u8] = br#"{"detail":"The request body did not arrive in time."}"#;

const JOURNAL_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS dirty_documents (document TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS journal (
    id          TEXT PRIMARY KEY,
    created_at  TEXT NOT NULL,
    kind        TEXT NOT NULL,
    payload     TEXT NOT NULL,
    applied     INTEGER NOT NULL DEFAULT 0,
    applied_at  TEXT,
    attempts    INTEGER NOT NULL DEFAULT 0,
    last_error  TEXT
);
CREATE INDEX IF NOT EXISTS idx_journal_unapplied ON journal(applied, created_at);
";

/// Strict parser for `DIARY_RUST_STANDALONE`.
pub fn parse_switch(raw: Option<&str>) -> Result<bool, &'static str> {
    match raw {
        None | Some("") | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(INVALID_SWITCH_MSG),
    }
}

/// Strict `OsStr` parser for `DIARY_RUST_STANDALONE`. Non-UTF-8 values are rejected without
/// echoing them.
pub fn parse_switch_os(raw: Option<&OsStr>) -> Result<bool, &'static str> {
    match raw {
        None => Ok(false),
        Some(v) => match v.to_str() {
            Some(s) => parse_switch(Some(s)),
            None => Err(INVALID_SWITCH_MSG),
        },
    }
}

/// Read and strictly validate `DIARY_RUST_STANDALONE` from the process environment.
pub fn from_env() -> Result<bool, &'static str> {
    parse_switch_os(std::env::var_os(SWITCH).as_deref())
}

/// Command-line arguments for `noevia-diary --standalone`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub host: String,
    pub port: Option<u16>,
}

/// Parse `--standalone [--host H] [--port P]`.
pub fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut out = Args {
        host: DEFAULT_HOST.into(),
        port: None,
    };
    let mut it = args.iter();
    if it.next().map(String::as_str) != Some("--standalone") {
        return Err("expected --standalone".into());
    }
    while let Some(a) = it.next() {
        match a.as_str() {
            "--host" => {
                out.host = it.next().ok_or("--host needs a value")?.clone();
            }
            "--port" => {
                let raw = it.next().ok_or("--port needs a port number")?;
                let p = raw
                    .parse::<u16>()
                    .map_err(|_| "--port needs a valid port number".to_string())?;
                out.port = Some(p);
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ built-in --healthcheck

/// Run `noevia-diary --healthcheck`: connect to `http://127.0.0.1:${DIARY_PORT:-8010}/api/health`
/// with a 3s timeout, attaching `Authorization: Bearer <DIARY_AUTH_TOKEN>` when set (never
/// printing or echoing the token). Returns exit code 0 on HTTP 200, 1 otherwise.
pub async fn healthcheck() -> u8 {
    let port: u16 = match std::env::var("DIARY_PORT") {
        Ok(raw) if !raw.trim().is_empty() => match raw.trim().parse::<u16>() {
            Ok(p) if p > 0 => p,
            _ => {
                eprintln!("noevia-diary: invalid DIARY_PORT for healthcheck");
                return 1;
            }
        },
        _ => DEFAULT_PORT,
    };
    let token = std::env::var("DIARY_AUTH_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let url = format!("http://127.0.0.1:{port}/api/health");
    match healthcheck_url(&url, token.as_deref(), HEALTHCHECK_TIMEOUT).await {
        Ok(()) => 0,
        Err(reason) => {
            eprintln!("noevia-diary: healthcheck failed ({reason})");
            1
        }
    }
}

/// Probe `url` with an optional bearer token (never echoed in errors). Returns `Ok(())` only on
/// HTTP 200.
pub async fn healthcheck_url(
    url: &str,
    token: Option<&str>,
    timeout: Duration,
) -> Result<(), &'static str> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "client")?;
    let mut req = client.get(url);
    if let Some(tok) = token.filter(|t| !t.is_empty()) {
        req = req.header("Authorization", format!("Bearer {tok}"));
    }
    let resp = req.send().await.map_err(|_| "connect")?;
    if resp.status().as_u16() == 200 {
        Ok(())
    } else {
        Err("status")
    }
}

// ------------------------------------------------------------------ standalone bootstrap

fn utf8_env() -> Result<BTreeMap<String, String>, String> {
    std::env::vars_os()
        .map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect::<Option<_>>()
        .ok_or_else(|| "environment not UTF-8".to_string())
}

fn resolve_port(
    cli_port: Option<u16>,
    env: &BTreeMap<String, String>,
    loaded: &diary_operator::config::Config,
) -> Result<u16, String> {
    if let Some(p) = cli_port {
        return Ok(p);
    }
    if let Some(raw) = env.get("DIARY_PORT").filter(|s| !s.trim().is_empty()) {
        return raw
            .trim()
            .parse::<u16>()
            .map_err(|_| "invalid DIARY_PORT".to_string());
    }
    if let Some(v) = diary_operator::config::get(&loaded.data, "ui.port") {
        if let Ok(json_v) = diary_operator::server_config::to_json(&v) {
            if let Some(n) = json_v.as_u64() {
                if let Ok(p) = u16::try_from(n) {
                    return Ok(p);
                }
            }
        }
    }
    Ok(DEFAULT_PORT)
}

/// Build a standalone `Front` and resolved listen port from `config_dir` and `env`.
/// No child process is spawned and no control listener is opened.
pub fn build_front(
    config_dir: &Path,
    env: &BTreeMap<String, String>,
    cli_port: Option<u16>,
    tenant_delete: bool,
) -> Result<(Arc<Front>, u16), String> {
    let mut effective_env = env.clone();
    if !effective_env.contains_key("DIARY_CONFIG") {
        if let Some(alt) = effective_env
            .get("DIARY_CONFIG_PATH")
            .filter(|s| !s.trim().is_empty())
            .cloned()
        {
            effective_env.insert("DIARY_CONFIG".into(), alt);
        }
    }
    if !effective_env.contains_key("DB_PATH") {
        if let Some(root) = effective_env
            .get("DIARY_DATA_ROOT")
            .filter(|s| !s.trim().is_empty())
            .cloned()
        {
            let db_path = PathBuf::from(root).join("index.db");
            effective_env.insert("DB_PATH".into(), db_path.to_string_lossy().into_owned());
        }
    }
    // Standalone mode: all native Rust subsystems are active unconditionally.
    effective_env.insert("DIARY_CORPUS_WRITE_IMPL".into(), "rust".into());
    effective_env.insert("WORKSPACE_EXPORT_IMPL".into(), "rust".into());
    effective_env.insert(
        "DIARY_RUST_ROUTES".into(),
        diary_operator::server_config::ROUTES.join(","),
    );
    effective_env.insert("DIARY_RUST_WRITES".into(), "*".into());
    effective_env.insert("DIARY_RUST_EMBEDDING".into(), "on".into());

    let loaded = diary_operator::config::load(None, config_dir, &effective_env)?;
    let port = resolve_port(cli_port, &effective_env, &loaded)?;

    let start = diary_operator::server_config::Start {
        port,
        control_token: "",
        forward_secret: "",
    };
    let mut cfg_val =
        diary_operator::server_config::main_mode(&loaded.data, &effective_env, &start)?;
    if let Value::Object(ref mut map) = cfg_val {
        map.entry("external_sources".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
    }
    let cfg = config::parse(&cfg_val.to_string())?;
    let exchange_setup = crate::exchange::setup(&loaded.data, config_dir)?;
    let legacy_exchange_setup = crate::exchange::setup(&loaded.data, config_dir)?;

    let front = Arc::new(
        Front::new(String::new(), String::new(), 0)
            .with_standalone(true)
            .with_recovery_here(true)
            .with_tenant_delete(tenant_delete)
            .with_index_support(true)
            .with_workspace_ops(true)
            .with_legacy_storage(true),
    );
    front.set_exchange_setup(exchange_setup);
    front.set_legacy_exchange_setup(legacy_exchange_setup);
    front
        .install(cfg)
        .map_err(|e| format!("standalone install failed: {e}"))?;
    Ok((front, port))
}

/// Non-blocking startup model check (equivalent to Python's `_model_startup_check`).
/// Logs warnings for any configured chat/aux model not served; never blocks or fails startup.
fn spawn_model_startup_check(app: Arc<App>) {
    let Some(models) = app.models.as_ref() else {
        return;
    };
    if models.main.cfg.base_url.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let Some(models) = app.models.as_ref() else {
            return;
        };
        let h = crate::health::health(&app.http, models, !app.auth_token.is_empty()).await;
        for key in h.model_warnings {
            eprintln!(
                "noevia-diary: WARNING model setting {key} names an id the model engine does not serve"
            );
        }
    });
}

/// Run `noevia-diary --standalone`: direct Rust bootstrap, zero child process, zero control port,
/// graceful SIGTERM/SIGINT shutdown.
pub async fn run(args: Args) -> u8 {
    let tenant_delete = match crate::tenant_delete::from_env() {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("noevia-diary: {msg}");
            return 2;
        }
    };
    let env = match utf8_env() {
        Ok(e) => e,
        Err(msg) => {
            eprintln!("noevia-diary: {msg}");
            return 2;
        }
    };
    let config_dir = front::config_dir();
    let (front, port) = match build_front(&config_dir, &env, args.port, tenant_delete) {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("noevia-diary: standalone startup failed: {msg}");
            return 2;
        }
    };
    if let Some(app) = front.app().cloned() {
        spawn_model_startup_check(app);
    }
    let listener = match tokio::net::TcpListener::bind((args.host.as_str(), port)).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("noevia-diary: cannot listen on {}:{port}: {e}", args.host);
            return 3;
        }
    };
    let actual_port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
    eprintln!(
        "noevia-diary: standalone listening on {}:{actual_port}",
        args.host
    );
    let router = axum::Router::new().fallback(move |req: axum::http::Request<Body>| {
        let front = front.clone();
        async move { front::public(front, req).await }
    });
    match axum::serve(listener, router)
        .with_graceful_shutdown(front::stop_signal())
        .await
    {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("noevia-diary: standalone server error: {e}");
            1
        }
    }
}

// ------------------------------------------------------------------ standalone tenant readiness

struct ReservedPub<'a>(&'a Journal<'a>);

impl Publication for ReservedPub<'_> {
    fn run(
        &self,
        write: &mut dyn FnMut() -> diary_retrieval::Result<()>,
    ) -> diary_retrieval::Result<()> {
        let mut outcome: Option<diary_retrieval::Result<()>> = None;
        self.0
            .publish_effect(|| {
                outcome = Some(write());
                Ok(())
            })
            .map_err(|e| diary_retrieval::Error::Sqlite(e.message().to_string()))?;
        outcome.unwrap_or(Ok(()))
    }
}

fn ensure_index_schema(
    root: &Path,
    held: &write::WriteGuard<'_>,
    app: &App,
) -> Result<(), &'static str> {
    let index_path = root.join("managed-index.db");
    let primary_path = root.join("managed-diary.db");
    if !primary_path.is_file() {
        return Ok(());
    }
    // Check whether journal + dirty_documents already exist without writing.
    let need_journal_schema = if index_path.is_file() {
        let conn = Connection::open_with_flags(
            &index_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|_| "open_index_ro")?;
        let has_journal: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='journal')",
                [],
                |r| r.get(0),
            )
            .unwrap_or(false);
        let has_dirty: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='dirty_documents')",
                [],
                |r| r.get(0),
            )
            .unwrap_or(false);
        !(has_journal && has_dirty)
    } else {
        true
    };
    if need_journal_schema {
        // Reserve the primary authority first (lock order: primary -> index).
        let mut primary =
            Connection::open_with_flags(&primary_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
                .map_err(|_| "open_primary")?;
        primary
            .busy_timeout(Duration::from_secs(30))
            .map_err(|_| "primary_timeout")?;
        let tx = primary
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| "primary_tx")?;
        let pending: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM meta WHERE key='backup_effect_pending')",
                [],
                |r| r.get(0),
            )
            .unwrap_or(true);
        if pending {
            return Err("backup_pending");
        }
        let idx = Connection::open(&index_path).map_err(|_| "create_index")?;
        idx.busy_timeout(Duration::from_secs(30))
            .map_err(|_| "index_timeout")?;
        idx.execute_batch("PRAGMA synchronous=FULL;")
            .map_err(|_| "index_pragma")?;
        idx.execute_batch(JOURNAL_SCHEMA)
            .map_err(|_| "journal_schema")?;
        drop(idx);
        let _ = tx.rollback();
    }
    // Ensure retrieval schema (chunks, chunk_embeddings, vec_chunks, meta, embedding_state).
    if let Some(embedder) = app.save_embedder.get().cloned() {
        let journal = Journal::open(&index_path, held).map_err(|_| "journal_open")?;
        let _ = Retriever::open(
            &index_path,
            Shared(embedder),
            ReservedPub(&journal),
            Options::default(),
        );
    }
    Ok(())
}

/// In standalone mode, ensure a valid, authenticated tenant has:
/// 1. Fresh empty managed activation (when brand-new, local/no-remote, not blocked, no legacy
///    corpus, and not on `POST /api/storage-import` or `DELETE /api/internal/tenant`).
/// 2. `managed-index.db` initialized with journal + retrieval schemas whenever `managed-diary.active`
///    is present (covers fresh accounts and post-`storage-import` cutovers).
pub(crate) async fn ensure_tenant_ready(
    app: &Arc<App>,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    asserted: bool,
) {
    // Skip service-wide, delete, local-exchange, and storage-import routes.
    if matches!(
        path,
        "/api/internal/embedding"
            | "/api/internal/tenant"
            | "/api/local-exchange"
            | "/api/storage-import"
    ) {
        return;
    }
    if *method == Method::GET && path == "/api/health" {
        let has_storage = !server::header(headers, "x-cowork-storage").is_empty();
        if !has_storage {
            return;
        }
    }
    if !matches!(server::check_auth(app, headers), Ok(true)) {
        return;
    }
    if !app.tenant_key.is_empty() && !asserted {
        return;
    }
    let header_uid = server::header(headers, "x-cowork-user-id");
    if header_uid.is_empty() || !server::is_uuid(&header_uid) {
        return;
    }
    let uid = header_uid.to_ascii_lowercase();
    if app.writers.is_fenced(&uid) || app.writers.is_deleted_natively(&uid) {
        return;
    }
    let root = app.data_root.join("users").join(&uid);
    // Fast path: already active and index DB already exists.
    if root.join("managed-diary.active").is_file() && root.join("managed-index.db").is_file() {
        return;
    }
    let storage_header = server::header(headers, "x-cowork-storage");
    if storage_header.len() > server::MAX_STORAGE_HEADER_LEN {
        return;
    }
    let blocked = server::header(headers, "x-cowork-storage-blocked") == "1";
    let legacy_owner_hdr = server::header(headers, "x-cowork-legacy-owner") == "1";
    let app2 = app.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let _ = app2
            .writers
            .with_lock_as(&uid, None, app2.write_wait, |held| {
                if crate::backup::pending(&root) {
                    return;
                }
                if !root.join("managed-diary.active").is_file() {
                    if blocked {
                        return;
                    }
                    let descriptor = server::strict_descriptor(&storage_header).ok().flatten();
                    if crate::legacy_storage::is_fresh_tenant(
                        &app2,
                        &uid,
                        descriptor.as_ref(),
                        legacy_owner_hdr,
                    ) {
                        let _ = crate::legacy_storage::activate_empty_managed_tenant(&app2, &uid);
                    }
                }
                if root.join("managed-diary.active").is_file() {
                    let _ = ensure_index_schema(&root, held, &app2);
                }
            });
    })
    .await;
}

// ------------------------------------------------------------------ standalone chat completions

fn chat_error(status: u16, message: &str, err_type: &str) -> Response<Body> {
    server::json_response(
        status,
        &json!({ "error": { "message": message, "type": err_type } }),
    )
}

/// Complete standalone handler for `POST /v1/chat/completions` on managed tenants (or invalid /
/// unauthenticated requests when `legacy_storage` did not take the request). Never declines.
pub(crate) async fn handle_chat_completions(
    app: &Arc<App>,
    headers: &HeaderMap,
    asserted: bool,
    buffered: &mut Option<Bytes>,
    stream: &mut Option<Body>,
) -> Response<Body> {
    match server::check_auth(app, headers) {
        Ok(true) => {}
        Ok(false) => return chat_error(401, "unauthorized", "auth_error"),
        Err(()) => return server::internal_error(),
    }
    let bytes = match (buffered.take(), stream.take()) {
        (Some(b), _) => b,
        (None, Some(s)) => {
            match tokio::time::timeout(BODY_DEADLINE, axum::body::to_bytes(s, server::MAX_BODY))
                .await
            {
                Ok(Ok(b)) => b,
                Ok(Err(_)) => {
                    return Response::builder()
                        .status(413)
                        .header("content-type", "application/json")
                        .body(Body::from(TOO_LARGE))
                        .unwrap_or_default();
                }
                Err(_) => {
                    return Response::builder()
                        .status(408)
                        .header("content-type", "application/json")
                        .body(Body::from(BODY_TIMEOUT))
                        .unwrap_or_default();
                }
            }
        }
        (None, None) => Bytes::new(),
    };
    let parsed_json: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => return chat_error(400, "invalid JSON body", "invalid_request_error"),
    };
    let Some(body_obj) = parsed_json.as_object() else {
        return chat_error(400, "invalid request body", "invalid_request_error");
    };
    let has_user_msg = body_obj
        .get("messages")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .rev()
                .find(|m| m.get("role").and_then(Value::as_str) == Some("user"))
        })
        .and_then(|m| m.get("content"))
        .and_then(Value::as_str)
        .is_some_and(|s| !crate::py::strip(s).is_empty());
    if !has_user_msg {
        return chat_error(400, "no user message", "invalid_request_error");
    }
    let header_uid = server::header(headers, "x-cowork-user-id");
    let raw_uid = if header_uid.is_empty() {
        app.legacy_user_id.clone()
    } else {
        header_uid
    };
    if !server::is_uuid(&raw_uid) {
        return server::detail(400, "missing or invalid X-Cowork-User-ID");
    }
    if !app.tenant_key.is_empty() && !asserted {
        return server::detail(401, "tenant assertion required");
    }
    let storage = server::header(headers, "x-cowork-storage");
    if storage.len() > server::MAX_STORAGE_HEADER_LEN {
        return server::detail(413, "X-Cowork-Storage header too large");
    }
    if let Ok(Some(d)) = server::strict_descriptor(&storage) {
        if !server::descriptor_ok(app, &raw_uid, &d) {
            return server::detail(400, "invalid storage descriptor");
        }
    }
    let uid = raw_uid.to_ascii_lowercase();
    let root = app.data_root.join("users").join(&uid);
    if crate::backup::pending(&root) {
        return crate::backup::uncertain();
    }
    let Some(setup) = app.exchange.get().cloned() else {
        return chat_error(503, "exchange engine not initialized", "api_error");
    };
    let Some(parsed) = crate::exchange::parse(&bytes, false) else {
        return chat_error(400, "invalid request body", "invalid_request_error");
    };
    if let Some(resp) = parsed.before_tenant_state() {
        return resp;
    }
    let (app2, uid2) = (app.clone(), uid.clone());
    let _ =
        tokio::task::spawn_blocking(move || crate::recovery::recover_for_reads(&app2, &uid2)).await;
    match crate::exchange::serve(app.clone(), setup, app.sessions.clone(), uid, parsed).await {
        Some(resp) => resp,
        None => chat_error(503, "diary exchange unavailable", "api_error"),
    }
}

// ------------------------------------------------------------------ 404 / 405 & disabled delete

/// Handle `DELETE /api/internal/tenant` in standalone mode when `DIARY_RUST_TENANT_DELETE` is OFF.
/// Authenticates and validates headers first, then returns 503 without touching disk or forwarding.
pub(crate) fn disabled_tenant_delete(
    app: &App,
    headers: &HeaderMap,
    asserted: bool,
) -> Response<Body> {
    match server::check_auth(app, headers) {
        Ok(true) => {}
        Ok(false) => return server::error(401, "unauthorized"),
        Err(()) => return server::internal_error(),
    }
    let raw_uid = server::header(headers, "x-cowork-user-id");
    if !server::is_uuid(&raw_uid) {
        return server::error(400, "invalid user");
    }
    if !app.tenant_key.is_empty() && !asserted {
        return server::error(401, "tenant assertion required");
    }
    server::detail(503, "tenant deletion disabled")
}

/// All 24 Diary HTTP route paths and their allowed methods (exact parity with `app.py`).
const KNOWN_ROUTES: &[(&str, &str)] = &[
    ("/api/health", "GET"),
    ("/api/months", "GET"),
    ("/api/day", "GET"),
    ("/api/files", "GET"),
    ("/api/file", "POST, PUT"),
    ("/api/directory", "POST"),
    ("/api/entries/append", "POST"),
    ("/api/entries/edit", "POST"),
    ("/api/external-sources", "GET"),
    ("/api/external-sources/import", "POST"),
    ("/api/storage-status", "GET"),
    ("/api/storage-backup", "POST"),
    ("/api/storage-import", "POST"),
    ("/api/workspace-export", "GET"),
    ("/api/workspace-trash", "GET, POST"),
    ("/api/workspace-ops", "POST"),
    ("/api/workspace-import", "POST"),
    ("/api/internal/embedding", "GET, POST"),
    ("/api/internal/tenant", "DELETE"),
    ("/v1/chat/completions", "POST"),
    ("/api/local-exchange", "POST"),
];

/// Standalone fallback when no handler claimed the request: returns Starlette/FastAPI-exact `405`
/// with `Allow` header if `path` is a known route for a different method, or `404` otherwise.
/// Never returns `421` or forwards to a child process.
pub fn route_not_matched(method: &Method, path: &str) -> Response<Body> {
    for &(known_path, allowed) in KNOWN_ROUTES {
        if path == known_path {
            let method_allowed = allowed
                .split(',')
                .any(|m| m.trim().eq_ignore_ascii_case(method.as_str()));
            if !method_allowed {
                let mut resp = server::detail(405, "Method Not Allowed");
                if let Ok(v) = HeaderValue::from_str(allowed) {
                    resp.headers_mut().insert("allow", v);
                }
                return resp;
            }
            // Known route+method that did not match earlier: return 500 rather than 421.
            return server::internal_error();
        }
    }
    server::detail(404, "Not Found")
}

/// Standalone response for non-managed tenant hitting managed-only workspace routes.
pub(crate) fn non_managed_workspace_409(
    route: crate::workspace_ops::WorkspaceRoute,
) -> Response<Body> {
    let msg = match route {
        crate::workspace_ops::WorkspaceRoute::TrashList
        | crate::workspace_ops::WorkspaceRoute::TrashChange => {
            "Trash requires app-managed Diary storage."
        }
        crate::workspace_ops::WorkspaceRoute::Ops => {
            "File operations require app-managed Diary storage."
        }
        crate::workspace_ops::WorkspaceRoute::Import => {
            "ZIP import requires app-managed Diary storage. Use isolated operator restore for legacy storage."
        }
    };
    let mut resp = server::detail(409, msg);
    resp.headers_mut()
        .insert("cache-control", HeaderValue::from_static("no-store"));
    resp
}

/// FastAPI-like 422 response for malformed JSON bodies in standalone mode.
pub(crate) fn invalid_body_422() -> Response<Body> {
    server::detail(422, "invalid request body")
}

/// Strip remote descriptors containing non-string fields in standalone backup route.
pub(crate) fn sanitize_backup_descriptor(
    raw: Option<Map<String, Value>>,
) -> Option<Map<String, Value>> {
    raw.filter(|s| {
        !["baseUrl", "username", "secret", "corpusRoot"]
            .iter()
            .any(|key| s.get(*key).is_some_and(|v| !v.is_string()))
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn strict_switch_accepts_only_off_and_one() {
        assert_eq!(parse_switch(None), Ok(false));
        assert_eq!(parse_switch(Some("")), Ok(false));
        assert_eq!(parse_switch(Some("0")), Ok(false));
        assert_eq!(parse_switch(Some("1")), Ok(true));
        for bad in [
            "on",
            "ON",
            "true",
            "yes",
            "2",
            " 1",
            "1 ",
            "0 ",
            "secret-sentinel-value",
        ] {
            let err = parse_switch(Some(bad)).unwrap_err();
            assert_eq!(err, INVALID_SWITCH_MSG);
            assert!(!err.contains("secret-sentinel-value"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn strict_switch_rejects_non_utf8_without_echoing() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let bad = OsString::from_vec(vec![b'1', 0xff, 0xfe]);
        assert_eq!(parse_switch_os(Some(&bad)), Err(INVALID_SWITCH_MSG));
    }

    #[test]
    fn parse_args_defaults_and_overrides() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let a = parse_args(&s(&["--standalone"])).unwrap();
        assert_eq!(a.host, "0.0.0.0");
        assert_eq!(a.port, None);
        let a = parse_args(&s(&[
            "--standalone",
            "--host",
            "127.0.0.1",
            "--port",
            "9090",
        ]))
        .unwrap();
        assert_eq!(a.host, "127.0.0.1");
        assert_eq!(a.port, Some(9090));
        assert!(parse_args(&s(&["--standalone", "--port", "bad"])).is_err());
        assert!(parse_args(&s(&["--standalone", "--unknown"])).is_err());
        assert!(parse_args(&s(&["--main"])).is_err());
    }

    #[test]
    fn unmatched_routes_return_404_and_405_never_421() {
        let r404 = route_not_matched(&Method::GET, "/api/does-not-exist");
        assert_eq!(r404.status().as_u16(), 404);
        let r405 = route_not_matched(&Method::POST, "/api/health");
        assert_eq!(r405.status().as_u16(), 405);
        assert_eq!(
            r405.headers().get("allow").and_then(|v| v.to_str().ok()),
            Some("GET")
        );
        let r405_file = route_not_matched(&Method::DELETE, "/api/file");
        assert_eq!(r405_file.status().as_u16(), 405);
        assert_eq!(
            r405_file
                .headers()
                .get("allow")
                .and_then(|v| v.to_str().ok()),
            Some("POST, PUT")
        );
    }
}
