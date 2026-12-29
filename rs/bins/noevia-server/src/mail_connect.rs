//! Connect Gmail routes (`/api/mail/*`, off unless `NOEVIA_MAIL_SOCKET` is set; `docs/mail-connect.md`).
//!
//! Only the one account that has Novie's page (`NOEVIA_NOVIE_TAB_ACCOUNT`, administrator, browser
//! session only). The server generates `state` (32 random bytes) and PKCE S256 in memory only,
//! bound to session, account and mailbox for 10 minutes, one use, removed before anything else
//! happens. The mail service swaps the code over a local Unix socket; the refresh token and client
//! secret never reach this server. Google's `code` and `state` are never logged or put in redirects.

pub mod socket;

use crate::{identity, novie_tab, reply, App};
use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use rand_core::{OsRng, RngCore};
use serde_json::{json, Value};
use server_auth::{Credential, Creds, Role};
use sha2::{Digest, Sha256};
use socket::{AccountRow, ConnectFailCode, ConnectOutcome, EndReason, MailState, MailboxId, Right};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

/// Absolute path to the isolated mail service's Unix socket. Unset or empty = feature off.
pub const SOCKET_ENV: &str = "NOEVIA_MAIL_SOCKET";

pub const PREFIX: &str = "/api/mail";
pub const ACCOUNTS_PATH: &str = "/api/mail/accounts";
pub const BACK_PATH: &str = "/api/mail/google/back";
/// The flag in `GET /api/features`, for that one account when configured.
pub const FLAG: &str = "mail";

const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const PAGE_HASH_BASE: &str = "/#/settings/accounts-ai";
const PENDING_TTL_MS: i64 = 10 * 60 * 1000;
const LAST_TRY_TTL_MS: i64 = 10 * 60 * 1000;
const MAX_CONNECT_BODY: usize = 64;
const MAX_QUERY_LEN: usize = 4096;
const MAX_CODE_LEN: usize = 2048;
const MAX_STATE_LEN: usize = 256;

/// Operator configuration for Mail Connect.
#[derive(Clone)]
pub struct Settings {
    account: String,
    socket: PathBuf,
    expected_peer_uid: u32,
    timeout: Duration,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("mail_connect::Settings(..)")
    }
}

impl Settings {
    /// `Ok(None)` when `NOEVIA_MAIL_SOCKET` is unset or empty.
    /// Returns `Err` if set to an invalid socket path or without `NOEVIA_NOVIE_TAB_ACCOUNT`.
    pub fn read(get: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, String> {
        let socket_raw = get(SOCKET_ENV).unwrap_or_default();
        let socket_trimmed = socket_raw.trim();
        if socket_trimmed.is_empty() {
            return Ok(None);
        }
        if !valid_socket_path(socket_trimmed) {
            return Err(format!(
                "{SOCKET_ENV}: must be an absolute Unix socket path of letters, digits and / . _ - (max 107 bytes, no ..)"
            ));
        }
        let account = get(novie_tab::ACCOUNT_ENV)
            .unwrap_or_default()
            .trim()
            .to_owned();
        if account.is_empty() {
            return Err(format!(
                "{SOCKET_ENV}: requires {acct} to name the one account",
                acct = novie_tab::ACCOUNT_ENV
            ));
        }
        Ok(Some(Self {
            account,
            socket: PathBuf::from(socket_trimmed),
            expected_peer_uid: socket::MAIL_SERVICE_UID,
            timeout: socket::MAX_TIMEOUT,
        }))
    }

    /// Whether this is the one allowed account id.
    pub fn is_for(&self, account: &str) -> bool {
        self.account == account
    }

    /// Shortens the mail-service timeout for tests (clamped to [`socket::MAX_TIMEOUT`]).
    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout.clamp(Duration::from_millis(50), socket::MAX_TIMEOUT);
    }

    /// Overrides the expected `SO_PEERCRED` UID for tests against an unprivileged synthetic service.
    /// Production always uses [`socket::MAIL_SERVICE_UID`].
    pub fn set_expected_peer_uid_for_test(&mut self, uid: u32) {
        self.expected_peer_uid = uid;
    }

    pub fn expected_peer_uid(&self) -> u32 {
        self.expected_peer_uid
    }

    pub fn socket(&self) -> &std::path::Path {
        &self.socket
    }

    pub fn timeout(&self) -> Duration {
        self.timeout
    }
}

fn valid_socket_path(p: &str) -> bool {
    p.starts_with('/')
        && !p.ends_with('/')
        && p.len() > 1
        && p.len() <= 107
        && !p
            .split('/')
            .skip(1)
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        && p.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
}

/// Closed list of callback `result` values sent to the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackResult {
    Connected,
    Cancelled,
    OtherAccount,
    Rights,
    TooOld,
    NotHere,
    Project,
    SwitchedOff,
    Service,
    Failed,
}

impl BackResult {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Connected => "connected",
            Self::Cancelled => "cancelled",
            Self::OtherAccount => "other_account",
            Self::Rights => "rights",
            Self::TooOld => "too_old",
            Self::NotHere => "not_here",
            Self::Project => "project",
            Self::SwitchedOff => "switched_off",
            Self::Service => "service",
            Self::Failed => "failed",
        }
    }
}

/// In-memory pending OAuth authorization flow, removed immediately on callback use.
struct PendingFlow {
    state_hash: [u8; 32],
    verifier: Zeroizing<String>,
    session_hash: String,
    account_id: String,
    mailbox: MailboxId,
    redirect: String,
    expires_at_ms: i64,
}

/// Last known snapshot of a mailbox from the mail service (in memory only).
#[derive(Clone)]
struct Snapshot {
    state: MailState,
    address: Option<String>,
    since: Option<String>,
    last_read: Option<String>,
    ended_at: Option<String>,
    reason: Option<EndReason>,
    rights: Vec<Right>,
    checked_at: Option<String>,
    has_client: bool,
}

impl Snapshot {
    fn from_row(row: &AccountRow, checked_at: Option<String>) -> Self {
        Self {
            state: row.state,
            address: row.address.clone(),
            since: row.since.clone(),
            last_read: row.last_read.clone(),
            ended_at: row.ended_at.clone(),
            reason: row.reason,
            rights: row.rights.clone(),
            checked_at,
            has_client: row.client.as_deref().is_some_and(|c| !c.is_empty()),
        }
    }

    fn empty() -> Self {
        Self {
            state: MailState::Unknown,
            address: None,
            since: None,
            last_read: None,
            ended_at: None,
            reason: None,
            rights: Vec::new(),
            checked_at: None,
            has_client: false,
        }
    }
}

#[derive(Clone)]
struct LastTry {
    address: String,
    at: String,
    expires_at_ms: i64,
}

/// One value per mailbox, reached by its id, so there is no index that could be out of range.
#[derive(Default)]
struct PerMailbox<T> {
    his: T,
    novie: T,
}

impl<T> PerMailbox<T> {
    fn get(&self, id: MailboxId) -> &T {
        match id {
            MailboxId::His => &self.his,
            MailboxId::Novie => &self.novie,
        }
    }

    fn get_mut(&mut self, id: MailboxId) -> &mut T {
        match id {
            MailboxId::His => &mut self.his,
            MailboxId::Novie => &mut self.novie,
        }
    }

    fn each_mut(&mut self) -> [&mut T; 2] {
        [&mut self.his, &mut self.novie]
    }
}

struct Inner {
    pending: PerMailbox<Option<PendingFlow>>,
    snapshots: PerMailbox<Option<Snapshot>>,
    last_tries: PerMailbox<Option<LastTry>>,
}

type LogFn = Arc<dyn Fn(&str) + Send + Sync>;

/// In-memory state owned by `App`. Nothing here is persisted to disk or database.
pub struct State {
    inner: Mutex<Inner>,
    /// One concurrent slot for `GET /api/mail/accounts` polls; never blocks actions.
    poll_slot: Arc<Semaphore>,
    /// One concurrent slot for Connect / Disconnect / callback exchanges.
    action_slot: Arc<Semaphore>,
    clock_offset_ms: std::sync::atomic::AtomicI64,
    log: Mutex<Option<LogFn>>,
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

impl State {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                pending: PerMailbox::default(),
                snapshots: PerMailbox::default(),
                last_tries: PerMailbox::default(),
            }),
            poll_slot: Arc::new(Semaphore::new(1)),
            action_slot: Arc::new(Semaphore::new(1)),
            clock_offset_ms: std::sync::atomic::AtomicI64::new(0),
            log: Mutex::new(None),
        }
    }

    /// Advances the internal clock (in milliseconds) for expiry tests without sleeping.
    pub fn advance_clock_ms(&self, delta_ms: i64) {
        self.clock_offset_ms
            .fetch_add(delta_ms, std::sync::atomic::Ordering::SeqCst);
    }

    /// Installs a log sink (in addition to `eprintln!`) so tests can inspect every emitted line.
    pub fn set_log_sink(&self, sink: LogFn) {
        if let Ok(mut slot) = self.log.lock() {
            *slot = Some(sink);
        }
    }

    fn now_ms(&self) -> i64 {
        identity::now_ms().saturating_add(
            self.clock_offset_ms
                .load(std::sync::atomic::Ordering::SeqCst),
        )
    }

    fn note(&self, line: String) {
        if let Ok(slot) = self.log.lock() {
            if let Some(sink) = slot.as_ref() {
                sink(&line);
            }
        }
        eprintln!("{line}");
    }
}

fn note_op(state: &State, op: &'static str, outcome: &'static str, mailbox: Option<MailboxId>, since: Instant) {
    let ms = since.elapsed().as_millis();
    let line = match mailbox {
        Some(id) => format!("[mail-connect] {op} {outcome} mailbox={} ms={ms}", id.as_str()),
        None => format!("[mail-connect] {op} {outcome} ms={ms}"),
    };
    state.note(line);
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b.iter())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

fn sha256_bytes(s: &str) -> [u8; 32] {
    let digest = Sha256::digest(s.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn random_b64url_32() -> Zeroizing<String> {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let encoded = URL_SAFE_NO_PAD.encode(bytes);
    // Wipe raw stack buffer.
    bytes.fill(0);
    Zeroizing::new(encoded)
}

/// RFC 7636 S256 code challenge: `BASE64URL_NO_PAD(SHA256(verifier))`.
pub fn pkce_challenge_s256(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    URL_SAFE_NO_PAD.encode(digest)
}

fn format_rfc3339_secs(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or(chrono::DateTime::UNIX_EPOCH)
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Builds Google's authorization URL from fixed parts in code.
/// Never includes `include_granted_scopes`.
pub fn build_google_auth_url(
    client_id: &str,
    redirect_uri: &str,
    mailbox: MailboxId,
    state: &str,
    code_challenge: &str,
) -> Option<String> {
    let mut url = url::Url::parse(GOOGLE_AUTH_URL).ok()?;
    url.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", mailbox.google_scope())
        .append_pair("access_type", "offline")
        .append_pair("prompt", "consent")
        .append_pair("state", state)
        .append_pair("code_challenge", code_challenge)
        .append_pair("code_challenge_method", "S256");
    Some(url.into())
}

/// Validates and normalizes the server's configured public origin (never from request headers).
pub fn validate_public_origin(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let parsed = url::Url::parse(trimmed).ok()?;
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return None;
    }
    let host = parsed.host_str()?;
    let is_loopback = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    let scheme_ok = parsed.scheme() == "https" || (parsed.scheme() == "http" && is_loopback);
    if !scheme_ok {
        return None;
    }
    let path = parsed.path();
    if path != "/" && !path.is_empty() {
        return None;
    }
    Some(parsed.origin().ascii_serialization())
}

fn configured_redirect_uri(app: &App) -> Option<String> {
    let env_origin = app
        .config
        .account
        .as_ref()
        .map(|a| a.public_origin.as_str())
        .unwrap_or("");
    let setting = |key: &str| -> Option<String> {
        let store = app.identity.store_blocking().ok()?;
        store
            .read(|r| {
                r.row("SELECT value FROM settings WHERE key=?1", [key], |row| {
                    row.get::<_, String>(0)
                })
            })
            .ok()
            .flatten()
            .filter(|v| !v.is_empty())
    };
    let raw = setting("public_origin_admin")
        .or_else(|| (!env_origin.is_empty()).then(|| env_origin.to_owned()))
        .or_else(|| setting("public_origin"))?;
    let origin = validate_public_origin(&raw)?;
    Some(format!("{origin}{BACK_PATH}"))
}

/// True when `path` is `/api/mail` or under `/api/mail/`.
pub fn is_mail_path(path: &str) -> bool {
    path == PREFIX
        || path
            .strip_prefix(PREFIX)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// True when the request targets the OAuth return route (used to prevent HEAD -> GET conversion).
pub fn is_back_path(path: &str) -> bool {
    path == BACK_PATH
}

/// Returns `Some(creds)` only when Mail Connect is enabled AND the request targets `/api/mail/*`.
pub fn knock(app: &App, req: &Request<Body>) -> Option<Creds> {
    app.config.mail_connect.as_ref()?;
    let raw = req.uri().path();
    let whatwg = identity::whatwg_pathname_of(req.uri());
    let hits = is_mail_path(raw) || whatwg.as_deref().is_some_and(is_mail_path);
    hits.then(|| novie_tab::creds(req.method(), req.headers()))
}

enum Route {
    Accounts,
    Connect(MailboxId),
    Disconnect(MailboxId),
    Back,
}

fn parse_route(method: &Method, path: &str) -> Option<Route> {
    match (method.as_str(), path) {
        ("GET", ACCOUNTS_PATH) => Some(Route::Accounts),
        ("GET", BACK_PATH) => Some(Route::Back),
        ("POST", p) => p
            .strip_prefix("/api/mail/accounts/")
            .and_then(|r| r.strip_suffix("/connect"))
            .and_then(MailboxId::parse)
            .map(Route::Connect),
        ("DELETE", p) => p
            .strip_prefix("/api/mail/accounts/")
            .and_then(MailboxId::parse)
            .map(Route::Disconnect),
        _ => None,
    }
}

/// Caller identity for Mail Connect (admin, browser session, matching account id).
struct Owner {
    account_id: String,
    session_hash: String,
}

async fn check_owner(app: &Arc<App>, creds: &Creds, path: &str) -> Option<Owner> {
    let settings = app.config.mail_connect.as_ref()?;
    let (layer, creds, path) = (Arc::clone(&app.identity), creds.clone(), path.to_owned());
    let asked =
        tokio::task::spawn_blocking(move || layer.gate_current_blocking(&creds, &path)).await;
    let Ok(Ok(it)) = asked else { return None };
    if !settings.is_for(&it.user.id)
        || it.user.role != Role::Admin
        || it.account_role != Role::Admin
    {
        return None;
    }
    let Credential::Session { id_hash, .. } = &it.credential else {
        return None;
    };
    Some(Owner {
        account_id: it.user.id.clone(),
        session_hash: id_hash.clone(),
    })
}

/// Checks whether a request to `GET /api/mail/google/back` is a top-level document navigation.
/// Embedded frames, `fetch`/`XHR`, scripts, images, and cross-site subresource loads are refused.
pub fn callback_navigation_ok(headers: &HeaderMap) -> bool {
    let one = |name: &str| -> Result<Option<String>, ()> {
        let mut vals = headers.get_all(name).iter();
        let Some(first) = vals.next() else {
            return Ok(None);
        };
        if vals.next().is_some() {
            return Err(());
        }
        let s = first.to_str().map_err(|_| ())?.trim().to_ascii_lowercase();
        Ok(Some(s))
    };
    let (Ok(mode), Ok(dest), Ok(site)) = (
        one("sec-fetch-mode"),
        one("sec-fetch-dest"),
        one("sec-fetch-site"),
    ) else {
        return false;
    };
    if let Some(m) = mode.as_deref() {
        if m != "navigate" {
            return false;
        }
    }
    if let Some(d) = dest.as_deref() {
        if d != "document" {
            return false;
        }
    }
    // Cross-site / same-site browser requests MUST explicitly declare navigate + document.
    if matches!(site.as_deref(), Some("cross-site") | Some("same-site")) {
        return mode.as_deref() == Some("navigate") && dest.as_deref() == Some("document");
    }
    // Any other unexpected Sec-Fetch-Site value is refused.
    if let Some(s) = site.as_deref() {
        if !matches!(s, "same-origin" | "none") {
            return false;
        }
    }
    true
}

fn no_store_json(status: StatusCode, body: &Value) -> Response<Body> {
    let mut res = reply::json(status, body, true);
    res.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    res
}

fn not_found() -> Response<Body> {
    no_store_json(StatusCode::NOT_FOUND, &json!({"error": "Not found"}))
}

fn redirect_back(mailbox: Option<MailboxId>, result: BackResult) -> Response<Body> {
    let location = match mailbox {
        Some(id) => format!(
            "{PAGE_HASH_BASE}?mail={}&result={}",
            id.as_str(),
            result.as_str()
        ),
        None => format!("{PAGE_HASH_BASE}?result={}", result.as_str()),
    };
    let mut res = Response::new(Body::empty());
    *res.status_mut() = StatusCode::SEE_OTHER;
    let h = res.headers_mut();
    reply::security_headers(h, true);
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'"),
    );
    if let Ok(v) = HeaderValue::from_str(&location) {
        h.insert(header::LOCATION, v);
    }
    res
}

/// Entry point for all `/api/mail/*` requests when Mail Connect is enabled.
pub async fn serve(app: &Arc<App>, creds: Creds, req: Request<Body>) -> Response<Body> {
    let Some(settings) = app.config.mail_connect.clone() else {
        return not_found();
    };
    let raw_path = req.uri().path().to_owned();
    let whatwg = identity::whatwg_pathname_of(req.uri());
    // Refuse non-canonical paths (e.g. `/api/x/../mail/google/back`).
    let Some(canon) = whatwg.filter(|w| w == &raw_path) else {
        return not_found();
    };
    let method = req.method().clone();
    let Some(route) = parse_route(&method, &canon) else {
        if canon == BACK_PATH {
            let mut res = no_store_json(
                StatusCode::METHOD_NOT_ALLOWED,
                &json!({"error": "Method not allowed"}),
            );
            res.headers_mut()
                .insert(header::ALLOW, HeaderValue::from_static("GET"));
            return res;
        }
        return not_found();
    };

    match route {
        Route::Back => handle_back(app, &settings, creds, req).await,
        other => {
            // Same-origin read protection matching novie_tab::who (writes also pass Origin+CSRF in gate_current_blocking).
            if !matches!(creds.sec_fetch_site.as_deref(), None | Some("same-origin")) {
                return not_found();
            }
            let Some(_owner) = check_owner(app, &creds, &canon).await else {
                return not_found();
            };
            let owner = _owner;
            match other {
                Route::Accounts => handle_accounts(app, &settings, &owner).await,
                Route::Connect(_id) => handle_connect(app, &settings, owner, req).await,
                Route::Disconnect(id) => handle_disconnect(app, &settings, id).await,
                Route::Back => unreachable!(),
            }
        }
    }
}

fn account_json(
    id: MailboxId,
    snap: &Snapshot,
    effective_state: MailState,
    last: Option<MailState>,
    last_try: Option<&LastTry>,
) -> Value {
    let reason = match effective_state {
        MailState::Ended => snap.reason,
        MailState::Unknown if last == Some(MailState::Ended) => snap.reason,
        _ => None,
    };
    let last_try_val = last_try.map(|lt| json!({"address": lt.address, "at": lt.at}));
    // `client` is NEVER included here.
    json!({
        "id": id.as_str(),
        "state": effective_state,
        "address": snap.address,
        "since": snap.since,
        "lastRead": snap.last_read,
        "endedAt": snap.ended_at,
        "reason": reason,
        "rights": snap.rights,
        "checkedAt": snap.checked_at,
        "last": last,
        "lastTry": last_try_val,
    })
}

/// Checks whether a pending flow's owning session is still live, unexpired, unblocked, and admin.
fn session_still_live(app: &App, session_hash: &str, now_ms: i64) -> bool {
    use server_auth::js;
    use server_store::rusqlite::types::Value as SqlVal;
    let Ok(store) = app.identity.store_blocking() else {
        return false;
    };
    let found = store.read(|r| {
        r.row(
            "SELECT u.disabled_at, u.role, s.expires_at, s.last_seen_at \
             FROM sessions s JOIN users u ON u.id=s.user_id WHERE s.id_hash=?1",
            [session_hash],
            |row| {
                Ok((
                    row.get::<_, SqlVal>(0)?,
                    row.get::<_, SqlVal>(1)?,
                    row.get::<_, SqlVal>(2)?,
                    row.get::<_, SqlVal>(3)?,
                ))
            },
        )
    });
    let Ok(Some((disabled_at, role, expires_at, last_seen_at))) = found else {
        return false;
    };
    let now_f = now_ms as f64;
    let is_admin = js::text(&role) == Some("admin");
    let not_disabled = !js::truthy(&disabled_at);
    let not_expired = js::number(&expires_at).is_some_and(|e| e > now_f);
    let not_idle =
        js::number(&last_seen_at).is_some_and(|l| l + server_auth::identity::IDLE_MS > now_f);
    is_admin && not_disabled && not_expired && not_idle
}

/// Drops any pending flow belonging to a session that is signing out (`POST /api/auth/logout`).
pub async fn before_sign_out(app: &Arc<App>, creds: &Creds) -> Option<String> {
    app.config.mail_connect.as_ref()?;
    let owner = check_owner(app, creds, novie_tab::SIGN_OUT).await?;
    Some(owner.session_hash)
}

/// Clears any pending tries owned by the signed-out session.
pub fn after_sign_out(app: &Arc<App>, session_hash: &str) {
    if let Ok(mut inner) = app.mail_connect.inner.lock() {
        for slot in inner.pending.each_mut() {
            if slot
                .as_ref()
                .is_some_and(|p| ct_eq(p.session_hash.as_bytes(), session_hash.as_bytes()))
            {
                *slot = None;
            }
        }
    }
}

async fn prune_stale_pending(app: &Arc<App>, owner_session_hash: &str, now: i64) {
    let mut to_check: Vec<(MailboxId, String)> = Vec::new();
    if let Ok(mut inner) = app.mail_connect.inner.lock() {
        for id in MailboxId::ALL {
            let slot = inner.pending.get_mut(id);
            let expired = slot.as_ref().is_some_and(|p| now > p.expires_at_ms);
            if expired {
                *slot = None;
            } else if let Some(p) = slot.as_ref() {
                if !ct_eq(p.session_hash.as_bytes(), owner_session_hash.as_bytes()) {
                    to_check.push((id, p.session_hash.clone()));
                }
            }
        }
        for slot in inner.last_tries.each_mut() {
            if slot.as_ref().is_some_and(|lt| now > lt.expires_at_ms) {
                *slot = None;
            }
        }
    }
    for (id, sess_hash) in to_check {
        let app_c = Arc::clone(app);
        let hash_c = sess_hash.clone();
        let live = tokio::task::spawn_blocking(move || session_still_live(&app_c, &hash_c, now))
            .await
            .unwrap_or(false);
        if !live {
            if let Ok(mut inner) = app.mail_connect.inner.lock() {
                let slot = inner.pending.get_mut(id);
                if slot
                    .as_ref()
                    .is_some_and(|p| ct_eq(p.session_hash.as_bytes(), sess_hash.as_bytes()))
                {
                    *slot = None;
                }
            }
        }
    }
}

async fn handle_accounts(app: &Arc<App>, settings: &Settings, owner: &Owner) -> Response<Body> {
    let since = Instant::now();
    let now = app.mail_connect.now_ms();
    prune_stale_pending(app, &owner.session_hash, now).await;

    let permit = Arc::clone(&app.mail_connect.poll_slot).try_acquire_owned();
    let (fetched, outcome_override) = match permit {
        Ok(_permit) => (
            socket::fetch_accounts(
                settings.socket(),
                settings.expected_peer_uid(),
                settings.timeout(),
            )
            .await,
            None,
        ),
        Err(_) => (Err(socket::ServiceError::IoError), Some("busy")),
    };
    let now_rfc = format_rfc3339_secs(now);

    let mut out = Vec::new();
    match fetched {
        Ok(rows) => {
            let mut inner = match app.mail_connect.inner.lock() {
                Ok(g) => g,
                Err(_) => return no_store_json(StatusCode::SERVICE_UNAVAILABLE, &json!({"error": "Unavailable", "code": "service"})),
            };
            for row in &rows {
                let has_client = row.client.as_deref().is_some_and(|c| !c.is_empty());

                if row.state == MailState::Unknown {
                    // Mail service couldn't check Google: keep last known values and checkedAt.
                    let prev = inner.snapshots.get(row.id).clone();
                    let (snap, last) = match prev {
                        Some(mut p) => {
                            let last_state = if p.state == MailState::Unknown {
                                None
                            } else {
                                Some(p.state)
                            };
                            p.has_client = has_client;
                            (p, last_state)
                        }
                        None => (Snapshot::from_row(row, None), None),
                    };
                    *inner.snapshots.get_mut(row.id) = Some(snap.clone());
                    if row.id == MailboxId::Novie && !has_client {
                        continue;
                    }
                    let lt = inner.last_tries.get(row.id).as_ref();
                    out.push(account_json(row.id, &snap, MailState::Unknown, last, lt));
                } else {
                    let snap = Snapshot::from_row(row, Some(now_rfc.clone()));
                    *inner.snapshots.get_mut(row.id) = Some(snap.clone());
                    if row.id == MailboxId::Novie && !has_client {
                        continue;
                    }
                    let effective = if inner.pending.get(row.id).is_some()
                        && matches!(row.state, MailState::None | MailState::Ended)
                    {
                        MailState::Waiting
                    } else {
                        row.state
                    };
                    let lt = inner.last_tries.get(row.id).as_ref();
                    out.push(account_json(row.id, &snap, effective, None, lt));
                }
            }
            // If `novie` disappeared from the service answer, clear its cached client flag.
            if !rows.iter().any(|row| row.id == MailboxId::Novie) {
                if let Some(s) = inner.snapshots.get_mut(MailboxId::Novie).as_mut() {
                    s.has_client = false;
                }
            }
            note_op(&app.mail_connect, "accounts", "ok", None, since);
        }
        Err(err) => {
            let inner = match app.mail_connect.inner.lock() {
                Ok(g) => g,
                Err(_) => return no_store_json(StatusCode::SERVICE_UNAVAILABLE, &json!({"error": "Unavailable", "code": "service"})),
            };
            for id in MailboxId::ALL {
                let snap = inner.snapshots.get(id).as_ref();
                if id == MailboxId::Novie && !snap.is_some_and(|s| s.has_client) {
                    continue;
                }
                let (view, last) = match snap {
                    Some(s) => {
                        let last_state = if s.state == MailState::Unknown {
                            None
                        } else {
                            Some(s.state)
                        };
                        (s.clone(), last_state)
                    }
                    None => (Snapshot::empty(), None),
                };
                let lt = inner.last_tries.get(id).as_ref();
                out.push(account_json(id, &view, MailState::Unknown, last, lt));
            }
            note_op(
                &app.mail_connect,
                "accounts",
                outcome_override.unwrap_or_else(|| err.code()),
                None,
                since,
            );
        }
    }

    no_store_json(StatusCode::OK, &json!({ "accounts": out }))
}

async fn handle_connect(
    app: &Arc<App>,
    settings: &Settings,
    owner: Owner,
    req: Request<Body>,
) -> Response<Body> {
    let since = Instant::now();
    let Some(id) = req
        .uri()
        .path()
        .strip_prefix("/api/mail/accounts/")
        .and_then(|r| r.strip_suffix("/connect"))
        .and_then(MailboxId::parse)
    else {
        return not_found();
    };
    // Spec: POST /api/mail/accounts/<id>/connect takes no body.
    match crate::account_routes::read_body(req.into_body(), MAX_CONNECT_BODY).await {
        Ok(read) if !read.over && read.bytes.iter().all(u8::is_ascii_whitespace) => {}
        _ => {
            note_op(&app.mail_connect, "connect", "bad_body", Some(id), since);
            return no_store_json(
                StatusCode::BAD_REQUEST,
                &json!({"error": "No request body is expected.", "code": "bad_request"}),
            );
        }
    }

    // Redirect URI is always built from the server's configured public origin, never Host headers.
    let app_for_origin = Arc::clone(app);
    let redirect = tokio::task::spawn_blocking(move || configured_redirect_uri(&app_for_origin))
        .await
        .ok()
        .flatten();
    let Some(redirect) = redirect else {
        note_op(&app.mail_connect, "connect", "no_origin", Some(id), since);
        return no_store_json(
            StatusCode::CONFLICT,
            &json!({"error": "Set this server's web address first.", "code": "no_origin"}),
        );
    };

    let Ok(_action_permit) = Arc::clone(&app.mail_connect.action_slot).try_acquire_owned() else {
        note_op(&app.mail_connect, "connect", "busy", Some(id), since);
        return no_store_json(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"error": "The mail service is busy. Try again in a moment.", "code": "service"}),
        );
    };

    // Check the mail service is alive, fetch the client ID, and verify not already connected.
    let rows = match socket::fetch_accounts(
        settings.socket(),
        settings.expected_peer_uid(),
        settings.timeout(),
    )
    .await
    {
        Ok(rows) => rows,
        Err(err) => {
            note_op(&app.mail_connect, "connect", err.code(), Some(id), since);
            return no_store_json(
                StatusCode::SERVICE_UNAVAILABLE,
                &json!({"error": "The mail service did not answer.", "code": "service"}),
            );
        }
    };
    let Some(row) = rows.iter().find(|r| r.id == id) else {
        note_op(&app.mail_connect, "connect", "not_found", Some(id), since);
        return not_found();
    };
    let Some(client_id) = row.client.as_deref().filter(|c| !c.is_empty()) else {
        note_op(&app.mail_connect, "connect", "no_client", Some(id), since);
        return if id == MailboxId::Novie {
            not_found()
        } else {
            no_store_json(
                StatusCode::CONFLICT,
                &json!({"error": "This mailbox is not set up yet.", "code": "project"}),
            )
        };
    };
    if row.state == MailState::Connected {
        note_op(&app.mail_connect, "connect", "already_connected", Some(id), since);
        return no_store_json(
            StatusCode::CONFLICT,
            &json!({"error": "Disconnect this mailbox first.", "code": "connected"}),
        );
    }

    let state_token = random_b64url_32();
    let verifier = random_b64url_32();
    let challenge = pkce_challenge_s256(&verifier);
    let Some(url) = build_google_auth_url(client_id, &redirect, id, &state_token, &challenge) else {
        note_op(&app.mail_connect, "connect", "bad_url", Some(id), since);
        return no_store_json(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"error": "Could not build the sign-in address.", "code": "service"}),
        );
    };

    let now = app.mail_connect.now_ms();
    let expires_at_ms = now.saturating_add(PENDING_TTL_MS);
    let until = format_rfc3339_secs(expires_at_ms);
    let flow = PendingFlow {
        state_hash: sha256_bytes(&state_token),
        verifier,
        session_hash: owner.session_hash,
        account_id: owner.account_id,
        mailbox: id,
        redirect,
        expires_at_ms,
    };
    // Replaces any earlier pending flow for this mailbox.
    {
        let Ok(mut inner) = app.mail_connect.inner.lock() else {
            return no_store_json(
                StatusCode::SERVICE_UNAVAILABLE,
                &json!({"error": "Unavailable", "code": "service"}),
            );
        };
        if row.state != MailState::Unknown {
            *inner.snapshots.get_mut(id) =
                Some(Snapshot::from_row(row, Some(format_rfc3339_secs(now))));
        }
        *inner.pending.get_mut(id) = Some(flow);
    }
    note_op(&app.mail_connect, "connect", "ok", Some(id), since);
    no_store_json(StatusCode::OK, &json!({ "url": url, "until": until }))
}

async fn handle_disconnect(app: &Arc<App>, settings: &Settings, id: MailboxId) -> Response<Body> {
    let since = Instant::now();
    let Ok(_action_permit) = Arc::clone(&app.mail_connect.action_slot).try_acquire_owned() else {
        note_op(&app.mail_connect, "disconnect", "busy", Some(id), since);
        return no_store_json(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({"error": "The mail service is busy. Try again in a moment.", "code": "service"}),
        );
    };
    match socket::disconnect_mailbox(
        settings.socket(),
        settings.expected_peer_uid(),
        settings.timeout(),
        id,
    )
    .await
    {
        Ok(reply) if reply.disconnected => {
            let now = app.mail_connect.now_ms();
            if let Ok(mut inner) = app.mail_connect.inner.lock() {
                *inner.pending.get_mut(id) = None;
                *inner.last_tries.get_mut(id) = None;
                let snapshot = inner.snapshots.get_mut(id);
                let has_client = snapshot.as_ref().is_some_and(|s| s.has_client);
                let address = snapshot.as_ref().and_then(|s| s.address.clone());
                *snapshot = Some(Snapshot {
                    state: MailState::Ended,
                    address,
                    since: None,
                    last_read: None,
                    ended_at: Some(format_rfc3339_secs(now)),
                    reason: Some(EndReason::Us),
                    rights: Vec::new(),
                    checked_at: Some(format_rfc3339_secs(now)),
                    has_client,
                });
            }
            note_op(
                &app.mail_connect,
                "disconnect",
                if reply.revoked_at_google {
                    "ok_revoked"
                } else {
                    "ok_unrevoked"
                },
                Some(id),
                since,
            );
            no_store_json(
                StatusCode::OK,
                &json!({ "disconnected": true, "revokedAtGoogle": reply.revoked_at_google }),
            )
        }
        Ok(_) => {
            note_op(&app.mail_connect, "disconnect", "not_disconnected", Some(id), since);
            no_store_json(
                StatusCode::SERVICE_UNAVAILABLE,
                &json!({"error": "The mail service did not disconnect this mailbox.", "code": "service"}),
            )
        }
        Err(err) => {
            note_op(&app.mail_connect, "disconnect", err.code(), Some(id), since);
            no_store_json(
                StatusCode::SERVICE_UNAVAILABLE,
                &json!({"error": "The mail service did not answer.", "code": "service"}),
            )
        }
    }
}

async fn handle_back(
    app: &Arc<App>,
    settings: &Settings,
    creds: Creds,
    req: Request<Body>,
) -> Response<Body> {
    let since = Instant::now();
    // 1. Must be a top-level document navigation (never iframe/embed/fetch/XHR).
    if !callback_navigation_ok(req.headers()) {
        note_op(&app.mail_connect, "back", "bad_nav", None, since);
        return no_store_json(StatusCode::FORBIDDEN, &json!({"error": "Forbidden"}));
    }

    // Extract query parameters into Zeroizing buffers immediately; never log any value.
    let raw_query = req.uri().query().unwrap_or("");
    if raw_query.len() > MAX_QUERY_LEN {
        note_op(&app.mail_connect, "back", "query_too_long", None, since);
        return redirect_back(None, BackResult::Failed);
    }
    let mut param_state: Option<Zeroizing<String>> = None;
    let mut param_code: Option<Zeroizing<String>> = None;
    let mut param_error: Option<Zeroizing<String>> = None;
    let mut dup_param = false;
    for (k, v) in url::form_urlencoded::parse(raw_query.as_bytes()) {
        match k.as_ref() {
            "state" => {
                if param_state.is_some() {
                    dup_param = true;
                } else {
                    param_state = Some(Zeroizing::new(v.into_owned()));
                }
            }
            "code" => {
                if param_code.is_some() {
                    dup_param = true;
                } else {
                    param_code = Some(Zeroizing::new(v.into_owned()));
                }
            }
            "error" => {
                if param_error.is_some() {
                    dup_param = true;
                } else {
                    param_error = Some(Zeroizing::new(v.into_owned()));
                }
            }
            _ => {}
        }
    }

    // 2. Check signed-in owner browser session (cross-site GET allowed here because navigation check passed).
    let owner = check_owner(app, &creds, BACK_PATH).await;

    // 3. Look up and atomically REMOVE any matching pending flow BEFORE anything else happens
    //    (including on `not_here`, so a try that returned in the wrong window stops waiting at once).
    let incoming_hash = param_state
        .filter(|s| !s.is_empty() && s.len() <= MAX_STATE_LEN)
        .map(|raw_state| sha256_bytes(&raw_state));
    let taken: Option<PendingFlow> = match incoming_hash {
        Some(hash) => {
            let Ok(mut inner) = app.mail_connect.inner.lock() else {
                note_op(&app.mail_connect, "back", "lock_error", None, since);
                return redirect_back(
                    None,
                    if owner.is_none() {
                        BackResult::NotHere
                    } else {
                        BackResult::Service
                    },
                );
            };
            let mut matched = None;
            for id in MailboxId::ALL {
                if let Some(p) = inner.pending.get(id).as_ref() {
                    if ct_eq(&p.state_hash, &hash) {
                        matched = Some(id);
                    }
                }
            }
            matched.and_then(|id| inner.pending.get_mut(id).take())
        }
        None => None,
    };

    let Some(owner) = owner else {
        // End any matched try without calling the mail service or revealing whether it existed.
        drop(taken);
        note_op(&app.mail_connect, "back", "not_here", None, since);
        return redirect_back(None, BackResult::NotHere);
    };
    let Some(flow) = taken else {
        note_op(&app.mail_connect, "back", "too_old", None, since);
        return redirect_back(None, BackResult::TooOld);
    };

    // Check session & account binding (flow is already removed, strictly one-use).
    if !ct_eq(flow.session_hash.as_bytes(), owner.session_hash.as_bytes())
        || flow.account_id != owner.account_id
    {
        note_op(&app.mail_connect, "back", "not_here", None, since);
        return redirect_back(None, BackResult::NotHere);
    }

    let now = app.mail_connect.now_ms();
    if now > flow.expires_at_ms {
        note_op(&app.mail_connect, "back", "expired", Some(flow.mailbox), since);
        return redirect_back(Some(flow.mailbox), BackResult::TooOld);
    }
    if dup_param {
        note_op(&app.mail_connect, "back", "dup_param", Some(flow.mailbox), since);
        return redirect_back(Some(flow.mailbox), BackResult::Failed);
    }

    // 4. Handle Google error response (e.g. Cancel). Never echo raw error text.
    if let Some(err) = param_error.filter(|e| !e.is_empty()) {
        if err.as_str() == "access_denied" {
            note_op(&app.mail_connect, "back", "cancelled", Some(flow.mailbox), since);
            return redirect_back(Some(flow.mailbox), BackResult::Cancelled);
        }
        note_op(&app.mail_connect, "back", "google_error", Some(flow.mailbox), since);
        return redirect_back(Some(flow.mailbox), BackResult::Failed);
    }

    // 5. Require a valid code.
    let Some(code) = param_code.filter(|c| !c.is_empty() && c.len() <= MAX_CODE_LEN) else {
        note_op(&app.mail_connect, "back", "no_code", Some(flow.mailbox), since);
        return redirect_back(Some(flow.mailbox), BackResult::Failed);
    };

    // 6. Ask the mail service to swap code + PKCE verifier at Google.
    let Ok(_action_permit) = Arc::clone(&app.mail_connect.action_slot).try_acquire_owned() else {
        note_op(&app.mail_connect, "back", "busy", Some(flow.mailbox), since);
        return redirect_back(Some(flow.mailbox), BackResult::Service);
    };
    let outcome = socket::connect_mailbox(
        settings.socket(),
        settings.expected_peer_uid(),
        settings.timeout(),
        flow.mailbox,
        &code,
        &flow.verifier,
        &flow.redirect,
    )
    .await;
    drop(code);
    drop(flow.verifier);

    let (result, outcome_word) = match outcome {
        Ok(ConnectOutcome::Connected) => {
            if let Ok(mut inner) = app.mail_connect.inner.lock() {
                *inner.last_tries.get_mut(flow.mailbox) = None;
            }
            (BackResult::Connected, "connected")
        }
        Ok(ConnectOutcome::OtherAccount { address }) => {
            let now = app.mail_connect.now_ms();
            if let Ok(mut inner) = app.mail_connect.inner.lock() {
                *inner.last_tries.get_mut(flow.mailbox) = Some(LastTry {
                    address,
                    at: format_rfc3339_secs(now),
                    expires_at_ms: now.saturating_add(LAST_TRY_TTL_MS),
                });
            }
            (BackResult::OtherAccount, "other_account")
        }
        Ok(ConnectOutcome::Rights) => (BackResult::Rights, "rights"),
        Ok(ConnectOutcome::Failed { code }) => match code {
            ConnectFailCode::TooOld => (BackResult::TooOld, "svc_too_old"),
            ConnectFailCode::Project => (BackResult::Project, "svc_project"),
            ConnectFailCode::SwitchedOff => (BackResult::SwitchedOff, "svc_switched_off"),
            ConnectFailCode::Away => (BackResult::Service, "svc_away"),
            ConnectFailCode::ConnectedAlready => {
                // Spec: `connected_already` = `connected` after a fresh look at `accounts`.
                match socket::fetch_accounts(
                    settings.socket(),
                    settings.expected_peer_uid(),
                    settings.timeout(),
                )
                .await
                {
                    Ok(rows) => {
                        let is_connected = rows
                            .iter()
                            .any(|r| r.id == flow.mailbox && r.state == MailState::Connected);
                        let now = app.mail_connect.now_ms();
                        let now_rfc = format_rfc3339_secs(now);
                        if let Ok(mut inner) = app.mail_connect.inner.lock() {
                            for row in &rows {
                                if row.state != MailState::Unknown {
                                    *inner.snapshots.get_mut(row.id) =
                                        Some(Snapshot::from_row(row, Some(now_rfc.clone())));
                                }
                            }
                            if is_connected {
                                *inner.last_tries.get_mut(flow.mailbox) = None;
                            }
                        }
                        if is_connected {
                            (BackResult::Connected, "connected_already_ok")
                        } else {
                            (BackResult::Failed, "connected_already_no")
                        }
                    }
                    Err(err) => (BackResult::Service, err.code()),
                }
            }
            ConnectFailCode::BadRequest => (BackResult::Failed, "svc_bad_request"),
            ConnectFailCode::Unknown => (BackResult::Failed, "svc_unknown_code"),
        },
        Err(err) => (BackResult::Service, err.code()),
    };

    note_op(&app.mail_connect, "back", outcome_word, Some(flow.mailbox), since);
    redirect_back(Some(flow.mailbox), result)
}

#[cfg(test)]
#[path = "mail_connect/tests.rs"]
mod tests;
