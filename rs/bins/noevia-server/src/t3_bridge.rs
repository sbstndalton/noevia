//! Same-origin single-sign-in `/t3/*` unified HTTP + WebSocket bridge (`H40`, Step 1 of
//! `ONE-APP-MERGE-PLAN.md`).
//!
//! Off by default (`NOEVIA_T3_UNIFIED_BRIDGE` unset, empty, or `0`). When enabled:
//! - Serves `GET /api/t3/status` with authenticated person browser session.
//! - Reverse-proxies `/t3/*` (HTTP + optional canonicalized static assets) and `GET /t3/ws`
//!   (WebSocket upgrade) to a strictly loopback-only upstream (`127.0.0.1:<port>` or `[::1]:<port>`).
//! - Reuses `fork_door`'s Ed25519 signing (`sign_door_assertion`), header allowlists,
//!   `ws_guard::WsFrameGuard`, and immediate sign-out stream-cut mechanics.
//! - Strips client `x-noevia-door-*` / `authorization` / `cookie` headers and injects a fresh
//!   short-lived `X-Noevia-Door-Assertion` bound to the verified Noevia user account + session id.
//! - Strips upstream `Set-Cookie` headers unconditionally so T3 can never plant a second cookie.
//! - Rejects any Diary-targeting path or query (raw, multi-pass percent-encoded, backslash,
//!   zero-width / full-width) with `403 diary_forbidden` before touching upstream.

use crate::fork_door::ws_guard::WsFrameGuard;
use crate::fork_door::{
    apply_plain_security_headers, apply_response_security_headers, decode_canonical_b64url_32,
    has_duplicate_noevia_auth_cookie, is_immutable_t3_asset, is_safe_relative_location,
    is_ws_handshake, random_token, sanitize_request_headers, sha256_bytes, single_header,
    strip_csp_report_directives, ALLOWED_RESPONSE_HEADERS, ASSERTION_MAX_BYTES, ASSERTION_PREFIX,
    ASSERTION_TTL_S, CONNECT_TIMEOUT, MAX_REQ_BODY, MAX_URI_LEN, MAX_WS_FRAME_BYTES,
    RESPONSE_IDLE_TIMEOUT, SIGN_OUT_PATH,
};
use crate::{code_routes, egress, identity, owner_loop, reply, App};
use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, Request, Response, StatusCode, Uri};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use bytes::Bytes;
use ed25519_dalek::{Signer, SigningKey};
use http_body_util::{BodyExt, Limited};
use serde_json::json;
use server_auth::{Credential, Creds, Refusal};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::AbortHandle;
use tokio::time::timeout;
use zeroize::Zeroizing;

pub const ENABLE_ENV: &str = "NOEVIA_T3_UNIFIED_BRIDGE";
pub const UPSTREAM_ORIGIN_ENV: &str = "NOEVIA_T3_UPSTREAM_ORIGIN";
pub const SIGNING_KEY_FILE_ENV: &str = "NOEVIA_T3_SIGNING_KEY_FILE";
pub const AUD_ENV: &str = "NOEVIA_T3_AUD";
pub const ASSETS_DIR_ENV: &str = "NOEVIA_T3_ASSETS_DIR";

pub const DEFAULT_AUD: &str = "noevia-unified-t3-v1";
pub const STATUS_PATH: &str = "/api/t3/status";
pub const BASE_PATH: &str = "/t3";
pub const PREFIX: &str = "/t3/";
pub const WS_PATH: &str = "/t3/ws";
pub const ASSERTION_HEADER: &str = "x-noevia-door-assertion";

const HEALTH_PROBE_PATH: &str = "/api/health";
const HEALTH_PROBE_TIMEOUT: Duration = Duration::from_millis(1500);
const REVOKED_TTL_MS: i64 = 60_000;
const MAX_REVOKED_ENTRIES: usize = 256;
const HTTP_MAX_OPEN: usize = 32;
const WS_MAX_OPEN: usize = 16;
const MAX_ASSET_BYTES: u64 = 32 * 1024 * 1024;
const IMMUTABLE_CACHE_CONTROL: &str = "private, max-age=31536000, immutable";
const BRIDGE_CSP: &str =
    "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; \
media-src 'self' blob:; worker-src 'self'; frame-src 'self'; frame-ancestors 'self'; \
object-src 'none'; base-uri 'self'; form-action 'self'";

const DIARY_NEEDLES: &[&str] = &[
    "/var/lib/noevia-diary",
    "noevia-diary",
    "/var/lib/diaryro",
    "diaryro",
    "cowork/state/diary",
    "cowork-diary-extras",
    "cowork-chat-context-diary-",
    "notes to check",
    "diary://",
    "diary:/",
    "/api/diary",
    "/diary",
    "diary_tainted",
    "diary-tainted",
    "diary_entry",
    "diary-entry",
    "diary",
];

#[derive(Clone)]
pub struct Settings {
    pub upstream_origin: String,
    pub upstream_addr: SocketAddr,
    pub upstream_host: String,
    pub signing_key: Arc<SigningKey>,
    pub aud: String,
    pub assets_dir: Option<PathBuf>,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("t3_bridge::Settings(..)")
    }
}

/// Parse strictly loopback-only `http://127.0.0.1:<port>` or `http://[::1]:<port>` origin.
/// Rejects DNS hostnames (including `localhost`), HTTPS/file/ws schemes, paths, queries,
/// fragments, userinfo, and zero ports to prevent SSRF and DNS rebinding.
pub fn parse_loopback_upstream_origin(raw: &str) -> Result<(String, SocketAddr, String), String> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| format!("{UPSTREAM_ORIGIN_ENV}: must start with http://"))?;
    if rest.is_empty()
        || rest.contains(['/', '?', '#', '@', '\\', ' ', '\t', '\r', '\n'])
    {
        return Err(format!(
            "{UPSTREAM_ORIGIN_ENV}: expected exact http://127.0.0.1:<port> or http://[::1]:<port>"
        ));
    }
    let addr: SocketAddr = rest.parse().map_err(|_| {
        format!(
            "{UPSTREAM_ORIGIN_ENV}: expected exact loopback IP literal with port (127.0.0.1:<port> or [::1]:<port>)"
        )
    })?;
    if !addr.ip().is_loopback() || addr.port() == 0 {
        return Err(format!(
            "{UPSTREAM_ORIGIN_ENV}: only loopback 127.0.0.1:<port> or [::1]:<port> is allowed"
        ));
    }
    let host = match addr {
        SocketAddr::V4(v4) => format!("{}:{}", v4.ip(), v4.port()),
        SocketAddr::V6(v6) => format!("[{}]:{}", v6.ip(), v6.port()),
    };
    let origin = format!("http://{host}");
    Ok((origin, addr, host))
}

fn read_signing_key_file(raw_path: &str) -> Result<Arc<SigningKey>, String> {
    if raw_path.is_empty() {
        return Err(format!("{SIGNING_KEY_FILE_ENV}: required when {ENABLE_ENV}=1"));
    }
    let p = Path::new(raw_path);
    if !p.is_absolute() {
        return Err(format!("{SIGNING_KEY_FILE_ENV}: must be absolute"));
    }
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(p)
        .map_err(|_| format!("{SIGNING_KEY_FILE_ENV}: cannot read key file"))?;
    let meta = file
        .metadata()
        .map_err(|_| format!("{SIGNING_KEY_FILE_ENV}: cannot stat key file"))?;
    if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 {
        return Err(format!("{SIGNING_KEY_FILE_ENV}: must be a regular 0400 file"));
    }
    let mut raw = Zeroizing::new(Vec::with_capacity(128));
    file.take(128)
        .read_to_end(&mut raw)
        .map_err(|_| format!("{SIGNING_KEY_FILE_ENV}: unreadable"))?;
    let text = Zeroizing::new(
        String::from_utf8(std::mem::take(&mut *raw))
            .map_err(|_| format!("{SIGNING_KEY_FILE_ENV}: must be UTF-8 hex"))?,
    );
    let sk = owner_loop::parse_signing_key_hex(text.trim())
        .map_err(|_| format!("{SIGNING_KEY_FILE_ENV}: expected 64 lowercase hex seed"))?;
    Ok(Arc::new(sk))
}

fn parse_assets_dir(raw: &str) -> Result<Option<PathBuf>, String> {
    if raw.is_empty() {
        return Ok(None);
    }
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\\') {
        return Err(format!(
            "{ASSETS_DIR_ENV}: contains forbidden control characters or backslash"
        ));
    }
    let p = Path::new(raw);
    if !p.is_absolute() {
        return Err(format!("{ASSETS_DIR_ENV}: must be an absolute path"));
    }
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(format!("{ASSETS_DIR_ENV}: must not contain .. components"));
    }
    Ok(Some(p.to_path_buf()))
}

impl Settings {
    pub fn read(get: &dyn Fn(&str) -> Option<String>) -> Result<Option<Self>, String> {
        let val = |k: &str| get(k).map(|s| s.trim().to_owned()).unwrap_or_default();
        match val(ENABLE_ENV).as_str() {
            "" | "0" => return Ok(None),
            "1" => {}
            _ => return Err(format!("{ENABLE_ENV}: must be 0, 1, or unset")),
        }
        let (upstream_origin, upstream_addr, upstream_host) =
            parse_loopback_upstream_origin(&val(UPSTREAM_ORIGIN_ENV))?;
        let signing_key = read_signing_key_file(&val(SIGNING_KEY_FILE_ENV))?;
        let aud = {
            let a = val(AUD_ENV);
            if a.is_empty() {
                DEFAULT_AUD.to_owned()
            } else {
                a
            }
        };
        if aud.len() > 64
            || !aud
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(format!(
                "{AUD_ENV}: invalid audience (1..=64 [A-Za-z0-9._-])"
            ));
        }
        let assets_dir = parse_assets_dir(&val(ASSETS_DIR_ENV))?;
        Ok(Some(Self {
            upstream_origin,
            upstream_addr,
            upstream_host,
            signing_key,
            aud,
            assets_dir,
        }))
    }
}

struct AbortOnDrop(AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct WsRegistry {
    next_id: u64,
    by_session: HashMap<String, HashMap<u64, AbortHandle>>,
    revoked_sessions: HashMap<String, i64>,
}

impl WsRegistry {
    fn new() -> Self {
        Self {
            next_id: 1,
            by_session: HashMap::new(),
            revoked_sessions: HashMap::new(),
        }
    }

    fn prune_revoked(&mut self, now_ms: i64) {
        self.revoked_sessions.retain(|_, exp| *exp > now_ms);
    }

    fn is_revoked(&mut self, session_id: &str, now_ms: i64) -> bool {
        self.prune_revoked(now_ms);
        self.revoked_sessions.contains_key(session_id)
    }
}

pub struct State {
    ws_registry: Mutex<WsRegistry>,
    http_slots: Arc<Semaphore>,
    ws_slots: Arc<Semaphore>,
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

pub struct WsLiveGuard {
    state: Arc<State>,
    session_id: String,
    id: u64,
}

impl Drop for WsLiveGuard {
    fn drop(&mut self) {
        if let Ok(mut reg) = self.state.ws_registry.lock() {
            let remove_session = if let Some(map) = reg.by_session.get_mut(&self.session_id) {
                map.remove(&self.id);
                map.is_empty()
            } else {
                false
            };
            if remove_session {
                reg.by_session.remove(&self.session_id);
            }
        }
    }
}

impl State {
    pub fn new() -> Self {
        Self {
            ws_registry: Mutex::new(WsRegistry::new()),
            http_slots: Arc::new(Semaphore::new(HTTP_MAX_OPEN)),
            ws_slots: Arc::new(Semaphore::new(WS_MAX_OPEN)),
        }
    }

    pub fn is_session_revoked(&self, session_id: &str) -> bool {
        let now_ms = identity::now_ms();
        self.ws_registry
            .lock()
            .map_or(true, |mut reg| reg.is_revoked(session_id, now_ms))
    }

    /// Registers an active `/t3/ws` relay task for `session_id`.
    /// Aborts immediately and returns `None` if `session_id` has been revoked.
    pub fn register_ws(self: &Arc<Self>, session_id: &str, handle: AbortHandle) -> Option<WsLiveGuard> {
        let now_ms = identity::now_ms();
        let Ok(mut reg) = self.ws_registry.lock() else {
            handle.abort();
            return None;
        };
        if reg.is_revoked(session_id, now_ms) {
            handle.abort();
            return None;
        }
        let id = reg.next_id;
        reg.next_id = reg.next_id.wrapping_add(1);
        reg.by_session
            .entry(session_id.to_owned())
            .or_default()
            .insert(id, handle);
        Some(WsLiveGuard {
            state: Arc::clone(self),
            session_id: session_id.to_owned(),
            id,
        })
    }

    /// Records `session_id` as revoked and immediately aborts every open `/t3/ws` stream for it.
    /// Returns the number of streams cut.
    pub fn cut_session_streams(&self, session_id: &str) -> usize {
        let now_ms = identity::now_ms();
        let handles: Vec<AbortHandle> = match self.ws_registry.lock() {
            Ok(mut reg) => {
                reg.prune_revoked(now_ms);
                if reg.revoked_sessions.len() >= MAX_REVOKED_ENTRIES {
                    if let Some(old_k) = reg
                        .revoked_sessions
                        .iter()
                        .min_by_key(|(_, exp)| **exp)
                        .map(|(k, _)| k.clone())
                    {
                        reg.revoked_sessions.remove(&old_k);
                    }
                }
                reg.revoked_sessions
                    .insert(session_id.to_owned(), now_ms.saturating_add(REVOKED_TTL_MS));
                reg.by_session
                    .remove(session_id)
                    .map(|m| m.into_values().collect())
                    .unwrap_or_default()
            }
            Err(_) => return 0,
        };
        let count = handles.len();
        for h in handles {
            h.abort();
        }
        count
    }

    pub fn active_ws_count(&self, session_id: &str) -> usize {
        self.ws_registry
            .lock()
            .ok()
            .and_then(|reg| reg.by_session.get(session_id).map(HashMap::len))
            .unwrap_or(0)
    }

    pub fn active_session_ids(&self) -> Vec<String> {
        self.ws_registry
            .lock()
            .map(|reg| reg.by_session.keys().cloned().collect())
            .unwrap_or_default()
    }
}

pub fn owns_status(raw_path: &str, norm_path: Option<&str>) -> bool {
    raw_path == STATUS_PATH || norm_path == Some(STATUS_PATH)
}

pub fn owns_bridge(raw_path: &str, norm_path: Option<&str>) -> bool {
    let matches_prefix = |p: &str| p == BASE_PATH || p.starts_with(PREFIX);
    matches_prefix(raw_path) || norm_path.is_some_and(matches_prefix)
}

fn error_json(status: StatusCode, error: &str, code: &str) -> Response<Body> {
    let mut res = reply::json(status, &json!({ "error": error, "code": code }), true);
    apply_plain_security_headers(res.headers_mut());
    res
}

fn unauthorized_response() -> Response<Body> {
    let mut res = reply::json(
        StatusCode::UNAUTHORIZED,
        &json!({ "error": "unauthorized" }),
        true,
    );
    apply_plain_security_headers(res.headers_mut());
    res.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static("Bearer realm=\"cowork\""),
    );
    res
}

fn person_session_required_response() -> Response<Body> {
    error_json(
        StatusCode::FORBIDDEN,
        "This requires a signed-in person browser session.",
        "person_session_required",
    )
}

fn diary_forbidden_response() -> Response<Body> {
    error_json(
        StatusCode::FORBIDDEN,
        "Diary access is forbidden through the T3 bridge.",
        "diary_forbidden",
    )
}

fn bad_path_response() -> Response<Body> {
    error_json(StatusCode::BAD_REQUEST, "Invalid path.", "bad_path")
}

fn not_found_response() -> Response<Body> {
    let mut res = error_json(StatusCode::NOT_FOUND, "Not found", "not_found");
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    res
}

fn require_person_session(id: &server_auth::Identity) -> Result<(String, String), Box<Response<Body>>> {
    if !code_routes::started_by_person(id) {
        return Err(Box::new(person_session_required_response()));
    }
    let sid = match &id.credential {
        Credential::Session { id_hash, .. } => id_hash.clone(),
        Credential::Device { grant_id, .. } => grant_id.clone(),
        Credential::Legacy => "legacy".to_owned(),
    };
    Ok((id.user.id.clone(), sid))
}

fn map_rejection(rej: identity::Rejection) -> Response<Body> {
    match rej {
        identity::Rejection::Refused(Refusal::Unauthorized) => unauthorized_response(),
        identity::Rejection::Refused(Refusal::BrowserOnly | Refusal::ServiceScope) => {
            person_session_required_response()
        }
        identity::Rejection::Refused(Refusal::Csrf) => {
            error_json(StatusCode::FORBIDDEN, "Origin or CSRF check failed.", "forbidden")
        }
        identity::Rejection::BadUrl => bad_path_response(),
        identity::Rejection::Unavailable => error_json(
            StatusCode::SERVICE_UNAVAILABLE,
            "Sign-in is unavailable right now.",
            "auth_unavailable",
        ),
    }
}

fn decode_percent_once(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes.get(i) == Some(&b'%') {
            if let (Some(&h1), Some(&h2)) = (bytes.get(i + 1), bytes.get(i + 2)) {
                if let (Some(n1), Some(n2)) = ((h1 as char).to_digit(16), (h2 as char).to_digit(16))
                {
                    out.push(((n1 << 4) | n2) as u8);
                    i += 3;
                    continue;
                }
            }
        }
        if let Some(&b) = bytes.get(i) {
            out.push(b);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn collapse_slashes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_slash = false;
    for ch in input.chars() {
        let mapped = if ch == '\\' { '/' } else { ch };
        if mapped == '/' {
            if !prev_slash {
                out.push('/');
            }
            prev_slash = true;
        } else {
            out.push(mapped);
            prev_slash = false;
        }
    }
    out
}

fn text_targets_diary(raw: &str) -> bool {
    let mut current = raw.to_owned();
    for _ in 0..6 {
        let folded = policy_leaves::diary_scope::normalise(&current);
        let slashed = collapse_slashes(&folded);
        for form in [folded.as_str(), slashed.as_str()] {
            if DIARY_NEEDLES.iter().any(|needle| form.contains(needle)) {
                return true;
            }
            if form
                .split(['/', '\\', '&', '=', ':', '.', '_', '-', '?', '#'])
                .any(|seg| !seg.is_empty() && policy_leaves::diary_scope::is_diary_or_journal_marker(seg))
            {
                return true;
            }
        }
        let decoded = decode_percent_once(&current);
        if decoded == current {
            break;
        }
        current = decoded;
    }
    false
}

/// Hard Diary wall run on both path and query before any upstream connection or file read.
pub fn is_diary_target(raw_path: &str, raw_query: Option<&str>) -> bool {
    if text_targets_diary(raw_path) {
        return true;
    }
    raw_query.is_some_and(text_targets_diary)
}

/// Validates path traversal rules and strips the `/t3` prefix safely:
/// - `/t3` -> `/`
/// - `/t3/` -> `/`
/// - `/t3/api/auth/session` -> `/api/auth/session`
///
/// Rejects raw/encoded `..`, `%2e`, `%2f`, `%5c`, `%00`, `%25`, `\`, control chars, `//`,
/// and URIs exceeding `MAX_URI_LEN`.
pub fn strip_and_validate_t3_path(uri: &Uri) -> Result<(String, Option<String>), Box<Response<Body>>> {
    let raw_uri = uri.to_string();
    if raw_uri.len() > MAX_URI_LEN {
        return Err(Box::new(bad_path_response()));
    }
    let raw_path = uri.path();
    if raw_path.len() > MAX_URI_LEN
        || !raw_path.starts_with('/')
        || raw_path.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\\')
        || raw_path.contains("//")
    {
        return Err(Box::new(bad_path_response()));
    }
    let lower_path = raw_path.to_ascii_lowercase();
    if ["%2e", "%2f", "%5c", "%00", "%25"]
        .iter()
        .any(|enc| lower_path.contains(enc))
    {
        return Err(Box::new(bad_path_response()));
    }
    if raw_path.split('/').any(|seg| seg == "." || seg == "..") {
        return Err(Box::new(bad_path_response()));
    }
    let stripped = if raw_path == BASE_PATH || raw_path == PREFIX {
        "/".to_owned()
    } else if let Some(rest) = raw_path.strip_prefix(BASE_PATH) {
        if rest.starts_with('/') {
            rest.to_owned()
        } else {
            return Err(Box::new(bad_path_response()));
        }
    } else {
        return Err(Box::new(bad_path_response()));
    };
    let clean_query = match uri.query() {
        Some(q) => {
            if q.bytes().any(|b| b < 0x20 || b == 0x7f) {
                return Err(Box::new(bad_path_response()));
            }
            let lower_q = q.to_ascii_lowercase();
            if lower_q.contains("%00") {
                return Err(Box::new(bad_path_response()));
            }
            Some(q.to_owned())
        }
        None => None,
    };
    Ok((stripped, clean_query))
}

fn sign_unified_assertion(
    signing_key: &SigningKey,
    aud: &str,
    sub: &str,
    sid_b64: &str,
    jti_b64: &str,
    iat_s: i64,
) -> Result<Zeroizing<String>, &'static str> {
    if decode_canonical_b64url_32(sid_b64).is_none() || decode_canonical_b64url_32(jti_b64).is_none() {
        return Err("non_canonical_id");
    }
    if sub.is_empty()
        || sub.len() > 256
        || sub.trim().is_empty()
        || sub.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err("invalid_sub");
    }
    let payload = json!({
        "v": 1,
        "aud": aud,
        "sub": sub,
        "sid": sid_b64,
        "jti": jti_b64,
        "iat": iat_s,
        "exp": iat_s.saturating_add(ASSERTION_TTL_S),
    });
    let payload_b64 = URL_SAFE_NO_PAD.encode(payload.to_string().as_bytes());
    let mut msg = Zeroizing::new(Vec::with_capacity(ASSERTION_PREFIX.len() + payload_b64.len()));
    msg.extend_from_slice(ASSERTION_PREFIX);
    msg.extend_from_slice(payload_b64.as_bytes());
    let sig_b64 = URL_SAFE_NO_PAD.encode(signing_key.sign(&msg).to_bytes());
    let assertion = Zeroizing::new(format!("{payload_b64}.{sig_b64}"));
    if assertion.len() > ASSERTION_MAX_BYTES {
        return Err("assertion_too_large");
    }
    Ok(assertion)
}

fn build_assertion_value(
    settings: &Settings,
    user_id: &str,
    session_id_hash: &str,
) -> Result<HeaderValue, &'static str> {
    let sid_digest = sha256_bytes(&format!("t3:{user_id}:{session_id_hash}"));
    let sid_b64 = URL_SAFE_NO_PAD.encode(sid_digest);
    let jti = random_token();
    if decode_canonical_b64url_32(&sid_b64).is_none()
        || decode_canonical_b64url_32(jti.as_str()).is_none()
    {
        return Err("non_canonical_id");
    }
    let iat_s = identity::now_ms() / 1000;
    let assertion = sign_unified_assertion(
        &settings.signing_key,
        &settings.aud,
        user_id,
        &sid_b64,
        jti.as_str(),
        iat_s,
    )?;
    let mut hv = HeaderValue::from_str(assertion.as_str()).map_err(|_| "bad_header")?;
    hv.set_sensitive(true);
    Ok(hv)
}

fn build_upstream_request_headers(
    client_headers: &HeaderMap,
    settings: &Settings,
    user_id: &str,
    session_id_hash: &str,
    ws: bool,
) -> Result<HeaderMap, &'static str> {
    // Reuses fork_door's strict allowlist (drops all x-noevia-*, authorization, cookie, forwarding headers).
    let mut out = sanitize_request_headers(client_headers, ws, &[]);
    let host_hv = HeaderValue::from_str(&settings.upstream_host).map_err(|_| "bad_host")?;
    out.insert(header::HOST, host_hv);
    let assertion_hv = build_assertion_value(settings, user_id, session_id_hash)?;
    out.insert(HeaderName::from_static(ASSERTION_HEADER), assertion_hv);
    Ok(out)
}

fn sanitize_bridge_response_headers(
    h: &mut HeaderMap,
    status: StatusCode,
    upstream_path: &str,
    has_query: bool,
) -> Result<(), &'static str> {
    // Unconditionally strip every Set-Cookie so T3 can NEVER plant a second browser cookie.
    h.remove(header::SET_COOKIE);
    // Validate Location on every status (not just 3xx).
    for loc_val in h.get_all(header::LOCATION) {
        let Ok(loc) = loc_val.to_str() else {
            return Err("bad_redirect");
        };
        if !is_safe_relative_location(loc) {
            return Err("bad_redirect");
        }
    }
    let cache_control = if (status == StatusCode::OK || status == StatusCode::NOT_MODIFIED)
        && is_immutable_t3_asset(upstream_path, has_query, h)
    {
        IMMUTABLE_CACHE_CONTROL
    } else {
        "no-store"
    };
    let mut filtered = HeaderMap::new();
    for (name, val) in h.iter() {
        let n = name.as_str();
        if !ALLOWED_RESPONSE_HEADERS.contains(&n) {
            continue;
        }
        if n == "content-security-policy-report-only" {
            if let Ok(s) = val.to_str() {
                if let Some(cleaned) = strip_csp_report_directives(s) {
                    if let Ok(hv) = HeaderValue::from_str(&cleaned) {
                        filtered.append(name.clone(), hv);
                    }
                }
            }
            continue;
        }
        if cache_control == "no-store" && (n == "etag" || n == "last-modified") {
            continue;
        }
        filtered.append(name.clone(), val.clone());
    }
    *h = filtered;
    apply_response_security_headers(h, BRIDGE_CSP, true, cache_control);
    Ok(())
}

async fn probe_upstream_ready(addr: SocketAddr, host: &str) -> bool {
    let run = async {
        let stream = egress::tcp_connect_checked(addr).await.ok()?;
        let (mut sender, conn) = egress::http1_handshake_io(hyper_util::rt::TokioIo::new(stream))
            .await
            .ok()?;
        let _driver = egress::spawn_in_context(async move {
            let _ = conn.await;
        });
        let req = Request::builder()
            .method(Method::GET)
            .uri(HEALTH_PROBE_PATH)
            .header(header::HOST, host)
            .header(header::CONNECTION, "close")
            .body(Body::empty())
            .ok()?;
        let res = sender.send_request(req).await.ok()?;
        Some(res.status().is_success())
    };
    timeout(HEALTH_PROBE_TIMEOUT, run)
        .await
        .ok()
        .flatten()
        .unwrap_or(false)
}

/// `GET /api/t3/status`: requires a signed-in person browser session.
/// Never leaks upstream response bodies or error messages.
pub async fn serve_status(app: &Arc<App>, req: Request<Body>) -> Response<Body> {
    if req.method() != Method::GET {
        return error_json(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed.", "method_not_allowed");
    }
    if has_duplicate_noevia_auth_cookie(req.headers()) {
        return unauthorized_response();
    }
    let creds = Creds::from_headers(
        req.method().as_str(),
        req.headers().iter().map(|(k, v)| (k.as_str(), v.as_bytes())),
    );
    let layer = Arc::clone(&app.identity);
    let id = match tokio::task::spawn_blocking(move || layer.gate_current_blocking(&creds, STATUS_PATH)).await {
        Ok(Ok(id)) => id,
        Ok(Err(rej)) => return map_rejection(rej),
        Err(_) => {
            return error_json(
                StatusCode::SERVICE_UNAVAILABLE,
                "Sign-in is unavailable right now.",
                "auth_unavailable",
            );
        }
    };
    if let Err(res) = require_person_session(&id) {
        return *res;
    }
    let Some(settings) = app.config.t3_bridge.as_ref() else {
        let mut res = reply::json(
            StatusCode::OK,
            &json!({
                "enabled": false,
                "ready": false,
                "basePath": BASE_PATH,
                "authMode": "noevia-session",
                "modes": []
            }),
            true,
        );
        apply_plain_security_headers(res.headers_mut());
        return res;
    };
    let ready = probe_upstream_ready(settings.upstream_addr, &settings.upstream_host).await;
    let mut res = reply::json(
        StatusCode::OK,
        &json!({
            "enabled": true,
            "ready": ready,
            "basePath": BASE_PATH,
            "authMode": "noevia-session",
            "modes": ["code"]
        }),
        true,
    );
    apply_plain_security_headers(res.headers_mut());
    res
}

fn asset_content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

enum AssetLookup {
    Served(Response<Body>),
    Refused(Response<Body>),
    NotPresent,
}

fn try_serve_local_asset(root: &Path, upstream_path: &str, head_only: bool) -> AssetLookup {
    let rel = upstream_path.trim_start_matches('/');
    if !rel.is_empty() {
        for seg in rel.split('/') {
            if seg.starts_with('.') || seg == ".." || seg == "." || seg.contains(['\\', '\0']) {
                return AssetLookup::Refused(not_found_response());
            }
        }
    }
    let Ok(canon_root) = std::fs::canonicalize(root) else {
        return AssetLookup::NotPresent;
    };
    let candidate = if rel.is_empty() {
        canon_root.join("index.html")
    } else {
        canon_root.join(rel)
    };
    let resolved = match std::fs::canonicalize(&candidate) {
        Ok(p) => {
            if !p.starts_with(&canon_root) {
                return AssetLookup::Refused(not_found_response());
            }
            if p.is_file() {
                p
            } else if p.is_dir() {
                let idx = p.join("index.html");
                match std::fs::canonicalize(&idx) {
                    Ok(i) if i.starts_with(&canon_root) && i.is_file() => i,
                    _ => return AssetLookup::NotPresent,
                }
            } else {
                return AssetLookup::NotPresent;
            }
        }
        Err(_) => {
            // Check symlink escaping root explicitly before SPA fallback.
            if std::fs::symlink_metadata(&candidate).is_ok() {
                return AssetLookup::Refused(not_found_response());
            }
            let has_ext = rel
                .rsplit('/')
                .next()
                .is_some_and(|leaf| leaf.contains('.'));
            if has_ext {
                return AssetLookup::NotPresent;
            }
            let idx = canon_root.join("index.html");
            match std::fs::canonicalize(&idx) {
                Ok(i) if i.starts_with(&canon_root) && i.is_file() => i,
                _ => return AssetLookup::NotPresent,
            }
        }
    };
    use std::os::unix::fs::OpenOptionsExt;
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    let Ok(mut file) = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(&resolved)
    else {
        return AssetLookup::Refused(not_found_response());
    };
    let Ok(meta) = file.metadata() else {
        return AssetLookup::Refused(not_found_response());
    };
    if !meta.is_file() || meta.len() > MAX_ASSET_BYTES {
        return AssetLookup::Refused(not_found_response());
    }
    let body = if head_only {
        Body::empty()
    } else {
        let mut buf = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
        if file.read_to_end(&mut buf).is_err() {
            return AssetLookup::Refused(not_found_response());
        }
        Body::from(buf)
    };
    let mut res = Response::new(body);
    *res.status_mut() = StatusCode::OK;
    if let Ok(ct) = HeaderValue::from_str(asset_content_type(&resolved)) {
        res.headers_mut().insert(header::CONTENT_TYPE, ct);
    }
    let is_html = resolved
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html"));
    let cache = if !is_html && upstream_path.starts_with("/assets/") {
        IMMUTABLE_CACHE_CONTROL
    } else {
        "no-store"
    };
    apply_response_security_headers(res.headers_mut(), BRIDGE_CSP, true, cache);
    AssetLookup::Served(res)
}

fn wants_upgrade(h: &HeaderMap) -> bool {
    h.contains_key(header::UPGRADE)
        || h.get_all(header::CONNECTION)
            .iter()
            .any(|v| v.to_str().is_ok_and(|s| s.to_ascii_lowercase().contains("upgrade")))
}

fn has_upgrade_token(h: &HeaderMap) -> bool {
    h.get_all(header::CONNECTION).iter().any(|v| {
        v.to_str()
            .is_ok_and(|s| s.split(',').any(|t| t.trim().eq_ignore_ascii_case("upgrade")))
    })
}

fn method_allowed(m: &Method) -> bool {
    matches!(
        *m,
        Method::GET
            | Method::HEAD
            | Method::POST
            | Method::PUT
            | Method::PATCH
            | Method::DELETE
            | Method::OPTIONS
    )
}

/// Unified entry point for `/t3/*` (HTTP reverse proxy / static assets) and `GET /t3/ws`.
pub async fn serve_bridge(app: &Arc<App>, req: Request<Body>) -> Response<Body> {
    let (Some(settings), Some(state)) = (app.config.t3_bridge.as_ref(), app.t3_bridge.as_ref()) else {
        return not_found_response();
    };
    if !method_allowed(req.method()) {
        return error_json(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed.", "method_not_allowed");
    }
    let raw_path = req.uri().path();
    let raw_query = req.uri().query();
    // 1. Hard Diary wall BEFORE touching upstream or filesystem.
    if is_diary_target(raw_path, raw_query) {
        return diary_forbidden_response();
    }
    // 2. Path normalization & traversal wall BEFORE auth/upstream.
    let (upstream_path, upstream_query) = match strip_and_validate_t3_path(req.uri()) {
        Ok(pair) => pair,
        Err(res) => return *res,
    };
    // 3. Duplicate cookie check.
    if has_duplicate_noevia_auth_cookie(req.headers()) {
        return unauthorized_response();
    }
    let is_ws = raw_path == WS_PATH || wants_upgrade(req.headers());
    if is_ws && raw_path != WS_PATH {
        return not_found_response();
    }
    // 4. Strictly require active person browser session.
    let creds = Creds::from_headers(
        req.method().as_str(),
        req.headers().iter().map(|(k, v)| (k.as_str(), v.as_bytes())),
    );
    let layer = Arc::clone(&app.identity);
    let now_ms = identity::now_ms();
    let id = match tokio::task::spawn_blocking(move || {
        if is_ws {
            layer.gate_own_page_blocking(&creds, now_ms)
        } else {
            layer.gate_embedded_blocking(&creds, now_ms)
        }
    })
    .await
    {
        Ok(Ok(id)) => id,
        Ok(Err(rej)) => return map_rejection(rej),
        Err(_) => {
            return error_json(
                StatusCode::SERVICE_UNAVAILABLE,
                "Sign-in is unavailable right now.",
                "auth_unavailable",
            );
        }
    };
    let (user_id, session_id_hash) = match require_person_session(&id) {
        Ok(pair) => pair,
        Err(res) => return *res,
    };
    if state.is_session_revoked(&session_id_hash) {
        return unauthorized_response();
    }
    if is_ws {
        return serve_ws(settings, state, req, &upstream_path, upstream_query.as_deref(), &user_id, &session_id_hash).await;
    }
    // Optional local static asset serving (non-API, GET/HEAD only).
    if let Some(assets_dir) = settings.assets_dir.as_ref() {
        if matches!(*req.method(), Method::GET | Method::HEAD)
            && !upstream_path.starts_with("/api/")
            && upstream_path != "/ws"
            && !upstream_path.starts_with("/ws/")
        {
            let head_only = *req.method() == Method::HEAD;
            match try_serve_local_asset(assets_dir, &upstream_path, head_only) {
                AssetLookup::Served(res) => return res,
                AssetLookup::Refused(res) => return res,
                AssetLookup::NotPresent => {}
            }
        }
    }
    serve_http_proxy(
        settings,
        state,
        req,
        &upstream_path,
        upstream_query.as_deref(),
        &user_id,
        &session_id_hash,
    )
    .await
}

fn origin_form_uri(path: &str, query: Option<&str>) -> Option<Uri> {
    let combined = match query {
        Some(q) if !q.is_empty() => format!("{path}?{q}"),
        _ => path.to_owned(),
    };
    combined.parse::<Uri>().ok()
}

async fn serve_http_proxy(
    settings: &Settings,
    state: &Arc<State>,
    req: Request<Body>,
    upstream_path: &str,
    upstream_query: Option<&str>,
    user_id: &str,
    session_id_hash: &str,
) -> Response<Body> {
    let Ok(slot) = Arc::clone(&state.http_slots).try_acquire_owned() else {
        return error_json(StatusCode::TOO_MANY_REQUESTS, "Too many connections.", "too_many");
    };
    let has_query = upstream_query.is_some();
    let Some(pq) = origin_form_uri(upstream_path, upstream_query) else {
        return bad_path_response();
    };
    if let Ok(Some(raw_cl)) = single_header(req.headers(), "content-length") {
        let Ok(cl) = raw_cl.trim().parse::<u64>() else {
            return bad_path_response();
        };
        if cl > MAX_REQ_BODY as u64 {
            return error_json(StatusCode::PAYLOAD_TOO_LARGE, "Upload too large.", "too_large");
        }
    }
    let (mut parts, body) = req.into_parts();
    let out_headers = match build_upstream_request_headers(&parts.headers, settings, user_id, session_id_hash, false) {
        Ok(h) => h,
        Err(_) => return error_json(StatusCode::INTERNAL_SERVER_ERROR, "Bridge signing failed.", "signing_error"),
    };
    parts.uri = pq;
    parts.headers = out_headers;
    let stream = match timeout(CONNECT_TIMEOUT, egress::tcp_connect_checked(settings.upstream_addr)).await {
        Ok(Ok(s)) => s,
        _ => return error_json(StatusCode::BAD_GATEWAY, "T3 backend unavailable.", "upstream_unavailable"),
    };
    let (mut sender, conn) = match timeout(
        CONNECT_TIMEOUT,
        egress::http1_handshake_io(hyper_util::rt::TokioIo::new(stream)),
    )
    .await
    {
        Ok(Ok(pair)) => pair,
        _ => return error_json(StatusCode::BAD_GATEWAY, "T3 backend unavailable.", "upstream_unavailable"),
    };
    let driver = egress::spawn_in_context(async move {
        let _ = conn.await;
    });
    let driver_guard = AbortOnDrop(driver.abort_handle());
    let limited = Limited::new(body, MAX_REQ_BODY);
    let res = match timeout(RESPONSE_IDLE_TIMEOUT, sender.send_request(Request::from_parts(parts, limited))).await {
        Ok(Ok(r)) => r,
        _ => {
            return error_json(StatusCode::BAD_GATEWAY, "T3 backend unavailable.", "upstream_unavailable");
        }
    };
    let (mut rparts, mut incoming) = res.into_parts();
    if rparts.status == StatusCode::SWITCHING_PROTOCOLS {
        return error_json(StatusCode::BAD_GATEWAY, "Unsafe response refused.", "bad_upstream");
    }
    if sanitize_bridge_response_headers(&mut rparts.headers, rparts.status, upstream_path, has_query).is_err() {
        return error_json(StatusCode::BAD_GATEWAY, "Unsafe response refused.", "bad_upstream");
    }
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(16);
    let _pump = egress::spawn_in_context(async move {
        let _slot = slot;
        let _driver = driver_guard;
        loop {
            let next = tokio::select! {
                _ = tx.closed() => break,
                r = timeout(RESPONSE_IDLE_TIMEOUT, incoming.frame()) => match r {
                    Ok(f) => f,
                    Err(_) => break,
                },
            };
            match next {
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data() {
                        if tx.send(Ok(data)).await.is_err() {
                            break;
                        }
                    }
                }
                Some(Err(_)) => {
                    let _ = tx.send(Err(std::io::Error::other("upstream read failed"))).await;
                    break;
                }
                None => break,
            }
        }
    });
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    Response::from_parts(rparts, Body::from_stream(stream))
}

#[allow(clippy::too_many_arguments)]
async fn serve_ws(
    settings: &Settings,
    state: &Arc<State>,
    mut req: Request<Body>,
    upstream_path: &str,
    upstream_query: Option<&str>,
    user_id: &str,
    session_id_hash: &str,
) -> Response<Body> {
    if !is_ws_handshake(req.method(), req.headers()) {
        return error_json(StatusCode::BAD_REQUEST, "Invalid WebSocket upgrade.", "bad_ws");
    }
    // Enforce absent or same-origin Sec-Fetch-Site in addition to gate_own_page_blocking.
    match single_header(req.headers(), "sec-fetch-site") {
        Ok(None) | Ok(Some("same-origin")) => {}
        _ => return error_json(StatusCode::FORBIDDEN, "Cross-origin WebSocket refused.", "bad_origin"),
    }
    let Some(expected_accept) = single_header(req.headers(), "sec-websocket-key")
        .ok()
        .flatten()
        .map(|k| screen_view::accept_key(k.as_bytes()))
    else {
        return error_json(StatusCode::BAD_REQUEST, "Invalid WebSocket key.", "bad_ws");
    };
    let Ok(permit): Result<OwnedSemaphorePermit, _> = Arc::clone(&state.ws_slots).try_acquire_owned() else {
        return error_json(StatusCode::TOO_MANY_REQUESTS, "Too many connections.", "too_many");
    };
    let Some(pq) = origin_form_uri(upstream_path, upstream_query) else {
        return bad_path_response();
    };
    let out_headers = match build_upstream_request_headers(req.headers(), settings, user_id, session_id_hash, true) {
        Ok(h) => h,
        Err(_) => return error_json(StatusCode::INTERNAL_SERVER_ERROR, "Bridge signing failed.", "signing_error"),
    };
    let on_upgrade = hyper::upgrade::on(&mut req);
    let stream = match timeout(CONNECT_TIMEOUT, egress::tcp_connect_checked(settings.upstream_addr)).await {
        Ok(Ok(s)) => s,
        _ => return error_json(StatusCode::BAD_GATEWAY, "T3 backend unavailable.", "upstream_unavailable"),
    };
    let (mut sender, conn) = match timeout(
        CONNECT_TIMEOUT,
        egress::http1_handshake_io(hyper_util::rt::TokioIo::new(stream)),
    )
    .await
    {
        Ok(Ok(pair)) => pair,
        _ => return error_json(StatusCode::BAD_GATEWAY, "T3 backend unavailable.", "upstream_unavailable"),
    };
    let driver = egress::spawn_in_context(async move {
        let _ = conn.with_upgrades().await;
    });
    let driver_guard = AbortOnDrop(driver.abort_handle());
    let mut up_req = Request::new(Body::empty());
    *up_req.method_mut() = Method::GET;
    *up_req.uri_mut() = pq;
    *up_req.headers_mut() = out_headers;
    let mut res = match timeout(CONNECT_TIMEOUT, sender.send_request(up_req)).await {
        Ok(Ok(r)) => r,
        _ => {
            return error_json(StatusCode::BAD_GATEWAY, "T3 backend unavailable.", "upstream_unavailable");
        }
    };
    if res.status() != StatusCode::SWITCHING_PROTOCOLS || res.headers().contains_key(header::SET_COOKIE) {
        return error_json(StatusCode::BAD_GATEWAY, "Unsafe WebSocket response refused.", "bad_upstream");
    }
    let upgrade_ok = matches!(single_header(res.headers(), "upgrade"), Ok(Some(u)) if u.eq_ignore_ascii_case("websocket"));
    let conn_ok = has_upgrade_token(res.headers());
    let Some(accept) = single_header(res.headers(), "sec-websocket-accept")
        .ok()
        .flatten()
        .filter(|s| *s == expected_accept)
        .and_then(|s| HeaderValue::from_str(s).ok())
    else {
        return error_json(StatusCode::BAD_GATEWAY, "Bad WebSocket accept header.", "bad_upstream");
    };
    if !upgrade_ok || !conn_ok {
        return error_json(StatusCode::BAD_GATEWAY, "Bad WebSocket upgrade response.", "bad_upstream");
    }
    let proto = match single_header(res.headers(), "sec-websocket-protocol") {
        Ok(Some(p)) => HeaderValue::from_str(p).ok(),
        Ok(None) => None,
        Err(()) => {
            return error_json(StatusCode::BAD_GATEWAY, "Bad WebSocket protocol header.", "bad_upstream");
        }
    };
    let up_upgrade = hyper::upgrade::on(&mut res);
    let (guard_tx, guard_rx) = tokio::sync::oneshot::channel::<WsLiveGuard>();
    let relay = egress::spawn_in_context(async move {
        let _permit = permit;
        let _driver = driver_guard;
        let Ok(_live_guard) = guard_rx.await else {
            return;
        };
        let (cli, up) = match timeout(CONNECT_TIMEOUT, async { tokio::try_join!(on_upgrade, up_upgrade) }).await {
            Ok(Ok(pair)) => pair,
            _ => return,
        };
        let (mut cr, mut cw) = tokio::io::split(hyper_util::rt::TokioIo::new(cli));
        let (mut ur, mut uw) = tokio::io::split(hyper_util::rt::TokioIo::new(up));
        let mut c2u_guard = WsFrameGuard::new(MAX_WS_FRAME_BYTES, true, true);
        let mut u2c_guard = WsFrameGuard::new(MAX_WS_FRAME_BYTES, false, true);
        let c2u = async {
            let mut buf = vec![0u8; 16384];
            while let Ok(n) = cr.read(&mut buf).await {
                if n == 0 { break; }
                let Some(chunk) = buf.get(..n) else { break; };
                if c2u_guard.feed(chunk).is_err() { break; }
                if uw.write_all(chunk).await.is_err() { break; }
            }
        };
        let u2c = async {
            let mut buf = vec![0u8; 16384];
            while let Ok(n) = ur.read(&mut buf).await {
                if n == 0 { break; }
                let Some(chunk) = buf.get(..n) else { break; };
                if u2c_guard.feed(chunk).is_err() { break; }
                if cw.write_all(chunk).await.is_err() { break; }
            }
        };
        tokio::select! {
            () = c2u => {}
            () = u2c => {}
        }
    });
    let Some(live_guard) = state.register_ws(session_id_hash, relay.abort_handle()) else {
        return unauthorized_response();
    };
    let _ = guard_tx.send(live_guard);
    let mut out = Response::new(Body::empty());
    *out.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    out.headers_mut().insert(header::SEC_WEBSOCKET_ACCEPT, accept);
    if let Some(p) = proto {
        out.headers_mut().insert(header::SEC_WEBSOCKET_PROTOCOL, p);
    }
    out.headers_mut().insert(header::CONNECTION, HeaderValue::from_static("upgrade"));
    out.headers_mut().insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    out
}

/// Sign-out hook for `POST /api/auth/logout` (returns Noevia session `id_hash` for ANY person session).
pub async fn before_sign_out(app: &Arc<App>, creds: &Creds) -> Option<String> {
    app.t3_bridge.as_ref()?;
    let layer = Arc::clone(&app.identity);
    let creds = creds.clone();
    let id = tokio::task::spawn_blocking(move || layer.gate_current_blocking(&creds, SIGN_OUT_PATH))
        .await
        .ok()?
        .ok()?;
    match id.credential {
        Credential::Session { id_hash, .. } => Some(id_hash),
        _ => None,
    }
}

/// Cuts all open `/t3/ws` streams for `session_id_hash` immediately after sign-out completes.
pub fn after_sign_out(app: &Arc<App>, session_id_hash: &str) {
    if let Some(state) = app.t3_bridge.as_ref() {
        state.cut_session_streams(session_id_hash);
    }
}

/// Captures currently active `/t3/ws` session hashes before `DELETE /api/auth/sessions/*`.
pub fn before_sessions_ended(app: &Arc<App>) -> Option<Vec<String>> {
    let state = app.t3_bridge.as_ref()?;
    let ids = state.active_session_ids();
    (!ids.is_empty()).then_some(ids)
}

/// Cuts any `/t3/ws` stream whose Noevia session row no longer exists after `DELETE /api/auth/sessions/*`.
pub async fn after_sessions_ended(app: &Arc<App>, before: Vec<String>) {
    let Some(state) = app.t3_bridge.as_ref() else {
        return;
    };
    let app_c = Arc::clone(app);
    let before_c = before.clone();
    let alive: HashSet<String> = tokio::task::spawn_blocking(move || {
        let Ok(store) = app_c.identity.store_blocking() else {
            return HashSet::new();
        };
        let mut kept = HashSet::new();
        let _ = store.read(|r| {
            for sid in &before_c {
                if let Ok(Some(_)) = r.row("SELECT id_hash FROM sessions WHERE id_hash=?1", [sid.as_str()], |row| row.get::<_, String>(0)) {
                    kept.insert(sid.clone());
                }
            }
            Ok(())
        });
        kept
    })
    .await
    .unwrap_or_default();
    for sid in before {
        if !alive.contains(&sid) {
            state.cut_session_streams(&sid);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
    use super::*;
    use crate::serve;
    use ed25519_dalek::{Signature, Verifier};
    use http_body_util::BodyExt;
    use server_auth::js::digest;
    use server_store::{db_path, rusqlite::Connection};
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::{TcpListener, TcpStream};
    use tower::ServiceExt;

    const OWNER_ID: &str = "00000000-0000-4000-8000-000000000001";
    const OWNER_SESSION: &str = "t3-owner-session-token-01";
    const OWNER_CSRF: &str = "t3-owner-csrf-token-01";
    const DEVICE_TOKEN: &str = "nva_synthetic-t3-device-token-0001";
    const SERVICE_TOKEN: &str = "nvs_synthetic-t3-service-token-0001";
    const TEST_SEED_HEX: &str = "0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20";

    fn write_key_file(dir: &Path) -> String {
        let p = dir.join("t3-signing.key");
        std::fs::write(&p, format!("{TEST_SEED_HEX}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o400)).unwrap();
        p.display().to_string()
    }

    fn verify_assertion_header(
        header_val: &str,
        expected_aud: &str,
        expected_sub: &str,
        expected_sid_b64: &str,
    ) {
        let sk = owner_loop::parse_signing_key_hex(TEST_SEED_HEX).unwrap();
        let (payload_b64, sig_b64) = header_val.split_once('.').expect("dot separator");
        assert_eq!(
            crate::fork_door::ASSERTION_PREFIX,
            b"noevia-fork-door-v1\n",
            "domain prefix must match H41 byte-for-byte"
        );
        let mut msg = Vec::from(b"noevia-fork-door-v1\n".as_slice());
        msg.extend_from_slice(payload_b64.as_bytes());
        let sig_bytes: [u8; 64] = URL_SAFE_NO_PAD
            .decode(sig_b64)
            .unwrap()
            .try_into()
            .unwrap();
        sk.verifying_key()
            .verify(&msg, &Signature::from_bytes(&sig_bytes))
            .expect("valid ed25519 signature");
        let payload_bytes = URL_SAFE_NO_PAD.decode(payload_b64).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&payload_bytes).unwrap();
        assert_eq!(v["v"], 1);
        assert_eq!(v["aud"], expected_aud);
        assert_eq!(v["sub"], expected_sub);
        assert_eq!(v["sid"], expected_sid_b64);
        assert!(v["jti"].as_str().is_some_and(|s| s.len() == 43));
        assert!(v["exp"].as_i64().unwrap() > v["iat"].as_i64().unwrap());
    }

    struct Fixture {
        app: Arc<App>,
        origin: String,
        _dir: tempfile::TempDir,
    }

    fn build_fixture(enabled: bool, upstream_origin: Option<&str>, assets_dir: Option<&Path>) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let web = dir.path().join("web");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&web).unwrap();
        std::fs::write(web.join("index.html"), "<!doctype html><title>App</title>\n").unwrap();
        let origin = "https://noevia.example.test".to_owned();
        let mut env: HashMap<String, String> = HashMap::from([
            ("NOEVIA_LEGACY_UPSTREAM".into(), "http://127.0.0.1:9".into()),
            ("UI_DATA_DIR".into(), data.display().to_string()),
            ("NOEVIA_WEB_DIST".into(), web.display().to_string()),
            ("NOEVIA_FRONT_ONLY".into(), "1".into()),
            ("PUBLIC_ORIGIN".into(), origin.clone()),
            ("TRUST_PROXY".into(), "true".into()),
            ("NOEVIA_FEATURE_NATIVE_CLIENT_AUTH".into(), "true".into()),
            ("NOEVIA_OLD_COOKIE_NAMES".into(), "0".into()),
        ]);
        if enabled {
            let key_file = write_key_file(dir.path());
            env.insert(ENABLE_ENV.into(), "1".into());
            env.insert(
                UPSTREAM_ORIGIN_ENV.into(),
                upstream_origin.unwrap_or("http://127.0.0.1:3773").to_owned(),
            );
            env.insert(SIGNING_KEY_FILE_ENV.into(), key_file);
            if let Some(ad) = assets_dir {
                env.insert(ASSETS_DIR_ENV.into(), ad.display().to_string());
            }
        }
        let boot_ctx = boot_schema::Context::from_lookup(|k: &str| env.get(k).cloned());
        boot_schema::ensure(&data, &boot_ctx, &mut |buf| {
            use rand_core::RngCore;
            rand_core::OsRng.fill_bytes(buf);
        })
        .unwrap();
        let db = Connection::open(db_path(&data)).unwrap();
        let now = identity::now_ms();
        db.execute(
            "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) \
             VALUES(?1,'owner','owner','Owner','admin','unused','wa-owner',?2,?2)",
            (OWNER_ID, now),
        )
        .unwrap();
        db.execute(
            "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip) \
             VALUES(?1,?2,?3,?4,?4,?5,'test-ua','127.0.0.1')",
            (digest(OWNER_SESSION), OWNER_ID, digest(OWNER_CSRF), now, now + 3_600_000),
        )
        .unwrap();
        db.execute(
            "INSERT INTO device_grants VALUES('g-dev',?1,'Mac',?2,?2,?3,'127.0.0.1','test-ua')",
            (OWNER_ID, now, now + 86_400_000),
        )
        .unwrap();
        db.execute(
            "INSERT INTO device_tokens VALUES(?1,'g-dev','access',?2,?3,NULL,NULL)",
            (digest(DEVICE_TOKEN), now, now + 3_600_000),
        )
        .unwrap();
        db.execute(
            "INSERT INTO device_grants VALUES('g-svc',?1,'service:wrong:chat',?2,?2,?3,'127.0.0.1','test-ua')",
            (OWNER_ID, now, now + 86_400_000),
        )
        .unwrap();
        db.execute(
            "INSERT INTO device_tokens VALUES(?1,'g-svc','access',?2,?3,NULL,NULL)",
            (digest(SERVICE_TOKEN), now, now + 3_600_000),
        )
        .unwrap();
        drop(db);
        let cfg = crate::config::Config::from_lookup(|k| env.get(k).cloned()).unwrap();
        let app = App::new(cfg);
        Fixture { app, origin, _dir: dir }
    }

    async fn send_oneshot(app: &Arc<App>, mut req: Request<Body>) -> (StatusCode, HeaderMap, String) {
        req.extensions_mut().insert(axum::extract::ConnectInfo(serve::Conn {
            peer: "127.0.0.1:50000".parse().unwrap(),
            local: Some("127.0.0.1:3000".parse().unwrap()),
        }));
        let res = crate::router(Arc::clone(app)).oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let body = res.into_body().collect().await.unwrap().to_bytes();
        (status, headers, String::from_utf8_lossy(&body).into_owned())
    }

    #[test]
    fn config_rejects_non_loopback_and_defaults_off() {
        let dir = tempfile::tempdir().unwrap();
        let key_file = write_key_file(dir.path());
        assert!(Settings::read(&|_| None).unwrap().is_none());
        assert!(Settings::read(&|k| (k == ENABLE_ENV).then(|| "0".into())).unwrap().is_none());
        assert!(Settings::read(&|k| (k == ENABLE_ENV).then(|| "true".into())).is_err());

        for bad in [
            "http://192.168.1.5:3773", // host-hygiene: allow private-ipv4 -- negative test verifying non-loopback LAN IP rejection
            "https://evil.example",
            "https://127.0.0.1:3773",
            "file:///etc/passwd",
            "http://localhost:3773",
            "http://127.0.0.1:0",
            "http://127.0.0.1:3773/path",
            "http://user@127.0.0.1:3773",
            "http://127.0.0.1",
            "http://[::2]:3773",
        ] {
            let env: HashMap<&str, String> = HashMap::from([
                (ENABLE_ENV, "1".into()),
                (UPSTREAM_ORIGIN_ENV, bad.into()),
                (SIGNING_KEY_FILE_ENV, key_file.clone()),
            ]);
            assert!(
                Settings::read(&|k| env.get(k).cloned()).is_err(),
                "expected rejection for {bad}"
            );
        }

        for good in ["http://127.0.0.1:3773", "http://[::1]:3773"] {
            let env: HashMap<&str, String> = HashMap::from([
                (ENABLE_ENV, "1".into()),
                (UPSTREAM_ORIGIN_ENV, good.into()),
                (SIGNING_KEY_FILE_ENV, key_file.clone()),
            ]);
            let parsed = Settings::read(&|k| env.get(k).cloned()).unwrap().unwrap();
            assert_eq!(parsed.upstream_origin, good);
            assert_eq!(parsed.aud, DEFAULT_AUD);
            assert_eq!(format!("{parsed:?}"), "t3_bridge::Settings(..)");
        }
    }

    #[tokio::test]
    async fn status_auth_off_and_on_against_loopback_mock() {
        // OFF mode
        let off = build_fixture(false, None, None);
        let (st, _, _) = send_oneshot(
            &off.app,
            Request::builder().method(Method::GET).uri(STATUS_PATH).body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        // Device bearer token reaches serve_status and is refused with 403 person_session_required.
        let (st, _, body) = send_oneshot(
            &off.app,
            Request::builder()
                .method(Method::GET)
                .uri(STATUS_PATH)
                .header(header::AUTHORIZATION, format!("Bearer {DEVICE_TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "body={body}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["code"], "person_session_required");

        // Service bearer token is refused by the top-level service_scope_pre gate with uniform 403 forbidden.
        let (st, _, body) = send_oneshot(
            &off.app,
            Request::builder()
                .method(Method::GET)
                .uri(STATUS_PATH)
                .header(header::AUTHORIZATION, format!("Bearer {SERVICE_TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "body={body}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["error"], "forbidden");

        // Direct serve_status call also refuses service bearer tokens with 403 person_session_required.
        let res = serve_status(
            &off.app,
            Request::builder()
                .method(Method::GET)
                .uri(STATUS_PATH)
                .header(header::AUTHORIZATION, format!("Bearer {SERVICE_TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["code"], "person_session_required");

        let (st, _, body) = send_oneshot(
            &off.app,
            Request::builder()
                .method(Method::GET)
                .uri(STATUS_PATH)
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["enabled"], false);
        assert_eq!(v["ready"], false);
        assert_eq!(v["basePath"], "/t3");
        assert_eq!(v["authMode"], "noevia-session");
        assert_eq!(v["modes"], json!([]));

        // Bridge routes fail closed when OFF.
        let (st, _, _) = send_oneshot(
            &off.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/auth/session")
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);

        // ON mode against fake loopback server
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server_task = tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                    .await;
            }
        });
        let on = build_fixture(true, Some(&format!("http://{addr}")), None);
        let (st, _, body) = send_oneshot(
            &on.app,
            Request::builder()
                .method(Method::GET)
                .uri(STATUS_PATH)
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        server_task.await.unwrap();
        assert_eq!(st, StatusCode::OK);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["enabled"], true);
        assert_eq!(v["ready"], true);
        assert_eq!(v["basePath"], "/t3");
        assert_eq!(v["authMode"], "noevia-session");
        assert_eq!(v["modes"], json!(["code"]));
    }

    #[tokio::test]
    async fn proxy_injects_signed_assertion_strips_spoofed_headers_and_upstream_set_cookie() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let captured = Arc::new(Mutex::new(String::new()));
        let captured_c = Arc::clone(&captured);
        let srv = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap();
            *captured_c.lock().unwrap() = String::from_utf8_lossy(&buf[..n]).into_owned();
            let reply = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: t3_session=evil; Path=/\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}";
            let _ = sock.write_all(reply).await;
        });
        let fx = build_fixture(true, Some(&format!("http://{addr}")), None);
        let (st, hdrs, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/auth/session")
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header(header::AUTHORIZATION, "Bearer spoofed")
                .header("x-noevia-door-assertion", "spoofed.sig")
                .header("x-noevia-door-user", "evil")
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        srv.await.unwrap();
        assert_eq!(st, StatusCode::OK, "body={body}");
        assert_eq!(body, "{\"ok\":true}");
        assert!(hdrs.get(header::SET_COOKIE).is_none(), "upstream Set-Cookie leaked!");

        let raw_req = captured.lock().unwrap().clone();
        assert!(raw_req.starts_with("GET /api/auth/session HTTP/1.1\r\n"), "got: {raw_req}");
        let lower = raw_req.to_ascii_lowercase();
        assert!(!lower.contains("spoofed"), "spoofed header leaked: {raw_req}");
        assert!(!lower.contains("x-noevia-door-user"), "spoofed door user leaked: {raw_req}");
        assert!(!lower.contains("\ncookie:") && !lower.contains("\rcookie:"), "cookie leaked: {raw_req}");
        assert!(!lower.contains("authorization:"), "authorization leaked: {raw_req}");
        let assertion = raw_req
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.eq_ignore_ascii_case(ASSERTION_HEADER).then(|| v.trim())
            })
            .expect("missing x-noevia-door-assertion");
        let expected_sid = URL_SAFE_NO_PAD.encode(sha256_bytes(&format!(
            "t3:{OWNER_ID}:{}",
            digest(OWNER_SESSION)
        )));
        verify_assertion_header(assertion, DEFAULT_AUD, OWNER_ID, &expected_sid);
    }

    #[tokio::test]
    async fn diary_wall_and_traversal_refused_before_upstream() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hit_count = Arc::new(AtomicUsize::new(0));
        let hit_c = Arc::clone(&hit_count);
        let srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                hit_c.fetch_add(1, Ordering::SeqCst);
                let _ = sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").await;
            }
        });
        let fx = build_fixture(true, Some(&format!("http://{addr}")), None);
        for diary_uri in [
            "/t3/diary",
            "/t3/api/diary/entries",
            "/t3/api/files?path=/var/lib/noevia-diary/secret",
            "/t3/api/files?path=%2fvar%2flib%2fnoevia-diary",
            "/t3/api/files?path=%252fvar%252flib%252fnoevia-diary",
            "/t3/api/files?path=%5cvar%5clib%5cdiaryro",
            "/t3/api/search?q=d%E2%80%8Biary",
            "/t3/api/search?q=%EF%BC%A4%EF%BC%A9%EF%BC%A1%EF%BC%B2%EF%BC%B9",
        ] {
            let (st, _, body) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(Method::GET)
                    .uri(diary_uri)
                    .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                    .header("sec-fetch-site", "same-origin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "uri={diary_uri} body={body}");
            let v: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(v["code"], "diary_forbidden", "uri={diary_uri}");
        }

        for bad_uri in [
            "/t3/api/%2e%2e/etc/passwd",
            "/t3/api/%2fsecret",
            "/t3/api/%5csecret",
            "/t3/api/test%00.js",
            "/t3/api/..%2fsecret",
        ] {
            let (st, _, body) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(Method::GET)
                    .uri(bad_uri)
                    .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                    .header("sec-fetch-site", "same-origin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert!(
                st == StatusCode::BAD_REQUEST || st == StatusCode::FORBIDDEN,
                "uri={bad_uri} got {st} body={body}"
            );
        }

        assert_eq!(hit_count.load(Ordering::SeqCst), 0, "upstream was touched!");
        srv.abort();
    }

    #[tokio::test]
    async fn ws_proxy_bidirectional_and_cut_immediately_on_sign_out() {
        let up_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_addr = up_listener.local_addr().unwrap();
        let seen_assertion = Arc::new(Mutex::new(String::new()));
        let seen_c = Arc::clone(&seen_assertion);
        let up_task = tokio::spawn(async move {
            let (mut sock, _) = up_listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = sock.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
            let key = req_text
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case("sec-websocket-key").then(|| v.trim().to_owned())
                })
                .unwrap();
            if let Some(a) = req_text.lines().find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.eq_ignore_ascii_case(ASSERTION_HEADER).then(|| v.trim().to_owned())
            }) {
                *seen_c.lock().unwrap() = a;
            }
            let accept = screen_view::accept_key(key.as_bytes());
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            );
            sock.write_all(resp.as_bytes()).await.unwrap();
            // Echo one unmasked text frame back after receiving masked client frame.
            let mut frame = vec![0u8; 1024];
            let rn = sock.read(&mut frame).await.unwrap();
            if rn >= 6 {
                let len = usize::from(frame[1] & 0x7f);
                let mask = [frame[2], frame[3], frame[4], frame[5]];
                let mut payload = vec![0u8; len];
                for i in 0..len {
                    payload[i] = frame[6 + i] ^ mask[i % 4];
                }
                let mut reply = vec![0x81u8, len as u8];
                reply.extend_from_slice(&payload);
                let _ = sock.write_all(&reply).await;
            }
            // Hold open until bridge cuts the stream on sign-out.
            let mut sink = [0u8; 64];
            loop {
                match sock.read(&mut sink).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        });

        let fx = build_fixture(true, Some(&format!("http://{up_addr}")), None);
        let front_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let front_addr = front_listener.local_addr().unwrap();
        let app_c = Arc::clone(&fx.app);
        let front_task = tokio::spawn(async move {
            axum::serve(
                front_listener,
                crate::router(app_c).into_make_service_with_connect_info::<serve::Conn>(),
            )
            .await
            .unwrap();
        });

        let mut client = TcpStream::connect(front_addr).await.unwrap();
        let ws_key = "dGhlIHNhbXBsZSBub25jZQ==";
        let upgrade_req = format!(
            "GET /t3/ws HTTP/1.1\r\nHost: noevia.example.test\r\nOrigin: {}\r\nSec-Fetch-Site: same-origin\r\nCookie: __Host-noevia_session={OWNER_SESSION}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {ws_key}\r\n\r\n",
            fx.origin
        );
        client.write_all(upgrade_req.as_bytes()).await.unwrap();
        let mut resp_buf = vec![0u8; 1024];
        let n = client.read(&mut resp_buf).await.unwrap();
        let resp_text = String::from_utf8_lossy(&resp_buf[..n]);
        assert!(resp_text.starts_with("HTTP/1.1 101 Switching Protocols"), "got: {resp_text}");

        // Send masked text frame "hi".
        let mask = [0x37u8, 0xfa, 0x21, 0x3d];
        let out_frame = [0x81u8, 0x82, mask[0], mask[1], mask[2], mask[3], b'h' ^ mask[0], b'i' ^ mask[1]];
        client.write_all(&out_frame).await.unwrap();
        let mut echo_buf = [0u8; 16];
        let en = timeout(Duration::from_secs(3), client.read(&mut echo_buf)).await.unwrap().unwrap();
        assert_eq!(&echo_buf[..en], b"\x81\x02hi");

        let assertion = seen_assertion.lock().unwrap().clone();
        let expected_sid = URL_SAFE_NO_PAD.encode(sha256_bytes(&format!(
            "t3:{OWNER_ID}:{}",
            digest(OWNER_SESSION)
        )));
        verify_assertion_header(&assertion, DEFAULT_AUD, OWNER_ID, &expected_sid);

        let sid_hash = digest(OWNER_SESSION);
        assert_eq!(fx.app.t3_bridge.as_ref().unwrap().active_ws_count(&sid_hash), 1);
        let cut = fx.app.t3_bridge.as_ref().unwrap().cut_session_streams(&sid_hash);
        assert_eq!(cut, 1);

        // Client socket must close immediately after cut_session_streams.
        let mut after_buf = [0u8; 16];
        let closed = timeout(Duration::from_secs(2), client.read(&mut after_buf)).await.unwrap().unwrap();
        assert_eq!(closed, 0, "ws stream was not cut on sign-out");

        up_task.abort();
        front_task.abort();
    }

    #[test]
    fn assets_dir_blocks_dotfiles_and_escaping_symlinks() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.txt");
        std::fs::write(&secret, "TOPSECRET").unwrap();
        std::fs::write(root.path().join("index.html"), "<!doctype html><title>T3</title>").unwrap();
        std::fs::write(root.path().join(".env"), "SECRET=1").unwrap();
        std::os::unix::fs::symlink(&secret, root.path().join("escape.txt")).unwrap();

        assert!(matches!(
            try_serve_local_asset(root.path(), "/index.html", false),
            AssetLookup::Served(res) if res.status() == StatusCode::OK
        ));
        assert!(matches!(
            try_serve_local_asset(root.path(), "/.env", false),
            AssetLookup::Refused(res) if res.status() == StatusCode::NOT_FOUND
        ));
        assert!(matches!(
            try_serve_local_asset(root.path(), "/escape.txt", false),
            AssetLookup::Refused(res) if res.status() == StatusCode::NOT_FOUND
        ));
    }
}
