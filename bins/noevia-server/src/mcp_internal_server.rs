//! noevia#2987 (in-app tool server move, PR2): noevia's own MCP server (core `server/mcp-internal.cjs`),
//! served by this process on the loopback port core used (`MCP_INTERNAL_PORT`) behind
//! `NOEVIA_RUST_MCP_INTERNAL=1` (strict, read once; core reads the same key and then binds nothing there).
//! Unset or any other value: nothing here starts and core's listener answers as today.
//!
//! The wire is core's three JSON-RPC calls (`initialize`, `notifications/initialized`, `tools/list`,
//! `tools/call`; anything else is "method not found") on one POST path, with core's status codes, bodies and
//! error texts. Auth is core's capability token, unchanged: `base64url(payload).base64url(HMAC-SHA256)` under
//! `derive('mcp-internal-token')` (the key discovery and [`crate::mcp_call`] already mint with), version 1,
//! expiry, a discovery token that may list but never call, a write capability (`w`) every write tool needs, and
//! one `tools/call` per `jti` (core's replay guard). Identity comes only from the verified token.
//!
//! What answers each tool (the per-tool owner):
//! - the catalogue (`tools/list`): this process, from `mcp_internal_tools.v1.json` (core's 16 definitions,
//!   recorded by tools/gen-mcp-internal-catalogue.cjs), filtered as core constructs it: `diary_append` only with
//!   features.diaryMcpWrite as discovery reads it, the six storage tools only when the front offers them
//!   (NOEVIA_RUST_STORAGE_TOOLS=1 with NOEVIA_RUST_MCP_CALLS=1).
//! - `project_list_files`, `project_read_file`: this process when NOEVIA_RUST_INAPP_READS=1 and
//!   [`crate::project_file_read::inapp_answer`] words the answer as core does; otherwise core.
//! - `diary_read_month` (noevia-rs#920): this process, when its own Diary client reads the month for the token's
//!   account ([`Ports::diary_month`]); otherwise core. Named difference from core: core cuts a month longer than
//!   one tool result (core TOOL_RESULT_CAP, 8000 UTF-16 units) at its END, and the sidecar writes the month oldest
//!   day first, so a long month lost its newest entries and "what did I write most recently?" named an older day.
//!   [`diary_month_text`] keeps the newest entries instead and says the older ones were left out.
//! - every other tool (`diary_read_today`, `diary_list_months`, `diary_append`, `project_search`, the three project writes, the
//!   storage tools' refusal): core's executor, relayed to `POST /internal/mcp-internal/call` on core's main
//!   port with the store token and the same bearer (core verifies it again and runs it in the token's scope).
//!   With core down a relayed call answers an `isError` text instead (a write whose outcome is unknown says so).
//!
//! Named differences from core: the signature is decoded as strict base64url (core's decoder skips characters
//! outside the alphabet; every token core or this front mints is canonical either way); a body over 256 KiB is
//! answered 400 "invalid request" (core resets the connection while answering the same).
use crate::serve;
use axum::body::{Body, Bytes};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request, Response, StatusCode};
use axum::Router;
use js_json::JValue;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// The switch both sides read.
pub const SWITCH: &str = "NOEVIA_RUST_MCP_INTERNAL";
/// core `mcp-internal.cjs` `RELAY_PATH`.
pub const RELAY_PATH: &str = "/internal/mcp-internal/call";
/// What the front logs when it serves the in-app tools.
pub const STARTUP_LOG: &str = "noevia-server: NOEVIA_RUST_MCP_INTERNAL=1: noevia's own MCP tools are served here (core answers relayed calls only)";

const PROTOCOL_VERSION: &str = "2025-06-18";
const MAX_BODY_BYTES: usize = 256 * 1024;
const MAX_TOKEN_LEN: usize = 4096;
/// How long a tools/list waits for core's diaryMcpWrite construction value at a paired start.
const DIARY_SETTLE: Duration = Duration::from_secs(8);
/// Logged once per process when that wait runs out (noevia#3209): the setting name only, no content, no account.
pub const DIARY_SETTLE_LOG: &str = "noevia-server: noevia's own MCP tools waited 8 s for core to register features.diaryMcpWrite and it did not; the tool list uses the front's value until core does (logged once)";
const RELAY_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_RELAY_REPLY: usize = 8 * 1024 * 1024;
const CATALOGUE_JSON: &str = include_str!("mcp_internal_tools.v1.json");
const STORAGE_TOOLS: [&str; 6] = [
    "storage_list_folder",
    "storage_read_file",
    "storage_find_files",
    "storage_write_file",
    "storage_create_folder",
    "storage_delete_file",
];

/// `NOEVIA_RUST_MCP_INTERNAL=1`, read once.
pub fn native() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| switch_on(std::env::var(SWITCH).ok().as_deref()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BindState {
    Pending,
    Ready,
    Failed,
}

fn bind_channel() -> &'static tokio::sync::watch::Sender<BindState> {
    static TX: OnceLock<tokio::sync::watch::Sender<BindState>> = OnceLock::new();
    TX.get_or_init(|| tokio::sync::watch::channel(BindState::Pending).0)
}

/// Whether this process intends to bind the in-app MCP listener on loopback (`NOEVIA_RUST_MCP_INTERNAL=1`
/// with a valid plan and secrets key). Used by discovery (#3240/#3284) so its first pass waits briefly for
/// the local bind instead of logging a startup race failure and falling back to a 30–90 s retry window.
pub(crate) fn expect_bind(app: &crate::App) -> bool {
    if !native() {
        return false;
    }
    let internal = crate::mcp_discovery_backend::internal_server_url(&app.config.mcp);
    let port = std::env::var("MCP_INTERNAL_PORT").ok();
    let dav = std::env::var("COWORK_DAV_PORT").ok();
    matches!(
        plan(
            port.as_deref(),
            internal.as_deref(),
            app.config.port,
            dav.as_deref()
        ),
        Plan::Serve { .. }
    ) && app
        .mcp
        .as_ref()
        .and_then(|m| crate::mcp_discovery_backend::internal_token_key(m))
        .is_some()
}

/// Records a terminal bind state on `tx` even when no receiver is currently subscribed
/// (`tokio::sync::watch::Sender::send` drops the update when receiver_count == 0).
fn set_bind_state(tx: &tokio::sync::watch::Sender<BindState>, state: BindState) {
    let _ = tx.send_replace(state);
}

fn bind_pending_on(tx: &tokio::sync::watch::Sender<BindState>) -> bool {
    *tx.borrow() == BindState::Pending
}

/// Whether `start()` has not yet reported `Ready` or `Failed`.
pub(crate) fn bind_pending() -> bool {
    bind_pending_on(bind_channel())
}

/// Waits up to `timeout` for `start()` to finish binding the local in-app MCP listener.
/// Returns `true` when bound (`Ready`), `false` on bind failure or timeout.
pub(crate) async fn wait_bound(timeout: Duration) -> bool {
    wait_bound_on(bind_channel(), timeout).await
}

async fn wait_bound_on(tx: &tokio::sync::watch::Sender<BindState>, timeout: Duration) -> bool {
    let mut rx = tx.subscribe();
    let cur = *rx.borrow_and_update();
    if cur != BindState::Pending {
        return cur == BindState::Ready;
    }
    let ready = match tokio::time::timeout(timeout, rx.wait_for(|s| *s != BindState::Pending)).await
    {
        Ok(Ok(s)) => *s == BindState::Ready,
        _ => false,
    };
    ready
}

struct BindGuard(bool);
impl Drop for BindGuard {
    fn drop(&mut self) {
        if self.0 {
            set_bind_state(bind_channel(), BindState::Failed);
        }
    }
}

/// The strict `^1$` reading.
pub fn switch_on(value: Option<&str>) -> bool {
    value == Some("1")
}

/// core's 16 definitions, in core's order (every construction's list is a filter of it).
pub fn full_catalogue() -> &'static [JValue] {
    static ALL: OnceLock<Vec<JValue>> = OnceLock::new();
    ALL.get_or_init(|| match js_json::parse(CATALOGUE_JSON) {
        Ok(JValue::Arr(items)) => items,
        _ => Vec::new(),
    })
}

/// core `catalogueOf(createInternalTools(ports))` for one construction.
pub fn catalogue(diary_write: bool, storage: bool) -> Vec<JValue> {
    full_catalogue()
        .iter()
        .filter(|t| {
            let name = t.get("name").as_str().unwrap_or("");
            (diary_write || name != "diary_append") && (storage || !STORAGE_TOOLS.contains(&name))
        })
        .cloned()
        .collect()
}

/// core TOOL_RESULT_CAP (toolboxes.cjs), what one tool result may hold, in UTF-16 units.
pub const TOOL_RESULT_CAP: usize = 8000;

/// core `diary_read_month`'s `month`: `String(args.month || '').trim()` matching `/^\d{4}-\d{2}$/`. Only a
/// string month is read here (anything else is core's to answer, its error text included).
fn diary_month_arg(arguments: &JValue) -> Option<String> {
    let month = arguments.get("month").as_str()?;
    let month = month.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\u{0b}');
    let b = month.as_bytes();
    let shaped = b.len() == 7
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        });
    shaped.then(|| month.to_owned())
}

/// The model's copy of one month (noevia-rs#920): core's `out.log || '(no entries in <month>)'`, and a month
/// longer than [`TOOL_RESULT_CAP`] keeps its NEWEST entries (the log is oldest day first), from the start of a
/// line where one starts early in what is kept, after a first line that says the older entries were left out.
pub fn diary_month_text(month: &str, log: &str) -> String {
    if log.is_empty() {
        return format!("(no entries in {month})");
    }
    if log.encode_utf16().count() <= TOOL_RESULT_CAP {
        return log.to_owned();
    }
    let head = format!(
        "[{month} is longer than one read holds, so its older entries are left out. The entries below are its newest; the last one is the latest.]\n"
    );
    let room = TOOL_RESULT_CAP.saturating_sub(head.encode_utf16().count());
    let mut taken = 0;
    let mut start = log.len();
    for (i, c) in log.char_indices().rev() {
        taken += c.len_utf16();
        if taken > room {
            break;
        }
        start = i;
    }
    let mut tail = log.get(start..).unwrap_or("");
    if let Some(nl) = tail.find('\n').filter(|&nl| nl < tail.len() / 4) {
        tail = tail.get(nl + 1..).unwrap_or(tail);
    }
    format!("{head}{tail}")
}

fn is_write(entry: &JValue) -> bool {
    entry.get("annotations").get("readOnlyHint").as_bool() == Some(false)
}

// ── Capability tokens (core verifyToken / createReplayGuard) ───────────────────────────────────

/// Verified claims, or core's refusal reason.
pub fn verify_token(key: &[u8], token: &str, now_ms: i64) -> Result<JValue, &'static str> {
    // `token.length`: the header was read as latin1, one unit per byte.
    if token.chars().count() > MAX_TOKEN_LEN {
        return Err("malformed");
    }
    let Some(dot) = token.find('.') else {
        return Err("malformed");
    };
    if dot == 0 || token.get(dot + 1..).is_some_and(|r| r.contains('.')) {
        return Err("malformed");
    }
    let (body, sig) = (
        token.get(..dot).unwrap_or(""),
        token.get(dot + 1..).unwrap_or(""),
    );
    let given = b64url_decode(sig).unwrap_or_default();
    let expected = crate::mcp_discovery_backend::hmac_sha256(key, body.as_bytes());
    if given.len() != expected.len() || !same_bytes(&given, &expected) {
        return Err("bad signature");
    }
    let claims = b64url_decode(body)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .and_then(|t| js_json::parse(&t).ok())
        .ok_or("malformed")?;
    if !claims.truthy() || claims.get("v").as_num() != Some(1.0) {
        return Err("version");
    }
    match claims.get("exp").as_num() {
        Some(exp) if exp > now_ms as f64 => {}
        _ => return Err("expired"),
    }
    if !claims.get("jti").as_str().is_some_and(|j| !j.is_empty()) {
        return Err("malformed");
    }
    Ok(claims)
}

fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(s.trim_end_matches('='))
        .ok()
}

/// core `createReplayGuard`: one `tools/call` per `jti`.
#[derive(Default)]
pub struct ReplayGuard {
    used: Mutex<HashMap<String, f64>>,
}

impl ReplayGuard {
    pub fn consume(&self, claims: &JValue, now_ms: i64) -> bool {
        let jti = claims.get("jti").as_str().unwrap_or("").to_owned();
        let exp = claims.get("exp").as_num().unwrap_or(0.0);
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        if used.len() > 4096 {
            used.retain(|_, e| *e > now_ms as f64);
        }
        if used.contains_key(&jti) {
            return false;
        }
        used.insert(jti, exp);
        true
    }
}

// ── JSON-RPC (core rpcError / rpcOk / textResult) ────────────────────────────────────────────────

fn rpc_error(id: &JValue, code: i64, message: &str) -> JValue {
    JValue::obj([
        ("jsonrpc", JValue::from("2.0")),
        ("id", null_if_undefined(id)),
        (
            "error",
            JValue::obj([
                ("code", JValue::from(code)),
                ("message", JValue::from(message)),
            ]),
        ),
    ])
}

fn rpc_ok(id: &JValue, result: JValue) -> JValue {
    JValue::obj([
        ("jsonrpc", JValue::from("2.0")),
        ("id", null_if_undefined(id)),
        ("result", result),
    ])
}

/// `id ?? null`.
fn null_if_undefined(id: &JValue) -> JValue {
    if id.is_nullish() {
        JValue::Null
    } else {
        id.clone()
    }
}

/// core `textResult(text, isError)`.
pub fn text_result(text: &str, is_error: bool) -> JValue {
    let content = JValue::Arr(vec![JValue::obj([
        ("type", JValue::from("text")),
        ("text", JValue::from(text)),
    ])]);
    if is_error {
        JValue::obj([("content", content), ("isError", JValue::from(true))])
    } else {
        JValue::obj([("content", content)])
    }
}

/// One answer: status and body (`None`: an empty body, core's 202).
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Option<String>,
}

fn reply(status: u16, body: &JValue) -> Reply {
    Reply {
        status,
        body: Some(js_json::stringify(body).unwrap_or_else(|| "null".into())),
    }
}

/// What a relayed call came back as.
pub enum Relayed {
    /// core answered (status, body bytes).
    Answer(u16, Vec<u8>),
    /// Nothing was sent (core not reachable, refused the relay, or the relay is not configured).
    NotSent,
    /// Sent, but no complete answer came back (a write may have run).
    Unknown,
}

/// The executor ports (core's handlers that stay core's, and the front's own reads).
pub trait Ports: Send + Sync {
    /// features.diaryMcpWrite as discovery reads it.
    fn diary_write(&self) -> impl std::future::Future<Output = bool> + Send;
    /// The storage file tools are listed.
    fn storage_tools(&self) -> bool;
    /// The front's own answer to a project read, or `None` to leave it to core.
    fn inapp_read(
        &self,
        uid: &str,
        pid: Option<&str>,
        name: &str,
        arguments: &JValue,
    ) -> impl std::future::Future<Output = Option<JValue>> + Send;
    /// noevia-rs#920: the month's log (the sidecar's `log`, `""` for none) for account `uid` through the front's
    /// own Diary client, or `None` to leave the call to core (no Diary client, the add-on off, a held storage
    /// login, or any failure: core then answers as it always did).
    fn diary_month(
        &self,
        uid: &str,
        month: &str,
    ) -> impl std::future::Future<Output = Option<String>> + Send;
    /// Relay the call (raw body, the `Authorization` value) to core's executor.
    fn relay(
        &self,
        raw: Bytes,
        authorization: Option<String>,
    ) -> impl std::future::Future<Output = Relayed> + Send;
    fn now_ms(&self) -> i64;
}

/// The listener's state.
pub struct Server<P: Ports> {
    pub key: Vec<u8>,
    pub path: String,
    pub ports: P,
    pub guard: ReplayGuard,
}

const UNAVAILABLE: &str =
    "ERROR: noevia's own tools cannot run this one right now (its executor is not running). Try again in a moment.";
const UNKNOWN_OUTCOME: &str = "ERROR: noevia lost the answer to this change, so it cannot tell whether it was saved. Outcome unknown: check before trying again.";

impl<P: Ports> Server<P> {
    /// core's listener for one request: method, path, the `Authorization` header and the raw body.
    pub async fn handle(
        &self,
        method: &Method,
        path_and_query: &str,
        authorization: Option<&[u8]>,
        raw: Result<Bytes, ()>,
    ) -> Reply {
        let path = path_and_query.split('?').next().unwrap_or("");
        if method != Method::POST || path != self.path {
            return reply(404, &JValue::obj([("error", JValue::from("not found"))]));
        }
        let Ok(raw) = raw else {
            return reply(400, &rpc_error(&JValue::Null, -32600, "invalid request"));
        };
        let Ok(message) = js_json::parse(&String::from_utf8_lossy(&raw)) else {
            return reply(400, &rpc_error(&JValue::Null, -32700, "parse error"));
        };
        // Node reads headers as latin1 strings.
        let auth: String = authorization
            .map(|b| b.iter().map(|&c| char::from(c)).collect())
            .unwrap_or_default();
        let token = auth.strip_prefix("Bearer ").unwrap_or("");
        match self.rpc(&message, token, raw, &auth).await {
            Some(r) => r,
            None => reply(400, &rpc_error(&JValue::Null, -32600, "invalid request")),
        }
    }

    /// core `createHandler`'s `handle(message, token)`; `None` where core's would throw.
    async fn rpc(&self, message: &JValue, token: &str, raw: Bytes, auth: &str) -> Option<Reply> {
        // `message && message.id`, `message && message.method`
        let (id, method) = if message.truthy() {
            (message.get("id").clone(), message.get("method").clone())
        } else {
            (message.clone(), message.clone())
        };
        let claims = match verify_token(&self.key, token, self.ports.now_ms()) {
            Ok(c) => c,
            Err(why) => {
                return Some(reply(
                    401,
                    &rpc_error(&id, -32001, &format!("unauthorized: {why}")),
                ))
            }
        };
        match method.as_str() {
            Some("initialize") => {
                return Some(reply(
                    200,
                    &rpc_ok(
                        &id,
                        JValue::obj([
                            ("protocolVersion", JValue::from(PROTOCOL_VERSION)),
                            (
                                "capabilities",
                                JValue::obj([(
                                    "tools",
                                    JValue::obj(Vec::<(String, JValue)>::new()),
                                )]),
                            ),
                            (
                                "serverInfo",
                                JValue::obj([
                                    ("name", JValue::from("noevia-internal")),
                                    ("version", JValue::from("1")),
                                ]),
                            ),
                        ]),
                    ),
                ))
            }
            Some("notifications/initialized") => {
                return Some(Reply {
                    status: 202,
                    body: None,
                })
            }
            Some("tools/list") => {
                let list = catalogue(self.ports.diary_write().await, self.ports.storage_tools());
                return Some(reply(
                    200,
                    &rpc_ok(&id, JValue::obj([("tools", JValue::Arr(list))])),
                ));
            }
            Some("tools/call") => {}
            _ => {
                let shown = js_json::to_js_string(&method).ok()?;
                return Some(reply(
                    200,
                    &rpc_error(&id, -32601, &format!("method not found: {shown}")),
                ));
            }
        }
        if claims.get("d").truthy() {
            return Some(reply(
                403,
                &rpc_error(&id, -32002, "this token may list tools but not call them"),
            ));
        }
        if !claims.get("uid").truthy() {
            return Some(reply(
                403,
                &rpc_error(&id, -32002, "no user is in scope for this call"),
            ));
        }
        let params = if message.truthy() && message.get("params").truthy() {
            message.get("params").clone()
        } else {
            JValue::obj(Vec::<(String, JValue)>::new())
        };
        let name = params.get("name").as_str().unwrap_or("").to_owned();
        let all = catalogue(self.ports.diary_write().await, self.ports.storage_tools());
        let Some(entry) = all
            .iter()
            .find(|t| t.get("name").as_str() == Some(name.as_str()))
        else {
            return Some(reply(
                200,
                &rpc_ok(
                    &id,
                    text_result(&format!("ERROR: unknown tool \"{name}\""), true),
                ),
            ));
        };
        let write = is_write(entry);
        if write && !claims.get("w").truthy() {
            return Some(reply(
                403,
                &rpc_error(
                    &id,
                    -32003,
                    &format!("\"{name}\" changes data and was not approved"),
                ),
            ));
        }
        if !self.guard.consume(&claims, self.ports.now_ms()) {
            return Some(reply(
                401,
                &rpc_error(&id, -32004, "this authorization has already been used"),
            ));
        }
        let arguments = match params.get("arguments") {
            a @ JValue::Obj(_) => a.clone(),
            _ => JValue::obj(Vec::<(String, JValue)>::new()),
        };
        // The front's own project reads (claims are the token's, never the arguments').
        if matches!(name.as_str(), "project_list_files" | "project_read_file") {
            let uid = js_json::to_js_string(claims.get("uid")).ok()?;
            let pid = claims.get("pid");
            let pid = if pid.truthy() { pid.as_str() } else { None };
            if let Some(result) = self.ports.inapp_read(&uid, pid, &name, &arguments).await {
                return Some(reply(200, &rpc_ok(&id, result)));
            }
        }
        // noevia-rs#920: the Diary month read keeps the newest entries (claims are the token's, as above).
        if name == "diary_read_month" {
            if let Some(month) = diary_month_arg(&arguments) {
                let uid = js_json::to_js_string(claims.get("uid")).ok()?;
                if let Some(log) = self.ports.diary_month(&uid, &month).await {
                    let text = diary_month_text(&month, &log);
                    return Some(reply(200, &rpc_ok(&id, text_result(&text, false))));
                }
            }
        }
        let authorization = (!auth.is_empty()).then(|| auth.to_owned());
        Some(match self.ports.relay(raw, authorization).await {
            Relayed::Answer(status, body) => Reply {
                status,
                body: (!body.is_empty()).then(|| String::from_utf8_lossy(&body).into_owned()),
            },
            Relayed::NotSent => reply(200, &rpc_ok(&id, text_result(UNAVAILABLE, true))),
            Relayed::Unknown if write => {
                reply(200, &rpc_ok(&id, text_result(UNKNOWN_OUTCOME, true)))
            }
            Relayed::Unknown => reply(200, &rpc_ok(&id, text_result(UNAVAILABLE, true))),
        })
    }
}

/// The HTTP relay to core's main port.
pub struct HttpRelay {
    client: Option<reqwest::Client>,
    url: String,
    token: Option<String>,
}

impl HttpRelay {
    pub fn new(base: &str, token: Option<String>) -> Self {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(RELAY_TIMEOUT)
            .build()
            .ok();
        Self {
            client,
            url: format!("{base}{RELAY_PATH}"),
            token: token.filter(|t| !t.is_empty()),
        }
    }

    pub async fn send(&self, raw: Bytes, authorization: Option<String>) -> Relayed {
        let (Some(client), Some(token)) = (&self.client, &self.token) else {
            return Relayed::NotSent;
        };
        let mut req = client
            .post(&self.url)
            .header("x-noevia-store-token", token)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(raw);
        if let Some(a) = authorization {
            req = req.header(reqwest::header::AUTHORIZATION, a);
        }
        let mut resp = match req.send().await {
            Ok(r) => r,
            Err(e) if e.is_connect() || e.is_builder() => return Relayed::NotSent,
            Err(_) => return Relayed::Unknown,
        };
        let status = resp.status().as_u16();
        // core without the route (switch off there, or an older core): nothing ran.
        if status == 404 {
            return Relayed::NotSent;
        }
        let mut body = Vec::new();
        loop {
            match resp.chunk().await {
                Ok(Some(c)) => {
                    if body.len() + c.len() > MAX_RELAY_REPLY {
                        return Relayed::Unknown;
                    }
                    body.extend_from_slice(&c);
                }
                Ok(None) => break,
                Err(_) => return Relayed::Unknown,
            }
        }
        Relayed::Answer(status, body)
    }
}

/// The router: one fallback handler (core answers every path and method itself).
pub fn router<P: Ports + 'static>(
    server: Arc<Server<P>>,
    guard: Option<Arc<crate::code_net::CodeNetGuard>>,
) -> Router {
    Router::new().fallback(
        move |ConnectInfo(conn): ConnectInfo<serve::Conn>, request: Request<Body>| {
            let server = Arc::clone(&server);
            let guard = guard.clone();
            async move {
                if let Some(g) = guard {
                    if g.enabled()
                        && match conn.local {
                            Some(local) => g.refuses(local).await,
                            None => true,
                        }
                    {
                        return g.deny_listener("mcp-internal");
                    }
                }
                let (parts, body) = request.into_parts();
                let auth = header_bytes(&parts.headers);
                let raw = axum::body::to_bytes(body, MAX_BODY_BYTES)
                    .await
                    .map_err(|_| ());
                let pq = parts
                    .uri
                    .path_and_query()
                    .map(|p| p.as_str().to_owned())
                    .unwrap_or_else(|| parts.uri.path().to_owned());
                let out = server
                    .handle(&parts.method, &pq, auth.as_deref(), raw)
                    .await;
                to_response(out)
            }
        },
    )
}

fn header_bytes(h: &HeaderMap) -> Option<Vec<u8>> {
    h.get(axum::http::header::AUTHORIZATION)
        .map(|v| v.as_bytes().to_vec())
}

fn to_response(r: Reply) -> Response<Body> {
    let payload = r.body.unwrap_or_default();
    let mut resp = Response::new(Body::from(payload));
    *resp.status_mut() =
        StatusCode::from_u16(r.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    resp.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/json"),
    );
    resp
}

/// The wait behind [`Ports::diary_write`]: ask `state` (value, settled) every `step` until it is settled or `settle`
/// has passed, then answer the last value. The first time the wait runs out, in this process, `log` gets
/// [`DIARY_SETTLE_LOG`] once (noevia#3209); a settled answer logs nothing.
async fn settled_diary_write<F, Fut>(
    mut state: F,
    settle: Duration,
    step: Duration,
    logged: &AtomicBool,
    log: impl Fn(&str),
) -> bool
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = (bool, bool)>,
{
    let until = std::time::Instant::now() + settle;
    loop {
        let (on, settled) = state().await;
        if settled {
            return on;
        }
        if std::time::Instant::now() >= until {
            if !logged.swap(true, Ordering::SeqCst) {
                log(DIARY_SETTLE_LOG);
            }
            return on;
        }
        tokio::time::sleep(step).await;
    }
}

// ── Production wiring ───────────────────────────────────────────────────────────────────────────

/// The front's ports over [`crate::App`].
pub struct AppPorts {
    app: Arc<crate::App>,
    relay: HttpRelay,
}

impl Ports for AppPorts {
    async fn diary_write(&self) -> bool {
        // core lists diary_append from its start; while its registration is not readable yet (the first
        // seconds of a paired start) the front's value is only a placeholder, so wait for it a little
        // rather than answer a list without the tool (the discovery would keep that list).
        static LOGGED: AtomicBool = AtomicBool::new(false);
        settled_diary_write(
            || crate::mcp_discovery_backend::diary_mcp_write_state(&self.app),
            DIARY_SETTLE,
            Duration::from_millis(250),
            &LOGGED,
            |line| eprintln!("{line}"),
        )
        .await
    }

    fn storage_tools(&self) -> bool {
        storage_offered()
    }

    async fn inapp_read(
        &self,
        uid: &str,
        pid: Option<&str>,
        name: &str,
        arguments: &JValue,
    ) -> Option<JValue> {
        if !crate::project_file_read::inapp_enabled() {
            return None;
        }
        let data = self.app.config.data_dir.clone()?;
        let (uid, pid, name, arguments) = (
            uid.to_string(),
            pid.map(str::to_string),
            name.to_string(),
            arguments.clone(),
        );
        tokio::task::spawn_blocking(move || {
            crate::project_file_read::inapp_answer(
                &data,
                &uid,
                pid.as_deref(),
                &name,
                &arguments,
                |u| crate::project_file_read::account_active(&data, u),
            )
        })
        .await
        .ok()
        .flatten()
    }

    async fn diary_month(&self, uid: &str, month: &str) -> Option<String> {
        let diary = self.app.diary.as_ref()?;
        let data = self.app.config.data_dir.clone()?;
        let (layer, config, user) = (
            Arc::clone(&self.app.identity),
            diary.sidecar().config().clone(),
            uid.to_owned(),
        );
        // core's diary port: the account must exist, be enabled and have the Diary add-on; it runs as
        // `{ user, legacy: false }` (runAs), which is `Tenant::load_user` with the account's own role.
        let tenant = tokio::task::spawn_blocking(move || {
            let store = layer.store_blocking().ok()?;
            let role = store
                .read(|r| {
                    r.row(
                        "SELECT u.role FROM users u JOIN user_features f ON f.user_id=u.id WHERE u.id=?1 AND u.disabled_at IS NULL AND f.diary_enabled != 0",
                        [&user],
                        |r| r.get::<_, String>(0),
                    )
                })
                .ok()??;
            let role = if role == "admin" {
                server_auth::Role::Admin
            } else {
                server_auth::Role::Member
            };
            let tenant =
                server_diary::Tenant::load_user(&user, role, &store, &data, &config).ok()?;
            // A held storage login (or one that cannot be read) is core's to answer.
            if let Some(s) = tenant.storage_identity() {
                let fp = server_projects::storage_latch::fingerprint(
                    s.kind, s.base_url, s.bucket, s.username, &s.secret,
                );
                let held = server_projects::storage_latch::blocked(
                    &data,
                    &user,
                    &fp,
                    server_projects::wall_ms(),
                );
                if !matches!(held, Ok(None)) {
                    return None;
                }
            }
            Some(tenant)
        })
        .await
        .ok()??;
        let reply = diary
            .sidecar()
            .fetch_json(
                &tenant,
                reqwest::Method::GET,
                &format!("/api/day?month={month}"),
                None,
                Duration::from_secs(15),
            )
            .await
            .ok()?;
        if !reply.ok {
            return None;
        }
        // `out.log || ...`: a missing or empty log is no entries; any other non-text log is core's.
        match reply.body?.get("log") {
            JValue::Str(s) => Some(s.clone()),
            JValue::Undefined | JValue::Null | JValue::Bool(false) => Some(String::new()),
            _ => None,
        }
    }

    async fn relay(&self, raw: Bytes, authorization: Option<String>) -> Relayed {
        self.relay.send(raw, authorization).await
    }

    fn now_ms(&self) -> i64 {
        crate::identity::now_ms()
    }
}

#[cfg(feature = "rust-storage-browse")]
fn storage_offered() -> bool {
    crate::storage_tools_call::offered()
}

#[cfg(not(feature = "rust-storage-browse"))]
fn storage_offered() -> bool {
    false
}

/// What core's startup checks decide (port, an `internal` server entry, the port free of the UI's and DAV's).
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// Serve on this port at this path.
    Serve { port: u16, path: String },
    /// Nothing to serve; the warning core prints, if any.
    Idle(Option<String>),
}

/// core index.cjs's three-way check, with the path `new URL(url).pathname || '/mcp'`.
pub fn plan(
    port: Option<&str>,
    internal_url: Option<&str>,
    ui_port: u16,
    dav_port: Option<&str>,
) -> Plan {
    let port: u16 = port.and_then(|p| p.trim().parse::<u16>().ok()).unwrap_or(0);
    match (port, internal_url) {
        (0, None) => Plan::Idle(None),
        (p, None) => Plan::Idle(Some(format!(
            "[mcp] MCP_INTERNAL_PORT={p} is set but no MCP_SERVERS entry uses |internal, so nothing will call it. Add: noevia|http://127.0.0.1:{p}/mcp|internal"
        ))),
        (0, Some(_)) => Plan::Idle(Some(
            "[mcp] an MCP_SERVERS entry uses |internal but MCP_INTERNAL_PORT is not set, so noevia's own tools will not answer.".into(),
        )),
        (p, Some(url)) => {
            let dav: u16 = dav_port.and_then(|d| d.trim().parse().ok()).unwrap_or(0);
            if p == ui_port || p == dav {
                return Plan::Idle(Some(
                    "MCP_INTERNAL_PORT must differ from UI_PORT and COWORK_DAV_PORT".into(),
                ));
            }
            let path = url::Url::parse(url)
                .ok()
                .map(|u| u.path().to_owned())
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "/mcp".into());
            Plan::Serve { port: p, path }
        }
    }
}

/// Starts the listener when the switch is on (and core's checks pass). Never stops the front: a port that
/// cannot be bound is logged, and discovery then finds the server down as it would with core's listener down.
pub async fn start(
    app: &Arc<crate::App>,
    mut stop: tokio::sync::watch::Receiver<bool>,
) -> Option<tokio::task::JoinHandle<()>> {
    let mut guard = BindGuard(true);
    if !native() {
        return None;
    }
    let internal = crate::mcp_discovery_backend::internal_server_url(&app.config.mcp);
    let port = std::env::var("MCP_INTERNAL_PORT").ok();
    let dav = std::env::var("COWORK_DAV_PORT").ok();
    let (port, path) = match plan(
        port.as_deref(),
        internal.as_deref(),
        app.config.port,
        dav.as_deref(),
    ) {
        Plan::Serve { port, path } => (port, path),
        Plan::Idle(warning) => {
            if let Some(w) = warning {
                eprintln!("noevia-server: {w}");
            }
            return None;
        }
    };
    let Some(key) = app
        .mcp
        .as_ref()
        .and_then(|m| crate::mcp_discovery_backend::internal_token_key(m))
    else {
        eprintln!("noevia-server: {SWITCH}=1 but no secrets key is available, so noevia's own MCP tools are not served");
        return None;
    };
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("noevia-server: cannot listen on 127.0.0.1:{port} for noevia's own MCP tools: {e} (core must carry {SWITCH} and leave the port free)");
            return None;
        }
    };
    println!("{STARTUP_LOG}");
    println!("noevia-server: noevia internal MCP on http://127.0.0.1:{port}{path} (loopback only, never published)");
    let (base, token) = app.config.turn_fence_node.clone();
    let server = Arc::new(Server {
        key,
        path,
        ports: AppPorts {
            app: Arc::clone(app),
            relay: HttpRelay::new(&base, token),
        },
        guard: ReplayGuard::default(),
    });
    let limits = serve::Limits {
        header_read: Duration::from_secs(15),
        ..serve::Limits::default()
    };
    let handle = tokio::spawn(serve::serve_router(
        listener,
        router(server, Some(Arc::clone(&app.code_net))),
        limits,
        async move {
            let _ = stop.wait_for(|s| *s).await;
        },
    ));
    guard.0 = false;
    set_bind_state(bind_channel(), BindState::Ready);
    crate::mcp_discovery_backend::nudge_internal_bound(app);
    Some(handle)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bind_wait_wakes_on_ready_and_failed() {
        let (tx, _rx) = tokio::sync::watch::channel(BindState::Pending);
        let tx2 = tx.clone();
        let waiter = tokio::spawn(async move { wait_bound_on(&tx2, Duration::from_secs(5)).await });
        tokio::time::sleep(Duration::from_millis(15)).await;
        let _ = tx.send(BindState::Ready);
        assert!(waiter.await.unwrap());

        let (txf, _rxf) = tokio::sync::watch::channel(BindState::Pending);
        let txf2 = txf.clone();
        let waiter_fail =
            tokio::spawn(async move { wait_bound_on(&txf2, Duration::from_secs(5)).await });
        tokio::time::sleep(Duration::from_millis(15)).await;
        set_bind_state(&txf, BindState::Failed);
        assert!(!waiter_fail.await.unwrap());
    }

    #[tokio::test]
    async fn bind_state_persists_with_no_live_receiver() {
        // Drop the initial receiver immediately (same as bind_channel().0) so receiver_count == 0.
        let (tx, rx) = tokio::sync::watch::channel(BindState::Pending);
        drop(rx);
        assert!(bind_pending_on(&tx));
        set_bind_state(&tx, BindState::Ready);
        assert!(
            !bind_pending_on(&tx),
            "Ready state must survive with 0 receivers"
        );
        let start = std::time::Instant::now();
        assert!(wait_bound_on(&tx, Duration::from_secs(5)).await);
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "wait_bound_on must return immediately after Ready, not wait 5s"
        );

        let (txf, rxf) = tokio::sync::watch::channel(BindState::Pending);
        drop(rxf);
        assert!(bind_pending_on(&txf));
        set_bind_state(&txf, BindState::Failed);
        assert!(
            !bind_pending_on(&txf),
            "Failed state must survive with 0 receivers"
        );
        let start_f = std::time::Instant::now();
        assert!(!wait_bound_on(&txf, Duration::from_secs(5)).await);
        assert!(
            start_f.elapsed() < Duration::from_millis(500),
            "wait_bound_on must return immediately after Failed, not wait 5s"
        );
    }

    #[test]
    fn the_switch_is_strict() {
        assert!(switch_on(Some("1")));
        for v in [
            None,
            Some(""),
            Some("0"),
            Some("true"),
            Some("1 "),
            Some(" 1"),
            Some("on"),
        ] {
            assert!(!switch_on(v), "{v:?}");
        }
    }

    #[test]
    fn plan_is_cores_three_way_check() {
        let url = Some("http://127.0.0.1:8022/mcp");
        assert_eq!(plan(None, None, 9020, None), Plan::Idle(None));
        assert!(
            matches!(plan(Some("8022"), None, 9020, None), Plan::Idle(Some(w)) if w.contains("no MCP_SERVERS entry uses |internal"))
        );
        assert!(
            matches!(plan(None, url, 9020, None), Plan::Idle(Some(w)) if w.contains("MCP_INTERNAL_PORT is not set"))
        );
        assert!(matches!(
            plan(Some("9020"), url, 9020, None),
            Plan::Idle(Some(_))
        ));
        assert!(matches!(
            plan(Some("8022"), url, 9020, Some("8022")),
            Plan::Idle(Some(_))
        ));
        assert_eq!(
            plan(Some("8022"), url, 9020, Some("8090")),
            Plan::Serve {
                port: 8022,
                path: "/mcp".into()
            }
        );
        assert_eq!(
            plan(
                Some("8022"),
                Some("http://127.0.0.1:8022/rpc/x"),
                9020,
                None
            ),
            Plan::Serve {
                port: 8022,
                path: "/rpc/x".into()
            }
        );
        assert_eq!(
            plan(Some("8022"), Some("not a url"), 9020, None),
            Plan::Serve {
                port: 8022,
                path: "/mcp".into()
            }
        );
    }

    #[test]
    fn the_contract_holds_cores_sixteen_tools_and_their_write_set() {
        let all = full_catalogue();
        assert_eq!(all.len(), 16);
        let writes: Vec<&str> = all
            .iter()
            .filter(|t| is_write(t))
            .filter_map(|t| t.get("name").as_str())
            .collect();
        assert_eq!(
            writes,
            [
                "diary_append",
                "project_create_file",
                "project_append_file",
                "project_replace_text",
                "storage_write_file",
                "storage_create_folder",
                "storage_delete_file"
            ]
        );
        assert_eq!(catalogue(false, false).len(), 9);
        assert_eq!(catalogue(true, false).len(), 10);
        assert_eq!(catalogue(false, true).len(), 15);
    }

    #[tokio::test]
    async fn the_diary_write_wait_logs_once_when_it_runs_out_and_never_when_settled() {
        let logged = AtomicBool::new(false);
        let lines = Mutex::new(Vec::<String>::new());
        let log = |l: &str| lines.lock().unwrap().push(l.to_owned());
        let (ms30, ms5) = (Duration::from_millis(30), Duration::from_millis(5));
        // settled at once: the value, no log, flag untouched
        assert!(settled_diary_write(|| async { (true, true) }, ms30, ms5, &logged, &log).await);
        assert!(lines.lock().unwrap().is_empty() && !logged.load(Ordering::SeqCst));
        // settles on the third read: waits, no log
        let reads = std::sync::atomic::AtomicUsize::new(0);
        let late = || {
            let n = reads.fetch_add(1, Ordering::SeqCst) + 1;
            async move { (false, n >= 3) }
        };
        assert!(!settled_diary_write(late, ms30, ms5, &logged, &log).await);
        assert!(lines.lock().unwrap().is_empty());
        // never settles: the placeholder value after the wait, ONE line, and not again on the next timeout
        assert!(settled_diary_write(|| async { (true, false) }, ms30, ms5, &logged, &log).await);
        assert!(settled_diary_write(|| async { (true, false) }, ms30, ms5, &logged, &log).await);
        let got = lines.lock().unwrap().clone();
        assert_eq!(got, [DIARY_SETTLE_LOG]);
    }

    #[test]
    fn the_diary_write_timeout_line_names_the_setting_and_the_wait_and_carries_no_content() {
        assert!(DIARY_SETTLE_LOG.contains("features.diaryMcpWrite"));
        assert!(DIARY_SETTLE_LOG.contains(&format!("{} s", DIARY_SETTLE.as_secs())));
        assert!(!DIARY_SETTLE_LOG.contains('{') && !DIARY_SETTLE_LOG.contains("token"));
    }
}
