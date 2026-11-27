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
//!   target tenant and waits for any already in-flight child request to finish BEFORE taking the
//!   writer slot (so an in-flight child request waiting on `POST /internal/lease` can finish and
//!   cannot recreate `users/<uid>` after removal).
//! - Exclusive writer serialization (`Writers::with_delete_lock`): waits for any in-flight Rust
//!   write/backup/reindex/embedding pass or Python background writer lease.
//! - Backup-effect guard (`backup::pending(&root)`): an unsettled backup pauses deletion with 503
//!   WITHOUT tombstoning, evicting state, or removing any data.
//! - Tombstone-before-unlink: publishes the 24h tombstone & write fence and evicts all in-memory
//!   Rust tenant state (`sessions`, `recovered`, `front` stamp, `native_writes`) BEFORE removing
//!   `data_root/users/<uid>`.
//! - Removes ONLY `data_root/users/<uid>` (never follows symlinks, never touches sibling tenants).
//! - Idempotent on already-deleted or never-existent UUIDs (`200 {"ok":true}`).
//! - Partial-failure fail-closed: on genuine non-NotFound I/O removal error, keeps the tombstone
//!   active (subsequent accesses return 410), logs only `ErrorKind` (never paths/secrets/content),
//!   and returns `500 {"error":"tenant deletion incomplete"}` so callers can retry idempotently.

use crate::front::Front;
use crate::server::{self, App};
use crate::write::{Refused, Writers};
use axum::body::Body;
use axum::http::{HeaderMap, Method, Response};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// Strict switch enabling native `DELETE /api/internal/tenant` in main mode (`DIARY_MAIN=rust`).
pub const SWITCH: &str = "DIARY_RUST_TENANT_DELETE";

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

/// Read and strictly validate `DIARY_RUST_TENANT_DELETE` from the process environment.
/// Non-UTF-8 values are rejected without echoing them.
pub fn from_env() -> Result<bool, &'static str> {
    match std::env::var_os(SWITCH) {
        None => Ok(false),
        Some(v) => match v.to_str() {
            Some(s) => parse_switch(Some(s)),
            None => Err(INVALID_SWITCH_MSG),
        },
    }
}

// ------------------------------------------------------------------ per-tenant forward/delete gate

#[derive(Default)]
struct GateState {
    /// Count of requests currently forwarded to the Python child per tenant UUID.
    in_flight: HashMap<String, usize>,
    /// Tenants currently undergoing native deletion (blocks new child forwards until resolved).
    deleting: HashSet<String>,
}

/// Coordinates per-tenant child forwards with native `DELETE /api/internal/tenant`.
///
/// Lock order (deadlock-free): `DeleteGate` drain runs BEFORE `Writers::with_delete_lock`, so an
/// in-flight forwarded Python request that needs `POST /internal/lease` can acquire its lease and
/// finish cleanly while no new forwards for that tenant can start.
#[derive(Default)]
pub struct DeleteGate {
    state: Mutex<GateState>,
    notify: Notify,
}

/// Outcome of attempting to enter a child forward for a tenant.
pub enum ForwardSlot<'a> {
    /// Safe to forward to the Python child; hold the guard until the child finishes responding.
    Allowed(ForwardGuard<'a>),
    /// The tenant has been deleted natively (24h tombstone active); never forward to the child.
    Deleted,
    /// A concurrent deletion held the gate past `wait`.
    Busy,
}

/// RAII guard for one in-flight forwarded request to the Python child.
pub struct ForwardGuard<'a> {
    gate: &'a DeleteGate,
    uid: String,
}

impl Drop for ForwardGuard<'_> {
    fn drop(&mut self) {
        let drained = {
            let mut state = self.gate.state.lock().unwrap_or_else(|e| e.into_inner());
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
            self.gate.notify.notify_waiters();
        }
    }
}

/// RAII guard marking a tenant as actively deleting; owns an `Arc<Front>` so it can live inside
/// a detached `spawn_blocking` deletion task.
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
    /// Enter a child forward for `uid`. Waits if a native deletion of `uid` is currently in flight
    /// (so if deletion succeeds this request sees `Deleted` and gets 410 without reaching Python;
    /// if deletion fails closed with 503, this request proceeds normally).
    pub async fn enter_forward<'a>(
        &'a self,
        uid: &str,
        writers: &Writers,
        wait: Option<Duration>,
    ) -> ForwardSlot<'a> {
        let deadline = wait.map(|w| Instant::now() + w);
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if writers.is_deleted_natively(uid) {
                    return ForwardSlot::Deleted;
                }
                if !state.deleting.contains(uid) {
                    *state.in_flight.entry(uid.to_string()).or_insert(0) += 1;
                    return ForwardSlot::Allowed(ForwardGuard {
                        gate: self,
                        uid: uid.to_string(),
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

    /// Claim the per-tenant deletion gate and drain all in-flight child forwards for `uid`.
    /// Must be called BEFORE acquiring `Writers::with_delete_lock`.
    pub async fn begin_delete(
        front: &Arc<Front>,
        uid: &str,
        wait: Option<Duration>,
    ) -> Result<DeleteGateGuard, Refused> {
        let gate = front.delete_gate();
        let deadline = wait.map(|w| Instant::now() + w);
        // Phase 1: serialize concurrent native DELETE requests for the same tenant.
        let guard = loop {
            let notified = gate.notify.notified();
            tokio::pin!(notified);
            {
                let mut state = gate.state.lock().unwrap_or_else(|e| e.into_inner());
                if state.deleting.insert(uid.to_string()) {
                    break DeleteGateGuard {
                        front: front.clone(),
                        uid: uid.to_string(),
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
                if state.in_flight.get(uid).copied().unwrap_or(0) == 0 {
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

/// Route-accurate 401 Unauthorized response matching `diary/agent/app.py`.
fn unauthorized(method: &Method, path: &str) -> Response<Body> {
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
///   `api_health`), never forwarding to Python and never recreating `users/<uid>`.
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
        let Some(models) = app.models.as_ref() else {
            return server::internal_error();
        };
        let h = crate::health::health(&app.http, models, !app.auth_token.is_empty()).await;
        return server::json_response(200, &h);
    }
    if !app.tenant_key.is_empty() && !asserted {
        return server::detail(401, "tenant assertion required");
    }
    server::detail(410, "tenant deleted")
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
        return None;
    }
    let gate_guard = match DeleteGate::begin_delete(front, &uid, app.write_wait).await {
        Ok(g) => g,
        Err(Refused::Busy) => return Some(server::reply(crate::workspace::Reply::Busy)),
        Err(Refused::Fenced) => return Some(server::detail(410, "tenant deleted")),
    };
    let front2 = front.clone();
    let app2 = app.clone();
    // Detached blocking task: dropping the HTTP future cannot interrupt an in-flight delete,
    // and `_gate` stays held until the writer slot and filesystem cleanup finish.
    let resp = tokio::task::spawn_blocking(move || {
        let _gate = gate_guard;
        match app2.writers.with_delete_lock(&uid, app2.write_wait, || {
            let root = app2.data_root.join("users").join(&uid);
            // Check backup-effect guard BEFORE tombstoning, evicting, or removing any state.
            if crate::backup::pending(&root) {
                return crate::backup::uncertain();
            }
            // Publish 24h tombstone & write fence and evict all in-memory state BEFORE unlink.
            app2.writers.mark_deleted_natively(&uid);
            app2.sessions.forget_tenant(&uid);
            front2.forget(&uid);
            crate::recovery::forget(&app2, &uid);
            app2.writers.forget_native_writes(&uid);
            match remove_tenant_root(&root) {
                Ok(()) => server::json_response(200, &json!({ "ok": true })),
                Err(e) => {
                    eprintln!(
                        "noevia-diary: tenant root removal incomplete (io error kind: {:?})",
                        e.kind()
                    );
                    server::error(500, "tenant deletion incomplete")
                }
            }
        }) {
            Ok(resp) => resp,
            Err(Refused::Busy) => server::reply(crate::workspace::Reply::Busy),
            Err(Refused::Fenced) => server::detail(410, "tenant deleted"),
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
}
