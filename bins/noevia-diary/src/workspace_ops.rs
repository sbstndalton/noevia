//! Diary S4 (`DIARY_RUST_WORKSPACE_OPS=1`): native managed workspace mutations and reads:
//! - `GET /api/workspace-trash`
//! - `POST /api/workspace-trash`
//! - `POST /api/workspace-ops` (`stat`, `delete`, `move`, `copy`, `preserve`, plus optional
//!   `diary-workspace-transaction` receipt mode when `operationId` and receipt schema are present)
//! - `POST /api/workspace-import` (`action=preview|apply`, 32 MiB streaming body cap)
//!
//! Switch convention (strict):
//! - unset / `""` / `"0"` => OFF (default: exact pre-S4 behaviour; all 4 routes are declined /
//!   forwarded to Python unchanged).
//! - `"1"` => ON.
//! - any other value (including non-UTF-8 `OsString`) => refuse startup with exit code 2 without
//!   echoing the value.

use crate::corpus::{self, Layout};
use crate::front::{Front, WRITE_WAIT};
use crate::managed::{self, Managed};
use crate::py;
use crate::recovery;
use crate::server::{self, App};
use crate::workspace::{self, Reply};
use crate::write::{self, Journal, Refused};
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Method, Response, StatusCode};
use diary_workspace_import_apply::{self as import_apply, Error as ImportError};
use diary_workspace_rules::{
    self as rules, NewCapsule, ProtectionConfig, TrashState, TRASH_PREFIX,
};
use diary_workspace_transaction::{self as dwt, Condition, Fault, ProtectionConfigDto};
use http_body_util::BodyExt;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use workspace_restore_verify::{self as wrv, Reject};

/// Strict switch enabling native workspace trash, ops, and ZIP import routes.
pub const SWITCH: &str = "DIARY_RUST_WORKSPACE_OPS";

/// Error message for any invalid `DIARY_RUST_WORKSPACE_OPS` value (never echoes the value).
pub const INVALID_SWITCH_MSG: &str =
    "invalid DIARY_RUST_WORKSPACE_OPS value (expected unset, empty, 0, or 1)";

/// Strict browser ZIP upload cap (app.py: `size > 32 * 1024 * 1024`).
pub const MAX_IMPORT_BYTES: usize = 32 * 1024 * 1024;

/// ManagedCorpusBackend default backup debounce in seconds.
const DEBOUNCE_S: f64 = 3.0;

/// Body read deadline (matching front.rs BODY_DEADLINE).
const BODY_DEADLINE: Duration = Duration::from_secs(30);

const TOO_LARGE: &[u8] = br#"{"detail":"request body too large"}"#;
const BODY_TIMEOUT: &[u8] = br#"{"detail":"request body timed out"}"#;

/// Strict parser for `DIARY_RUST_WORKSPACE_OPS`.
pub fn parse_switch(raw: Option<&str>) -> Result<bool, &'static str> {
    match raw {
        None | Some("") | Some("0") => Ok(false),
        Some("1") => Ok(true),
        Some(_) => Err(INVALID_SWITCH_MSG),
    }
}

/// Strict `OsStr` parser for `DIARY_RUST_WORKSPACE_OPS`. Non-UTF-8 values are rejected without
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

/// Read and validate `DIARY_RUST_WORKSPACE_OPS` from the process environment.
pub fn from_env() -> Result<bool, &'static str> {
    parse_switch_os(std::env::var_os(SWITCH).as_deref())
}

/// The 4 HTTP routes owned by Diary S4 when `DIARY_RUST_WORKSPACE_OPS=1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceRoute {
    TrashList,
    TrashChange,
    Ops,
    Import,
}

/// Match `(method, decoded_path)` against the 4 S4 workspace routes.
pub fn match_route(method: &Method, path: &str) -> Option<WorkspaceRoute> {
    match (method.as_str(), path) {
        ("GET", "/api/workspace-trash") => Some(WorkspaceRoute::TrashList),
        ("POST", "/api/workspace-trash") => Some(WorkspaceRoute::TrashChange),
        ("POST", "/api/workspace-ops") => Some(WorkspaceRoute::Ops),
        ("POST", "/api/workspace-import") => Some(WorkspaceRoute::Import),
        _ => None,
    }
}

// ------------------------------------------------------------------ response helpers

fn json_no_store(status: u16, body: Vec<u8>) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .header("cache-control", "no-store")
        .body(Body::from(body))
        .unwrap_or_default()
}

fn json_raw(status: u16, body: Vec<u8>) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap_or_default()
}

fn raw_static(status: u16, body: &'static [u8]) -> Response<Body> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap_or_default()
}

fn no_store_value(status: u16, value: &Value) -> Response<Body> {
    json_no_store(status, serde_json::to_vec(value).unwrap_or_default())
}

fn detail_resp(status: u16, text: &str) -> Response<Body> {
    server::detail(status, text)
}

fn busy_resp() -> Response<Body> {
    server::reply(Reply::Busy)
}

enum ReadBodyError {
    TooLarge,
    Timeout,
    Stream,
}

/// Stream a request body incrementally up to `limit` bytes without buffering unbounded memory.
async fn read_bounded_body(
    mut body: Body,
    limit: usize,
    deadline: Duration,
) -> Result<Bytes, ReadBodyError> {
    let mut out = Vec::new();
    let fut = async {
        while let Some(frame_res) = body.frame().await {
            let frame = frame_res.map_err(|_| ReadBodyError::Stream)?;
            if let Ok(data) = frame.into_data() {
                if out.len().saturating_add(data.len()) > limit {
                    return Err(ReadBodyError::TooLarge);
                }
                out.extend_from_slice(&data);
            }
        }
        Ok(Bytes::from(out))
    };
    match tokio::time::timeout(deadline, fut).await {
        Ok(res) => res,
        Err(_) => Err(ReadBodyError::Timeout),
    }
}

fn declares_body(headers: &HeaderMap) -> bool {
    headers.contains_key("transfer-encoding")
        || headers
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim() != "0")
}

fn json_media(headers: &HeaderMap) -> bool {
    headers.get("content-type").is_none_or(|v| {
        py::latin1(v.as_bytes())
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .eq_ignore_ascii_case("application/json")
    })
}

fn declared_length(headers: &HeaderMap) -> Option<u64> {
    headers
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
}

// ------------------------------------------------------------------ tenant & auth checks

enum TenantCheck {
    Ready {
        uid: String,
        managed: Managed,
        layout: Layout,
    },
    Respond(Response<Body>),
    Decline,
}

fn check_tenant(
    app: &App,
    headers: &HeaderMap,
    asserted: bool,
    require_writer: bool,
    is_writer_fn: impl Fn(&str) -> bool,
    need_index: bool,
) -> TenantCheck {
    let header_uid = server::header(headers, "x-cowork-user-id");
    if header_uid.is_empty() {
        return if app.legacy_user_id.is_empty() {
            TenantCheck::Respond(detail_resp(400, "missing or invalid X-Cowork-User-ID"))
        } else {
            TenantCheck::Decline
        };
    }
    if !server::is_uuid(&header_uid) {
        return TenantCheck::Respond(detail_resp(400, "missing or invalid X-Cowork-User-ID"));
    }
    if !app.tenant_key.is_empty() && !asserted {
        return TenantCheck::Respond(detail_resp(401, "tenant assertion required"));
    }
    let storage = server::header(headers, "x-cowork-storage");
    if storage.len() > 4096 {
        return TenantCheck::Respond(detail_resp(413, "X-Cowork-Storage header too large"));
    }
    let Ok(descriptor) = server::strict_descriptor(&storage) else {
        return TenantCheck::Decline;
    };
    if let Some(d) = descriptor.as_ref() {
        if !server::descriptor_ok(app, &header_uid, d) {
            return TenantCheck::Respond(detail_resp(400, "invalid storage descriptor"));
        }
    }
    let uid = header_uid.to_ascii_lowercase();
    if app.writers.is_deleted_natively(&uid) {
        return TenantCheck::Respond(detail_resp(410, "tenant deleted"));
    }
    if app.writers.is_fenced(&uid) {
        return TenantCheck::Decline;
    }
    if require_writer && !is_writer_fn(&uid) {
        return TenantCheck::Decline;
    }
    let root = app.data_root.join("users").join(&uid);
    let Ok(Some((managed, settings))) = managed::ready_for_workspace_ops(&root, &uid, need_index)
    else {
        return TenantCheck::Decline;
    };
    let Some((layout, _)) = corpus::answer_layout(&app.corpus, &settings) else {
        return TenantCheck::Decline;
    };
    TenantCheck::Ready {
        uid,
        managed,
        layout,
    }
}

fn protection_for(layout: &Layout) -> ProtectionConfig {
    ProtectionConfig {
        remote_root: String::new(),
        entries_prefix: layout.entries_prefix.clone(),
        monthly_prefix: layout.monthly_prefix.clone(),
        month_file_template: layout.month_file_template.clone(),
        index_file: layout.index_file.clone(),
        month_names: corpus::MONTHS.iter().map(|s| (*s).to_string()).collect(),
    }
}

fn protection_dto_for(layout: &Layout) -> ProtectionConfigDto {
    ProtectionConfigDto {
        remote_root: String::new(),
        entries_prefix: layout.entries_prefix.clone(),
        monthly_prefix: layout.monthly_prefix.clone(),
        month_file_template: layout.month_file_template.clone(),
        index_file: layout.index_file.clone(),
        month_names: corpus::MONTHS.iter().map(|s| (*s).to_string()).collect(),
    }
}

// ------------------------------------------------------------------ front & server entry points

/// Entry point from `front::public` (`--main` mode) when `front.workspace_ops == true`.
/// Returns `Some(resp)` if handled natively, or `None` to decline and fall through to `forward()`
/// with `buffered` / `stream` preserved intact.
#[allow(clippy::too_many_arguments)]
pub async fn handle_front(
    front: &Arc<Front>,
    app: &Arc<App>,
    route: WorkspaceRoute,
    query: &[u8],
    headers: &HeaderMap,
    asserted: bool,
    buffered: &mut Option<Bytes>,
    stream: &mut Option<Body>,
) -> Option<Response<Body>> {
    let is_read = |uid: &str| front.is_writer(uid);
    let is_write = |uid: &str| front.is_writer(uid);
    handle_common(
        app, route, query, headers, asserted, is_read, is_write, buffered, stream,
    )
    .await
}

/// Entry point from `server::handle` (stdin-forwarded mode) when `app.workspace_ops == true`.
/// Returns `Response<Body>` (including `421` decline when declining).
#[allow(clippy::too_many_arguments)]
pub async fn handle_server(
    app: &Arc<App>,
    route: WorkspaceRoute,
    query: &[u8],
    headers: &HeaderMap,
    asserted: bool,
    mut buffered: Option<Bytes>,
    mut stream: Option<Body>,
) -> Response<Body> {
    let writer_flag = headers
        .get(server::WRITER_HEADER)
        .is_some_and(|v| v.as_bytes() == b"1");
    let is_read = |_: &str| true;
    let is_write = |_: &str| writer_flag;
    match handle_common(
        app,
        route,
        query,
        headers,
        asserted,
        is_read,
        is_write,
        &mut buffered,
        &mut stream,
    )
    .await
    {
        Some(resp) => resp,
        None => server::decline(),
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_common(
    app: &Arc<App>,
    route: WorkspaceRoute,
    query: &[u8],
    headers: &HeaderMap,
    asserted: bool,
    is_read: impl Fn(&str) -> bool,
    is_write: impl Fn(&str) -> bool,
    buffered: &mut Option<Bytes>,
    stream: &mut Option<Body>,
) -> Option<Response<Body>> {
    match route {
        WorkspaceRoute::TrashList => {
            if declares_body(headers) {
                return None;
            }
            match server::check_auth(app, headers) {
                Ok(true) => {}
                Ok(false) => return Some(detail_resp(401, "unauthorized")),
                Err(()) => return Some(server::internal_error()),
            }
            let (managed, _uid) = match check_tenant(app, headers, asserted, true, is_read, false) {
                TenantCheck::Ready { uid, managed, .. } => (managed, uid),
                TenantCheck::Respond(r) => return Some(r),
                TenantCheck::Decline => return None,
            };
            let after = py::query_get(query, "after").unwrap_or_default();
            let resp = tokio::task::spawn_blocking(move || list_trash(&managed, &after))
                .await
                .unwrap_or_else(|_| server::internal_error());
            Some(resp)
        }
        WorkspaceRoute::TrashChange | WorkspaceRoute::Ops => {
            if !json_media(headers)
                || declared_length(headers).is_some_and(|n| n > server::MAX_BODY as u64)
            {
                return None;
            }
            let bytes = match buffered.clone() {
                Some(b) => b,
                None => {
                    let s = stream.take()?;
                    match read_bounded_body(s, server::MAX_BODY, BODY_DEADLINE).await {
                        Ok(b) => {
                            *buffered = Some(b.clone());
                            b
                        }
                        Err(ReadBodyError::TooLarge) => return Some(raw_static(413, TOO_LARGE)),
                        Err(ReadBodyError::Timeout) => return Some(raw_static(408, BODY_TIMEOUT)),
                        Err(ReadBodyError::Stream) => return Some(server::internal_error()),
                    }
                }
            };
            // FastAPI parses `body: dict` before calling `check_auth` (422 -> decline to Python).
            let content_type = headers.get("content-type").map(|v| v.as_bytes());
            let json = workspace::file_body(content_type, &bytes)?;

            match server::check_auth(app, headers) {
                Ok(true) => {}
                Ok(false) => return Some(detail_resp(401, "unauthorized")),
                Err(()) => return Some(server::internal_error()),
            }

            if route == WorkspaceRoute::Ops
                && json.get("op").and_then(Value::as_str) == Some("stat")
            {
                let managed = match check_tenant(app, headers, asserted, true, is_read, false) {
                    TenantCheck::Ready { managed, .. } => managed,
                    TenantCheck::Respond(r) => return Some(r),
                    TenantCheck::Decline => return None,
                };
                let resp = tokio::task::spawn_blocking(move || ops_stat(&managed, &json))
                    .await
                    .unwrap_or_else(|_| server::internal_error());
                return Some(resp);
            }

            let (uid, managed, layout) =
                match check_tenant(app, headers, asserted, true, is_write, true) {
                    TenantCheck::Ready {
                        uid,
                        managed,
                        layout,
                    } => (uid, managed, layout),
                    TenantCheck::Respond(r) => return Some(r),
                    TenantCheck::Decline => return None,
                };
            let app2 = app.clone();
            let resp = tokio::task::spawn_blocking(move || {
                let root = app2.data_root.join("users").join(&uid);
                let out = app2.writers.with_lock_as(&uid, None, app2.write_wait, |held| {
                    if crate::backup::pending(&root) {
                        return Some(crate::backup::uncertain());
                    }
                    let Ok(Some(_)) = managed::ready_for_workspace_ops(&root, &uid, true) else {
                        return None;
                    };
                    let Ok(journal) = Journal::open(&root.join("managed-index.db"), held) else {
                        return None;
                    };
                    let pending = match journal.pending_count() {
                        Ok(n) => n,
                        Err(_) => return None,
                    };
                    if pending > 0 {
                        let msg = if route == WorkspaceRoute::TrashChange {
                            "Finish pending Diary writes before changing Trash."
                        } else {
                            "Finish pending Diary writes before changing files."
                        };
                        return Some(detail_resp(409, msg));
                    }
                    let res = if route == WorkspaceRoute::TrashChange {
                        change_trash(&app2, &uid, &managed, &layout, &json)
                    } else {
                        ops_mutate(&app2, &uid, &managed, &layout, &json)
                    };
                    match res {
                        MutationOutcome::Success(resp) => {
                            if crate::reindex::drain_outbox(&journal).is_err() {
                                if route == WorkspaceRoute::TrashChange {
                                    eprintln!("noevia-diary: workspace trash index transfer pending");
                                } else {
                                    eprintln!("noevia-diary: workspace operation index transfer pending");
                                }
                            }
                            recovery::unserve(&app2, &uid);
                            Some(resp)
                        }
                        MutationOutcome::Error(resp) => Some(resp),
                        MutationOutcome::Decline => None,
                    }
                });
                match out {
                    Ok(Some(resp)) => {
                        if app2.write_wait.is_some()
                            && resp.status() != StatusCode::MISDIRECTED_REQUEST
                        {
                            app2.writers.note_native_write(&uid);
                        }
                        Some(resp)
                    }
                    Ok(None) => None,
                    Err(Refused::Busy) => Some(busy_resp()),
                    Err(Refused::Fenced) => {
                        if app2.writers.is_deleted_natively(&uid) {
                            Some(detail_resp(410, "tenant deleted"))
                        } else {
                            None
                        }
                    }
                }
            })
            .await
            .unwrap_or_else(|_| Some(server::internal_error()));
            resp
        }
        WorkspaceRoute::Import => {
            // Exact app.py order: auth -> query validation -> 32 MiB bounded stream -> tenant -> lock.
            match server::check_auth(app, headers) {
                Ok(true) => {}
                Ok(false) => return Some(detail_resp(401, "unauthorized")),
                Err(()) => return Some(server::internal_error()),
            }
            let action = py::query_get(query, "action").unwrap_or_default();
            let name = py::query_get(query, "name").unwrap_or_default();
            let reviewed = py::query_get(query, "fingerprint").unwrap_or_default();
            let valid_action = action == "preview" || action == "apply";
            let valid_fp = action != "apply" || is_hex64(&reviewed);
            if !valid_action || !valid_fp {
                return Some(detail_resp(
                    400,
                    "Invalid import action or preview fingerprint",
                ));
            }
            let body_bytes = match buffered.clone() {
                Some(b) => {
                    if b.len() > MAX_IMPORT_BYTES {
                        return Some(detail_resp(
                            413,
                            "Browser imports support ZIP files up to 32 MiB",
                        ));
                    }
                    b
                }
                None => {
                    let s = stream.take()?;
                    match read_bounded_body(s, MAX_IMPORT_BYTES, BODY_DEADLINE).await {
                        Ok(b) => {
                            *buffered = Some(b.clone());
                            b
                        }
                        Err(ReadBodyError::TooLarge) => {
                            return Some(detail_resp(
                                413,
                                "Browser imports support ZIP files up to 32 MiB",
                            ));
                        }
                        Err(ReadBodyError::Timeout) => return Some(raw_static(408, BODY_TIMEOUT)),
                        Err(ReadBodyError::Stream) => return Some(server::internal_error()),
                    }
                }
            };
            let (uid, managed, _layout) =
                match check_tenant(app, headers, asserted, true, is_write, true) {
                    TenantCheck::Ready {
                        uid,
                        managed,
                        layout,
                    } => (uid, managed, layout),
                    TenantCheck::Respond(r) => return Some(r),
                    TenantCheck::Decline => return None,
                };
            let app2 = app.clone();
            let is_apply = action == "apply";
            let resp = tokio::task::spawn_blocking(move || {
                let root = app2.data_root.join("users").join(&uid);
                let out = app2
                    .writers
                    .with_lock_as(&uid, None, app2.write_wait, |held| {
                        if crate::backup::pending(&root) {
                            return Some(crate::backup::uncertain());
                        }
                        let Ok(Some(_)) = managed::ready_for_workspace_ops(&root, &uid, true)
                        else {
                            return None;
                        };
                        let Ok(journal) = Journal::open(&root.join("managed-index.db"), held)
                        else {
                            return None;
                        };
                        let pending = match journal.pending_count() {
                            Ok(n) => n,
                            Err(_) => return None,
                        };
                        if pending > 0 {
                            return Some(detail_resp(
                                409,
                                "Finish pending Diary writes before importing.",
                            ));
                        }
                        if is_apply {
                            match import_apply_op(
                                &app2,
                                &uid,
                                &managed,
                                &body_bytes,
                                &name,
                                &reviewed,
                            ) {
                                MutationOutcome::Success(resp) => {
                                    if crate::reindex::drain_outbox(&journal).is_err() {
                                        eprintln!(
                                            "noevia-diary: workspace import index transfer pending"
                                        );
                                    }
                                    recovery::unserve(&app2, &uid);
                                    Some(resp)
                                }
                                MutationOutcome::Error(resp) => Some(resp),
                                MutationOutcome::Decline => None,
                            }
                        } else {
                            Some(import_preview_op(&managed, &body_bytes, &name))
                        }
                    });
                match out {
                    Ok(Some(resp)) => {
                        if is_apply
                            && app2.write_wait.is_some()
                            && resp.status() != StatusCode::MISDIRECTED_REQUEST
                        {
                            app2.writers.note_native_write(&uid);
                        }
                        Some(resp)
                    }
                    Ok(None) => None,
                    Err(Refused::Busy) => Some(busy_resp()),
                    Err(Refused::Fenced) => {
                        if app2.writers.is_deleted_natively(&uid) {
                            Some(detail_resp(410, "tenant deleted"))
                        } else {
                            None
                        }
                    }
                }
            })
            .await
            .unwrap_or_else(|_| Some(server::internal_error()));
            resp
        }
    }
}

// ------------------------------------------------------------------ GET /api/workspace-trash

fn list_trash(managed: &Managed, after: &str) -> Response<Body> {
    let after_norm = if after.is_empty() {
        String::new()
    } else {
        match rules::normalize_uuid(after) {
            Ok(id) => id,
            Err(_) => return detail_resp(409, "A valid recovery operation ID is required"),
        }
    };
    let conn = match open_ro(managed.db_path()) {
        Ok(c) => c,
        Err(_) => return server::internal_error(),
    };
    let prefix_chars = TRASH_PREFIX.chars().count() as i64;
    let after_key = if after_norm.is_empty() {
        TRASH_PREFIX.to_string()
    } else {
        format!("{TRASH_PREFIX}{after_norm}.json")
    };
    let rows: Vec<(String, Vec<u8>)> = {
        let Ok(mut stmt) = conn.prepare(
            "SELECT path, data FROM files WHERE substr(path, 1, ?1) = ?2 AND path > ?3 ORDER BY path LIMIT 101",
        ) else {
            return server::internal_error();
        };
        let Ok(mapped) = stmt.query_map(params![prefix_chars, TRASH_PREFIX, after_key], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        }) else {
            return server::internal_error();
        };
        match mapped.collect::<Result<Vec<_>, _>>() {
            Ok(v) => v,
            Err(_) => return server::internal_error(),
        }
    };
    let has_more = rows.len() > 100;
    let mut records = Vec::with_capacity(rows.len().min(100));
    for (path, data) in rows.iter().take(100) {
        let chars: Vec<char> = path.chars().collect();
        let stem: String = if chars.len() >= TRASH_PREFIX.len() + 5 {
            chars
                .get(TRASH_PREFIX.len()..chars.len() - 5)
                .unwrap_or(&[])
                .iter()
                .collect()
        } else {
            String::new()
        };
        let operation = match rules::normalize_uuid(&stem) {
            Ok(id) => id,
            Err(_) => return detail_resp(409, "A valid recovery operation ID is required"),
        };
        match rules::decode_legacy(data, &operation) {
            Ok(capsule) => {
                if let Some(summary) = capsule_summary(&capsule.record) {
                    records.push(summary);
                } else {
                    eprintln!("noevia-diary: trash record missing trashedAt skipped in listing");
                    records.push(invalid_trash_record(&operation));
                }
            }
            Err(_) => {
                eprintln!("noevia-diary: trash record invalid and skipped in listing");
                records.push(invalid_trash_record(&operation));
            }
        }
    }
    let next = if has_more {
        records
            .last()
            .and_then(|r| r.get("id"))
            .cloned()
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    no_store_value(200, &json!({ "records": records, "next": next }))
}

fn capsule_summary(record: &Map<String, Value>) -> Option<Value> {
    let mut out = Map::new();
    for key in ["id", "path", "version", "state", "trashedAt"] {
        out.insert(key.to_string(), record.get(key)?.clone());
    }
    Some(Value::Object(out))
}

fn invalid_trash_record(operation: &str) -> Value {
    json!({
        "id": operation,
        "path": Value::Null,
        "version": Value::Null,
        "state": "invalid",
        "trashedAt": Value::Null,
        "invalid": true,
    })
}

// ------------------------------------------------------------------ POST /api/workspace-trash

enum MutationOutcome {
    Success(Response<Body>),
    Error(Response<Body>),
    Decline,
}

fn change_trash(
    app: &App,
    uid: &str,
    managed: &Managed,
    layout: &Layout,
    body: &Map<String, Value>,
) -> MutationOutcome {
    let Some(raw_id) = body.get("id").and_then(Value::as_str) else {
        return MutationOutcome::Error(detail_resp(
            409,
            "A valid recovery operation ID is required",
        ));
    };
    let Ok(operation) = rules::normalize_uuid(raw_id) else {
        return MutationOutcome::Error(detail_resp(
            409,
            "A valid recovery operation ID is required",
        ));
    };
    let action = match body.get("action").and_then(Value::as_str) {
        Some("trash") => "trash",
        Some("restore") => "restore",
        _ => return MutationOutcome::Error(detail_resp(409, "Choose trash or restore")),
    };

    // If caller supplied an operationId and the DB has the diary-workspace-transaction receipt
    // schema, run through diary-workspace-transaction to preserve exact SHA-256 receipt parity.
    if body.contains_key("operationId") && has_receipt_schema(managed.db_path()) {
        return run_dwt_trash(app, uid, managed, layout, body, &operation, action);
    }

    let protection = protection_for(layout);
    let capsule = format!("{TRASH_PREFIX}{operation}.json");
    let mut conn = match open_rw_full(managed.db_path()) {
        Ok(c) => c,
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    };
    let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(t) => t,
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    };
    match diary_backup_run::pending_effect(&tx) {
        Ok(true) => return MutationOutcome::Error(busy_resp()),
        Ok(false) => {}
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    }
    let existing: Option<Vec<u8>> = match tx
        .query_row("SELECT data FROM files WHERE path = ?", [&capsule], |r| {
            r.get(0)
        })
        .optional()
    {
        Ok(v) => v,
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    };
    let now = write::now_epoch();
    let (summary_map, already_applied, full_path) = if action == "trash" {
        let Some(path) = body.get("path").and_then(Value::as_str) else {
            return MutationOutcome::Error(detail_resp(400, "Invalid path"));
        };
        if let Err(msg) = workspace::safe_path(path, false) {
            return MutationOutcome::Error(detail_resp(400, msg));
        }
        let full = rules::join("", &[path]);
        match protection.protected(&full) {
            Ok(true) => {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "Diary capture files, month files, the index and AI Memory cannot be moved to Trash",
                ));
            }
            Ok(false) => {}
            Err(_) => return MutationOutcome::Decline,
        }
        let expected_version = body.get("version").and_then(Value::as_str);
        if let Some(existing_bytes) = existing {
            let Ok(decoded) = rules::decode_legacy(&existing_bytes, &operation) else {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "Recovery record is invalid; preserved bytes have not been changed",
                ));
            };
            if decoded.record.get("path").and_then(Value::as_str) != Some(path)
                || decoded.record.get("version").and_then(Value::as_str) != expected_version
            {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "Operation ID was already used for a different file version",
                ));
            }
            let Some(Value::Object(sum)) = capsule_summary(&decoded.record) else {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "Recovery record is invalid; preserved bytes have not been changed",
                ));
            };
            (sum, true, full)
        } else {
            let row: Option<(Vec<u8>, String)> = match tx
                .query_row(
                    "SELECT data, version FROM files WHERE path = ?",
                    [&full],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
            {
                Ok(v) => v,
                Err(_) => return MutationOutcome::Error(server::internal_error()),
            };
            let Some((raw, version)) = row else {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "File changed or is missing. Reopen it before moving it to Trash.",
                ));
            };
            if expected_version != Some(version.as_str()) {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "File changed or is missing. Reopen it before moving it to Trash.",
                ));
            }
            if rules::trashable(&raw).is_err() {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "Capture records or files over 512 KiB cannot be moved to Trash",
                ));
            }
            if trash_namespace_conflict(&tx, &capsule) {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "Recovery namespace conflicts with existing data",
                ));
            }
            if tx
                .execute("DELETE FROM files WHERE path = ?", [&full])
                .is_err()
            {
                return MutationOutcome::Error(server::internal_error());
            }
            let Ok(encoded) = rules::encode_writer(&NewCapsule {
                id: &operation,
                path,
                raw: &raw,
                state: TrashState::Trashed,
                trashed_at: now,
                restored_at: None,
            }) else {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "Capture records or files over 512 KiB cannot be moved to Trash",
                ));
            };
            let enc_hash = rules::sha256(&encoded);
            if tx
                .execute(
                    "INSERT OR REPLACE INTO files VALUES (?,?,?,?)",
                    params![&capsule, &encoded, &enc_hash, now],
                )
                .is_err()
            {
                return MutationOutcome::Error(server::internal_error());
            }
            let mut sum = Map::new();
            sum.insert("id".into(), Value::String(operation));
            sum.insert("path".into(), Value::String(path.to_string()));
            sum.insert("version".into(), Value::String(version));
            sum.insert("state".into(), Value::String("trashed".into()));
            sum.insert("trashedAt".into(), json!(now));
            (sum, false, full)
        }
    } else {
        let Some(existing_bytes) = existing else {
            return MutationOutcome::Error(detail_resp(409, "Recovery record was not found"));
        };
        let Ok(decoded) = rules::decode_legacy(&existing_bytes, &operation) else {
            return MutationOutcome::Error(detail_resp(
                409,
                "Recovery record is invalid; preserved bytes have not been changed",
            ));
        };
        let Some(rec_path) = decoded.record.get("path").and_then(Value::as_str) else {
            return MutationOutcome::Error(detail_resp(
                409,
                "Recovery record is invalid; preserved bytes have not been changed",
            ));
        };
        if let Err(msg) = workspace::safe_path(rec_path, false) {
            return MutationOutcome::Error(detail_resp(400, msg));
        }
        let full = rules::join("", &[rec_path]);
        match protection.protected(&full) {
            Ok(true) => {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "Diary capture files, month files, the index and AI Memory cannot be moved to Trash",
                ));
            }
            Ok(false) => {}
            Err(_) => return MutationOutcome::Decline,
        }
        if decoded.record.get("state").and_then(Value::as_str) == Some("restored") {
            let Some(Value::Object(sum)) = capsule_summary(&decoded.record) else {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "Recovery record is invalid; preserved bytes have not been changed",
                ));
            };
            (sum, true, full)
        } else {
            if restore_path_occupied(&tx, &full) {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "The original path is occupied. Restore never overwrites existing data.",
                ));
            }
            let Some(version) = decoded.record.get("version").and_then(Value::as_str) else {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "Recovery record is invalid; preserved bytes have not been changed",
                ));
            };
            if tx
                .execute(
                    "INSERT INTO files VALUES (?,?,?,?)",
                    params![&full, &decoded.raw, version, now],
                )
                .is_err()
            {
                return MutationOutcome::Error(server::internal_error());
            }
            let encoded = match encode_restored_capsule(
                &decoded.record,
                &operation,
                rec_path,
                &decoded.raw,
                now,
            ) {
                Ok(b) => b,
                Err(_) => return MutationOutcome::Error(server::internal_error()),
            };
            let enc_hash = rules::sha256(&encoded);
            if tx
                .execute(
                    "INSERT OR REPLACE INTO files VALUES (?,?,?,?)",
                    params![&capsule, &encoded, &enc_hash, now],
                )
                .is_err()
            {
                return MutationOutcome::Error(server::internal_error());
            }
            let Some(Value::Object(mut sum)) = capsule_summary(&decoded.record) else {
                return MutationOutcome::Error(detail_resp(
                    409,
                    "Recovery record is invalid; preserved bytes have not been changed",
                ));
            };
            sum.insert("state".into(), Value::String("restored".into()));
            (sum, false, full)
        }
    };

    if !already_applied {
        if tx
            .execute(
                "INSERT OR IGNORE INTO workspace_index_outbox VALUES (?)",
                [&full_path],
            )
            .is_err()
        {
            return MutationOutcome::Error(server::internal_error());
        }
        if write::bump(&tx, now).is_err() {
            return MutationOutcome::Error(server::internal_error());
        }
        if tx.commit().is_err() {
            return MutationOutcome::Error(server::internal_error());
        }
    }
    let mut out = summary_map;
    out.insert("alreadyApplied".into(), Value::Bool(already_applied));
    out.insert("indexPending".into(), Value::Bool(true));
    MutationOutcome::Success(no_store_value(200, &Value::Object(out)))
}

fn trash_namespace_conflict(tx: &Transaction<'_>, capsule: &str) -> bool {
    let trash_root = TRASH_PREFIX.trim_end_matches('/');
    let capsule_slash = format!("{capsule}/");
    let capsule_slash_chars = capsule_slash.chars().count() as i64;
    let c1: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?)",
            [trash_root],
            |r| r.get(0),
        )
        .unwrap_or(true);
    let c2: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM directories WHERE path = ?)",
            [capsule],
            |r| r.get(0),
        )
        .unwrap_or(true);
    let c3: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE substr(path, 1, ?1) = ?2 LIMIT 1)",
            params![capsule_slash_chars, capsule_slash],
            |r| r.get(0),
        )
        .unwrap_or(true);
    c1 || c2 || c3
}

fn restore_path_occupied(tx: &Transaction<'_>, full: &str) -> bool {
    let prefix = format!("{full}/");
    let prefix_chars = prefix.chars().count() as i64;
    let direct_or_child: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?1 OR substr(path, 1, ?2) = ?3 UNION ALL SELECT 1 FROM directories WHERE path = ?1 OR substr(path, 1, ?2) = ?3)",
            params![full, prefix_chars, prefix],
            |r| r.get(0),
        )
        .unwrap_or(true);
    if direct_or_child {
        return true;
    }
    for (at, _) in full.match_indices('/') {
        if let Some(ancestor) = full.get(..at) {
            let is_file: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?)",
                    [ancestor],
                    |r| r.get(0),
                )
                .unwrap_or(true);
            if is_file {
                return true;
            }
        }
    }
    false
}

fn encode_restored_capsule(
    record: &Map<String, Value>,
    operation: &str,
    path: &str,
    raw: &[u8],
    now: f64,
) -> Result<Vec<u8>, ()> {
    if record.len() == 7 {
        if let Some(trashed_at) = record.get("trashedAt").and_then(Value::as_f64) {
            if let Ok(encoded) = rules::encode_writer(&NewCapsule {
                id: operation,
                path,
                raw,
                state: TrashState::Restored,
                trashed_at,
                restored_at: Some(now),
            }) {
                return Ok(encoded);
            }
        }
    }
    let mut updated = record.clone();
    updated.insert("state".into(), Value::String("restored".into()));
    updated.insert("restoredAt".into(), json!(now));
    Ok(write::py_json_value(&Value::Object(updated)).into_bytes())
}

// ------------------------------------------------------------------ POST /api/workspace-ops

struct FileRow {
    data: Vec<u8>,
    version: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeKind {
    File,
    Dir,
}

fn parse_rel_path(val: Option<&Value>) -> Result<String, (u16, &'static str)> {
    let Some(raw) = val.and_then(Value::as_str) else {
        return Err((400, "Invalid path"));
    };
    if raw.chars().count() > 500 || raw.contains(['\\', '\0']) {
        return Err((400, "Invalid path"));
    }
    match rules::rel_path(raw, false) {
        Ok(rel) => Ok(rel),
        Err(_) => {
            if raw.trim_matches('/').is_empty() {
                Err((403, "The workspace root cannot be changed"))
            } else {
                Err((403, "Choose a path inside the diary folder"))
            }
        }
    }
}

fn ops_stat(managed: &Managed, body: &Map<String, Value>) -> Response<Body> {
    let relative = match parse_rel_path(body.get("path")) {
        Ok(r) => r,
        Err((status, msg)) => return detail_resp(status, msg),
    };
    let full = rules::join("", &[&relative]);
    let conn = match open_ro(managed.db_path()) {
        Ok(c) => c,
        Err(_) => return server::internal_error(),
    };
    let prefix = format!("{full}/");
    let prefix_chars = prefix.chars().count() as i64;
    let files: Vec<rules::FileVersion> = {
        let Ok(mut stmt) = conn
            .prepare("SELECT path, version FROM files WHERE path = ?1 OR substr(path, 1, ?2) = ?3")
        else {
            return server::internal_error();
        };
        let Ok(rows) = stmt.query_map(params![&full, prefix_chars, &prefix], |r| {
            Ok(rules::FileVersion {
                path: r.get(0)?,
                version: r.get(1)?,
            })
        }) else {
            return server::internal_error();
        };
        match rows.collect::<Result<Vec<_>, _>>() {
            Ok(v) => v,
            Err(_) => return server::internal_error(),
        }
    };
    let dirs: Vec<String> = {
        let Ok(mut stmt) = conn
            .prepare("SELECT path FROM directories WHERE path = ?1 OR substr(path, 1, ?2) = ?3")
        else {
            return server::internal_error();
        };
        let Ok(rows) = stmt.query_map(params![&full, prefix_chars, &prefix], |r| r.get(0)) else {
            return server::internal_error();
        };
        match rows.collect::<Result<Vec<_>, _>>() {
            Ok(v) => v,
            Err(_) => return server::internal_error(),
        }
    };
    if let Some(exact) = files.iter().find(|f| f.path == full) {
        return no_store_value(
            200,
            &json!({
                "path": relative,
                "isDir": false,
                "version": exact.version,
                "entries": 1,
            }),
        );
    }
    if !files.is_empty() || !dirs.is_empty() {
        let version = rules::folder_version(&files, &dirs, &full);
        return no_store_value(
            200,
            &json!({
                "path": relative,
                "isDir": true,
                "version": version,
                "entries": files.len() + dirs.len(),
            }),
        );
    }
    detail_resp(404, "File or folder not found")
}

fn ops_mutate(
    app: &App,
    uid: &str,
    managed: &Managed,
    layout: &Layout,
    body: &Map<String, Value>,
) -> MutationOutcome {
    let Some(op) = body.get("op").and_then(Value::as_str) else {
        return MutationOutcome::Error(detail_resp(
            400,
            "Choose stat, delete, move, copy or preserve",
        ));
    };
    if !matches!(op, "delete" | "move" | "copy" | "preserve") {
        return MutationOutcome::Error(detail_resp(
            400,
            "Choose stat, delete, move, copy or preserve",
        ));
    }

    // If caller supplied an operationId and the DB has the diary-workspace-transaction receipt
    // schema, run through diary-workspace-transaction directly to preserve exact SHA-256 receipt
    // fingerprint & replay semantics.
    if body.contains_key("operationId") && has_receipt_schema(managed.db_path()) {
        return run_dwt_ops(app, uid, managed, layout, body, op);
    }

    let protection = protection_for(layout);
    match op {
        "delete" => ops_delete(managed, &protection, body),
        "move" => ops_transfer(managed, &protection, body, false),
        "copy" => ops_transfer(managed, &protection, body, true),
        "preserve" => ops_preserve(managed, &protection, body),
        _ => MutationOutcome::Error(detail_resp(
            400,
            "Choose stat, delete, move, copy or preserve",
        )),
    }
}

fn load_tree(
    tx: &Transaction<'_>,
    full: &str,
) -> Result<(BTreeMap<String, FileRow>, Vec<String>), rusqlite::Error> {
    let prefix = format!("{full}/");
    let prefix_chars = prefix.chars().count() as i64;
    let mut files = BTreeMap::new();
    {
        let mut stmt = tx.prepare(
            "SELECT path, data, version FROM files WHERE path = ?1 OR substr(path, 1, ?2) = ?3",
        )?;
        let rows = stmt.query_map(params![full, prefix_chars, &prefix], |r| {
            Ok((
                r.get::<_, String>(0)?,
                FileRow {
                    data: r.get(1)?,
                    version: r.get(2)?,
                },
            ))
        })?;
        for row in rows {
            let (p, f) = row?;
            files.insert(p, f);
        }
    }
    let dirs = {
        let mut stmt =
            tx.prepare("SELECT path FROM directories WHERE path = ?1 OR substr(path, 1, ?2) = ?3")?;
        let rows = stmt.query_map(params![full, prefix_chars, &prefix], |r| {
            r.get::<_, String>(0)
        })?;
        rows.collect::<Result<Vec<_>, _>>()?
    };
    Ok((files, dirs))
}

fn tree_kind(files: &BTreeMap<String, FileRow>, dirs: &[String], full: &str) -> Option<NodeKind> {
    if files.contains_key(full) {
        Some(NodeKind::File)
    } else if !files.is_empty() || !dirs.is_empty() {
        Some(NodeKind::Dir)
    } else {
        None
    }
}

fn compute_version(
    kind: NodeKind,
    files: &BTreeMap<String, FileRow>,
    dirs: &[String],
    full: &str,
) -> String {
    match kind {
        NodeKind::File => files
            .get(full)
            .map(|r| r.version.clone())
            .unwrap_or_default(),
        NodeKind::Dir => {
            let fvs: Vec<rules::FileVersion> = files
                .iter()
                .map(|(p, r)| rules::FileVersion {
                    path: p.clone(),
                    version: r.version.clone(),
                })
                .collect();
            rules::folder_version(&fvs, dirs, full)
        }
    }
}

fn check_version(
    kind: NodeKind,
    files: &BTreeMap<String, FileRow>,
    dirs: &[String],
    full: &str,
    expected: Option<&Value>,
    label: &str,
) -> Result<(), (u16, String)> {
    let Some(exp) = expected.and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return Err((
            428,
            format!("Read the {label} ETag and send it with If-Match"),
        ));
    };
    let current = compute_version(kind, files, dirs, full);
    if current != exp {
        return Err((412, format!("The {label} changed; read it again")));
    }
    Ok(())
}

fn check_bounds(files: &BTreeMap<String, FileRow>, dirs: &[String]) -> Result<(), (u16, String)> {
    let total_bytes: usize = files
        .values()
        .fold(0usize, |acc, r| acc.saturating_add(r.data.len()));
    rules::check_tree_bounds(files.len(), dirs.len(), total_bytes).map_err(|_| {
        (
            507,
            format!(
                "Folder operations are limited to {} entries and 50 MiB",
                rules::MAX_ENTRIES
            ),
        )
    })
}

fn refuse_protected(
    protection: &ProtectionConfig,
    files: &BTreeMap<String, FileRow>,
    dirs: &[String],
    full: &str,
) -> Result<(), Option<(u16, &'static str)>> {
    let is_prot = |p: &str| match protection.protected(p) {
        Ok(true) => Err(Some((
            403,
            "Diary capture files, month files, the index and AI Memory are protected",
        ))),
        Ok(false) => Ok(()),
        Err(_) => Err(None),
    };
    is_prot(full)?;
    for p in files.keys() {
        is_prot(p)?;
    }
    for d in dirs {
        is_prot(d)?;
    }
    Ok(())
}

fn parent_exists(tx: &Transaction<'_>, full: &str) -> Result<bool, rusqlite::Error> {
    let Some((parent, _)) = full.rsplit_once('/') else {
        return Ok(true);
    };
    if parent.is_empty() {
        return Ok(true);
    }
    let parent_is_file: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?)",
        [parent],
        |r| r.get(0),
    )?;
    if parent_is_file {
        return Ok(false);
    }
    let prefix = format!("{parent}/");
    let prefix_chars = prefix.chars().count() as i64;
    tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM directories WHERE path = ?1 UNION SELECT 1 FROM files WHERE substr(path, 1, ?2) = ?3 UNION SELECT 1 FROM directories WHERE substr(path, 1, ?2) = ?3 LIMIT 1)",
        params![parent, prefix_chars, prefix],
        |r| r.get(0),
    )
}

fn keep_parent(tx: &Transaction<'_>, full: &str) -> Result<(), rusqlite::Error> {
    let Some((parent, _)) = full.rsplit_once('/') else {
        return Ok(());
    };
    if parent.is_empty() {
        return Ok(());
    }
    let prefix = format!("{parent}/");
    let prefix_chars = prefix.chars().count() as i64;
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM files WHERE substr(path, 1, ?1) = ?2 UNION SELECT 1 FROM directories WHERE path = ?3 OR substr(path, 1, ?1) = ?2 LIMIT 1)",
        params![prefix_chars, prefix, parent],
        |r| r.get(0),
    )?;
    if !exists {
        tx.execute("INSERT OR IGNORE INTO directories VALUES (?)", [parent])?;
    }
    Ok(())
}

fn insert_capsule(
    tx: &Transaction<'_>,
    full: &str,
    row: &FileRow,
    now: f64,
    restore_as: Option<&str>,
) -> Result<String, (u16, &'static str)> {
    if rules::trashable(&row.data).is_err() {
        return Err((
            403,
            "Capture records or files over 512 KiB cannot be moved to Trash",
        ));
    }
    let operation = write::uuid4().map_err(|_| (500, "Internal Server Error"))?;
    let relative = restore_as.unwrap_or(full);
    let encoded = rules::encode_writer(&NewCapsule {
        id: &operation,
        path: relative,
        raw: &row.data,
        state: TrashState::Trashed,
        trashed_at: now,
        restored_at: None,
    })
    .map_err(|_| {
        (
            403,
            "Capture records or files over 512 KiB cannot be moved to Trash",
        )
    })?;
    let key = format!("{TRASH_PREFIX}{operation}.json");
    let enc_hash = rules::sha256(&encoded);
    tx.execute(
        "INSERT INTO files VALUES (?,?,?,?)",
        params![&key, &encoded, &enc_hash, now],
    )
    .map_err(|_| (500, "Internal Server Error"))?;
    Ok(operation)
}

fn commit_ops(tx: Transaction<'_>, touched: &[String], now: f64) -> Result<(), ()> {
    for path in touched {
        tx.execute(
            "INSERT OR IGNORE INTO workspace_index_outbox VALUES (?)",
            [path],
        )
        .map_err(|_| ())?;
    }
    write::bump(&tx, now).map_err(|_| ())?;
    tx.commit().map_err(|_| ())
}

fn ops_delete(
    managed: &Managed,
    protection: &ProtectionConfig,
    body: &Map<String, Value>,
) -> MutationOutcome {
    let relative = match parse_rel_path(body.get("path")) {
        Ok(r) => r,
        Err((s, m)) => return MutationOutcome::Error(detail_resp(s, m)),
    };
    let full = rules::join("", &[&relative]);
    let mut conn = match open_rw_full(managed.db_path()) {
        Ok(c) => c,
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    };
    let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(t) => t,
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    };
    match diary_backup_run::pending_effect(&tx) {
        Ok(true) => return MutationOutcome::Error(busy_resp()),
        Ok(false) => {}
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    }
    let Ok((files, dirs)) = load_tree(&tx, &full) else {
        return MutationOutcome::Error(server::internal_error());
    };
    let Some(kind) = tree_kind(&files, &dirs, &full) else {
        return MutationOutcome::Error(detail_resp(404, "File or folder not found"));
    };
    if let Err(err) = refuse_protected(protection, &files, &dirs, &full) {
        return match err {
            Some((s, m)) => MutationOutcome::Error(detail_resp(s, m)),
            None => MutationOutcome::Decline,
        };
    }
    if let Err((s, m)) = check_version(kind, &files, &dirs, &full, body.get("version"), "source") {
        return MutationOutcome::Error(detail_resp(s, &m));
    }
    if let Err((s, m)) = check_bounds(&files, &dirs) {
        return MutationOutcome::Error(detail_resp(s, &m));
    }
    if files.keys().any(|p| p.starts_with(TRASH_PREFIX)) {
        return MutationOutcome::Error(detail_resp(403, "Trash records cannot be deleted"));
    }
    if files
        .keys()
        .any(|p| !p.to_ascii_lowercase().ends_with(".md"))
    {
        return MutationOutcome::Error(detail_resp(
            409,
            "The folder holds files this endpoint cannot show; remove it in the app",
        ));
    }
    let now = write::now_epoch();
    let mut trashed = Vec::with_capacity(files.len());
    for (p, row) in &files {
        match insert_capsule(&tx, p, row, now, None) {
            Ok(op_id) => trashed.push(op_id),
            Err((500, _)) => return MutationOutcome::Error(server::internal_error()),
            Err((s, m)) => return MutationOutcome::Error(detail_resp(s, m)),
        }
    }
    let prefix = format!("{full}/");
    let prefix_chars = prefix.chars().count() as i64;
    if tx
        .execute(
            "DELETE FROM files WHERE path = ?1 OR substr(path, 1, ?2) = ?3",
            params![&full, prefix_chars, &prefix],
        )
        .is_err()
        || tx
            .execute(
                "DELETE FROM directories WHERE path = ?1 OR substr(path, 1, ?2) = ?3",
                params![&full, prefix_chars, &prefix],
            )
            .is_err()
        || keep_parent(&tx, &full).is_err()
    {
        return MutationOutcome::Error(server::internal_error());
    }
    let touched: Vec<String> = files.keys().cloned().collect();
    if commit_ops(tx, &touched, now).is_err() {
        return MutationOutcome::Error(server::internal_error());
    }
    MutationOutcome::Success(no_store_value(
        200,
        &json!({ "deleted": relative, "trash": trashed }),
    ))
}

fn ops_preserve(
    managed: &Managed,
    protection: &ProtectionConfig,
    body: &Map<String, Value>,
) -> MutationOutcome {
    let relative = match parse_rel_path(body.get("path")) {
        Ok(r) => r,
        Err((s, m)) => return MutationOutcome::Error(detail_resp(s, m)),
    };
    let full = rules::join("", &[&relative]);
    let mut conn = match open_rw_full(managed.db_path()) {
        Ok(c) => c,
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    };
    let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(t) => t,
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    };
    match diary_backup_run::pending_effect(&tx) {
        Ok(true) => return MutationOutcome::Error(busy_resp()),
        Ok(false) => {}
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    }
    let Ok((files, dirs)) = load_tree(&tx, &full) else {
        return MutationOutcome::Error(server::internal_error());
    };
    if tree_kind(&files, &dirs, &full) != Some(NodeKind::File) {
        return MutationOutcome::Error(detail_resp(404, "File not found"));
    }
    match protection.protected(&full) {
        Ok(true) => {
            return MutationOutcome::Error(detail_resp(
                428,
                "Diary capture files, month files, the index and AI Memory need If-Match to be replaced",
            ));
        }
        Ok(false) => {}
        Err(_) => return MutationOutcome::Decline,
    }
    if let Err((s, m)) = check_version(
        NodeKind::File,
        &files,
        &dirs,
        &full,
        body.get("version"),
        "source",
    ) {
        return MutationOutcome::Error(detail_resp(s, &m));
    }
    let now = write::now_epoch();
    let Ok(restore_as) = rules::replaced_name(&relative, now) else {
        return MutationOutcome::Error(server::internal_error());
    };
    let Some(file_row) = files.get(&full) else {
        return MutationOutcome::Error(detail_resp(404, "File not found"));
    };
    let operation = match insert_capsule(&tx, &full, file_row, now, Some(&restore_as)) {
        Ok(op_id) => op_id,
        Err((500, _)) => return MutationOutcome::Error(server::internal_error()),
        Err((s, m)) => return MutationOutcome::Error(detail_resp(s, m)),
    };
    if commit_ops(tx, &[], now).is_err() {
        return MutationOutcome::Error(server::internal_error());
    }
    MutationOutcome::Success(no_store_value(
        200,
        &json!({ "path": relative, "trash": operation }),
    ))
}

fn ops_transfer(
    managed: &Managed,
    protection: &ProtectionConfig,
    body: &Map<String, Value>,
    keep_source: bool,
) -> MutationOutcome {
    let source_rel = match parse_rel_path(body.get("path")) {
        Ok(r) => r,
        Err((s, m)) => return MutationOutcome::Error(detail_resp(s, m)),
    };
    let dest_rel = match parse_rel_path(body.get("destination")) {
        Ok(r) => r,
        Err((s, m)) => return MutationOutcome::Error(detail_resp(s, m)),
    };
    let source = rules::join("", &[&source_rel]);
    let destination = rules::join("", &[&dest_rel]);
    if destination == source
        || destination
            .strip_prefix(&source)
            .is_some_and(|tail| tail.starts_with('/'))
    {
        return MutationOutcome::Error(detail_resp(
            403,
            "A folder cannot be moved or copied into itself",
        ));
    }
    let overwrite = body.get("overwrite") == Some(&Value::Bool(true));

    let mut conn = match open_rw_full(managed.db_path()) {
        Ok(c) => c,
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    };
    let tx = match conn.transaction_with_behavior(TransactionBehavior::Immediate) {
        Ok(t) => t,
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    };
    match diary_backup_run::pending_effect(&tx) {
        Ok(true) => return MutationOutcome::Error(busy_resp()),
        Ok(false) => {}
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    }
    let Ok((files, dirs)) = load_tree(&tx, &source) else {
        return MutationOutcome::Error(server::internal_error());
    };
    let Some(kind) = tree_kind(&files, &dirs, &source) else {
        return MutationOutcome::Error(detail_resp(404, "File or folder not found"));
    };

    let check_dest_protected = || -> Result<(), Option<(u16, &'static str)>> {
        match protection.protected(&destination) {
            Ok(true) => {
                return Err(Some((
                    403,
                    "Diary capture files, month files, the index and AI Memory are protected",
                )));
            }
            Ok(false) => {}
            Err(_) => return Err(None),
        }
        if keep_source || kind == NodeKind::Dir {
            for p in files.keys().chain(dirs.iter()) {
                let tail = p.strip_prefix(&source).unwrap_or("");
                let projected = format!("{destination}{tail}");
                match protection.protected(&projected) {
                    Ok(true) => {
                        return Err(Some((
                            403,
                            "Diary capture files, month files, the index and AI Memory are protected",
                        )));
                    }
                    Ok(false) => {}
                    Err(_) => return Err(None),
                }
            }
        }
        Ok(())
    };

    if keep_source {
        if let Err(err) = check_dest_protected() {
            return match err {
                Some((s, m)) => MutationOutcome::Error(detail_resp(s, m)),
                None => MutationOutcome::Decline,
            };
        }
        if body.contains_key("version") {
            if let Err((s, m)) =
                check_version(kind, &files, &dirs, &source, body.get("version"), "source")
            {
                return MutationOutcome::Error(detail_resp(s, &m));
            }
        }
    } else {
        if let Err(err) = refuse_protected(protection, &files, &dirs, &source) {
            return match err {
                Some((s, m)) => MutationOutcome::Error(detail_resp(s, m)),
                None => MutationOutcome::Decline,
            };
        }
        if let Err((s, m)) =
            check_version(kind, &files, &dirs, &source, body.get("version"), "source")
        {
            return MutationOutcome::Error(detail_resp(s, &m));
        }
        if let Err(err) = check_dest_protected() {
            return match err {
                Some((s, m)) => MutationOutcome::Error(detail_resp(s, m)),
                None => MutationOutcome::Decline,
            };
        }
    }
    if let Err((s, m)) = check_bounds(&files, &dirs) {
        return MutationOutcome::Error(detail_resp(s, &m));
    }
    if kind == NodeKind::File && !destination.to_ascii_lowercase().ends_with(".md") {
        return MutationOutcome::Error(detail_resp(403, "Only Markdown file names are allowed"));
    }
    match parent_exists(&tx, &destination) {
        Ok(true) => {}
        Ok(false) => {
            return MutationOutcome::Error(detail_resp(409, "Destination folder does not exist"))
        }
        Err(_) => return MutationOutcome::Error(server::internal_error()),
    }
    let Ok((dest_files, dest_dirs)) = load_tree(&tx, &destination) else {
        return MutationOutcome::Error(server::internal_error());
    };
    let dest_kind = tree_kind(&dest_files, &dest_dirs, &destination);
    let now = write::now_epoch();
    let mut replaced = false;
    if let Some(dk) = dest_kind {
        if !overwrite {
            return MutationOutcome::Error(detail_resp(
                412,
                "Destination exists; send Overwrite: T with its ETag to replace it",
            ));
        }
        if dk != NodeKind::File || kind != NodeKind::File {
            return MutationOutcome::Error(detail_resp(
                409,
                "Replacing folders is not supported; delete the destination first",
            ));
        }
        if let Err((s, m)) = check_version(
            dk,
            &dest_files,
            &dest_dirs,
            &destination,
            body.get("destinationVersion"),
            "destination",
        ) {
            return MutationOutcome::Error(detail_resp(s, &m));
        }
        let Some(old_row) = dest_files.get(&destination) else {
            return MutationOutcome::Error(server::internal_error());
        };
        if let Err((s, m)) = insert_capsule(&tx, &destination, old_row, now, None) {
            return if s == 500 {
                MutationOutcome::Error(server::internal_error())
            } else {
                MutationOutcome::Error(detail_resp(s, m))
            };
        }
        if tx
            .execute("DELETE FROM files WHERE path = ?", [&destination])
            .is_err()
        {
            return MutationOutcome::Error(server::internal_error());
        }
        replaced = true;
    }

    let mut touched = Vec::new();
    for (path, row) in &files {
        let tail = path.strip_prefix(&source).unwrap_or("");
        let target = format!("{destination}{tail}");
        if keep_source {
            let hash = rules::sha256(&row.data);
            if tx
                .execute(
                    "INSERT INTO files VALUES (?,?,?,?)",
                    params![&target, &row.data, &hash, now],
                )
                .is_err()
            {
                return MutationOutcome::Error(server::internal_error());
            }
        } else {
            if tx
                .execute(
                    "UPDATE files SET path = ?, updated = ? WHERE path = ?",
                    params![&target, now, path],
                )
                .is_err()
            {
                return MutationOutcome::Error(server::internal_error());
            }
            touched.push(path.clone());
        }
        touched.push(target);
    }
    for dir in &dirs {
        let tail = dir.strip_prefix(&source).unwrap_or("");
        let target = format!("{destination}{tail}");
        if keep_source {
            if tx
                .execute("INSERT OR IGNORE INTO directories VALUES (?)", [&target])
                .is_err()
            {
                return MutationOutcome::Error(server::internal_error());
            }
        } else if tx
            .execute(
                "UPDATE directories SET path = ? WHERE path = ?",
                params![&target, dir],
            )
            .is_err()
        {
            return MutationOutcome::Error(server::internal_error());
        }
    }
    if !keep_source && keep_parent(&tx, &source).is_err() {
        return MutationOutcome::Error(server::internal_error());
    }
    if commit_ops(tx, &touched, now).is_err() {
        return MutationOutcome::Error(server::internal_error());
    }
    MutationOutcome::Success(no_store_value(
        200,
        &json!({
            "path": source_rel,
            "destination": dest_rel,
            "replaced": replaced,
        }),
    ))
}

// ------------------------------------------------------------------ diary-workspace-transaction bridge

fn has_receipt_schema(db_path: &Path) -> bool {
    let Ok(conn) = open_ro(db_path) else {
        return false;
    };
    let has_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='workspace_operation_receipts')",
            [],
            |r| r.get(0),
        )
        .unwrap_or(false);
    if !has_table {
        return false;
    }
    conn.query_row(
        "SELECT value FROM meta WHERE key='workspace_operation_namespace'",
        [],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

fn read_namespace(db_path: &Path) -> Option<String> {
    let conn = open_ro(db_path).ok()?;
    conn.query_row(
        "SELECT value FROM meta WHERE key='workspace_operation_namespace'",
        [],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

fn parse_string_condition(body: &Map<String, Value>, key: &str) -> Result<Condition<String>, ()> {
    match body.get(key) {
        None => Ok(Condition::Absent),
        Some(Value::Null) => Ok(Condition::Null),
        Some(Value::String(s)) => Ok(Condition::Value(s.clone())),
        Some(_) => Err(()),
    }
}

fn parse_bool_condition(body: &Map<String, Value>, key: &str) -> Result<Condition<bool>, ()> {
    match body.get(key) {
        None => Ok(Condition::Absent),
        Some(Value::Null) => Ok(Condition::Null),
        Some(Value::Bool(b)) => Ok(Condition::Value(*b)),
        Some(_) => Err(()),
    }
}

fn run_dwt_ops(
    app: &App,
    uid: &str,
    managed: &Managed,
    layout: &Layout,
    body: &Map<String, Value>,
    op: &str,
) -> MutationOutcome {
    let Some(db_path_str) = abs_db_path(managed.db_path()) else {
        return MutationOutcome::Decline;
    };
    let Some(op_id) = body.get("operationId").and_then(Value::as_str) else {
        return MutationOutcome::Error(detail_resp(400, "Invalid operationId"));
    };
    let ns = match body.get("operationNamespace") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return MutationOutcome::Error(detail_resp(400, "Invalid operationNamespace")),
        None => read_namespace(managed.db_path()),
    };
    let Ok(source_version) = parse_string_condition(body, "version") else {
        return MutationOutcome::Error(detail_resp(400, "Invalid version"));
    };
    let Ok(destination_version) = parse_string_condition(body, "destinationVersion") else {
        return MutationOutcome::Error(detail_resp(400, "Invalid destinationVersion"));
    };
    let Ok(overwrite) = parse_bool_condition(body, "overwrite") else {
        return MutationOutcome::Error(detail_resp(400, "Invalid overwrite"));
    };
    let req = dwt::Request {
        version: 1,
        db_path: db_path_str,
        expected_tenant: uid.to_string(),
        operation_namespace: ns,
        op: op.to_string(),
        operation_id: Some(op_id.to_string()),
        capsule_id: body
            .get("capsuleId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        source: body.get("path").and_then(Value::as_str).map(str::to_owned),
        destination: body
            .get("destination")
            .and_then(Value::as_str)
            .map(str::to_owned),
        source_version,
        destination_version,
        overwrite,
        now: Some(write::now_epoch()),
        debounce: Some(DEBOUNCE_S),
        config: Some(protection_dto_for(layout)),
        limit: None,
        cursor: None,
    };
    execute_dwt(app, uid, &req, false)
}

fn run_dwt_trash(
    app: &App,
    uid: &str,
    managed: &Managed,
    layout: &Layout,
    body: &Map<String, Value>,
    operation: &str,
    action: &str,
) -> MutationOutcome {
    let Some(db_path_str) = abs_db_path(managed.db_path()) else {
        return MutationOutcome::Decline;
    };
    let Some(op_id) = body.get("operationId").and_then(Value::as_str) else {
        return MutationOutcome::Error(detail_resp(400, "Invalid operationId"));
    };
    let ns = match body.get("operationNamespace") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return MutationOutcome::Error(detail_resp(400, "Invalid operationNamespace")),
        None => read_namespace(managed.db_path()),
    };
    let Ok(source_version) = parse_string_condition(body, "version") else {
        return MutationOutcome::Error(detail_resp(409, "Invalid version"));
    };
    let req = dwt::Request {
        version: 1,
        db_path: db_path_str,
        expected_tenant: uid.to_string(),
        operation_namespace: ns,
        op: action.to_string(),
        operation_id: Some(op_id.to_string()),
        capsule_id: Some(operation.to_string()),
        source: body.get("path").and_then(Value::as_str).map(str::to_owned),
        destination: None,
        source_version,
        destination_version: Condition::Absent,
        overwrite: Condition::Absent,
        now: Some(write::now_epoch()),
        debounce: Some(DEBOUNCE_S),
        config: Some(protection_dto_for(layout)),
        limit: None,
        cursor: None,
    };
    execute_dwt(app, uid, &req, true)
}

fn execute_dwt(
    app: &App,
    uid: &str,
    req: &dwt::Request,
    add_index_pending: bool,
) -> MutationOutcome {
    match dwt::execute_guarded(req, |_tx| {
        if app.writers.is_fenced(uid) {
            Err(Fault::Database)
        } else {
            Ok(())
        }
    }) {
        Ok(rep) => {
            let Ok(mut val) = rep.body().to_value() else {
                return MutationOutcome::Error(server::internal_error());
            };
            if rep.status() == 200 {
                if add_index_pending {
                    if let Value::Object(ref mut map) = val {
                        map.insert("indexPending".into(), Value::Bool(true));
                    }
                }
                MutationOutcome::Success(no_store_value(200, &val))
            } else {
                let encoded = serde_json::to_vec(&val).unwrap_or_default();
                MutationOutcome::Error(json_raw(rep.status(), encoded))
            }
        }
        Err(fault) => MutationOutcome::Error(detail_resp(
            fault.status(),
            &format!("workspace transaction refused ({})", fault.code()),
        )),
    }
}

// ------------------------------------------------------------------ POST /api/workspace-import

/// Exact Python `workspace_restore.py` `MESSAGES` map.
pub fn reject_message(reason: Reject) -> &'static str {
    match reason {
        Reject::ArchiveTooLarge => "Archive exceeds 272 MiB",
        Reject::Invalid => "Invalid workspace archive or manifest",
        Reject::Entries => "Too many archive entries or duplicate paths",
        Reject::Path => "Invalid corpus path",
        Reject::EntryType => "Links, special files and encrypted entries are unsupported",
        Reject::EntryLimits => "Archive entry exceeds limits or uses unsupported compression",
        Reject::DirectoryNotEmpty => "Directory entries must be empty",
        Reject::TypeMismatch => "Archive entry type does not match its path",
        Reject::Expanded => "Expanded archive exceeds limits",
        Reject::ManifestSize => "Manifest exceeds 8 MiB",
        Reject::ManifestObject => "Invalid manifest object",
        Reject::Format => "Unsupported workspace format",
        Reject::Counts => "Invalid manifest counts",
        Reject::DuplicateDirectory => "Duplicate directory",
        Reject::FileRecord => "Invalid manifest file record",
        Reject::Overlap => "Duplicate or overlapping path",
        Reject::Checksum => "Source checksum or size mismatch",
        Reject::ParentOverlap => "File overlaps a parent directory",
        Reject::EntriesMismatch => "Archive contains missing or unlisted entries",
        Reject::TotalsInvalid => "Invalid manifest totals",
        Reject::TotalsMismatch => "Manifest totals mismatch",
    }
}

/// Python `workspace_import.destination_path(name)`.
pub fn destination_path(name: &str) -> Result<String, &'static str> {
    const BAD: &str = "Choose a new folder name of 1\u{2013}100 characters";
    let trimmed = py::strip(name);
    if trimmed.is_empty()
        || trimmed.chars().count() > 100
        || trimmed.contains('/')
        || trimmed.starts_with('.')
        || trimmed.chars().any(|c| (c as u32) < 32)
    {
        return Err(BAD);
    }
    let dest = format!("Imports/{trimmed}");
    if !wrv::safe_key(&dest) {
        return Err("Invalid corpus path");
    }
    Ok(dest)
}

/// Python `workspace_import.fingerprint(body, destination)`.
pub fn import_fingerprint(body: &[u8], destination: &str) -> String {
    let mut h = Sha256::new();
    h.update(destination.as_bytes());
    h.update([0]);
    h.update(body);
    format!("{:x}", h.finalize())
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn import_conflicts(conn: &Connection, destination: &str) -> Result<Vec<String>, rusqlite::Error> {
    let mut found = BTreeSet::new();
    let mut stmt = conn.prepare("SELECT path FROM files UNION SELECT path FROM directories")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let prefix = format!("{destination}/");
    for row in rows {
        let p = row?;
        if p == destination || p.starts_with(&prefix) {
            found.insert(p);
        }
    }
    for (at, _) in destination.match_indices('/') {
        if let Some(ancestor) = destination.get(..at) {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM files WHERE path = ?)",
                [ancestor],
                |r| r.get(0),
            )?;
            if exists {
                found.insert(ancestor.to_string());
            }
        }
    }
    Ok(found.into_iter().collect())
}

fn import_preview_op(managed: &Managed, body: &[u8], name: &str) -> Response<Body> {
    let archive = match wrv::verify_archive(body) {
        Ok(a) => a,
        Err(reason) => return detail_resp(400, reject_message(reason)),
    };
    let destination = match destination_path(name) {
        Ok(d) => d,
        Err(msg) => return detail_resp(400, msg),
    };
    let fp = import_fingerprint(body, &destination);
    let mut conn = match open_ro(managed.db_path()) {
        Ok(c) => c,
        Err(_) => return server::internal_error(),
    };
    let Ok(tx) = conn.transaction_with_behavior(TransactionBehavior::Deferred) else {
        return server::internal_error();
    };
    let applied: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM workspace_imports WHERE fingerprint = ?)",
            [&fp],
            |r| r.get(0),
        )
        .unwrap_or(false);
    let Ok(blocked) = import_conflicts(&tx, &destination) else {
        return server::internal_error();
    };
    let hashes: HashSet<String> = {
        let Ok(mut stmt) = tx.prepare("SELECT version FROM files") else {
            return server::internal_error();
        };
        let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) else {
            return server::internal_error();
        };
        match rows.collect::<Result<HashSet<_>, _>>() {
            Ok(h) => h,
            Err(_) => return server::internal_error(),
        }
    };
    let listing = archive.listing();
    let files: Vec<&str> = listing.files.iter().map(|f| f.path.as_str()).collect();
    let duplicates: Vec<&str> = listing
        .files
        .iter()
        .filter(|f| hashes.contains(&f.sha256))
        .map(|f| f.path.as_str())
        .collect();
    no_store_value(
        200,
        &json!({
            "fingerprint": fp,
            "destination": destination,
            "fileCount": listing.files.len(),
            "bytes": listing.bytes,
            "files": files,
            "directories": listing.directories,
            "conflicts": blocked,
            "duplicates": duplicates,
            "mode": "new-folder-only",
            "alreadyApplied": applied,
        }),
    )
}

fn import_apply_op(
    app: &App,
    uid: &str,
    managed: &Managed,
    body: &[u8],
    name: &str,
    reviewed: &str,
) -> MutationOutcome {
    let destination = match destination_path(name) {
        Ok(d) => d,
        Err(msg) => return MutationOutcome::Error(detail_resp(409, msg)),
    };
    let Some(db_path_str) = abs_db_path(managed.db_path()) else {
        return MutationOutcome::Decline;
    };
    let req = import_apply::Request {
        version: 1,
        db_path: db_path_str,
        expected_tenant: uid.to_string(),
        destination,
        reviewed_fingerprint: reviewed.to_string(),
        debounce: DEBOUNCE_S,
    };
    let applied = import_apply::apply_guarded(
        &req,
        body,
        || {
            let now = write::now_epoch();
            if now.is_finite() {
                Ok(now)
            } else {
                Err(ImportError::Clock)
            }
        },
        || {
            if app.writers.is_fenced(uid) {
                Err(ImportError::Database)
            } else {
                Ok(())
            }
        },
    );
    match applied {
        Ok(res) => MutationOutcome::Success(no_store_value(
            200,
            &json!({
                "destination": res.destination,
                "fileCount": res.file_count,
                "alreadyApplied": res.already_applied,
                "indexPending": true,
            }),
        )),
        Err(ImportError::Destination) => MutationOutcome::Error(detail_resp(
            409,
            "Choose a new folder name of 1\u{2013}100 characters",
        )),
        Err(ImportError::Fingerprint) => MutationOutcome::Error(detail_resp(
            409,
            "Archive or destination changed. Review a fresh preview.",
        )),
        Err(ImportError::Conflict) => MutationOutcome::Error(detail_resp(
            409,
            "Destination already exists or conflicts. Choose a new folder.",
        )),
        Err(ImportError::Archive(reason)) => {
            MutationOutcome::Error(detail_resp(409, reject_message(reason)))
        }
        Err(ImportError::BackupPending) => MutationOutcome::Error(crate::backup::uncertain()),
        Err(
            err @ (ImportError::Frame
            | ImportError::Database
            | ImportError::Schema
            | ImportError::Tenant
            | ImportError::Inactive
            | ImportError::Clock
            | ImportError::Generation),
        ) => {
            eprintln!(
                "noevia-diary: workspace import unavailable ({})",
                err.code()
            );
            MutationOutcome::Error(detail_resp(
                503,
                "Workspace import is unavailable. Try again later.",
            ))
        }
    }
}

// ------------------------------------------------------------------ SQLite helpers

fn abs_db_path(path: &Path) -> Option<String> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    abs.to_str().map(str::to_owned)
}

fn open_ro(path: &Path) -> Result<Connection, rusqlite::Error> {
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(WRITE_WAIT)?;
    Ok(conn)
}

fn open_rw_full(path: &Path) -> Result<Connection, rusqlite::Error> {
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(WRITE_WAIT)?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    Ok(conn)
}

// ------------------------------------------------------------------ unit tests

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn parse_switch_accepts_only_unset_empty_0_and_1() {
        assert_eq!(parse_switch(None), Ok(false));
        assert_eq!(parse_switch(Some("")), Ok(false));
        assert_eq!(parse_switch(Some("0")), Ok(false));
        assert_eq!(parse_switch(Some("1")), Ok(true));
        for bad in ["true", "false", "on", "off", "2", " 1", "1 ", "secret-val"] {
            let err = parse_switch(Some(bad)).unwrap_err();
            assert_eq!(err, INVALID_SWITCH_MSG);
        }
        assert!(!parse_switch(Some("secret-val"))
            .unwrap_err()
            .contains("secret-val"));
    }

    #[test]
    fn parse_switch_os_rejects_non_utf8_without_echo() {
        let bad = OsString::from_vec(vec![0xff, 0xfe, b'x']);
        let err = parse_switch_os(Some(bad.as_os_str())).unwrap_err();
        assert_eq!(err, INVALID_SWITCH_MSG);
        assert_eq!(parse_switch_os(None), Ok(false));
        assert_eq!(parse_switch_os(Some(OsStr::new("1"))), Ok(true));
    }

    #[test]
    fn destination_path_matches_python_rules() {
        assert_eq!(destination_path("Copy").unwrap(), "Imports/Copy");
        assert_eq!(
            destination_path("  My Folder  ").unwrap(),
            "Imports/My Folder"
        );
        for bad in [
            "",
            "   ",
            ".hidden",
            "a/b",
            "a\\b",
            "../up",
            "a\x01b",
            &"x".repeat(101),
        ] {
            assert!(destination_path(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn rel_path_status_codes_match_python() {
        assert_eq!(
            parse_rel_path(Some(&json!("notes/a.md"))).unwrap(),
            "notes/a.md"
        );
        assert_eq!(
            parse_rel_path(Some(&json!("/notes/a.md/"))).unwrap(),
            "notes/a.md"
        );
        assert_eq!(parse_rel_path(None).unwrap_err().0, 400);
        assert_eq!(parse_rel_path(Some(&json!("a\\b"))).unwrap_err().0, 400);
        assert_eq!(parse_rel_path(Some(&json!("/"))).unwrap_err().0, 403);
        assert_eq!(
            parse_rel_path(Some(&json!(".hidden/a.md"))).unwrap_err().0,
            403
        );
        assert_eq!(
            parse_rel_path(Some(&json!("a/../b.md"))).unwrap_err().0,
            403
        );
    }

    #[test]
    fn abs_db_path_resolves_relative_data_root() {
        let got = abs_db_path(Path::new("data/users/u/managed-diary.db")).unwrap();
        assert!(Path::new(&got).is_absolute(), "{got}");
        assert!(got.ends_with("data/users/u/managed-diary.db"), "{got}");
    }

    #[test]
    fn import_fingerprint_matches_python_sha256_contract() {
        let body = b"synthetic-zip-bytes";
        let dest = "Imports/Copy";
        let got = import_fingerprint(body, dest);
        let mut h = Sha256::new();
        h.update(b"Imports/Copy\0synthetic-zip-bytes");
        assert_eq!(got, format!("{:x}", h.finalize()));
        assert!(is_hex64(&got));
        assert!(!is_hex64("not-a-hex64"));
    }
}
