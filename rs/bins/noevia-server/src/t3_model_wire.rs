//! Unix-domain socket Home model wire (`H52a`) for `noevia-t3-bridge` under `network_mode: none`.
//!
//! Enables live Chat/Code Noevia Home models for the isolated T3 sidecar without granting T3
//! any TCP stack, DNS access, or bearer tokens.
//!
//! Security boundaries:
//! - OFF by default (`NOEVIA_T3_MODEL_WIRE_UNIX` unset or empty).
//! - Fails closed if `NOEVIA_T3_UNIFIED_BRIDGE != 1`, if the socket path collides with
//!   `NOEVIA_T3_UPSTREAM_UNIX` / `unix://`, if the path fails strict validation (absolute,
//!   `<= 104` bytes, no `..`/control/whitespace/`%`/`\`, no Diary/Novie/OpenCloud/ssh needles),
//!   if socket mode is anything other than `0600` (default) or `0660`, or if the bound account
//!   is ambiguous or missing from `NOEVIA_T3_UNIFIED_BRIDGE_ALLOWED_ACCOUNTS`.
//! - Refuses to unlink symlinks or non-socket files at bind time; sets `0600`/`0660` immediately;
//!   tracks `(dev, ino)` so drop/shutdown only removes its own socket inode.
//! - Bounds concurrency to 8 connections, headers to 16 KiB, body to 16 MiB, with read timeouts.
//! - Strips incoming `authorization`, `cookie`, `x-noevia-*`, `x-hermes-*`, `x-forwarded-*`,
//!   `x-original-url`, and `x-rewrite-url` headers so T3 can never spoof identity or lineage.
//! - Rejects any Diary-targeting path/query, `..`, `//`, `%`, `\`, control chars, or whitespace.
//! - Mandatory pre-route Diary-taint wall (`hermes_diary_bridge::diary_egress_tainted_for_ctx`)
//!   inside `egress::scope_context` with `CredentialScope::Unbound` before servicing ANY request.
//! - Strictly serves only `GET /v1/models` and `POST /v1/chat/completions` (local Home models
//!   only, `Lane::Agent`, `swap = false`, `allow_above_high = false`).

use crate::{egress, gateway, gateway_chat, hermes_diary_bridge, reply, App};
use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderName, Method, Request, Response, StatusCode, Uri};
use bytes::Bytes;
use http_body_util::{BodyExt, LengthLimitError, Limited};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub const MODEL_WIRE_UNIX_ENV: &str = "NOEVIA_T3_MODEL_WIRE_UNIX";
pub const MODEL_WIRE_ACCOUNT_ENV: &str = "NOEVIA_T3_MODEL_WIRE_ACCOUNT";
pub const MODEL_WIRE_MODE_ENV: &str = "NOEVIA_T3_MODEL_WIRE_UNIX_MODE";

pub const MAX_CONCURRENT_CONNECTIONS: usize = 8;
pub const MAX_REQUEST_BODY_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_REQUEST_HEADER_BYTES: usize = 16 * 1024;
pub const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(15);
pub const BODY_READ_TIMEOUT: Duration = Duration::from_secs(30);
pub const KEEP_ALIVE_IDLE: Duration = Duration::from_secs(5);

#[cfg(unix)]
const FORBIDDEN_MODEL_WIRE_NEEDLES: &[&str] = &[
    "/.ssh",
    ".ssh",
    "/ssh/",
    "sshd",
    "ssh",
    "id_rsa",
    "id_ed25519",
    "authorized_keys",
    "/var/lib/noevia-diary",
    "noevia-diary",
    "/var/lib/diaryro",
    "diaryro",
    "cowork/state/diary",
    "notes to check",
    "novie-home",
    "opencloud-drive",
    "opencloud",
    "novie",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub socket_path: PathBuf,
    pub account_id: String,
    pub socket_mode: u32,
}

fn valid_account_id(acct: &str) -> bool {
    !acct.is_empty()
        && acct.len() <= 128
        && acct
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn parse_socket_mode(raw: Option<String>) -> Result<u32, String> {
    match raw.as_deref() {
        None | Some("") | Some("0600") => Ok(0o600),
        Some("0660") => Ok(0o660),
        Some(_) => Err(format!(
            "{MODEL_WIRE_MODE_ENV}: must be unset, \"0600\", or \"0660\""
        )),
    }
}

#[cfg(unix)]
fn path_has_forbidden_model_wire_needle(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    FORBIDDEN_MODEL_WIRE_NEEDLES
        .iter()
        .any(|needle| lower.contains(needle))
}

#[cfg(unix)]
fn validate_model_wire_path(raw: &str, upstream_unix: Option<&Path>) -> Result<PathBuf, String> {
    let path = crate::t3_bridge::validate_unix_socket_path(MODEL_WIRE_UNIX_ENV, raw)?;
    if path_has_forbidden_model_wire_needle(raw) {
        return Err(format!(
            "{MODEL_WIRE_UNIX_ENV}: path targets a forbidden area"
        ));
    }
    let canon_parent = path
        .parent()
        .and_then(|parent| std::fs::canonicalize(parent).ok());
    if let Some(ref cp) = canon_parent {
        if path_has_forbidden_model_wire_needle(&cp.to_string_lossy()) {
            return Err(format!(
                "{MODEL_WIRE_UNIX_ENV}: parent resolves into a forbidden area"
            ));
        }
    }
    if let Some(up) = upstream_unix {
        if up == path.as_path() {
            return Err(format!(
                "{MODEL_WIRE_UNIX_ENV}: must be distinct from {}",
                crate::t3_bridge::UPSTREAM_UNIX_ENV
            ));
        }
        if let (Some(cp), Some(up_parent), Some(fname), Some(up_fname)) = (
            canon_parent.as_ref(),
            up.parent(),
            path.file_name(),
            up.file_name(),
        ) {
            if let Ok(canon_up_parent) = std::fs::canonicalize(up_parent) {
                if cp == &canon_up_parent && fname == up_fname {
                    return Err(format!(
                        "{MODEL_WIRE_UNIX_ENV}: must be distinct from {}",
                        crate::t3_bridge::UPSTREAM_UNIX_ENV
                    ));
                }
            }
        }
    }
    Ok(path)
}

impl Settings {
    pub fn read(
        get: &dyn Fn(&str) -> Option<String>,
        bridge_enabled: bool,
        allowed_accounts: &[String],
        upstream_unix: Option<&Path>,
    ) -> Result<Option<Self>, String> {
        let raw_path = get(MODEL_WIRE_UNIX_ENV).unwrap_or_default();
        if raw_path.is_empty() {
            return Ok(None);
        }
        if !bridge_enabled {
            return Err(format!(
                "{MODEL_WIRE_UNIX_ENV}: requires {}=1",
                crate::t3_bridge::ENABLE_ENV
            ));
        }
        #[cfg(unix)]
        let socket_path = validate_model_wire_path(&raw_path, upstream_unix)?;
        #[cfg(not(unix))]
        {
            let _ = upstream_unix;
            return Err(format!(
                "{MODEL_WIRE_UNIX_ENV}: Unix-domain model wire is only supported on Unix"
            ));
        }
        let socket_mode = parse_socket_mode(get(MODEL_WIRE_MODE_ENV))?;
        let raw_account = get(MODEL_WIRE_ACCOUNT_ENV).unwrap_or_default();
        let account_id = if raw_account.is_empty() {
            if allowed_accounts.len() != 1 {
                return Err(format!(
                    "{MODEL_WIRE_ACCOUNT_ENV}: required unless {} has exactly one account",
                    crate::t3_bridge::ALLOWED_ACCOUNTS_ENV
                ));
            }
            match allowed_accounts.first() {
                Some(sole) if valid_account_id(sole) => sole.clone(),
                _ => {
                    return Err(format!(
                        "{MODEL_WIRE_ACCOUNT_ENV}: sole allowed account is invalid"
                    ));
                }
            }
        } else {
            if !valid_account_id(&raw_account) {
                return Err(format!("{MODEL_WIRE_ACCOUNT_ENV}: invalid account id"));
            }
            if !allowed_accounts.iter().any(|a| a == &raw_account) {
                return Err(format!(
                    "{MODEL_WIRE_ACCOUNT_ENV}: must be listed in {}",
                    crate::t3_bridge::ALLOWED_ACCOUNTS_ENV
                ));
            }
            raw_account
        };
        Ok(Some(Self {
            socket_path,
            account_id,
            socket_mode,
        }))
    }
}

/// Handle owning the running Unix-domain listener task and socket inode cleanup on drop.
pub struct ListenerHandle {
    #[cfg(unix)]
    shutdown_tx: tokio::sync::watch::Sender<bool>,
    #[cfg(unix)]
    abort_handle: tokio::task::AbortHandle,
    #[cfg(unix)]
    socket_path: PathBuf,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    cleaned: bool,
}

impl ListenerHandle {
    #[cfg(unix)]
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn shutdown(mut self) {
        self.cleanup_inner();
    }

    #[cfg(unix)]
    fn cleanup_inner(&mut self) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        let _ = self.shutdown_tx.send(true);
        self.abort_handle.abort();
        unlink_if_owned_socket(&self.socket_path, self.dev, self.ino);
    }

    #[cfg(not(unix))]
    fn cleanup_inner(&mut self) {}
}

impl Drop for ListenerHandle {
    fn drop(&mut self) {
        self.cleanup_inner();
    }
}

#[cfg(unix)]
fn unlink_if_owned_socket(path: &Path, dev: u64, ino: u64) {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if !meta.file_type().is_symlink()
            && meta.file_type().is_socket()
            && meta.dev() == dev
            && meta.ino() == ino
        {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(unix)]
fn prepare_and_bind_socket(
    path: &Path,
    mode: u32,
) -> Result<(tokio::net::UnixListener, u64, u64), String> {
    use std::io::ErrorKind;
    use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};

    let raw = path
        .to_str()
        .ok_or_else(|| format!("{MODEL_WIRE_UNIX_ENV}: socket path must be UTF-8"))?;
    let validated = validate_model_wire_path(raw, None)?;
    match std::fs::symlink_metadata(&validated) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "{MODEL_WIRE_UNIX_ENV}: refusing to unlink symlink at socket path"
                ));
            }
            if !meta.file_type().is_socket() {
                return Err(format!(
                    "{MODEL_WIRE_UNIX_ENV}: refusing to unlink non-socket file at socket path"
                ));
            }
            std::fs::remove_file(&validated).map_err(|_| {
                format!("{MODEL_WIRE_UNIX_ENV}: failed to remove stale socket file")
            })?;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(_) => {
            return Err(format!(
                "{MODEL_WIRE_UNIX_ENV}: cannot inspect existing socket path"
            ));
        }
    }

    let listener = tokio::net::UnixListener::bind(&validated)
        .map_err(|_| format!("{MODEL_WIRE_UNIX_ENV}: failed to bind Unix socket"))?;
    let pre_meta = std::fs::symlink_metadata(&validated).map_err(|_| {
        let _ = std::fs::remove_file(&validated);
        format!("{MODEL_WIRE_UNIX_ENV}: failed to stat bound Unix socket")
    })?;
    if pre_meta.file_type().is_symlink() || !pre_meta.file_type().is_socket() {
        return Err(format!(
            "{MODEL_WIRE_UNIX_ENV}: bound path is not a Unix socket"
        ));
    }
    let perms = std::fs::Permissions::from_mode(mode);
    if std::fs::set_permissions(&validated, perms).is_err() {
        unlink_if_owned_socket(&validated, pre_meta.dev(), pre_meta.ino());
        return Err(format!(
            "{MODEL_WIRE_UNIX_ENV}: failed to set socket permissions"
        ));
    }
    Ok((listener, pre_meta.dev(), pre_meta.ino()))
}

fn total_header_bytes(headers: &HeaderMap) -> usize {
    headers
        .iter()
        .map(|(name, val)| name.as_str().len().saturating_add(val.as_bytes().len()).saturating_add(4))
        .sum()
}

fn should_strip_header(name: &HeaderName) -> bool {
    let lower = name.as_str();
    lower == header::AUTHORIZATION.as_str()
        || lower == header::COOKIE.as_str()
        || lower.starts_with("x-noevia-")
        || lower.starts_with("x-hermes-")
        || lower.starts_with("x-forwarded-")
        || lower == "x-original-url"
        || lower == "x-rewrite-url"
}

fn strip_spoof_headers(headers: &mut HeaderMap) {
    let to_remove: Vec<HeaderName> = headers
        .keys()
        .filter(|name| should_strip_header(name))
        .cloned()
        .collect();
    for name in to_remove {
        headers.remove(&name);
    }
}

fn path_rejected_by_wall(uri: &Uri) -> bool {
    let raw_path = uri.path();
    if !raw_path.starts_with('/') {
        return true;
    }
    if raw_path.contains("..")
        || raw_path.contains("//")
        || raw_path.contains('%')
        || raw_path.contains('\\')
        || raw_path.bytes().any(|b| b < 0x20 || b == 0x7f)
        || raw_path.chars().any(char::is_whitespace)
    {
        return true;
    }
    if crate::t3_bridge::contains_diary_target(raw_path) {
        return true;
    }
    if let Some(q) = uri.query() {
        if q.contains("..")
            || q.contains('%')
            || q.contains('\\')
            || q.bytes().any(|b| b < 0x20 || b == 0x7f)
            || crate::t3_bridge::contains_diary_target(q)
        {
            return true;
        }
    }
    false
}

fn is_json_content_type(headers: &HeaderMap) -> bool {
    let Some(val) = headers.get(header::CONTENT_TYPE) else {
        return false;
    };
    let Ok(text) = val.to_str() else {
        return false;
    };
    let media_type = text
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    media_type == "application/json"
}

/// Annotates `/v1/models` entries eligible for `#83` A86 mid-thought steering on the local
/// llama-fork-thing engine. Never annotates `embed`, `provider:*`, non-chat, Diary, or
/// `novie_live_hermes` entries.
fn annotate_steer_capabilities(roles: &js_json::JValue, body: &mut serde_json::Value) {
    let Some(list) = body.get_mut("data").and_then(serde_json::Value::as_array_mut) else {
        return;
    };
    for entry in list {
        let Some(obj) = entry.as_object_mut() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(serde_json::Value::as_str) else {
            continue;
        };
        if id == "embed"
            || gateway::is_provider_ref(id)
            || crate::t3_bridge::contains_diary_target(id)
            || gateway_chat::value_targets_novie_live_hermes(id)
        {
            continue;
        }
        let kind = obj
            .get("noevia")
            .and_then(|n| n.get("kind"))
            .and_then(serde_json::Value::as_str);
        let has_chat = obj
            .get("noevia")
            .and_then(|n| n.get("capabilities"))
            .and_then(serde_json::Value::as_array)
            .is_some_and(|caps| caps.iter().any(|c| c.as_str() == Some("chat")));
        if !has_chat {
            continue;
        }
        let eligible = match kind {
            Some("role") => gateway_chat::resolve(roles, id).is_some_and(|resolved| {
                !gateway::is_provider_ref(&resolved)
                    && !crate::t3_bridge::contains_diary_target(&resolved)
                    && !gateway_chat::value_targets_novie_live_hermes(&resolved)
            }),
            Some("local") => true,
            _ => false,
        };
        if eligible {
            obj.insert(
                "noevia_steer".to_owned(),
                serde_json::json!({
                    "supported": true,
                    "mode": "continue_final_message",
                    "field": gateway_chat::STEER_CONTINUE_FIELD,
                    "single_loop_max": gateway_chat::STEER_SINGLE_LOOP_MAX,
                }),
            );
        }
    }
}

fn account_disabled_response() -> Response<Body> {
    gateway::error(
        StatusCode::FORBIDDEN,
        "permission_error",
        "account_disabled",
        "This account is not active.",
    )
}

async fn account_is_live(app: &Arc<App>, account_id: &str) -> Result<bool, ()> {
    let app = Arc::clone(app);
    let uid = account_id.to_owned();
    tokio::task::spawn_blocking(move || {
        use server_store::rusqlite::types::Value as SqlValue;
        let store = app.identity.store_blocking().map_err(|_| ())?;
        let found = store
            .read(|r| {
                r.row(
                    "SELECT disabled_at FROM users WHERE id=?1",
                    [uid.as_str()],
                    |row| row.get::<_, SqlValue>(0),
                )
            })
            .map_err(|_| ())?;
        let Some(disabled_at) = found else {
            return Ok(false);
        };
        Ok(!server_auth::js::truthy(&disabled_at))
    })
    .await
    .map_err(|_| ())?
}

async fn read_bounded_body(body: Body) -> Result<Bytes, Box<Response<Body>>> {
    let limited = Limited::new(body, MAX_REQUEST_BODY_BYTES);
    match tokio::time::timeout(BODY_READ_TIMEOUT, limited.collect()).await {
        Err(_) => Err(Box::new(gateway::error(
            StatusCode::REQUEST_TIMEOUT,
            "invalid_request_error",
            "request_timeout",
            "Timed out reading request body.",
        ))),
        Ok(Ok(collected)) => Ok(collected.to_bytes()),
        Ok(Err(err)) => {
            if err.downcast_ref::<LengthLimitError>().is_some() {
                Err(Box::new(gateway::too_large()))
            } else {
                Err(Box::new(gateway::error(
                    StatusCode::BAD_REQUEST,
                    "invalid_request_error",
                    "invalid_body",
                    "Could not read request body.",
                )))
            }
        }
    }
}

/// Serves one HTTP/1.1 request arriving over the hardened single-account Unix model wire.
pub async fn handle_request(
    app: &Arc<App>,
    account_id: &str,
    mut req: Request<Body>,
) -> Response<Body> {
    let egress_ctx = egress::EgressContext::for_tenant(app, account_id);
    egress_ctx.set_credential_scope(egress::CredentialScope::Unbound);
    let account = account_id.to_owned();
    let app = Arc::clone(app);
    egress::scope_context(egress_ctx, async move {
        // 1. Header byte cap.
        if total_header_bytes(req.headers()) > MAX_REQUEST_HEADER_BYTES {
            return gateway::error(
                StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
                "invalid_request_error",
                "headers_too_large",
                "Request headers are too large.",
            );
        }

        // 2. Inspect Diary/temp-session, novie_live_hermes, and single-loop steer headers
        //    BEFORE stripping `x-noevia-*` / `x-hermes-*` spoof headers.
        let has_diary_header = gateway_chat::headers_flag_diary_or_temp_session(req.headers());
        let has_novie_live_header = gateway_chat::headers_target_novie_live_hermes(req.headers());
        let steer_header_result =
            if req.method() == Method::POST && req.uri().path() == "/v1/chat/completions" {
                Some(gateway_chat::parse_steer_headers(req.headers()))
            } else {
                None
            };

        // 3. Spoof header stripping.
        strip_spoof_headers(req.headers_mut());

        // 4. Strict Diary/traversal wall on path and query before touching any state.
        if path_rejected_by_wall(req.uri()) {
            return hermes_diary_bridge::diary_tainted_refused_response();
        }

        // 5. Mandatory pre-route Diary-taint wall (blocks BOTH /v1/models and /v1/chat/completions).
        if hermes_diary_bridge::diary_egress_tainted_for_ctx(&app, &account).await {
            return hermes_diary_bridge::diary_tainted_refused_response();
        }

        let path = req.uri().path().to_owned();
        let method = req.method().clone();
        match (method, path.as_str()) {
            (Method::GET, "/v1/models") => {
                match account_is_live(&app, &account).await {
                    Ok(true) => {}
                    Ok(false) => return account_disabled_response(),
                    Err(()) => return gateway::unavailable(),
                }
                let Some(roles) = gateway::roles_of_account(&app, &account).await else {
                    return gateway::unavailable();
                };
                let mut catalog = gateway::catalog_for_account(&app, &account, false, true).await;
                catalog.providers_allowed = false;
                catalog.providers.clear();
                catalog.embed = false;
                let mut body = gateway::models_body(&roles, &catalog);
                if !has_diary_header
                    && !has_novie_live_header
                    && app.config.maint.kind == server_stats::Kind::LlamaCpp
                    && app.config.maint.gate.is_some()
                {
                    annotate_steer_capabilities(&roles, &mut body);
                }
                reply::json(StatusCode::OK, &body, true)
            }
            (_, "/v1/models") => gateway::method_not_allowed("GET"),
            (Method::POST, "/v1/chat/completions") => {
                // Hard fences (fail-closed 403, BEFORE rate limit, body read, or upstream).
                if has_diary_header {
                    return hermes_diary_bridge::diary_tainted_refused_response();
                }
                if has_novie_live_header {
                    return gateway_chat::novie_live_runtime_refused();
                }
                let steer = match steer_header_result {
                    Some(Ok(dir)) => dir,
                    Some(Err(resp)) => return *resp,
                    None => None,
                };
                if steer.is_some_and(|d| d.mode == gateway_chat::SteerMode::ContinueFinalMessage)
                    && app.config.maint.kind != server_stats::Kind::LlamaCpp
                {
                    return gateway::error(
                        StatusCode::BAD_REQUEST,
                        "invalid_request_error",
                        "steer_unsupported_engine",
                        "Mid-thought steering requires the local llama-fork-thing engine.",
                    );
                }
                if !is_json_content_type(req.headers()) {
                    return gateway::error(
                        StatusCode::UNSUPPORTED_MEDIA_TYPE,
                        "invalid_request_error",
                        "unsupported_media_type",
                        "Content-Type must be application/json.",
                    );
                }
                if let Err(wait) = gateway::take_account_rate(&app, &account) {
                    return gateway::too_many(wait);
                }
                match account_is_live(&app, &account).await {
                    Ok(true) => {}
                    Ok(false) => return account_disabled_response(),
                    Err(()) => return gateway::unavailable(),
                }
                let body = match read_bounded_body(req.into_body()).await {
                    Ok(b) => b,
                    Err(resp) => return *resp,
                };
                let Some(roles) = gateway::roles_of_account(&app, &account).await else {
                    return gateway::unavailable();
                };
                let requested_model = serde_json::from_slice::<serde_json::Value>(&body)
                    .ok()
                    .and_then(|v| v.get("model")?.as_str().map(str::to_owned));
                let need_local = requested_model
                    .as_deref()
                    .is_some_and(|m| m.starts_with("local:"));
                let mut catalog =
                    gateway::catalog_for_account(&app, &account, false, need_local).await;
                catalog.providers_allowed = false;
                catalog.providers.clear();
                catalog.embed = false;
                gateway_chat::chat_with_max_body_and_steer(
                    &app,
                    &account,
                    &roles,
                    &catalog,
                    false,
                    false,
                    crate::inference_queue::Lane::Agent,
                    false,
                    MAX_REQUEST_BODY_BYTES,
                    steer,
                    &body,
                )
                .await
            }
            (_, "/v1/chat/completions") => gateway::method_not_allowed("POST"),
            _ => gateway::not_found("This path"),
        }
    })
    .await
}

#[cfg(unix)]
async fn serve_unix_connection(
    stream: tokio::net::UnixStream,
    app: Arc<App>,
    account_id: String,
    mut stop: tokio::sync::watch::Receiver<bool>,
) {
    use hyper::body::Incoming;
    use hyper_util::rt::{TokioIo, TokioTimer};
    use std::convert::Infallible;

    let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
        let app = Arc::clone(&app);
        let account = account_id.clone();
        async move {
            let res = handle_request(&app, &account, req.map(Body::new)).await;
            Ok::<_, Infallible>(res)
        }
    });
    let conn = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_READ_TIMEOUT)
        .max_buf_size(MAX_REQUEST_HEADER_BYTES)
        .keep_alive(true)
        .serve_connection(TokioIo::new(stream), svc);
    tokio::pin!(conn);
    let mut closing = false;
    loop {
        tokio::select! {
            _ = conn.as_mut() => return,
            _ = stop.wait_for(|s| *s), if !closing => {
                closing = true;
                conn.as_mut().graceful_shutdown();
            }
        }
    }
}

/// Starts the Unix-domain socket model wire listener if configured on `app.config.t3_bridge`.
/// Returns `Ok(None)` when disabled (off by default).
pub fn start(app: &Arc<App>) -> Result<Option<ListenerHandle>, String> {
    let Some(settings) = app
        .config
        .t3_bridge
        .as_ref()
        .and_then(|s| s.model_wire.clone())
    else {
        return Ok(None);
    };
    start_with_settings(app, settings).map(Some)
}

/// Starts the Unix-domain socket model wire listener with explicit validated settings.
#[cfg(unix)]
pub fn start_with_settings(app: &Arc<App>, settings: Settings) -> Result<ListenerHandle, String> {
    let (listener, dev, ino) = prepare_and_bind_socket(&settings.socket_path, settings.socket_mode)?;
    let (shutdown_tx, mut shutdown_rx) = tokio::sync::watch::channel(false);
    let permits = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_CONNECTIONS));
    let app_clone = Arc::clone(app);
    let account_id = settings.account_id.clone();
    let task_account = account_id.clone();
    let task = egress::spawn_for_tenant(app, task_account, async move {
        loop {
            let permit = tokio::select! {
                p = Arc::clone(&permits).acquire_owned() => match p {
                    Ok(p) => p,
                    Err(_) => return,
                },
                _ = shutdown_rx.wait_for(|s| *s) => return,
            };
            let accepted = tokio::select! {
                r = listener.accept() => r,
                _ = shutdown_rx.wait_for(|s| *s) => return,
            };
            let Ok((stream, _peer)) = accepted else {
                tokio::time::sleep(Duration::from_millis(25)).await;
                continue;
            };
            let conn_app = Arc::clone(&app_clone);
            let conn_account = account_id.clone();
            let conn_stop = shutdown_rx.clone();
            drop(egress::spawn_in_context(async move {
                serve_unix_connection(stream, conn_app, conn_account, conn_stop).await;
                drop(permit);
            }));
        }
    });
    Ok(ListenerHandle {
        shutdown_tx,
        abort_handle: task.abort_handle(),
        socket_path: settings.socket_path,
        dev,
        ino,
        cleaned: false,
    })
}

#[cfg(not(unix))]
pub fn start_with_settings(_app: &Arc<App>, _settings: Settings) -> Result<ListenerHandle, String> {
    Err(format!(
        "{MODEL_WIRE_UNIX_ENV}: Unix-domain model wire is only supported on Unix"
    ))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const OWNER_UUID: &str = "11111111-1111-4111-8111-111111111111";
    const SECOND_UUID: &str = "22222222-2222-4222-8222-222222222222";
    const NODE_SCHEMA: &str =
        include_str!("../../../crates/server-store/tests/fixtures/node-schema.sql");

    fn map_env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| {
            pairs
                .iter()
                .find(|(key, _)| *key == k)
                .map(|(_, val)| (*val).to_owned())
        }
    }

    fn make_test_app(
        gate_url: Option<&str>,
    ) -> (tempfile::TempDir, Arc<App>, server_store::rusqlite::Connection) {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let db = server_store::rusqlite::Connection::open(server_store::db_path(&data_dir)).unwrap();
        db.execute_batch(NODE_SCHEMA).unwrap();
        db.execute(
            "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) \
             VALUES(?1,'qa-owner','qa-owner','QA Owner','admin','x','w1',1,1)",
            [OWNER_UUID],
        )
        .unwrap();
        let user_dir = data_dir.join("users").join(OWNER_UUID);
        std::fs::create_dir_all(&user_dir).unwrap();
        std::fs::write(
            user_dir.join("auto-roles.json"),
            r#"{"fast":"qa-secret-fast.gguf","smart":"qa-secret-smart.gguf","code":"qa-secret-code.gguf","vision":"qa-secret-vision.gguf"}"#,
        )
        .unwrap();
        let data_str = data_dir.to_string_lossy().into_owned();
        let gate_str = gate_url.map(str::to_owned);
        let config = crate::config::Config::from_lookup(|k| match k {
            "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
            "UI_DATA_DIR" => Some(data_str.clone()),
            "NOEVIA_START_ID" => Some("11111111111111111111111111111111".into()),
            "PUBLIC_ORIGIN" => Some("https://noevia.example.test".into()),
            "MODEL_MANAGER_KIND" => gate_str.as_ref().map(|_| "llamacpp".to_owned()),
            "MODEL_MANAGER_BASE_URL" => gate_str.clone(),
            "INFERENCE_GATE_AGENT_TOKEN" => gate_str.as_ref().map(|_| "qa-agent-secret".to_owned()),
            _ => None,
        })
        .unwrap();
        let app = crate::App::new(config);
        (dir, app, db)
    }

    async fn send_unix_http(sock: &Path, raw_req: &[u8]) -> (u16, String, String) {
        let mut stream = tokio::net::UnixStream::connect(sock).await.unwrap();
        // Large oversized bodies may trigger an early 413 + close before the client finishes writing.
        if let Err(err) = stream.write_all(raw_req).await {
            if !matches!(
                err.kind(),
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
            ) {
                panic!("unexpected write error: {err}");
            }
        }
        let mut buf = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut buf))
            .await
            .unwrap()
            .unwrap();
        let text = String::from_utf8_lossy(&buf).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let status = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        (status, head.to_owned(), body.to_owned())
    }

    fn write_0400_key(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("t3-sign.key");
        std::fs::write(&p, "01".repeat(32)).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o400)).unwrap();
        p
    }

    #[test]
    fn config_validation_off_by_default_and_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("mw.sock");
        let sock_str = sock.to_string_lossy().into_owned();
        let up_sock = dir.path().join("up.sock");
        let up_str = up_sock.to_string_lossy().into_owned();

        // Off by default (bridge on or off).
        assert_eq!(
            Settings::read(&map_env(&[]), false, &[], None).unwrap(),
            None
        );
        assert_eq!(
            Settings::read(&map_env(&[]), true, &[OWNER_UUID.to_owned()], None).unwrap(),
            None
        );

        // Fails closed when bridge is disabled.
        assert!(Settings::read(
            &map_env(&[(MODEL_WIRE_UNIX_ENV, &sock_str)]),
            false,
            &[OWNER_UUID.to_owned()],
            None,
        )
        .is_err());

        // Sole allowed account default works with 0600 mode.
        let ok = Settings::read(
            &map_env(&[(MODEL_WIRE_UNIX_ENV, &sock_str)]),
            true,
            &[OWNER_UUID.to_owned()],
            Some(&up_sock),
        )
        .unwrap()
        .unwrap();
        assert_eq!(ok.socket_path, sock);
        assert_eq!(ok.account_id, OWNER_UUID);
        assert_eq!(ok.socket_mode, 0o600);

        // 0660 allowed; anything else rejected.
        let ok660 = Settings::read(
            &map_env(&[
                (MODEL_WIRE_UNIX_ENV, &sock_str),
                (MODEL_WIRE_MODE_ENV, "0660"),
            ]),
            true,
            &[OWNER_UUID.to_owned()],
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(ok660.socket_mode, 0o660);
        for bad_mode in ["0777", "0644", "600", " 0600", "0666", "rw"] {
            assert!(
                Settings::read(
                    &map_env(&[
                        (MODEL_WIRE_UNIX_ENV, &sock_str),
                        (MODEL_WIRE_MODE_ENV, bad_mode),
                    ]),
                    true,
                    &[OWNER_UUID.to_owned()],
                    None,
                )
                .is_err(),
                "expected mode {bad_mode:?} to fail"
            );
        }

        // Collision with NOEVIA_T3_UPSTREAM_UNIX rejected.
        assert!(Settings::read(
            &map_env(&[(MODEL_WIRE_UNIX_ENV, &up_str)]),
            true,
            &[OWNER_UUID.to_owned()],
            Some(&up_sock),
        )
        .is_err());

        // Multi-account allowlist without explicit account fails closed; explicit allowed succeeds; non-allowlisted fails.
        let two = vec![OWNER_UUID.to_owned(), SECOND_UUID.to_owned()];
        assert!(Settings::read(&map_env(&[(MODEL_WIRE_UNIX_ENV, &sock_str)]), true, &two, None).is_err());
        assert!(Settings::read(&map_env(&[(MODEL_WIRE_UNIX_ENV, &sock_str)]), true, &[], None).is_err());
        assert!(Settings::read(
            &map_env(&[
                (MODEL_WIRE_UNIX_ENV, &sock_str),
                (MODEL_WIRE_ACCOUNT_ENV, "33333333-3333-4333-8333-333333333333"),
            ]),
            true,
            &two,
            None,
        )
        .is_err());
        let picked = Settings::read(
            &map_env(&[
                (MODEL_WIRE_UNIX_ENV, &sock_str),
                (MODEL_WIRE_ACCOUNT_ENV, SECOND_UUID),
            ]),
            true,
            &two,
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(picked.account_id, SECOND_UUID);

        // Reject forbidden Diary/Novie/OpenCloud/ssh and malformed paths.
        let too_long = format!("/tmp/{}.sock", "a".repeat(105));
        for bad_path in [
            "relative.sock",
            "/tmp/../evil.sock",
            "/tmp//double.sock",
            "/tmp/bad%2esock",
            "/tmp/bad space.sock",
            "/tmp/bad\n.sock",
            "/var/lib/noevia-diary/mw.sock",
            "/tmp/diary-wire.sock",
            "/srv/novie/mw.sock",
            "/tmp/novie-home/mw.sock",
            "/tmp/OpenCloud-Drive/mw.sock",
            "/srv/agent/.ssh/agent.sock",
            "/tmp/ssh-wire.sock",
            &too_long,
        ] {
            assert!(
                Settings::read(
                    &map_env(&[(MODEL_WIRE_UNIX_ENV, bad_path)]),
                    true,
                    &[OWNER_UUID.to_owned()],
                    None,
                )
                .is_err(),
                "expected bad path {bad_path:?} to be rejected"
            );
        }

        // Verify t3_bridge::Settings::read rejects MODEL_WIRE_UNIX_ENV when bridge is disabled and on upstream collision.
        let key_path = write_0400_key(dir.path());
        let key_str = key_path.to_string_lossy().into_owned();
        assert!(crate::t3_bridge::Settings::read(&map_env(&[
            (crate::t3_bridge::ENABLE_ENV, "0"),
            (MODEL_WIRE_UNIX_ENV, &sock_str),
        ]))
        .is_err());
        assert!(crate::t3_bridge::Settings::read(&map_env(&[
            (crate::t3_bridge::ENABLE_ENV, "1"),
            (crate::t3_bridge::UPSTREAM_UNIX_ENV, &up_str),
            (crate::t3_bridge::SIGNING_KEY_FILE_ENV, &key_str),
            (crate::t3_bridge::ALLOWED_ACCOUNTS_ENV, OWNER_UUID),
            (MODEL_WIRE_UNIX_ENV, &up_str),
        ]))
        .is_err());
    }

    #[tokio::test]
    async fn bind_sets_0600_mode_and_refuses_non_socket_or_symlink() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, app, _db) = make_test_app(None);
        let sock_dir = tempfile::tempdir().unwrap();

        // Regular file must NOT be unlinked.
        let reg = sock_dir.path().join("reg.sock");
        std::fs::write(&reg, b"keep").unwrap();
        let err = start_with_settings(
            &app,
            Settings {
                socket_path: reg.clone(),
                account_id: OWNER_UUID.to_owned(),
                socket_mode: 0o600,
            },
        );
        assert!(err.is_err());
        assert_eq!(std::fs::read(&reg).unwrap(), b"keep");

        // Symlink must NOT be unlinked.
        let sym = sock_dir.path().join("sym.sock");
        std::os::unix::fs::symlink(&reg, &sym).unwrap();
        let err = start_with_settings(
            &app,
            Settings {
                socket_path: sym.clone(),
                account_id: OWNER_UUID.to_owned(),
                socket_mode: 0o600,
            },
        );
        assert!(err.is_err());
        assert!(std::fs::symlink_metadata(&sym)
            .unwrap()
            .file_type()
            .is_symlink());

        // Real socket binds with 0600 mode and cleans up on shutdown.
        let mw = sock_dir.path().join("mw.sock");
        let handle = start_with_settings(
            &app,
            Settings {
                socket_path: mw.clone(),
                account_id: OWNER_UUID.to_owned(),
                socket_mode: 0o600,
            },
        )
        .unwrap();
        let mode = std::fs::symlink_metadata(&mw).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        handle.shutdown();
        assert!(!mw.exists());

        // Stale socket is safely replaced and 0660 mode works.
        {
            let _stale = std::os::unix::net::UnixListener::bind(&mw).unwrap();
        }
        assert!(mw.exists());
        let handle660 = start_with_settings(
            &app,
            Settings {
                socket_path: mw.clone(),
                account_id: OWNER_UUID.to_owned(),
                socket_mode: 0o660,
            },
        )
        .unwrap();
        let mode660 = std::fs::symlink_metadata(&mw).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode660, 0o660);
        handle660.shutdown();
    }

    #[tokio::test]
    async fn unix_socket_models_and_strict_route_walls() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, app, _db) = make_test_app(None);
        let sock_dir = tempfile::tempdir().unwrap();
        let mw = sock_dir.path().join("mw.sock");
        let handle = start_with_settings(
            &app,
            Settings {
                socket_path: mw.clone(),
                account_id: OWNER_UUID.to_owned(),
                socket_mode: 0o600,
            },
        )
        .unwrap();
        let mode = std::fs::symlink_metadata(&mw).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        // GET /v1/models with spoofed headers still returns account roles with no file leak & no-store.
        let (st, head, body) = send_unix_http(
            &mw,
            b"GET /v1/models HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer fake\r\nCookie: sid=evil\r\nX-Noevia-Account: other\r\nX-Hermes-Session-Id: spoof\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(st, 200, "head={head} body={body}");
        assert!(head.to_ascii_lowercase().contains("cache-control: no-store"));
        assert!(!body.contains("qa-secret"), "leaked model filename: {body}");
        assert!(!body.contains(".gguf"), "leaked gguf extension: {body}");
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
        let ids: Vec<&str> = parsed["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["auto", "fast", "smart", "code", "vision"]);

        // Wrong method -> 405.
        let (st, _, _) = send_unix_http(
            &mw,
            b"DELETE /v1/models HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(st, 405);
        let (st, _, _) = send_unix_http(
            &mw,
            b"GET /v1/chat/completions HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(st, 405);

        // Diary / traversal paths -> 403; unknown non-Diary paths -> 404.
        for forbidden in ["/api/diary/list", "/v1/models/../diary"] {
            let req = format!(
                "GET {forbidden} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
            );
            let (st, _, _) = send_unix_http(&mw, req.as_bytes()).await;
            assert_eq!(st, 403, "expected 403 for {forbidden}");
        }
        for unknown in ["/api/auth/session", "/v1/embeddings", "/"] {
            let req = format!(
                "GET {unknown} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
            );
            let (st, _, _) = send_unix_http(&mw, req.as_bytes()).await;
            assert_eq!(st, 404, "expected 404 for {unknown}");
        }

        handle.shutdown();
    }

    #[tokio::test]
    async fn unix_socket_chat_completions_and_diary_taint_and_disabled_account() {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mock = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let hc = Arc::clone(&hits_srv);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let mut expected_len: Option<usize> = None;
                    let mut header_end: Option<usize> = None;
                    loop {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if header_end.is_none() {
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                let end = pos + 4;
                                header_end = Some(end);
                                let head = String::from_utf8_lossy(&buf[..pos]);
                                expected_len = head.lines().find_map(|line| {
                                    let (k, v) = line.split_once(':')?;
                                    k.trim()
                                        .eq_ignore_ascii_case("content-length")
                                        .then(|| v.trim().parse::<usize>().ok())
                                        .flatten()
                                });
                            }
                        }
                        if let Some(end) = header_end {
                            if buf.len() >= end + expected_len.unwrap_or(0) {
                                break;
                            }
                        }
                    }
                    let req = String::from_utf8_lossy(&buf);
                    hc.fetch_add(1, Ordering::SeqCst);
                    if req.contains("\"stream\":true") {
                        let sse = "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"model\":\"qa-secret-code.gguf\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\",\"reasoning_content\":\"secret\"}}]}\n\ndata: [DONE]\n\n";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                            sse.len()
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                    } else {
                        let payload = r#"{"id":"c1","object":"chat.completion","model":"qa-secret-code.gguf","timings":{"x":1},"choices":[{"index":0,"message":{"role":"assistant","content":"ok","reasoning_content":"hidden"}}],"usage":{"prompt_tokens":2,"completion_tokens":1}}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                            payload.len()
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                    }
                });
            }
        });

        let gate_url = format!("http://{addr}");
        let (dir, app, db) = make_test_app(Some(&gate_url));
        let sock_dir = tempfile::tempdir().unwrap();
        let mw = sock_dir.path().join("mw.sock");
        let handle = start_with_settings(
            &app,
            Settings {
                socket_path: mw.clone(),
                account_id: OWNER_UUID.to_owned(),
                socket_mode: 0o600,
            },
        )
        .unwrap();

        // 1. Non-JSON Content-Type -> 415.
        let payload = r#"{"model":"code","messages":[{"role":"user","content":"hi"}]}"#;
        let req_415 = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: localhost\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        );
        let (st, _, _) = send_unix_http(&mw, req_415.as_bytes()).await;
        assert_eq!(st, 415);
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        // 2. Oversized body (> 16 MiB) -> 413.
        let big_len = MAX_REQUEST_BODY_BYTES + 1;
        let mut req_big = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {big_len}\r\nConnection: close\r\n\r\n"
        )
        .into_bytes();
        req_big.resize(req_big.len() + big_len, b' ');
        let (st, _, _) = send_unix_http(&mw, &req_big).await;
        assert_eq!(st, 413);
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        // 3. Valid non-streaming POST /v1/chat/completions -> 200 scrubbed.
        let req_ok = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        );
        let (st, _, body) = send_unix_http(&mw, req_ok.as_bytes()).await;
        assert_eq!(st, 200, "body={body}");
        assert!(!body.contains("qa-secret-code"));
        assert!(!body.contains("hidden"));
        assert!(!body.contains("timings"));
        let val: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(val["model"], "code");
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        // 4. Valid streaming POST /v1/chat/completions -> 200 SSE scrubbed.
        let stream_payload = r#"{"model":"code","stream":true,"messages":[{"role":"user","content":"hi"}]}"#;
        let req_stream = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{stream_payload}",
            stream_payload.len()
        );
        let (st, head, body) = send_unix_http(&mw, req_stream.as_bytes()).await;
        assert_eq!(st, 200, "head={head} body={body}");
        assert!(head.to_ascii_lowercase().contains("text/event-stream"));
        assert!(body.contains("data: [DONE]"));
        assert!(!body.contains("qa-secret-code"));
        assert!(!body.contains("reasoning_content"));
        assert_eq!(hits.load(Ordering::SeqCst), 2);

        // 5. Disabled account -> 403 on BOTH GET /v1/models and POST /v1/chat/completions.
        db.execute(
            "UPDATE users SET disabled_at=1 WHERE id=?1",
            [OWNER_UUID],
        )
        .unwrap();
        let (st, _, _) = send_unix_http(
            &mw,
            b"GET /v1/models HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(st, 403);
        let (st, _, _) = send_unix_http(&mw, req_ok.as_bytes()).await;
        assert_eq!(st, 403);
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        db.execute(
            "UPDATE users SET disabled_at=NULL WHERE id=?1",
            [OWNER_UUID],
        )
        .unwrap();

        // 6. Diary-tainted account -> 403 on BOTH routes before calling gateway/gate.
        let now = crate::identity::now_ms();
        app.hermes_diary_bridge
            .test_set_tenant_taint_times_for_verification(
                &dir.path().join("data"),
                OWNER_UUID,
                now,
                now + 86_400_000,
            );
        let (st, _, body) = send_unix_http(
            &mw,
            b"GET /v1/models HTTP/1.1\r\nHost: localhost\r\nX-Hermes-Session-Id: spoof\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(st, 403, "tainted GET /v1/models body={body}");
        assert!(body.contains("diary_tainted_external_refused"));

        let (st, _, body) = send_unix_http(&mw, req_ok.as_bytes()).await;
        assert_eq!(st, 403, "tainted POST /v1/chat/completions body={body}");
        assert!(body.contains("diary_tainted_external_refused"));
        assert_eq!(hits.load(Ordering::SeqCst), 2, "gate hit while Diary-tainted");

        handle.shutdown();
        mock.abort();
    }

    #[tokio::test]
    async fn unix_socket_models_advertise_noevia_steer_only_for_eligible_local_models() {
        // Without llamacpp gate (Kind::None): no entry advertises noevia_steer.
        let (_dir_none, app_none, _db_none) = make_test_app(None);
        let sock_dir_none = tempfile::tempdir().unwrap();
        let mw_none = sock_dir_none.path().join("mw-none.sock");
        let h_none = start_with_settings(
            &app_none,
            Settings {
                socket_path: mw_none.clone(),
                account_id: OWNER_UUID.to_owned(),
                socket_mode: 0o600,
            },
        )
        .unwrap();
        let (st, _, body) = send_unix_http(
            &mw_none,
            b"GET /v1/models HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(st, 200);
        let parsed_none: serde_json::Value = serde_json::from_str(&body).unwrap();
        for item in parsed_none["data"].as_array().unwrap() {
            assert!(
                item.get("noevia_steer").is_none(),
                "non-llamacpp must not advertise noevia_steer: {item}"
            );
        }
        h_none.shutdown();

        // With llamacpp gate configured: eligible chat role entries advertise exact noevia_steer.
        let (_dir, app, _db) = make_test_app(Some("http://127.0.0.1:9"));
        let sock_dir = tempfile::tempdir().unwrap();
        let mw = sock_dir.path().join("mw-llama.sock");
        let handle = start_with_settings(
            &app,
            Settings {
                socket_path: mw.clone(),
                account_id: OWNER_UUID.to_owned(),
                socket_mode: 0o600,
            },
        )
        .unwrap();
        let (st, _, body) = send_unix_http(
            &mw,
            b"GET /v1/models HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(st, 200, "body={body}");
        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
        let expected_steer = serde_json::json!({
            "supported": true,
            "mode": "continue_final_message",
            "field": "reasoning_content",
            "single_loop_max": 1,
        });
        for item in parsed["data"].as_array().unwrap() {
            assert_eq!(item["noevia_steer"], expected_steer, "item={item}");
        }

        // Request tagged with novie_live_hermes, Diary, x-t3-*, or X-Original-Url header omits noevia_steer.
        for extra_hdr in [
            "X-Noevia-Profile: novie_live_hermes\r\n",
            "X-Noevia-Profile: novie%E2%80%8Blive_hermes\r\n",
            "X-Noevia-Scope: diary\r\n",
            "X-Noevia-Temp-Session: 1\r\n",
            "X-T3-Diary: 1\r\n",
            "X-T3-Scope: diary\r\n",
            "X-Original-Url: /api/diary\r\n",
        ] {
            let raw = format!(
                "GET /v1/models HTTP/1.1\r\nHost: localhost\r\n{extra_hdr}Connection: close\r\n\r\n"
            );
            let (st, _, body) = send_unix_http(&mw, raw.as_bytes()).await;
            assert_eq!(st, 200, "extra_hdr={extra_hdr}");
            let v: serde_json::Value = serde_json::from_str(&body).unwrap();
            for item in v["data"].as_array().unwrap() {
                assert!(
                    item.get("noevia_steer").is_none(),
                    "must omit noevia_steer for {extra_hdr}: {item}"
                );
            }
        }

        // Unit check on annotate_steer_capabilities: embed, provider:*, diary, novie_live_hermes excluded.
        let roles = js_json::JValue::Obj(vec![
            ("smart".into(), js_json::JValue::from("qa-smart.gguf")),
            (
                "fast".into(),
                js_json::JValue::from("provider:qa-row/qa-model"),
            ),
            ("code".into(), js_json::JValue::from("novie_live_hermes")),
            ("creative".into(), js_json::JValue::from("diary-local.gguf")),
        ]);
        let mut synthetic = serde_json::json!({
            "object": "list",
            "data": [
                {"id": "smart", "noevia": {"kind": "role", "capabilities": ["chat", "tools"]}},
                {"id": "fast", "noevia": {"kind": "role", "capabilities": ["chat", "tools"]}},
                {"id": "code", "noevia": {"kind": "role", "capabilities": ["chat", "tools"]}},
                {"id": "creative", "noevia": {"kind": "role", "capabilities": ["chat", "tools"]}},
                {"id": "embed", "noevia": {"kind": "role", "capabilities": ["embeddings"]}},
                {"id": "local:qa-ok", "noevia": {"kind": "local", "capabilities": ["chat", "tools"]}},
                {"id": "local:novie_live_hermes", "noevia": {"kind": "local", "capabilities": ["chat"]}},
                {"id": "local:novie:live:hermes", "noevia": {"kind": "local", "capabilities": ["chat"]}},
                {"id": "local:novie--live-hermes", "noevia": {"kind": "local", "capabilities": ["chat"]}},
                {"id": "local:diary-x", "noevia": {"kind": "local", "capabilities": ["chat"]}},
                {"id": "provider:r/m", "noevia": {"kind": "provider", "capabilities": ["chat"]}},
            ]
        });
        annotate_steer_capabilities(&roles, &mut synthetic);
        let list = synthetic["data"].as_array().unwrap();
        let has_steer = |id: &str| {
            list.iter()
                .find(|e| e["id"] == id)
                .unwrap()
                .get("noevia_steer")
                .is_some()
        };
        assert!(has_steer("smart"));
        assert!(has_steer("local:qa-ok"));
        for excluded in [
            "fast",
            "code",
            "creative",
            "embed",
            "local:novie_live_hermes",
            "local:novie:live:hermes",
            "local:novie--live-hermes",
            "local:diary-x",
            "provider:r/m",
        ] {
            assert!(!has_steer(excluded), "expected {excluded} excluded");
        }

        handle.shutdown();
    }

    #[tokio::test]
    async fn unix_socket_steer_loop_allowlist_and_hard_fences() {
        let hits = Arc::new(AtomicUsize::new(0));
        let last_body = Arc::new(std::sync::Mutex::new(String::new()));
        let hits_srv = Arc::clone(&hits);
        let body_srv = Arc::clone(&last_body);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mock = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let hc = Arc::clone(&hits_srv);
                let bc = Arc::clone(&body_srv);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let mut expected_len: Option<usize> = None;
                    let mut header_end: Option<usize> = None;
                    loop {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if header_end.is_none() {
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                let end = pos + 4;
                                header_end = Some(end);
                                let head = String::from_utf8_lossy(&buf[..pos]);
                                expected_len = head.lines().find_map(|line| {
                                    let (k, v) = line.split_once(':')?;
                                    k.trim()
                                        .eq_ignore_ascii_case("content-length")
                                        .then(|| v.trim().parse::<usize>().ok())
                                        .flatten()
                                });
                            }
                        }
                        if let Some(end) = header_end {
                            if buf.len() >= end + expected_len.unwrap_or(0) {
                                break;
                            }
                        }
                    }
                    let end = header_end.unwrap_or(buf.len());
                    let body_str = String::from_utf8_lossy(&buf[end..]).into_owned();
                    *bc.lock().unwrap() = body_str.clone();
                    hc.fetch_add(1, Ordering::SeqCst);
                    if body_str.contains("\"stream\":true") {
                        let sse = "data: {\"id\":\"c1\",\"object\":\"chat.completion.chunk\",\"model\":\"qa-secret-code.gguf\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\",\"reasoning_content\":\"secret\"}}]}\n\ndata: [DONE]\n\n";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                            sse.len()
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                    } else {
                        let payload = r#"{"id":"c1","object":"chat.completion","model":"qa-secret-code.gguf","choices":[{"index":0,"message":{"role":"assistant","content":"ok","reasoning_content":"hidden"}}],"usage":{"prompt_tokens":2,"completion_tokens":1}}"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                            payload.len()
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                    }
                });
            }
        });

        let gate_url = format!("http://{addr}");
        let (dir, app, _db) = make_test_app(Some(&gate_url));
        let sock_dir = tempfile::tempdir().unwrap();
        let mw = sock_dir.path().join("mw-steer.sock");
        let handle = start_with_settings(
            &app,
            Settings {
                socket_path: mw.clone(),
                account_id: OWNER_UUID.to_owned(),
                socket_mode: 0o600,
            },
        )
        .unwrap();

        let post = |headers: &str, payload: &str| {
            format!(
                "POST /v1/chat/completions HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                payload.len()
            )
        };

        let cont_payload = r#"{"model":"code","continue_final_message":"reasoning_content","messages":[{"role":"user","content":"hi"}]}"#;
        let plain_payload = r#"{"model":"code","messages":[{"role":"user","content":"hi"}]}"#;

        // 1. Default non-steer path: continue_final_message is NOT forwarded.
        let (st, _, _) = send_unix_http(&mw, post("", cont_payload).as_bytes()).await;
        assert_eq!(st, 200);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert!(!last_body.lock().unwrap().contains("continue_final_message"));

        // 2. Valid single-loop steer headers + "continue_final_message": "reasoning_content" -> forwarded!
        let valid_hdrs =
            "X-Noevia-Steer-Loop: 1\r\nX-Noevia-Steer-Mode: continue_final_message\r\n";
        let (st, _, resp_body) =
            send_unix_http(&mw, post(valid_hdrs, cont_payload).as_bytes()).await;
        assert_eq!(st, 200, "body={resp_body}");
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        let upstream_json: serde_json::Value =
            serde_json::from_str(&last_body.lock().unwrap()).unwrap();
        assert_eq!(
            upstream_json["continue_final_message"],
            "reasoning_content"
        );
        // Response reasoning_content remains scrubbed.
        assert!(!resp_body.contains("hidden"));

        // 3. Valid streaming steer request -> forwards continue_final_message, scrubs reasoning_content.
        let stream_cont_payload = r#"{"model":"code","stream":true,"continue_final_message":"reasoning_content","messages":[{"role":"user","content":"hi"}]}"#;
        let (st, head, sse_body) =
            send_unix_http(&mw, post(valid_hdrs, stream_cont_payload).as_bytes()).await;
        assert_eq!(st, 200, "head={head} body={sse_body}");
        assert!(head.to_ascii_lowercase().contains("text/event-stream"));
        assert!(sse_body.contains("data: [DONE]"));
        assert!(!sse_body.contains("reasoning_content"));
        assert!(!sse_body.contains("qa-secret-code"));
        let upstream_stream: serde_json::Value =
            serde_json::from_str(&last_body.lock().unwrap()).unwrap();
        assert_eq!(upstream_stream["continue_final_message"], "reasoning_content");
        assert_eq!(hits.load(Ordering::SeqCst), 3);

        // 4. Valid interrupt_restart without continue_final_message -> 200, field omitted.
        let restart_hdrs = "X-Noevia-Steer-Loop: 1\r\nX-Noevia-Steer-Mode: interrupt_restart\r\n";
        let (st, _, _) = send_unix_http(&mw, post(restart_hdrs, plain_payload).as_bytes()).await;
        assert_eq!(st, 200);
        assert_eq!(hits.load(Ordering::SeqCst), 4);
        assert!(!last_body.lock().unwrap().contains("continue_final_message"));

        // 5. Invalid loop cap / duplicate / bad mode / bad continue_final_message -> 400, zero upstream hits.
        let bad_cases = [
            (
                "X-Noevia-Steer-Loop: 2\r\nX-Noevia-Steer-Mode: continue_final_message\r\n",
                cont_payload,
            ),
            (
                "X-Noevia-Steer-Loop: 0\r\nX-Noevia-Steer-Mode: continue_final_message\r\n",
                cont_payload,
            ),
            (
                "X-Noevia-Steer-Loop: 1\r\nx-noevia-steer-loop: 1\r\nX-Noevia-Steer-Mode: continue_final_message\r\n",
                cont_payload,
            ),
            (
                "X-Noevia-Steer-Loop: abc\r\nX-Noevia-Steer-Mode: continue_final_message\r\n",
                cont_payload,
            ),
            (
                "X-Noevia-Steer-Loop: 1\r\nX-Noevia-Steer-Mode: bogus\r\n",
                cont_payload,
            ),
            (
                "X-Noevia-Steer-Loop: 1\r\n",
                cont_payload,
            ),
            (
                "X-Noevia-Steer-Mode: continue_final_message\r\n",
                cont_payload,
            ),
            (
                valid_hdrs,
                r#"{"model":"code","continue_final_message":"content","messages":[{"role":"user","content":"hi"}]}"#,
            ),
            (
                valid_hdrs,
                r#"{"model":"code","continue_final_message":true,"messages":[{"role":"user","content":"hi"}]}"#,
            ),
            (restart_hdrs, cont_payload),
        ];
        for (hdrs, payload) in bad_cases {
            let (st, _, b) = send_unix_http(&mw, post(hdrs, payload).as_bytes()).await;
            assert_eq!(
                st, 400,
                "expected 400 for hdrs={hdrs:?} payload={payload} body={b}"
            );
        }
        assert_eq!(hits.load(Ordering::SeqCst), 4, "upstream hit on invalid steer");

        // 6. Hard fence: novie_live_hermes header/caller/profile tag -> 403 (even over 415 Content-Type).
        for novie_hdr in [
            "X-Noevia-Profile: novie_live_hermes\r\n",
            "X-Noevia-Profile: novie:live:hermes\r\n",
            "X-Caller: novie-live-hermes\r\n",
            "X-Target-Runtime: novie_live_hermes\r\n",
        ] {
            let combined = format!("{valid_hdrs}{novie_hdr}");
            let (st, _, b) = send_unix_http(&mw, post(&combined, cont_payload).as_bytes()).await;
            assert_eq!(st, 403, "expected 403 for {novie_hdr}: {b}");
            assert!(b.contains("novie_live_runtime_locked"));
        }
        let req_403_over_415 = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: localhost\r\nContent-Type: text/plain\r\nX-Target-Runtime: novie_live_hermes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{cont_payload}",
            cont_payload.len()
        );
        let (st, _, b) = send_unix_http(&mw, req_403_over_415.as_bytes()).await;
        assert_eq!(st, 403, "expected 403 over 415: {b}");
        assert_eq!(hits.load(Ordering::SeqCst), 4);

        // 7. Hard fence: Diary / temporary-session / x-t3-* / X-Original-Url header -> 403 (even if steer header malformed).
        for diary_hdr in [
            "X-Noevia-Diary: 1\r\n",
            "X-Noevia-Scope: diary\r\n",
            "X-Noevia-Temp-Session: 1\r\n",
            "X-Hermes-Session-Scope: temporary\r\n",
            "X-T3-Diary: 1\r\n",
            "X-T3-Scope: diary\r\n",
            "X-T3-Session-Scope: temporary\r\n",
            "X-Original-Url: /api/diary\r\n",
            "X-Forwarded-Uri: /diary\r\n",
        ] {
            let combined = format!("X-Noevia-Steer-Loop: 2\r\n{diary_hdr}");
            let (st, _, b) = send_unix_http(&mw, post(&combined, cont_payload).as_bytes()).await;
            assert_eq!(st, 403, "expected 403 for {diary_hdr}: {b}");
            assert!(b.contains("diary_tainted_external_refused"));
        }
        assert_eq!(hits.load(Ordering::SeqCst), 4);

        // 8. strip_spoof_headers removes x-noevia-steer-* headers.
        let mut spoof = HeaderMap::new();
        spoof.insert("x-noevia-steer-loop", axum::http::HeaderValue::from_static("1"));
        spoof.insert(
            "x-noevia-steer-mode",
            axum::http::HeaderValue::from_static("continue_final_message"),
        );
        strip_spoof_headers(&mut spoof);
        assert!(spoof.is_empty(), "expected steer headers stripped: {spoof:?}");

        // 9. Hard fence: Diary-tainted account + valid steer headers -> 403, zero upstream hits.
        let now = crate::identity::now_ms();
        app.hermes_diary_bridge
            .test_set_tenant_taint_times_for_verification(
                &dir.path().join("data"),
                OWNER_UUID,
                now,
                now + 86_400_000,
            );
        let (st, _, b) = send_unix_http(&mw, post(valid_hdrs, cont_payload).as_bytes()).await;
        assert_eq!(st, 403, "body={b}");
        assert!(b.contains("diary_tainted_external_refused"));
        assert_eq!(hits.load(Ordering::SeqCst), 4);

        handle.shutdown();
        mock.abort();

        // 10. Non-llamacpp engine rejects continue_final_message steer mode with 400 steer_unsupported_engine.
        let (_dir_none, app_none, _db_none) = make_test_app(None);
        let sock_none = tempfile::tempdir().unwrap();
        let mw_none = sock_none.path().join("mw-none-steer.sock");
        let h_none = start_with_settings(
            &app_none,
            Settings {
                socket_path: mw_none.clone(),
                account_id: OWNER_UUID.to_owned(),
                socket_mode: 0o600,
            },
        )
        .unwrap();
        let (st, _, b) = send_unix_http(&mw_none, post(valid_hdrs, cont_payload).as_bytes()).await;
        assert_eq!(st, 400, "body={b}");
        assert!(b.contains("steer_unsupported_engine"));
        h_none.shutdown();
    }
}
