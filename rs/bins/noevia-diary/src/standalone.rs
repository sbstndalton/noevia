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
/// How long `--healthcheck` waits for `/api/health` (sbstndalton/noevia#3579). It was 3s, the
/// same as one model listing, so a diary whose model engine was slow or loading answered just after
/// the probe gave up and was reported unhealthy on every attempt. It now outlasts the health
/// check's whole model budget, and stays under the 5s Docker `timeout` of the deploy examples.
pub const HEALTHCHECK_TIMEOUT: Duration = Duration::from_secs(4);
const _: () = assert!(
    HEALTHCHECK_TIMEOUT.as_millis() >= crate::health::MODEL_CHECK_BUDGET.as_millis() + 750
        && HEALTHCHECK_TIMEOUT.as_millis() < 5000
);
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

/// The port and bearer token `--healthcheck` probes with, resolved exactly as `--standalone`
/// resolves them (#3378 R4): `DIARY_PORT` / `DIARY_AUTH_TOKEN`, else the YAML `ui.port` /
/// `ui.auth_token` (`DIARY_CONFIG`, `DIARY_CONFIG_PATH` or `<config_dir>/config.yaml`), else
/// port 8010 and no token. Errors are static (never echo a value, a path or the token).
pub fn healthcheck_target(
    config_dir: &Path,
    env: &BTreeMap<String, String>,
) -> Result<(u16, Option<String>), &'static str> {
    let effective_env = config_env(env);
    if let Some(raw) = effective_env.get("DIARY_PORT") {
        if !raw.trim().is_empty() && raw.trim().parse::<u16>().is_err() {
            return Err("invalid DIARY_PORT for healthcheck");
        }
    }
    let loaded = diary_operator::config::load(None, config_dir, &effective_env)
        .map_err(|_| "cannot read the diary configuration for healthcheck")?;
    let port = resolve_port(None, &effective_env, &loaded)
        .map_err(|_| "invalid DIARY_PORT for healthcheck")?;
    if port == 0 {
        return Err("invalid port for healthcheck");
    }
    let token = diary_operator::config::get(&loaded.data, "ui.auth_token")
        .and_then(|v| diary_operator::server_config::to_json(&v).ok())
        .and_then(|v| v.as_str().map(|s| crate::py::strip(s).to_string()))
        .filter(|s| !s.is_empty());
    Ok((port, token))
}

/// Run `noevia-diary --healthcheck`: connect to `http://127.0.0.1:<port>/api/health` with a
/// [`HEALTHCHECK_TIMEOUT`] (port and token as `--standalone` resolves them: env, then YAML `ui.port` /
/// `ui.auth_token`), attaching `Authorization: Bearer <token>` when set (never printing or
/// echoing the token). Returns exit code 0 on HTTP 200, 1 otherwise.
pub async fn healthcheck() -> u8 {
    let env = match utf8_env() {
        Ok(e) => e,
        Err(_) => {
            eprintln!("noevia-diary: healthcheck environment not UTF-8");
            return 1;
        }
    };
    let (port, token) = match healthcheck_target(&front::config_dir(), &env) {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("noevia-diary: {msg}");
            return 1;
        }
    };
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
/// The environment the standalone configuration loader reads (`DIARY_CONFIG_PATH` as an alias of
/// `DIARY_CONFIG`), shared by `--standalone` and `--healthcheck`.
fn config_env(env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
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
    effective_env
}

/// `~user` (and `~` without HOME) in `DIARY_EXTERNAL_SOURCES`, resolved as Python's
/// `Path.expanduser` does through the password database (`/etc/passwd` here): each such entry's
/// first component is replaced by the home directory; entries that cannot be resolved stay as
/// they are (the configuration loader then leaves `external_sources` unresolved, answered 503).
pub fn expand_external_sources(
    raw: &str,
    home: Option<&str>,
    passwd: &str,
    uid: Option<u32>,
) -> String {
    let lookup = |pred: &dyn Fn(&[&str]) -> bool| -> Option<String> {
        passwd.lines().find_map(|line| {
            let f: Vec<&str> = line.split(':').collect();
            (f.len() >= 7 && pred(&f))
                .then(|| f.get(5).map(|s| (*s).to_string()))
                .flatten()
        })
    };
    raw.split(',')
        .map(|part| {
            let p = crate::py::strip(part);
            if !p.starts_with('~') {
                return part.to_string();
            }
            let (first, rest) = match p.find('/') {
                Some(i) => (p.get(..i).unwrap_or(p), p.get(i..).unwrap_or("")),
                None => (p, ""),
            };
            let name = first.get(1..).unwrap_or("");
            let home_dir = if name.is_empty() {
                if home.is_some() {
                    // `~` with HOME: the loader's own expansion.
                    return part.to_string();
                }
                uid.and_then(|u| {
                    lookup(&|f| f.get(2).and_then(|v| v.parse::<u32>().ok()) == Some(u))
                })
            } else {
                lookup(&|f| f.first() == Some(&name))
            };
            match home_dir {
                Some(h) => {
                    let h = h.trim_end_matches('/');
                    let joined = format!("{h}{rest}");
                    if joined.is_empty() {
                        "/".to_string()
                    } else {
                        joined
                    }
                }
                None => part.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn process_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").ok().map(|m| m.uid())
}

pub fn build_front(
    config_dir: &Path,
    env: &BTreeMap<String, String>,
    cli_port: Option<u16>,
    tenant_delete: bool,
) -> Result<(Arc<Front>, u16), String> {
    let mut effective_env = config_env(env);
    if let Some(raw) = effective_env.get("DIARY_EXTERNAL_SOURCES").cloned() {
        if raw.contains('~') {
            let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
            let home = effective_env.get("HOME").cloned();
            let expanded = expand_external_sources(&raw, home.as_deref(), &passwd, process_uid());
            effective_env.insert("DIARY_EXTERNAL_SOURCES".into(), expanded);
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
    // An unresolvable DIARY_EXTERNAL_SOURCES leaves `external_sources` absent (None): its routes
    // then answer 503 after their auth and tenant checks (#3378), never a silent empty list.
    let cfg_val = diary_operator::server_config::main_mode(&loaded.data, &effective_env, &start)?;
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
        // sbstndalton/noevia#3515: the standalone image runs `--standalone` whatever the release
        // kit's switch says, so the binary itself refuses to serve while the legacy owner it can
        // see is not app-managed (exit 2: the container never turns healthy and the release rolls
        // back, instead of that owner getting a 503 on every request).
        if let Some(refusal) = legacy_owner_startup_refusal(&app.data_root, &app.legacy_user_id) {
            eprintln!("{refusal}");
            return 2;
        }
        eprintln!("{LEGACY_OWNER_STARTUP_NOTE}");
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
    // Unknown paths (404) and wrong methods (405) never build tenant state in Python (#3378 R2).
    if !is_known_route(method, path) {
        return;
    }
    // Skip service-wide, delete, local-exchange, storage-import, and storage-backup routes
    // (Python's backup route never initializes an empty diary).
    if matches!(
        path,
        "/api/internal/embedding"
            | "/api/internal/tenant"
            | "/api/local-exchange"
            | "/api/storage-import"
            | "/api/storage-backup"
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
                    // `_storage_credential` refuses before any state is built (400).
                    if let Ok(Some(d)) = storage_descriptor(&storage_header) {
                        if !server::descriptor_ok(&app2, &uid, &d) {
                            return;
                        }
                    }
                    if crate::legacy_storage::is_fresh_tenant(
                        &app2,
                        &uid,
                        &storage_header,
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

/// The `X-Cowork-Storage` descriptor as standalone mode reads it: absent/empty -> `Ok(None)`; a
/// strictly decoded JSON object -> `Ok(Some)`; anything else (not unpadded base64url, not JSON,
/// or JSON that is not an object) -> `Err(())`, answered 400 "invalid storage descriptor" and
/// never used to activate or build tenant storage (#3378 R1/R2). Size is checked by the caller.
pub(crate) fn storage_descriptor(raw: &str) -> Result<Option<Map<String, Value>>, ()> {
    if raw.is_empty() {
        return Ok(None);
    }
    match server::strict_descriptor(raw)? {
        Some(d) => Ok(Some(d)),
        None if raw.len() > server::MAX_STORAGE_HEADER_LEN => Ok(None),
        None => Err(()),
    }
}

/// Python's fresh-account rule for a descriptor (`_build_tenant_state_locked`:
/// `not (storage and storage.get("kind") != "local")`): only no descriptor, an empty object, or
/// `kind == "local"` may auto-activate. Anything malformed never does.
pub(crate) fn descriptor_allows_fresh(raw: &str) -> bool {
    match storage_descriptor(raw) {
        Ok(None) => raw.len() <= server::MAX_STORAGE_HEADER_LEN,
        Ok(Some(d)) => d.is_empty() || d.get("kind").and_then(Value::as_str) == Some("local"),
        Err(()) => false,
    }
}

/// Final standalone answer for a request no native handler reproduces (#3378 R1).
pub(crate) fn unserved(u: server::Unserved) -> Response<Body> {
    match u {
        server::Unserved::Storage => server::detail(400, "invalid storage descriptor"),
        server::Unserved::Deleted => server::detail(410, "tenant deleted"),
        server::Unserved::ExternalSources => {
            server::detail(503, "External Diary sources could not be resolved.")
        }
        server::Unserved::Settings => server::detail(
            503,
            "This Diary's storage settings are not supported by this service.",
        ),
        server::Unserved::Unavailable => server::detail(503, UNAVAILABLE),
    }
}

/// The 503 standalone mode answers instead of a decline (there is no child to decline to).
pub(crate) const UNAVAILABLE: &str = "Diary storage is not available for this request.";

/// The legacy owner's deployment-level corpus (Python's `legacy_owner` state) is not reproduced
/// natively: answered 503 in standalone mode (see the S6 runbook: flip ON only once the legacy
/// owner is app-managed; the release kit's `diary-switch.sh` refuses the switch while one exists,
/// sbstndalton/noevia#3483). The first such answer of the process is logged ([`LEGACY_OWNER_REFUSED_LOG`]),
/// so the outage is visible in the Diary log, not only to the owner.
pub(crate) fn legacy_owner_unavailable() -> Response<Body> {
    if first_legacy_owner_refusal() {
        eprintln!("{LEGACY_OWNER_REFUSED_LOG}");
    }
    server::detail(
        503,
        "The legacy Diary owner's deployment storage is not served in standalone mode.",
    )
}

/// The log line of the first refused legacy-owner request (no account id, no path).
pub const LEGACY_OWNER_REFUSED_LOG: &str = "noevia-diary: WARNING standalone mode answered a legacy Diary owner (WebDAV storage) with 503: that owner's Diary is unavailable until DIARY_RUST_STANDALONE is rolled back or the owner is moved to app-managed storage (sbstndalton/noevia#3483)";

static LEGACY_OWNER_REFUSED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// True exactly once per process: the first legacy-owner refusal.
fn first_legacy_owner_refusal() -> bool {
    !LEGACY_OWNER_REFUSED.swap(true, std::sync::atomic::Ordering::Relaxed)
}

/// The startup line about legacy owners (sbstndalton/noevia#3483): requests the web marks as the
/// legacy owner's (the legacy-owner request header) are answered 503. Never names an account or a path.
pub const LEGACY_OWNER_STARTUP_NOTE: &str = "noevia-diary: standalone mode: legacy Diary owners (WebDAV storage, no app-managed marker) are not served; their requests are answered 503 (sbstndalton/noevia#3483)";

/// The startup refusal (sbstndalton/noevia#3515). No account id, no path.
pub const LEGACY_OWNER_STARTUP_REFUSED: &str = "noevia-diary: standalone mode refusing to start: DIARY_LEGACY_USER_ID names a legacy Diary owner that is not on app-managed storage, and standalone mode cannot serve that owner (every request would be answered 503). Run the hybrid Diary image (DIARY_RUST_STANDALONE unset) until the owner is moved to app-managed storage (sbstndalton/noevia#3515)";

/// Whether standalone startup must be refused (sbstndalton/noevia#3515): `DIARY_LEGACY_USER_ID`
/// names a tenant (any case) whose Diary is not on app-managed storage
/// ([`crate::legacy_storage::is_managed_tenant`]: the `managed-diary.active` marker or an active
/// `managed-diary.db`). The same owner the release kit's `diary_legacy_owners` counts from the
/// Diary side; the web's `migration.json` owners are not visible to this container (their requests
/// carry the legacy-owner request header and are refused by the kit's switch and logged on their first 503).
/// A tenant directory that cannot be read counts as not managed (fail closed). An empty or non-UUID
/// value names no tenant (the Diary resolves no tenant from it either).
pub fn legacy_owner_startup_refusal(
    data_root: &Path,
    legacy_user_id: &str,
) -> Option<&'static str> {
    let uid = legacy_user_id.trim().to_ascii_lowercase();
    (server::is_uuid(&uid) && !crate::legacy_storage::is_managed_tenant(data_root, &uid))
        .then_some(LEGACY_OWNER_STARTUP_REFUSED)
}

/// A handler declined after its own checks: the standalone answer is a 503, never a 421.
pub(crate) fn declined_to_503(resp: Response<Body>) -> Response<Body> {
    if resp.status().as_u16() == 421 && resp.headers().contains_key(server::DECLINE_HEADER) {
        server::detail(503, UNAVAILABLE)
    } else {
        resp
    }
}

/// True for a path + method pair `app.py` routes (a request Python would not answer 404/405).
pub(crate) fn is_known_route(method: &Method, path: &str) -> bool {
    KNOWN_ROUTES.iter().any(|&(known_path, allowed)| {
        known_path == path
            && allowed
                .split(',')
                .any(|m| m.trim().eq_ignore_ascii_case(method.as_str()))
    })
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
/// A known route + method that no handler served answers its auth refusal (401) or 503.
/// Never returns `421` or forwards to a child process.
pub fn route_not_matched(method: &Method, path: &str) -> Response<Body> {
    route_not_matched_for(None, &HeaderMap::new(), method, path)
}

pub(crate) fn route_not_matched_for(
    app: Option<&App>,
    headers: &HeaderMap,
    method: &Method,
    path: &str,
) -> Response<Body> {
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
            // Known route+method that no handler served: its auth refusal first, then 503
            // (never 421 or a bare 500).
            if let Some(app) = app {
                match server::check_auth(app, headers) {
                    Err(()) => return server::internal_error(),
                    Ok(false) => {
                        return match server::route(method, path) {
                            Some(r) if !r.d4b() => server::error(401, "unauthorized"),
                            _ if path == "/v1/chat/completions" => {
                                chat_error(401, "unauthorized", "auth_error")
                            }
                            _ => server::detail(401, "unauthorized"),
                        };
                    }
                    Ok(true) => {}
                }
            }
            return server::detail(503, UNAVAILABLE);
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
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// sbstndalton/noevia#3515: startup is refused while DIARY_LEGACY_USER_ID names a tenant (any
    /// case) that is not app-managed, never naming the account; a managed tenant, an empty or a
    /// non-UUID value starts.
    #[test]
    fn startup_is_refused_while_the_legacy_owner_is_not_app_managed() {
        let dir = tempfile::tempdir().unwrap();
        let uid = "0f0f0f0f-0000-4000-8000-000000000a01";
        let refused = legacy_owner_startup_refusal(dir.path(), &uid.to_ascii_uppercase());
        assert_eq!(refused, Some(LEGACY_OWNER_STARTUP_REFUSED));
        let root = dir.path().join("users").join(uid);
        std::fs::create_dir_all(root.join("corpus")).unwrap();
        assert!(legacy_owner_startup_refusal(dir.path(), uid).is_some());
        std::fs::write(root.join("managed-diary.active"), uid).unwrap();
        assert_eq!(legacy_owner_startup_refusal(dir.path(), uid), None);
        assert_eq!(
            legacy_owner_startup_refusal(dir.path(), &format!(" {uid} ")),
            None
        );
        for none in ["", "  ", "not-a-uuid"] {
            assert_eq!(legacy_owner_startup_refusal(dir.path(), none), None);
        }
        for line in [LEGACY_OWNER_STARTUP_REFUSED, LEGACY_OWNER_STARTUP_NOTE] {
            assert!(!line.contains(uid) && !line.contains("/users/"), "{line}");
        }
    }

    /// The legacy-owner 503 is unchanged, and only the first one of the process is logged.
    #[test]
    fn the_legacy_owner_refusal_is_a_503_logged_once() {
        let first = (0..3).filter(|_| first_legacy_owner_refusal()).count();
        assert!(first <= 1, "logged at most once per process");
        assert!(!first_legacy_owner_refusal());
        let resp = legacy_owner_unavailable();
        assert_eq!(resp.status().as_u16(), 503);
        // No account directory or data path (the issue reference is the only slash).
        assert!(!LEGACY_OWNER_REFUSED_LOG.contains("/users/"));
        assert!(!LEGACY_OWNER_REFUSED_LOG.contains("DIARY_DATA_ROOT"));
    }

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
    fn external_sources_tilde_user_resolves_through_passwd() {
        let passwd = "root:x:0:0:root:/root:/bin/sh\nalice:x:1000:1000::/home/alice/:/bin/sh\n";
        assert_eq!(
            expand_external_sources("~alice/notes, /abs ,~root", None, passwd, None),
            "/home/alice/notes, /abs ,/root"
        );
        // `~` with HOME: left to the loader; without HOME: the process uid's entry.
        assert_eq!(
            expand_external_sources("~/n", Some("/h"), passwd, Some(0)),
            "~/n"
        );
        assert_eq!(
            expand_external_sources("~/n", None, passwd, Some(1000)),
            "/home/alice/n"
        );
        // Unresolvable entries stay (the loader then reports them unresolved).
        assert_eq!(
            expand_external_sources("~bob/x", None, passwd, None),
            "~bob/x"
        );
        assert_eq!(expand_external_sources("~/x", None, passwd, None), "~/x");
    }

    #[test]
    fn storage_descriptor_and_fresh_rule_follow_python() {
        let enc = |v: &str| {
            const TBL: &[u8; 64] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
            let b = v.as_bytes();
            let mut out = String::new();
            for chunk in b.chunks(3) {
                let n = (u32::from(chunk[0]) << 16)
                    | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
                    | u32::from(*chunk.get(2).unwrap_or(&0));
                for i in 0..=chunk.len() {
                    out.push(TBL[((n >> (18 - 6 * i)) & 63) as usize] as char);
                }
            }
            out
        };
        assert!(descriptor_allows_fresh(""));
        assert!(descriptor_allows_fresh(&enc("{}")));
        assert!(descriptor_allows_fresh(&enc(r#"{"kind":"local"}"#)));
        for not_fresh in [
            enc(r#"{"kind":"ftp"}"#),
            enc(r#"{"kind":"managed"}"#),
            enc(r#"{"kind":null}"#),
            enc(r#"{"kind":"webdav"}"#),
            enc("[1]"),
            "%%%".to_string(),
            "a".repeat(server::MAX_STORAGE_HEADER_LEN + 1),
        ] {
            assert!(!descriptor_allows_fresh(&not_fresh), "{not_fresh}");
        }
        assert!(storage_descriptor(&enc("[1]")).is_err());
        assert!(storage_descriptor("%%%").is_err());
        assert_eq!(storage_descriptor(""), Ok(None));
        assert!(storage_descriptor(&enc(r#"{"kind":"ftp"}"#))
            .unwrap()
            .is_some());
    }

    #[test]
    fn declines_become_503_and_known_routes_never_500() {
        let d = declined_to_503(server::decline());
        assert_eq!(d.status().as_u16(), 503);
        let ok = declined_to_503(server::detail(200, "x"));
        assert_eq!(ok.status().as_u16(), 200);
        assert_eq!(
            route_not_matched(&Method::GET, "/api/months")
                .status()
                .as_u16(),
            503
        );
        assert!(is_known_route(&Method::PUT, "/api/file"));
        assert!(!is_known_route(&Method::DELETE, "/api/file"));
        assert!(!is_known_route(&Method::GET, "/api/nope"));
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
