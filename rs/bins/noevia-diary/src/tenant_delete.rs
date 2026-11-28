//! Diary S2: native `DELETE /api/internal/tenant` behind strict `DIARY_RUST_TENANT_DELETE=1`.
//!
//! Clean-room Rust implementation from the Diary S2 contract and security invariants:
//! - Strict switch parsing: unset / `""` / `"0"` = OFF (default, byte-identical forwarding to
//!   Python); `"1"` = ON; any other value (including non-UTF-8) refuses startup immediately with
//!   exit code 2 without echoing the invalid value.
//! - Auth (`DIARY_AUTH_TOKEN`), strict UUID validation (`X-Cowork-User-ID`), and tenant assertion
//!   (`DIARY_TENANT_KEY`) run before touching any per-tenant lock, gate, or filesystem path.
//! - Mixed-mode safety: in `--main` mode, native deletion handles tenants whose writer slot is
//!   owned by this process (`DIARY_RUST_WRITES` covers the tenant, e.g. `*` or that UUID). Any
//!   non-writer tenant falls through to the Python child so Python's own locks govern it.
//! - Deadlock-free forward drain (`DeleteGate`): blocks new forwards to the Python child for the
//!   target tenant and waits for any already in-flight child request (including streaming response
//!   bodies such as SSE `/v1/chat/completions`) to reach EOF or drop BEFORE taking the writer slot.
//! - Exclusive writer serialization (`Writers::acquire_delete_lock`): waits for any in-flight Rust
//!   write/backup/reindex/embedding pass or Python background writer lease.
//! - Backup-effect guard (`backup::pending(&root)`): an unsettled backup pauses deletion with 503
//!   WITHOUT tombstoning, evicting state, or removing any data.
//! - Durable tombstone-before-unlink: persists the 24h tombstone outside `users/<uid>`
//!   (`data_root/tenant-tombstones.db`, reloaded and pruned at startup), sets the in-memory write
//!   and lease fence, evicts all Rust tenant state (`sessions`, `recovered`, `front` stamp,
//!   `native_writes`), and tells the Python child to evict/close its state (`_tenant_states`,
//!   `SESSIONS`, `_backup_backends`, `_deleted_tenants`) BEFORE removing `data_root/users/<uid>`.
//! - Removes ONLY `data_root/users/<uid>` (never follows symlinks, never touches sibling tenants).
//! - Idempotent on already-deleted or never-existent UUIDs (`200 {"ok":true}`).
//! - Partial-failure fail-closed: on persistence, child-eviction, or non-NotFound I/O removal
//!   error, keeps the 24h tombstone active (persisted across restarts; subsequent accesses return
//!   410), logs only safe error categories (never paths/secrets/content), and returns
//!   `500 {"error":"tenant deletion incomplete"}` so callers can retry idempotently.

use crate::front::{self, Front};
use crate::server::{self, App};
use crate::write::{Refused, Writers};
use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, Request, Response};
use http_body_util::BodyExt;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// Strict switch enabling native `DELETE /api/internal/tenant` in main mode (`DIARY_MAIN=rust`).
pub const SWITCH: &str = "DIARY_RUST_TENANT_DELETE";

/// Internal header marking a parent-initiated Python child tenant eviction call.
/// Stripped from all client requests by `front::public` (`x-noevia-diary-*`).
pub const EVICT_HEADER: &str = "x-noevia-diary-evict";

/// SQLite file under `data_root` (outside `users/<uid>`) persisting 24h native tombstones.
pub const TOMBSTONE_DB_FILE: &str = "tenant-tombstones.db";

/// Upper bound waiting for the Python child to evict/close a deleted tenant's state.
const CHILD_EVICT_TIMEOUT: Duration = Duration::from_secs(15);

/// Error message for any invalid `DIARY_RUST_TENANT_DELETE` value (never echoes the value).
pub const INVALID_SWITCH_MSG: &str =
    "invalid DIARY_RUST_TENANT_DELETE value (expected unset, empty, 0, or 1)";

/// Strict parser for `DIARY_RUST_TENANT_DELETE`.
/// Accepts only `None`, `Some("")`, `Some("0")` (off) or `Some("1")` (on).
pub fn parse_switch(raw: Option<&str>) -> Result<bool, &'static str> {
    match raw {
        None | Some("") | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(INVALID_SWITCH_MSG),
    }
}

/// Strict `OsStr` parser for `DIARY_RUST_TENANT_DELETE`. Non-UTF-8 values are rejected without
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

/// Read and strictly validate `DIARY_RUST_TENANT_DELETE` from the process environment.
/// Non-UTF-8 values are rejected without echoing them.
pub fn from_env() -> Result<bool, &'static str> {
    parse_switch_os(std::env::var_os(SWITCH).as_deref())
}

// ------------------------------------------------------------------ per-tenant forward/delete gate

#[derive(Default)]
struct GateState {
    /// Count of requests currently forwarded to the Python child per tenant UUID (including open
    /// streamed response bodies).
    in_flight: HashMap<String, usize>,
    /// Tenants currently undergoing native deletion (blocks new child forwards until resolved).
    deleting: HashSet<String>,
}

/// Coordinates per-tenant child forwards with native `DELETE /api/internal/tenant`.
///
/// Lock order (deadlock-free): `DeleteGate` drain runs BEFORE `Writers::acquire_delete_lock`, so
/// an in-flight forwarded Python request (including streamed `/v1/chat/completions`) that needs
/// `POST /internal/lease` can acquire its lease and finish cleanly while no new forwards for that
/// tenant can start.
#[derive(Default)]
pub struct DeleteGate {
    state: Mutex<GateState>,
    notify: Notify,
}

/// Outcome of attempting to enter a child forward for a tenant.
pub enum ForwardSlot {
    /// Safe to forward to the Python child; hold the guard until the response body reaches EOF or
    /// is dropped.
    Allowed(ForwardGuard),
    /// The tenant has been deleted natively (24h tombstone active); never forward to the child.
    Deleted,
    /// A concurrent deletion held the gate past `wait`.
    Busy,
}

/// Owned RAII guard for one in-flight forwarded request to the Python child. Held inside the
/// wrapped response body stream so streaming responses (SSE) remain counted until EOF or drop.
pub struct ForwardGuard {
    front: Arc<Front>,
    uid: String,
}

impl Drop for ForwardGuard {
    fn drop(&mut self) {
        let gate = self.front.delete_gate();
        let drained = {
            let mut state = gate.state.lock().unwrap_or_else(|e| e.into_inner());
            match state.in_flight.get_mut(&self.uid) {
                Some(count) if *count > 1 => {
                    *count -= 1;
                    false
                }
                Some(_) => {
                    state.in_flight.remove(&self.uid);
                    true
                }
                None => true,
            }
        };
        if drained {
            gate.notify.notify_waiters();
        }
    }
}

/// RAII guard marking a tenant as actively deleting; owns an `Arc<Front>` so it can live inside
/// a detached deletion task.
pub struct DeleteGateGuard {
    front: Arc<Front>,
    uid: String,
}

impl Drop for DeleteGateGuard {
    fn drop(&mut self) {
        {
            let mut state = self
                .front
                .delete_gate()
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            state.deleting.remove(&self.uid);
        }
        self.front.delete_gate().notify.notify_waiters();
    }
}

impl DeleteGate {
    #[cfg(test)]
    pub(crate) fn in_flight_count(&self, uid: &str) -> usize {
        let uid = uid.to_ascii_lowercase();
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .in_flight
            .get(&uid)
            .copied()
            .unwrap_or(0)
    }

    /// Enter a child forward for `uid`. Waits if a native deletion of `uid` is currently in flight
    /// (so if deletion succeeds this request sees `Deleted` and gets 410 without reaching Python;
    /// if deletion fails closed with 503, this request proceeds normally).
    pub async fn enter_forward(
        front: &Arc<Front>,
        uid: &str,
        writers: &Writers,
        wait: Option<Duration>,
    ) -> ForwardSlot {
        let uid = uid.to_ascii_lowercase();
        let gate = front.delete_gate();
        let deadline = wait.map(|w| Instant::now() + w);
        loop {
            let notified = gate.notify.notified();
            tokio::pin!(notified);
            {
                let mut state = gate.state.lock().unwrap_or_else(|e| e.into_inner());
                if writers.is_deleted_natively(&uid) {
                    return ForwardSlot::Deleted;
                }
                if !state.deleting.contains(&uid) {
                    *state.in_flight.entry(uid.clone()).or_insert(0) += 1;
                    return ForwardSlot::Allowed(ForwardGuard {
                        front: front.clone(),
                        uid,
                    });
                }
                // Register waiter BEFORE releasing mutex to avoid missed wakeups.
                notified.as_mut().enable();
            }
            match deadline {
                None => notified.await,
                Some(at) => {
                    let left = at.saturating_duration_since(Instant::now());
                    if left.is_zero() || tokio::time::timeout(left, notified).await.is_err() {
                        return ForwardSlot::Busy;
                    }
                }
            }
        }
    }

    /// Block new child forwards for `uid` and wait for any already in-flight child forwards
    /// (including active response body streams) to finish before native deletion acquires the
    /// writer slot.
    pub async fn begin_delete(
        front: &Arc<Front>,
        uid: &str,
        wait: Option<Duration>,
    ) -> Result<DeleteGateGuard, Refused> {
        let uid = uid.to_ascii_lowercase();
        let gate = front.delete_gate();
        let deadline = wait.map(|w| Instant::now() + w);
        // Phase 1: serialize concurrent native DELETE requests for the same tenant.
        let guard = loop {
            let notified = gate.notify.notified();
            tokio::pin!(notified);
            {
                let mut state = gate.state.lock().unwrap_or_else(|e| e.into_inner());
                if state.deleting.insert(uid.clone()) {
                    break DeleteGateGuard {
                        front: front.clone(),
                        uid: uid.clone(),
                    };
                }
                notified.as_mut().enable();
            }
            match deadline {
                None => notified.await,
                Some(at) => {
                    let left = at.saturating_duration_since(Instant::now());
                    if left.is_zero() || tokio::time::timeout(left, notified).await.is_err() {
                        return Err(Refused::Busy);
                    }
                }
            }
        };
        // Phase 2: drain any already in-flight child forwards for `uid`.
        loop {
            let notified = gate.notify.notified();
            tokio::pin!(notified);
            {
                let state = gate.state.lock().unwrap_or_else(|e| e.into_inner());
                if state.in_flight.get(&uid).copied().unwrap_or(0) == 0 {
                    return Ok(guard);
                }
                notified.as_mut().enable();
            }
            match deadline {
                None => notified.await,
                Some(at) => {
                    let left = at.saturating_duration_since(Instant::now());
                    if left.is_zero() || tokio::time::timeout(left, notified).await.is_err() {
                        drop(guard);
                        return Err(Refused::Busy);
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ tombstone & auth contract

/// True for the service-wide `/api/internal/embedding` endpoint (Python `_embedding_guard`:
/// never tenant-scoped; rejects any `X-Cowork-User-ID` with 400 rather than 410).
pub(crate) fn is_service_wide_embedding(method: &Method, path: &str) -> bool {
    (*method == Method::GET || *method == Method::POST) && path == "/api/internal/embedding"
}

/// Route-accurate 401 Unauthorized response matching `diary/agent/app.py`.
pub(crate) fn unauthorized(method: &Method, path: &str) -> Response<Body> {
    if *method == Method::POST && path == "/v1/chat/completions" {
        return server::json_response(
            401,
            &json!({ "error": { "message": "unauthorized", "type": "auth_error" } }),
        );
    }
    let detail_401 = server::route(method, path).is_some_and(server::Route::d4b)
        || matches!(
            path,
            "/api/storage-backup"
                | "/api/storage-import"
                | "/api/workspace-trash"
                | "/api/workspace-ops"
                | "/api/workspace-import"
                | "/api/local-exchange"
        );
    if detail_401 {
        server::detail(401, "unauthorized")
    } else {
        server::error(401, "unauthorized")
    }
}

/// Answer a request naming a tenant that was deleted natively within the 24h tombstone window.
///
/// Security & contract invariants:
/// - Authenticates FIRST so unauthenticated callers get 401 and never learn deletion state.
/// - `GET /api/health` returns probe-level 200 without tenant detail (matching Python's
///   `api_health`, including when `app.models` is `None`), never forwarding to Python and never
///   recreating `users/<uid>`.
/// - All other routes return `410 {"detail":"tenant deleted"}` without touching Python or disk.
pub async fn tombstone_response(
    app: &Arc<App>,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    asserted: bool,
) -> Response<Body> {
    match server::check_auth(app, headers) {
        Ok(true) => {}
        Ok(false) => return unauthorized(method, path),
        Err(()) => return server::internal_error(),
    }
    if *method == Method::GET && path == "/api/health" {
        let h = if let Some(models) = app.models.as_ref() {
            crate::health::health(&app.http, models, !app.auth_token.is_empty()).await
        } else {
            let configured = if app.llm_main.chat_model.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::Value::String(app.llm_main.chat_model.clone())
            };
            crate::health::Health {
                ok: true,
                auth_required: !app.auth_token.is_empty(),
                model: configured.clone(),
                model_configured: configured,
                model_source: "configured",
                model_warnings: Vec::new(),
            }
        };
        return server::json_response(200, &h);
    }
    if !app.tenant_key.is_empty() && !asserted {
        return server::detail(401, "tenant assertion required");
    }
    server::detail(410, "tenant deleted")
}

// ------------------------------------------------------------------ Python child eviction

async fn evict_child_tenant(front: &Front, uid: &str) -> Result<(), &'static str> {
    let url = format!(
        "http://127.0.0.1:{}/internal/tenant/evict?tenant={uid}",
        front.child_port
    );
    let uri = url
        .parse::<axum::http::Uri>()
        .map_err(|_| "invalid child uri")?;
    let mut req = Request::new(Body::empty());
    *req.method_mut() = Method::POST;
    *req.uri_mut() = uri;
    if let Ok(v) = HeaderValue::from_str(&front.secret) {
        req.headers_mut().insert(front::PARENT_HEADER, v);
    }
    req.headers_mut()
        .insert(EVICT_HEADER, HeaderValue::from_static("1"));
    let resp = tokio::time::timeout(CHILD_EVICT_TIMEOUT, front.http().request(req))
        .await
        .map_err(|_| "timeout")?
        .map_err(|e| {
            if e.is_connect() {
                "connect"
            } else {
                "transport"
            }
        })?;
    let status = resp.status();
    let _ = tokio::time::timeout(CHILD_EVICT_TIMEOUT, resp.into_body().collect()).await;
    if status.as_u16() == 200 {
        Ok(())
    } else {
        Err("non-200")
    }
}

// ------------------------------------------------------------------ filesystem removal

fn remove_tenant_root(root: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(root) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
        Ok(meta) => {
            if meta.file_type().is_symlink() || meta.is_file() {
                match std::fs::remove_file(root) {
                    Ok(()) => return Ok(()),
                    Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
                    Err(e) => return Err(e),
                }
            }
        }
    }
    match std::fs::remove_dir_all(root) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

// ------------------------------------------------------------------ route handler

/// Close and drop the tenant's cached S5a legacy-storage states off the async runtime.
async fn evict_legacy_states(app: &Arc<App>, uid: &str) {
    let app_ev = app.clone();
    let uid_ev = uid.to_owned();
    let _ = tokio::task::spawn_blocking(move || app_ev.legacy_tenants.evict_tenant(&uid_ev)).await;
}

/// `DELETE /api/internal/tenant` forwarded to Python (`DIARY_RUST_TENANT_DELETE=0` with
/// `DIARY_RUST_LEGACY_STORAGE=1`): close the tenant's cached legacy states first so none can commit
/// into the deleted corpus. Only for an authenticated, well-formed request (Python answers the rest).
pub async fn evict_legacy_before_forward(app: &Arc<App>, headers: &HeaderMap, asserted: bool) {
    if !matches!(server::check_auth(app, headers), Ok(true)) {
        return;
    }
    let raw_uid = server::header(headers, "x-cowork-user-id");
    if !server::is_uuid(&raw_uid) || (!app.tenant_key.is_empty() && !asserted) {
        return;
    }
    evict_legacy_states(app, &raw_uid.to_ascii_lowercase()).await;
}

/// Handle `DELETE /api/internal/tenant` natively (main mode with `DIARY_RUST_TENANT_DELETE=1`).
///
/// Returns `None` when the tenant is NOT a native writer (`DIARY_RUST_WRITES` does not cover `uid`
/// and the tenant was not already deleted natively): `front::public` then forwards the request to
/// the Python child so Python's own locks govern that tenant.
pub async fn handle(
    front: &Arc<Front>,
    app: &Arc<App>,
    headers: &HeaderMap,
    asserted: bool,
) -> Option<Response<Body>> {
    match server::check_auth(app, headers) {
        Ok(true) => {}
        Ok(false) => return Some(server::error(401, "unauthorized")),
        Err(()) => return Some(server::internal_error()),
    }
    let raw_uid = server::header(headers, "x-cowork-user-id");
    if !server::is_uuid(&raw_uid) {
        return Some(server::error(400, "invalid user"));
    }
    if !app.tenant_key.is_empty() && !asserted {
        return Some(server::error(401, "tenant assertion required"));
    }
    let uid = raw_uid.to_ascii_lowercase();
    if !front.is_writer(&uid) && !app.writers.is_deleted_natively(&uid) {
        evict_legacy_states(app, &uid).await;
        return None;
    }
    let gate_guard = match DeleteGate::begin_delete(front, &uid, app.write_wait).await {
        Ok(g) => g,
        Err(Refused::Busy) => return Some(server::reply(crate::workspace::Reply::Busy)),
        Err(Refused::Fenced) => return Some(server::detail(410, "tenant deleted")),
    };
    let front2 = front.clone();
    let app2 = app.clone();
    // Detached task: dropping the HTTP future cannot interrupt an in-flight delete, and both
    // `_gate` and `_slot` stay held until tombstone persistence, Python child eviction, and
    // filesystem cleanup finish.
    let resp = tokio::spawn(async move {
        let _gate = gate_guard;
        let app_slot = app2.clone();
        let uid_slot = uid.clone();
        let _slot = match tokio::task::spawn_blocking(move || {
            app_slot
                .writers
                .acquire_delete_lock(&uid_slot, app_slot.write_wait)
        })
        .await
        {
            Ok(Ok(slot)) => slot,
            Ok(Err(Refused::Busy)) | Err(_) => return server::reply(crate::workspace::Reply::Busy),
            Ok(Err(Refused::Fenced)) => return server::detail(410, "tenant deleted"),
        };

        let root = app2.data_root.join("users").join(&uid);
        let root_check = root.clone();
        // Check backup-effect guard BEFORE tombstoning, evicting, or removing any state.
        match tokio::task::spawn_blocking(move || crate::backup::pending(&root_check)).await {
            Ok(true) => return crate::backup::uncertain(),
            Ok(false) => {}
            Err(_) => return server::internal_error(),
        }

        // Persist + publish 24h tombstone & write/lease fence and evict all in-memory Rust state
        // BEFORE child eviction and unlink.
        let app_mark = app2.clone();
        let uid_mark = uid.clone();
        let mark_res =
            tokio::task::spawn_blocking(move || app_mark.writers.mark_deleted_natively(&uid_mark))
                .await;
        app2.sessions.forget_tenant(&uid);
        // `evict_tenant` waits on each state's `write_lock` (an in-flight write may hold it for a
        // storage round trip): never block the async runtime on it.
        evict_legacy_states(&app2, &uid).await;
        front2.forget(&uid);
        crate::recovery::forget(&app2, &uid);
        app2.writers.forget_native_writes(&uid);
        match mark_res {
            Ok(Ok(())) => {}
            Ok(Err(_)) | Err(_) => {
                eprintln!("noevia-diary: tenant tombstone persistence failed");
                return server::error(500, "tenant deletion incomplete");
            }
        }

        // Tell the Python child to mark `_deleted_tenants`, drop `SESSIONS` / `_backup_backends`,
        // and close cached tenant states (`_close_state`) BEFORE unlinking `users/<uid>`.
        // In standalone mode (S6), there is no Python child process.
        if !front2.is_standalone() {
            if let Err(kind) = evict_child_tenant(&front2, &uid).await {
                eprintln!("noevia-diary: child tenant eviction failed ({kind})");
                return server::error(500, "tenant deletion incomplete");
            }
        }

        let root_rm = root.clone();
        match tokio::task::spawn_blocking(move || remove_tenant_root(&root_rm)).await {
            Ok(Ok(())) => server::json_response(200, &json!({ "ok": true })),
            Ok(Err(e)) => {
                eprintln!(
                    "noevia-diary: tenant root removal incomplete (io error kind: {:?})",
                    e.kind()
                );
                server::error(500, "tenant deletion incomplete")
            }
            Err(_) => server::internal_error(),
        }
    })
    .await
    .unwrap_or_else(|_| server::internal_error());
    Some(resp)
}

#[cfg(test)]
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
            "secret-token",
        ] {
            assert_eq!(parse_switch(Some(bad)), Err(INVALID_SWITCH_MSG));
            assert!(!INVALID_SWITCH_MSG.contains("secret-token"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn strict_switch_rejects_non_utf8_os_string_without_echoing() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let bad = OsString::from_vec(vec![b'1', 0xff, 0xfe]);
        assert_eq!(parse_switch_os(Some(&bad)), Err(INVALID_SWITCH_MSG));
    }
}
