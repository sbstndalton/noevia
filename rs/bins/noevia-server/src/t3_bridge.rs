//! Same-origin single-sign-in `/t3/*` unified HTTP + WebSocket bridge (`H40`, Step 1 of
//! `ONE-APP-MERGE-PLAN.md`).
//!
//! Off by default (`NOEVIA_T3_UNIFIED_BRIDGE` unset, empty, or `0`). When enabled:
//! - Serves `GET /api/t3/status` with authenticated person browser session.
//! - Reverse-proxies `/t3/*` (HTTP + optional canonicalized static assets) and `GET /t3/ws`
//!   (WebSocket upgrade) to a strictly loopback-only TCP upstream (`127.0.0.1:<port>` or
//!   `[::1]:<port>`) or, on Unix, a strictly validated local Unix-domain socket upstream
//!   (`NOEVIA_T3_UPSTREAM_UNIX=/path/to.sock` or `NOEVIA_T3_UPSTREAM_ORIGIN=unix:///path/to.sock`).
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
use base64::engine::general_purpose::{STANDARD as B64_STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use bytes::Bytes;
use ed25519_dalek::{Signer, SigningKey};
use http_body_util::{BodyExt, Limited};
use serde::Deserialize;
use serde_json::json;
use server_auth::{Credential, Creds, Refusal};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::AbortHandle;
use tokio::time::timeout;
use zeroize::Zeroizing;

pub const ENABLE_ENV: &str = "NOEVIA_T3_UNIFIED_BRIDGE";
pub const UPSTREAM_ORIGIN_ENV: &str = "NOEVIA_T3_UPSTREAM_ORIGIN";
pub const UPSTREAM_UNIX_ENV: &str = "NOEVIA_T3_UPSTREAM_UNIX";
pub const SIGNING_KEY_FILE_ENV: &str = "NOEVIA_T3_SIGNING_KEY_FILE";
pub const AUD_ENV: &str = "NOEVIA_T3_AUD";
pub const ASSETS_DIR_ENV: &str = "NOEVIA_T3_ASSETS_DIR";
pub const ALLOWED_ACCOUNTS_ENV: &str = "NOEVIA_T3_UNIFIED_BRIDGE_ALLOWED_ACCOUNTS";
pub const MODES_ENV: &str = "NOEVIA_T3_UNIFIED_BRIDGE_MODES";
pub const FRAME_ORIGIN_ENV: &str = "NOEVIA_T3_FRAME_ORIGIN";
pub const TOP_LEVEL_ENV: &str = "NOEVIA_T3_TOP_LEVEL";

const ALLOWED_MODES: &[&str] = &["code", "chat", "settings", "tasks"];

pub const DEFAULT_AUD: &str = "noevia-unified-t3-v1";
pub const STATUS_PATH: &str = "/api/t3/status";
pub const NOVIE_STATUS_UPSTREAM_PATH: &str = "/api/noevia/novie/status";
pub const HANDOVER_PATH: &str = "/api/t3/handover";
pub const FRAME_HANDOVER_PATH: &str = "/t3/_handover";
pub const FRAME_COOKIE: &str = "__Host-noevia_t3_frame";
pub const BASE_PATH: &str = "/t3";
pub const PREFIX: &str = "/t3/";
pub const WS_PATH: &str = "/t3/ws";
pub const ASSERTION_HEADER: &str = "x-noevia-door-assertion";

const FRAME_HANDOVER_HEADER: &str = "x-noevia-handover";
const HANDOVER_TICKET_TTL_MS: i64 = 20_000;
const HANDOVER_TICKET_TTL_S: i64 = 20;
const MAX_PENDING_HANDOVER_TICKETS: usize = 256;
const MAX_FRAME_SESSIONS: usize = 256;
const MAX_HANDOVER_MINT_BODY: usize = 2048;
const MAX_HANDOVER_EXCHANGE_BODY: usize = 512;
const MAX_TARGET_PATH_LEN: usize = 1024;
const FRAME_HANDOVER_SCRIPT: &str = "(function(){var t=location.hash.slice(1);try{history.replaceState(null,'','/t3/_handover');}catch(e){}if(!t){document.body.textContent='Sign in to Noevia to continue.';return;}fetch('/t3/_handover',{method:'POST',credentials:'same-origin',headers:{'content-type':'application/json','x-noevia-handover':'1'},body:JSON.stringify({ticket:t})}).then(function(r){if(!r.ok)throw 0;return r.json();}).then(function(d){if(d&&typeof d.redirectTo==='string'&&d.redirectTo.startsWith('/t3/')&&!d.redirectTo.startsWith('/t3/_handover')){location.replace(d.redirectTo);}else{throw 0;}}).catch(function(){document.body.textContent='Sign in to Noevia to continue.';});})();";

const HEALTH_PROBE_PATH: &str = "/api/health";
const HEALTH_PROBE_TIMEOUT: Duration = Duration::from_millis(1500);
const MAX_UNIX_SOCKET_PATH_LEN: usize = 104;
const UNIX_UPSTREAM_HOST: &str = "127.0.0.1";
const FORBIDDEN_UNIX_PATH_NEEDLES: &[&str] = &[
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
const REVOKED_TTL_MS: i64 = 60_000;
const MAX_REVOKED_ENTRIES: usize = 256;
const HTTP_MAX_OPEN: usize = 256;
const HTTP_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(5);
const WS_MAX_OPEN: usize = 16;
const WS_RECHECK_INTERVAL: Duration = Duration::from_secs(15);
const WS_HARD_CUT: Duration = Duration::from_secs(30);
const MAX_ASSET_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PERCENT_DECODE_PASSES: usize = 8;
const IMMUTABLE_CACHE_CONTROL: &str = "private, max-age=31536000, immutable";
const DEFAULT_T3_SCRIPT_HASHES: &[&str] = &[
    "'sha256-DUa0KIBXmcnsIiLdOkShgnM3QOYOeL1955aTI3JI4Q4='",
    "'sha256-h4Za2MgVUzX0lF4KWAi8AfyduIlZ19wXNTWXILDs78o='",
    "'sha256-TP67sK0I1a5Fv92rBCq3vOH+ogdoV3MSOKWFpQ8vx/0='",
];
const MAX_SCRIPT_HASHES: usize = 8;
const BRIDGE_CSP: &str =
    "default-src 'self'; script-src 'self' 'wasm-unsafe-eval' \
'sha256-DUa0KIBXmcnsIiLdOkShgnM3QOYOeL1955aTI3JI4Q4=' \
'sha256-h4Za2MgVUzX0lF4KWAi8AfyduIlZ19wXNTWXILDs78o=' \
'sha256-TP67sK0I1a5Fv92rBCq3vOH+ogdoV3MSOKWFpQ8vx/0='; \
style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' blob:; \
media-src 'self' data: blob:; worker-src 'self' blob:; frame-src 'self'; frame-ancestors 'self'; \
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
    "journal",
];

const DIARY_HEADER_NAMES: &[&str] = &[
    "x-forwarded-uri",
    "x-forwarded-prefix",
    "x-original-url",
    "x-rewrite-url",
    "referer",
    "location",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpstreamTarget {
    Tcp(SocketAddr),
    #[cfg(unix)]
    Unix(PathBuf),
}

#[derive(Clone)]
pub struct Settings {
    pub upstream_origin: String,
    pub upstream_target: UpstreamTarget,
    pub upstream_host: String,
    pub signing_key: Arc<SigningKey>,
    pub aud: String,
    pub assets_dir: Option<PathBuf>,
    pub allowed_accounts: Vec<String>,
    pub modes: Vec<String>,
    pub frame_origin: Option<String>,
    pub frame_host: Option<String>,
    frame_default_port: Option<u16>,
    pub top_level: bool,
    /// Optional Unix-domain socket Home model wire (`NOEVIA_T3_MODEL_WIRE_UNIX`, off by default).
    pub model_wire: Option<crate::t3_model_wire::Settings>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameHostRoute {
    Bridge,
    NotFound,
}

fn strip_port_str(host_port: &str) -> &str {
    if let Some(rest) = host_port.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            return host_port.get(..=end + 1).unwrap_or(host_port);
        }
    }
    host_port.rsplit_once(':').map_or(host_port, |(h, _)| h)
}

fn parse_origin_strict(raw: &str, allow_loopback_http: bool, label: &str) -> Result<(String, String, u16), String> {
    if raw.is_empty() {
        return Err(format!("{label}: must not be empty"));
    }
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) || raw.chars().any(char::is_whitespace) {
        return Err(format!("{label}: must not contain whitespace or control characters"));
    }
    let lower = raw.to_ascii_lowercase();
    let (scheme, default_port, rest) = if let Some(r) = lower.strip_prefix("https://") {
        ("https", 443u16, r)
    } else if let Some(r) = lower.strip_prefix("http://") {
        if !allow_loopback_http {
            return Err(format!("{label}: must use https://"));
        }
        ("http", 80u16, r)
    } else {
        return Err(format!("{label}: must start with https:// (or loopback http:// for tests)"));
    };
    if rest.is_empty() || rest.contains(['/', '?', '#', '@', '\\', '*']) {
        return Err(format!("{label}: must be exact scheme://host[:port] with no path/query/hash/userinfo"));
    }
    let Some(host) = crate::fork_door::normalize_host(rest, Some(default_port)) else {
        return Err(format!("{label}: invalid host or port"));
    };
    let host_only = strip_port_str(&host);
    if scheme == "http" && !matches!(host_only, "127.0.0.1" | "localhost") {
        return Err(format!("{label}: http:// is only allowed for loopback 127.0.0.1 or localhost"));
    }
    if scheme == "https" && host_only.is_empty() {
        return Err(format!("{label}: invalid host"));
    }
    Ok((format!("{scheme}://{host}"), host, default_port))
}

/// Parse and validate `NOEVIA_T3_FRAME_ORIGIN` against `PUBLIC_ORIGIN`.
/// Rejects path/query/hash/userinfo/whitespace/control chars, non-loopback `http://`,
/// and any origin sharing the same host as `PUBLIC_ORIGIN`.
pub fn parse_frame_origin(
    raw_frame: &str,
    raw_public: &str,
) -> Result<Option<(String, String, u16)>, String> {
    if raw_frame.is_empty() {
        return Ok(None);
    }
    let (frame_origin, frame_host, default_port) =
        parse_origin_strict(raw_frame, true, FRAME_ORIGIN_ENV)?;
    let pub_trimmed = raw_public.trim();
    if !pub_trimmed.is_empty() {
        let (pub_origin, pub_host, _) =
            parse_origin_strict(pub_trimmed, true, "PUBLIC_ORIGIN")?;
        if frame_origin == pub_origin
            || strip_port_str(&frame_host) == strip_port_str(&pub_host)
        {
            return Err(format!(
                "{FRAME_ORIGIN_ENV}: must not share host with PUBLIC_ORIGIN"
            ));
        }
    }
    Ok(Some((frame_origin, frame_host, default_port)))
}

fn parse_top_level_flag(raw: &str) -> Result<bool, String> {
    match raw {
        "" | "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(format!("{TOP_LEVEL_ENV}: must be 0, 1, or unset")),
    }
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

fn path_targets_forbidden_area(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    if matches_diary_forms(&lower) {
        return true;
    }
    FORBIDDEN_UNIX_PATH_NEEDLES
        .iter()
        .any(|needle| lower.contains(needle))
}

/// Strictly validates a Unix-domain socket upstream path:
/// - Absolute path starting with `/`
/// - Length `2..=104` bytes (fits inside `sun_path` with NUL terminator)
/// - No NUL, control, whitespace, `%` percent-encoding, `\`, `?`, or `#`
/// - No empty (`//` or trailing `/`), `.`, or `..` segments
/// - No Diary, Novie, or OpenCloud-Drive needles in raw, lowercased, or canonicalized parent paths
/// - Rejects symlinks at the socket leaf and symlinks resolving into forbidden areas
#[cfg(unix)]
pub fn parse_unix_upstream_path(raw: &str) -> Result<PathBuf, String> {
    validate_unix_socket_path(UPSTREAM_UNIX_ENV, raw)
}

/// Strictly validates a Unix-domain socket path under the given config label:
/// - Absolute path starting with `/`
/// - Length `2..=104` bytes (fits inside `sun_path` with NUL terminator)
/// - No NUL, control, whitespace, `%` percent-encoding, `\`, `?`, or `#`
/// - No empty (`//` or trailing `/`), `.`, or `..` segments
/// - No Diary, Novie, or OpenCloud-Drive needles in raw, lowercased, or canonicalized parent paths
/// - Rejects symlinks at the socket leaf and symlinks resolving into forbidden areas
#[cfg(unix)]
pub(crate) fn validate_unix_socket_path(label: &str, raw: &str) -> Result<PathBuf, String> {
    if !raw.starts_with('/') {
        return Err(format!(
            "{label}: must be an absolute path starting with /"
        ));
    }
    if !(2..=MAX_UNIX_SOCKET_PATH_LEN).contains(&raw.len()) {
        return Err(format!(
            "{label}: path length must be 2..={MAX_UNIX_SOCKET_PATH_LEN} bytes"
        ));
    }
    if raw
        .bytes()
        .any(|b| b < 0x20 || b == 0x7f || b == b'\\' || b == b'%' || b == b'?' || b == b'#')
        || raw.chars().any(char::is_whitespace)
    {
        return Err(format!("{label}: contains forbidden characters"));
    }
    if raw
        .split('/')
        .skip(1)
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!(
            "{label}: must not contain empty, '.', or '..' path segments"
        ));
    }
    let path = PathBuf::from(raw);
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(format!(
            "{label}: must not contain '.' or '..' path components"
        ));
    }
    if path_targets_forbidden_area(raw) {
        return Err(format!("{label}: path targets a forbidden area"));
    }
    if let Ok(meta) = std::fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() {
            return Err(format!("{label}: symlink socket paths are forbidden"));
        }
    }
    let mut ancestor = path.parent();
    while let Some(dir) = ancestor {
        if let Ok(meta) = std::fs::symlink_metadata(dir) {
            match std::fs::canonicalize(dir) {
                Ok(canon) => {
                    if path_targets_forbidden_area(&canon.to_string_lossy()) {
                        return Err(format!("{label}: parent resolves into a forbidden area"));
                    }
                }
                Err(_) if meta.file_type().is_symlink() => {
                    return Err(format!("{label}: dangling symlink in parent path"));
                }
                Err(_) => {}
            }
            break;
        }
        ancestor = dir.parent();
    }
    Ok(path)
}

/// Parses either a loopback TCP origin (`NOEVIA_T3_UPSTREAM_ORIGIN=http://127.0.0.1:<port>`) or
/// a validated Unix-domain socket path (`NOEVIA_T3_UPSTREAM_UNIX=/...` or
/// `NOEVIA_T3_UPSTREAM_ORIGIN=unix:///...`). Fails closed if both env vars are non-empty.
pub fn parse_upstream_target(
    raw_origin: &str,
    raw_unix: &str,
) -> Result<(String, UpstreamTarget, String), String> {
    if !raw_origin.is_empty() && !raw_unix.is_empty() {
        return Err(format!(
            "{UPSTREAM_ORIGIN_ENV} and {UPSTREAM_UNIX_ENV} are mutually exclusive"
        ));
    }
    if !raw_unix.is_empty() {
        #[cfg(unix)]
        {
            let path = parse_unix_upstream_path(raw_unix)?;
            let origin = format!("unix://{}", path.display());
            return Ok((origin, UpstreamTarget::Unix(path), UNIX_UPSTREAM_HOST.to_owned()));
        }
        #[cfg(not(unix))]
        {
            return Err(format!(
                "{UPSTREAM_UNIX_ENV}: Unix-domain socket upstream is only supported on Unix"
            ));
        }
    }
    if let Some(sock_path) = raw_origin.strip_prefix("unix://") {
        #[cfg(unix)]
        {
            let path = parse_unix_upstream_path(sock_path)?;
            let origin = format!("unix://{}", path.display());
            return Ok((origin, UpstreamTarget::Unix(path), UNIX_UPSTREAM_HOST.to_owned()));
        }
        #[cfg(not(unix))]
        {
            let _ = sock_path;
            return Err(format!(
                "{UPSTREAM_ORIGIN_ENV}: unix:// upstream is only supported on Unix"
            ));
        }
    }
    let (origin, addr, host) = parse_loopback_upstream_origin(raw_origin)?;
    Ok((origin, UpstreamTarget::Tcp(addr), host))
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

fn parse_allowed_accounts(raw: &str) -> Result<Vec<String>, String> {
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for part in raw.split(',') {
        let acct = part.trim();
        if acct.is_empty()
            || acct.len() > 128
            || !acct
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(format!(
                "{ALLOWED_ACCOUNTS_ENV}: invalid account id (expected comma-separated [A-Za-z0-9._-]{{1,128}})"
            ));
        }
        if !out.iter().any(|existing: &String| existing == acct) {
            out.push(acct.to_owned());
        }
    }
    Ok(out)
}

fn parse_modes(raw: &str) -> Result<Vec<String>, String> {
    if raw.is_empty() {
        return Ok(vec!["code".to_owned()]);
    }
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(format!("{MODES_ENV}: contains forbidden control characters"));
    }
    let mut seen: HashSet<&str> = HashSet::with_capacity(ALLOWED_MODES.len());
    for part in raw.split(',') {
        let mode = part.trim().to_ascii_lowercase();
        if mode.is_empty() {
            return Err(format!("{MODES_ENV}: empty mode segment is not allowed"));
        }
        let Some(&canonical) = ALLOWED_MODES
            .iter()
            .find(|allowed| **allowed == mode.as_str())
        else {
            return Err(format!("{MODES_ENV}: forbidden or unknown mode"));
        };
        seen.insert(canonical);
    }
    let out: Vec<String> = ALLOWED_MODES
        .iter()
        .copied()
        .filter(|allowed| seen.contains(allowed))
        .map(str::to_owned)
        .collect();
    if out.is_empty() {
        return Err(format!("{MODES_ENV}: must specify at least one allowed mode"));
    }
    Ok(out)
}

impl Settings {
    pub fn read(get: &dyn Fn(&str) -> Option<String>) -> Result<Option<Self>, String> {
        let val = |k: &str| get(k).map(|s| s.trim().to_owned()).unwrap_or_default();
        match val(ENABLE_ENV).as_str() {
            "" | "0" => {
                crate::t3_model_wire::Settings::read(get, false, &[], None)?;
                return Ok(None);
            }
            "1" => {}
            _ => return Err(format!("{ENABLE_ENV}: must be 0, 1, or unset")),
        }
        if val(crate::fork_door::ENABLE_ENV) == "1" {
            return Err(format!(
                "{ENABLE_ENV}=1 cannot be enabled alongside {}=1",
                crate::fork_door::ENABLE_ENV
            ));
        }
        let raw_origin = get(UPSTREAM_ORIGIN_ENV).unwrap_or_default();
        let raw_unix = get(UPSTREAM_UNIX_ENV).unwrap_or_default();
        let (upstream_origin, upstream_target, upstream_host) =
            parse_upstream_target(&raw_origin, &raw_unix)?;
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
        let allowed_accounts = parse_allowed_accounts(&val(ALLOWED_ACCOUNTS_ENV))?;
        let raw_modes = get(MODES_ENV).unwrap_or_default();
        let modes = parse_modes(&raw_modes)?;
        let raw_frame = get(FRAME_ORIGIN_ENV).unwrap_or_default();
        let raw_public = get("PUBLIC_ORIGIN").unwrap_or_default();
        let (frame_origin, frame_host, frame_default_port) =
            match parse_frame_origin(&raw_frame, &raw_public)? {
                Some((origin, host, port)) => (Some(origin), Some(host), Some(port)),
                None => (None, None, None),
            };
        let top_level = parse_top_level_flag(&val(TOP_LEVEL_ENV))?;
        if top_level && frame_origin.is_none() {
            return Err(format!(
                "{TOP_LEVEL_ENV}=1 requires {FRAME_ORIGIN_ENV} to be configured"
            ));
        }
        #[cfg(unix)]
        let upstream_unix = match &upstream_target {
            UpstreamTarget::Unix(p) => Some(p.as_path()),
            UpstreamTarget::Tcp(_) => None,
        };
        #[cfg(not(unix))]
        let upstream_unix: Option<&Path> = None;
        let model_wire =
            crate::t3_model_wire::Settings::read(get, true, &allowed_accounts, upstream_unix)?;
        Ok(Some(Self {
            upstream_origin,
            upstream_target,
            upstream_host,
            signing_key,
            aud,
            assets_dir,
            allowed_accounts,
            modes,
            frame_origin,
            frame_host,
            frame_default_port,
            top_level,
            model_wire,
        }))
    }
}

struct AbortOnDrop(AbortHandle);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Clone)]
pub struct ActiveWsSession {
    pub session_id_hash: String,
    pub user_id: String,
    pub credential_epoch: Option<i64>,
}

struct ActiveWsEntry {
    user_id: String,
    credential_epoch: Option<i64>,
    handle: AbortHandle,
}

#[derive(Clone)]
struct HandoverTicket {
    user_id: String,
    session_id_hash: String,
    credential_epoch: Option<i64>,
    target_path: String,
    expires_at_ms: i64,
}

struct FrameSession {
    user_id: String,
    session_id_hash: String,
    credential_epoch: Option<i64>,
    expires_at_ms: i64,
}

struct WsRegistry {
    next_id: u64,
    by_session: HashMap<String, HashMap<u64, ActiveWsEntry>>,
    revoked_sessions: HashMap<String, i64>,
    handover_tickets: HashMap<[u8; 32], HandoverTicket>,
    frame_sessions: HashMap<[u8; 32], FrameSession>,
}

impl WsRegistry {
    fn new() -> Self {
        Self {
            next_id: 1,
            by_session: HashMap::new(),
            revoked_sessions: HashMap::new(),
            handover_tickets: HashMap::new(),
            frame_sessions: HashMap::new(),
        }
    }

    fn prune_revoked(&mut self, now_ms: i64) {
        self.revoked_sessions.retain(|_, exp| *exp > now_ms);
    }

    fn prune_handover_tickets(&mut self, now_ms: i64) {
        self.handover_tickets.retain(|_, t| t.expires_at_ms > now_ms);
    }

    fn prune_frame_sessions(&mut self, now_ms: i64) {
        self.frame_sessions.retain(|_, s| s.expires_at_ms > now_ms);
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
    pub fn register_ws(
        self: &Arc<Self>,
        session_id: &str,
        user_id: &str,
        credential_epoch: Option<i64>,
        handle: AbortHandle,
    ) -> Option<WsLiveGuard> {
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
            .insert(
                id,
                ActiveWsEntry {
                    user_id: user_id.to_owned(),
                    credential_epoch,
                    handle,
                },
            );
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
                reg.handover_tickets
                    .retain(|_, t| t.session_id_hash != session_id);
                reg.frame_sessions
                    .retain(|_, s| s.session_id_hash != session_id);
                reg.by_session
                    .remove(session_id)
                    .map(|m| m.into_values().map(|e| e.handle).collect())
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

    pub fn active_sessions(&self) -> Vec<ActiveWsSession> {
        let now_ms = identity::now_ms();
        self.ws_registry
            .lock()
            .map(|mut reg| {
                reg.prune_handover_tickets(now_ms);
                reg.prune_frame_sessions(now_ms);
                let mut seen: HashMap<String, ActiveWsSession> = HashMap::new();
                for (sid, entries) in &reg.by_session {
                    if let Some(first) = entries.values().next() {
                        seen.entry(sid.clone()).or_insert_with(|| ActiveWsSession {
                            session_id_hash: sid.clone(),
                            user_id: first.user_id.clone(),
                            credential_epoch: first.credential_epoch,
                        });
                    }
                }
                for fs in reg.frame_sessions.values() {
                    seen.entry(fs.session_id_hash.clone())
                        .or_insert_with(|| ActiveWsSession {
                            session_id_hash: fs.session_id_hash.clone(),
                            user_id: fs.user_id.clone(),
                            credential_epoch: fs.credential_epoch,
                        });
                }
                for ht in reg.handover_tickets.values() {
                    seen.entry(ht.session_id_hash.clone())
                        .or_insert_with(|| ActiveWsSession {
                            session_id_hash: ht.session_id_hash.clone(),
                            user_id: ht.user_id.clone(),
                            credential_epoch: ht.credential_epoch,
                        });
                }
                seen.into_values().collect()
            })
            .unwrap_or_default()
    }
}

pub fn owns_status(raw_path: &str, norm_path: Option<&str>) -> bool {
    raw_path == STATUS_PATH || norm_path == Some(STATUS_PATH)
}

pub fn owns_handover(raw_path: &str, norm_path: Option<&str>) -> bool {
    raw_path == HANDOVER_PATH || norm_path == Some(HANDOVER_PATH)
}

pub fn owns_bridge(raw_path: &str, norm_path: Option<&str>) -> bool {
    let matches_prefix = |p: &str| p == BASE_PATH || p.starts_with(PREFIX);
    matches_prefix(raw_path) || norm_path.is_some_and(matches_prefix)
}

fn single_cookie_value(headers: &HeaderMap, name: &str) -> Result<Option<String>, ()> {
    let mut found: Option<String> = None;
    for raw in headers.get_all(header::COOKIE) {
        let s = raw.to_str().map_err(|_| ())?;
        for part in s.split(';') {
            let Some((k, v)) = part.trim().split_once('=') else {
                continue;
            };
            if k.trim() == name {
                if found.is_some() {
                    return Err(());
                }
                found = Some(v.trim().to_owned());
            }
        }
    }
    Ok(found)
}

/// Host-scoped classifier for Option C (`NOEVIA_T3_FRAME_ORIGIN`).
/// Returns `None` when `frame_host` is unconfigured or the request targets another host.
/// Returns `Some(FrameHostRoute::NotFound)` fail-closed on conflicting/duplicate/malformed `Host`
/// headers or any non-`/t3/*` path on `frame_host`.
pub fn classify_frame_host(app: &App, req: &Request<Body>) -> Option<FrameHostRoute> {
    let settings = app.config.t3_bridge.as_ref()?;
    let frame_host = settings.frame_host.as_deref()?;
    let default_port = settings.frame_default_port;

    let mut hosts = req.headers().get_all(header::HOST).iter();
    let host_norm = match (hosts.next(), hosts.next()) {
        (Some(first), None) => {
            let Ok(raw) = first.to_str() else {
                return Some(FrameHostRoute::NotFound);
            };
            let Some(norm) = crate::fork_door::normalize_host(raw, default_port) else {
                return Some(FrameHostRoute::NotFound);
            };
            norm
        }
        (Some(_), Some(_)) => return Some(FrameHostRoute::NotFound),
        (None, _) => {
            let auth = req.uri().authority()?;
            let Some(norm) = crate::fork_door::normalize_host(auth.as_str(), default_port) else {
                return Some(FrameHostRoute::NotFound);
            };
            norm
        }
    };
    if let Some(auth) = req.uri().authority() {
        if crate::fork_door::normalize_host(auth.as_str(), default_port).as_deref()
            != Some(host_norm.as_str())
        {
            return Some(FrameHostRoute::NotFound);
        }
    }
    if host_norm != frame_host {
        for hdr in ["x-forwarded-host", "forwarded"] {
            for val in req.headers().get_all(hdr) {
                let Ok(s) = val.to_str() else {
                    return Some(FrameHostRoute::NotFound);
                };
                if hdr == "x-forwarded-host" {
                    for part in s.split(',') {
                        if crate::fork_door::normalize_host(part, default_port).as_deref()
                            == Some(frame_host)
                        {
                            return Some(FrameHostRoute::NotFound);
                        }
                    }
                } else if s.to_ascii_lowercase().contains(frame_host) {
                    return Some(FrameHostRoute::NotFound);
                }
            }
        }
        return None;
    }
    let raw = req.uri().path();
    let whatwg = identity::whatwg_pathname_of(req.uri());
    let path_ok = whatwg.as_deref() == Some(raw)
        && (raw == BASE_PATH || raw.starts_with(PREFIX))
        && !raw.contains("..")
        && !raw.contains("//")
        && !raw.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\\');
    if path_ok {
        Some(FrameHostRoute::Bridge)
    } else {
        Some(FrameHostRoute::NotFound)
    }
}

/// Appends `frame-src 'self' <frame_origin>` to the `/next` HTML CSP when Option C
/// (`NOEVIA_T3_FRAME_ORIGIN`) is configured so Chromium/WebKit allow embedding the dedicated
/// T3 origin inside `/next` without loosening `default-src 'self'`, `connect-src 'self'`,
/// or classic `/`.
pub fn allow_frame_src_on_html(app: &App, res: &mut Response<Body>) {
    let Some(frame_origin) = app
        .config
        .t3_bridge
        .as_ref()
        .and_then(|s| s.frame_origin.as_deref())
    else {
        return;
    };
    let is_html = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("text/html"));
    if !is_html {
        return;
    }
    let existing = res
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
        .unwrap_or(reply::CSP);
    if existing.contains("frame-src") {
        return;
    }
    let trimmed = existing.trim_end().trim_end_matches(';').trim_end();
    let updated = format!("{trimmed}; frame-src 'self' {frame_origin}");
    if let Ok(hv) = HeaderValue::from_str(&updated) {
        res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, hv);
    }
}

/// Resolves the active user id for a unique valid `__Host-noevia_t3_frame` cookie.
/// Returns `Err(())` if the registry lock is poisoned (callers must fail closed).
pub fn resolve_frame_cookie_user(app: &App, headers: &HeaderMap) -> Result<Option<String>, ()> {
    let Some(state) = app.t3_bridge.as_ref() else {
        return Ok(None);
    };
    let Ok(Some(token)) = single_cookie_value(headers, FRAME_COOKIE) else {
        return Ok(None);
    };
    if decode_canonical_b64url_32(&token).is_none() {
        return Ok(None);
    }
    let token_hash = sha256_bytes(&token);
    let now_ms = identity::now_ms();
    let mut reg = state.ws_registry.lock().map_err(|_| ())?;
    reg.prune_revoked(now_ms);
    let Some(session) = reg.frame_sessions.get(&token_hash) else {
        return Ok(None);
    };
    if session.expires_at_ms <= now_ms || reg.revoked_sessions.contains_key(&session.session_id_hash) {
        return Ok(None);
    }
    Ok(Some(session.user_id.clone()))
}

pub fn frame_not_found_response() -> Response<Body> {
    not_found_response()
}

/// Applies `PLAIN_CSP` as the single `Content-Security-Policy` header (replacing any prior value
/// inserted by `reply::json` so bridge responses never carry duplicate CSP headers).
fn apply_single_plain_security_headers(h: &mut HeaderMap) {
    h.remove(header::CONTENT_SECURITY_POLICY);
    apply_plain_security_headers(h);
}

fn error_json(status: StatusCode, error: &str, code: &str) -> Response<Body> {
    let mut res = reply::json(status, &json!({ "error": error, "code": code }), true);
    apply_single_plain_security_headers(res.headers_mut());
    res
}

fn unauthorized_response() -> Response<Body> {
    let mut res = reply::json(
        StatusCode::UNAUTHORIZED,
        &json!({ "error": "unauthorized" }),
        true,
    );
    apply_single_plain_security_headers(res.headers_mut());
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

/// Thin fail-closed intercept for `GET /t3/api/noevia/novie/status` (`H66` / `S7`).
///
/// Called from both `serve_bridge` (Option B) and `serve_frame_host` (Option C) after Diary path/
/// query/header walls, authentication, and account allowlist checks, and before static asset lookup
/// or upstream proxying. Never caches `Pass`, never widens `noevia_novie_pass`, and never emits
/// `Set-Cookie`.
async fn serve_novie_status(
    app: &Arc<App>,
    method: &Method,
    upstream_query: Option<&str>,
    user_id: &str,
) -> Response<Body> {
    let finalize = |mut res: Response<Body>| -> Response<Body> {
        apply_single_plain_security_headers(res.headers_mut());
        res.headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        res.headers_mut()
            .insert(header::VARY, HeaderValue::from_static("Cookie"));
        res.headers_mut().remove(header::SET_COOKIE);
        res
    };
    if crate::hermes_diary_bridge::diary_egress_tainted_for_ctx(app, user_id).await {
        if let Some(ctx) = egress::current_context() {
            ctx.mark_refused();
        }
        return finalize(crate::hermes_diary_bridge::diary_tainted_refused_response());
    }
    if *method != Method::GET {
        return finalize(error_json(
            StatusCode::METHOD_NOT_ALLOWED,
            "Method not allowed.",
            "method_not_allowed",
        ));
    }
    if upstream_query.is_some_and(|q| !q.is_empty()) {
        return finalize(error_json(
            StatusCode::BAD_REQUEST,
            "Query parameters are not allowed.",
            "bad_query",
        ));
    }
    let Some(tab) = app.config.novie_tab.as_ref().filter(|t| t.is_for(user_id)) else {
        return finalize(not_found_response());
    };
    match crate::novie_tab::room_status(app, tab, user_id, None).await {
        Ok(val) => finalize(reply::json(StatusCode::OK, &val, true)),
        Err(crate::novie_tab::RoomStatusError::NotForAccount) => finalize(not_found_response()),
        Err(crate::novie_tab::RoomStatusError::DoorUnavailable) => finalize(error_json(
            StatusCode::SERVICE_UNAVAILABLE,
            "Novie status is unavailable right now.",
            "novie_unavailable",
        )),
    }
}

fn account_allowed(id: &server_auth::Identity, allowed_accounts: &[String]) -> bool {
    !allowed_accounts.is_empty() && allowed_accounts.iter().any(|a| a == &id.user.id)
}

fn require_person_session(
    id: &server_auth::Identity,
    allowed_accounts: &[String],
) -> Result<(String, String, Option<i64>), Box<Response<Body>>> {
    if !code_routes::started_by_person(id) {
        return Err(Box::new(person_session_required_response()));
    }
    if !account_allowed(id, allowed_accounts) {
        return Err(Box::new(error_json(
            StatusCode::FORBIDDEN,
            "This requires an allowlisted account.",
            "forbidden",
        )));
    }
    let (sid, credential_epoch) = match &id.credential {
        Credential::Session {
            id_hash,
            credential_epoch,
            ..
        } => (id_hash.clone(), *credential_epoch),
        Credential::Device { grant_id, .. } => (grant_id.clone(), None),
        Credential::Legacy => ("legacy".to_owned(), None),
    };
    Ok((id.user.id.clone(), sid, credential_epoch))
}

fn query_session_liveness(
    app: &App,
    session_id_hash: &str,
    expected_user_id: &str,
    expected_epoch: Option<i64>,
    allowed_accounts: &[String],
) -> Result<Option<i64>, ()> {
    use server_auth::js;
    use server_store::rusqlite::types::Value as SqlValue;
    let store = app.identity.store_blocking().map_err(|_| ())?;
    let now = identity::now_ms() as f64;
    let found = store
        .read(|r| {
            r.row(
                "SELECT s.expires_at, s.last_seen_at, u.id, u.disabled_at, u.credential_epoch \
                 FROM sessions s JOIN users u ON u.id=s.user_id WHERE s.id_hash=?1",
                [session_id_hash],
                |row| {
                    Ok((
                        row.get::<_, SqlValue>(0)?,
                        row.get::<_, SqlValue>(1)?,
                        row.get::<_, SqlValue>(2)?,
                        row.get::<_, SqlValue>(3)?,
                        row.get::<_, SqlValue>(4)?,
                    ))
                },
            )
        })
        .map_err(|_| ())?;
    let Some((expires_at, last_seen_at, uid, disabled_at, epoch)) = found else {
        return Ok(None);
    };
    let epoch_val = match epoch {
        SqlValue::Integer(i) => Some(i),
        _ => None,
    };
    let exp_ms = match js::number(&expires_at) {
        Some(e) if e > now => e as i64,
        _ => return Ok(None),
    };
    let allow_ok =
        !allowed_accounts.is_empty() && allowed_accounts.iter().any(|a| a == expected_user_id);
    let live = js::text(&uid).is_some_and(|u| u == expected_user_id)
        && allow_ok
        && !js::truthy(&disabled_at)
        && js::number(&last_seen_at).is_some_and(|l| l + server_auth::identity::IDLE_MS > now)
        && epoch_val == expected_epoch;
    Ok(live.then_some(exp_ms))
}

/// Checks whether `session_id_hash` is still live, enabled, non-expired, non-idle,
/// matches `credential_epoch`, and satisfies strict allowlist scope.
pub fn session_still_live_sync(
    app: &App,
    session_id_hash: &str,
    expected_user_id: &str,
    expected_epoch: Option<i64>,
    allowed_accounts: &[String],
) -> Result<bool, ()> {
    query_session_liveness(
        app,
        session_id_hash,
        expected_user_id,
        expected_epoch,
        allowed_accounts,
    )
    .map(|opt| opt.is_some())
}

async fn run_ws_liveness_guard<F>(
    state: Arc<State>,
    session_id_hash: String,
    recheck: Duration,
    hard_cut: Duration,
    exp_ms: Option<i64>,
    check_fn: F,
) -> &'static str
where
    F: Fn() -> tokio::task::JoinHandle<bool> + Send + 'static,
{
    let ttl_deadline = exp_ms.map(|e| {
        let now_ms = identity::now_ms();
        let ttl = if e > now_ms {
            Duration::from_millis(u64::try_from(e - now_ms).unwrap_or(0))
        } else {
            Duration::ZERO
        };
        tokio::time::Instant::now() + ttl
    });
    let mut last_ok = tokio::time::Instant::now();
    let mut hard_deadline = last_ok + hard_cut;
    let mut next_recheck = last_ok + recheck;
    let mut pending: Option<tokio::task::JoinHandle<bool>> = None;
    let reason = loop {
        if state.is_session_revoked(&session_id_hash) {
            break "closed_revoked";
        }
        tokio::select! {
            () = async {
                match ttl_deadline {
                    Some(d) => tokio::time::sleep_until(d).await,
                    None => std::future::pending().await,
                }
            } => break "session_expired",
            () = tokio::time::sleep_until(hard_deadline) => break "closed_hard_cut",
            () = tokio::time::sleep_until(next_recheck), if pending.is_none() => {
                pending = Some(check_fn());
            }
            res = async {
                match pending.as_mut() {
                    Some(h) => h.await,
                    None => std::future::pending().await,
                }
            }, if pending.is_some() => {
                pending = None;
                match res {
                    Ok(true) => {
                        last_ok = tokio::time::Instant::now();
                        hard_deadline = last_ok + hard_cut;
                        next_recheck = last_ok + recheck;
                    }
                    _ => break "closed_recheck",
                }
            }
        }
    };
    if let Some(h) = pending.take() {
        h.abort();
    }
    reason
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

fn decode_hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Strict single-pass percent decoder: rejects truncated/malformed `%` escapes and invalid UTF-8.
fn decode_percent_once_strict(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let b = *bytes.get(i)?;
        if b == b'%' {
            let h1 = *bytes.get(i + 1)?;
            let h2 = *bytes.get(i + 2)?;
            let n1 = decode_hex_digit(h1)?;
            let n2 = decode_hex_digit(h2)?;
            out.push((n1 << 4) | n2);
            i += 3;
            continue;
        }
        out.push(b);
        i += 1;
    }
    String::from_utf8(out).ok()
}

fn resolve_dot_segments(path_like: &str) -> String {
    let leading_slash = path_like.starts_with('/');
    let mut stack: Vec<&str> = Vec::new();
    for segment in path_like.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            stack.pop();
            continue;
        }
        stack.push(segment);
    }
    if leading_slash {
        format!("/{}", stack.join("/"))
    } else {
        stack.join("/")
    }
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

fn matches_diary_forms(current: &str) -> bool {
    let folded = policy_leaves::diary_scope::normalise(current);
    let slashed = collapse_slashes(&folded);
    let resolved = resolve_dot_segments(&slashed);
    for form in [folded.as_str(), slashed.as_str(), resolved.as_str()] {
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
    false
}

fn text_targets_diary(raw: &str) -> bool {
    let mut current = raw.to_owned();
    for _ in 0..MAX_PERCENT_DECODE_PASSES {
        if matches_diary_forms(&current) {
            return true;
        }
        let Some(decoded) = decode_percent_once_strict(&current) else {
            // Malformed % escape or invalid UTF-8 fails closed.
            return true;
        };
        if decoded == current {
            return false;
        }
        current = decoded;
    }
    // Check the result of pass 8; if pass 9 would still change the string (or fail), fail closed.
    if matches_diary_forms(&current) {
        return true;
    }
    match decode_percent_once_strict(&current) {
        None => true,
        Some(pass_nine) => pass_nine != current,
    }
}

/// Hard Diary wall run on Diary-related request headers (matches `H41`'s `DIARY_HEADER_NAMES`).
pub fn headers_target_diary(headers: &HeaderMap) -> bool {
    for name in DIARY_HEADER_NAMES {
        for val in headers.get_all(*name) {
            match val.to_str() {
                Ok(s) => {
                    if text_targets_diary(s) {
                        return true;
                    }
                }
                // Non-UTF-8 value in a Diary-inspected header fails closed.
                Err(_) => return true,
            }
        }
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

/// Hard Diary wall run on a single target string (raw + up to 8-pass percent-decoded).
pub fn contains_diary_target(raw: &str) -> bool {
    text_targets_diary(raw)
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
    // Reject percent-encoded unreserved ASCII characters in paths (e.g. `/%61pi/...`, `/%77s`)
    // and any percent-encoding that decodes to control chars, slashes, backslashes, `%`, or dot segments.
    if raw_path.contains('%') {
        let Some(decoded_path) = decode_percent_once_strict(raw_path) else {
            return Err(Box::new(bad_path_response()));
        };
        if decoded_path
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || b == b'\\' || b == b'%')
            || decoded_path.contains("//")
            || decoded_path.split('/').any(|seg| seg == "." || seg == "..")
        {
            return Err(Box::new(bad_path_response()));
        }
        let pb = raw_path.as_bytes();
        let mut idx = 0usize;
        while idx < pb.len() {
            if pb.get(idx) == Some(&b'%') {
                let (Some(&h1), Some(&h2)) = (pb.get(idx + 1), pb.get(idx + 2)) else {
                    return Err(Box::new(bad_path_response()));
                };
                let (Some(n1), Some(n2)) = (decode_hex_digit(h1), decode_hex_digit(h2)) else {
                    return Err(Box::new(bad_path_response()));
                };
                let byte = (n1 << 4) | n2;
                if byte.is_ascii_alphanumeric()
                    || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/' | b'\\' | b'%')
                {
                    return Err(Box::new(bad_path_response()));
                }
                idx += 3;
                continue;
            }
            idx += 1;
        }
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

fn is_valid_sha256_csp_token(tok: &str) -> bool {
    let Some(inner) = tok.strip_prefix("'sha256-").and_then(|s| s.strip_suffix('\'')) else {
        return false;
    };
    if !(inner.len() == 43 || inner.len() == 44) {
        return false;
    }
    if !inner
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=')
    {
        return false;
    }
    if inner.len() == 44 {
        let Some(body) = inner.strip_suffix('=') else {
            return false;
        };
        if body.contains('=') {
            return false;
        }
        match B64_STANDARD.decode(inner) {
            Ok(bytes) => bytes.len() == 32 && B64_STANDARD.encode(&bytes) == inner,
            Err(_) => false,
        }
    } else {
        if inner.contains('=') {
            return false;
        }
        let padded = format!("{inner}=");
        match B64_STANDARD.decode(&padded) {
            Ok(bytes) => {
                bytes.len() == 32 && B64_STANDARD.encode(&bytes).trim_end_matches('=') == inner
            }
            Err(_) => false,
        }
    }
}

fn extract_validated_upstream_script_hashes(csp_header: Option<&str>) -> Vec<String> {
    let Some(raw) = csp_header else {
        return Vec::new();
    };
    if raw.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for directive in raw.split(';') {
        let mut parts = directive.split_ascii_whitespace();
        let Some(name) = parts.next() else {
            continue;
        };
        if !name.eq_ignore_ascii_case("script-src") {
            continue;
        }
        for tok in parts {
            if is_valid_sha256_csp_token(tok)
                && !out.iter().any(|existing: &String| existing == tok)
            {
                out.push(tok.to_owned());
                if out.len() >= MAX_SCRIPT_HASHES {
                    return out;
                }
            }
        }
        break;
    }
    out
}

fn build_csp_with_ancestors(ancestors: &str, script_hashes: &[String]) -> String {
    let safe_ancestors = if ancestors.is_empty() || ancestors == "*" {
        "'none'"
    } else {
        ancestors
    };
    let validated: Vec<String> = script_hashes
        .iter()
        .filter(|h| is_valid_sha256_csp_token(h))
        .take(MAX_SCRIPT_HASHES)
        .cloned()
        .collect();
    let hashes = if validated.is_empty() {
        DEFAULT_T3_SCRIPT_HASHES.join(" ")
    } else {
        validated.join(" ")
    };
    format!(
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval' {hashes}; \
style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; \
connect-src 'self' blob:; media-src 'self' data: blob:; worker-src 'self' blob:; \
frame-src 'self'; frame-ancestors {safe_ancestors}; \
object-src 'none'; base-uri 'self'; form-action 'self'"
    )
}

fn build_frame_csp(public_origin: &str, script_hashes: &[String]) -> String {
    let ancestors = if public_origin.is_empty() || public_origin == "*" {
        "'none'"
    } else {
        public_origin
    };
    build_csp_with_ancestors(ancestors, script_hashes)
}

fn sanitize_bridge_response_headers(
    h: &mut HeaderMap,
    status: StatusCode,
    upstream_path: &str,
    has_query: bool,
    csp_ancestors: &str,
    remove_xfo: bool,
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
    let upstream_hashes = h
        .get_all(header::CONTENT_SECURITY_POLICY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|s| {
            let hs = extract_validated_upstream_script_hashes(Some(s));
            (!hs.is_empty()).then_some(hs)
        })
        .unwrap_or_default();
    let effective_csp = build_csp_with_ancestors(csp_ancestors, &upstream_hashes);
    let mut filtered = HeaderMap::new();
    for (name, val) in h.iter() {
        let n = name.as_str();
        if !ALLOWED_RESPONSE_HEADERS.contains(&n) || n == "content-security-policy" {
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
    apply_response_security_headers(h, &effective_csp, true, cache_control);
    if remove_xfo {
        h.remove(header::X_FRAME_OPTIONS);
    }
    Ok(())
}

enum UpstreamStream {
    Tcp(tokio::net::TcpStream),
    #[cfg(unix)]
    Unix(tokio::net::UnixStream),
}

impl AsyncRead for UpstreamStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_read(cx, buf),
            #[cfg(unix)]
            Self::Unix(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for UpstreamStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_write(cx, buf),
            #[cfg(unix)]
            Self::Unix(s) => Pin::new(s).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_flush(cx),
            #[cfg(unix)]
            Self::Unix(s) => Pin::new(s).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_shutdown(cx),
            #[cfg(unix)]
            Self::Unix(s) => Pin::new(s).poll_shutdown(cx),
        }
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Self::Tcp(s) => Pin::new(s).poll_write_vectored(cx, bufs),
            #[cfg(unix)]
            Self::Unix(s) => Pin::new(s).poll_write_vectored(cx, bufs),
        }
    }

    fn is_write_vectored(&self) -> bool {
        match self {
            Self::Tcp(s) => s.is_write_vectored(),
            #[cfg(unix)]
            Self::Unix(s) => s.is_write_vectored(),
        }
    }
}

#[cfg(unix)]
async fn verify_unix_socket_nofollow(path: &Path) -> std::io::Result<()> {
    let p = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        use std::os::unix::fs::FileTypeExt;
        let meta = std::fs::symlink_metadata(&p).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "unix upstream unavailable")
        })?;
        if meta.file_type().is_symlink() || !meta.file_type().is_socket() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "unix upstream must be a non-symlink socket",
            ));
        }
        if let Some(parent) = p.parent() {
            let canon_parent = std::fs::canonicalize(parent).map_err(|_| {
                std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "unix upstream parent invalid",
                )
            })?;
            if path_targets_forbidden_area(&canon_parent.to_string_lossy()) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "unix upstream resolves into forbidden area",
                ));
            }
        }
        Ok(())
    })
    .await
    .map_err(|_| std::io::Error::other("unix upstream check failed"))?
}

#[cfg(unix)]
async fn unix_connect_checked(path: &Path) -> std::io::Result<tokio::net::UnixStream> {
    verify_unix_socket_nofollow(path).await?;
    tokio::net::UnixStream::connect(path).await
}

async fn connect_upstream(target: &UpstreamTarget) -> std::io::Result<UpstreamStream> {
    match target {
        UpstreamTarget::Tcp(addr) => egress::tcp_connect_checked(*addr)
            .await
            .map(UpstreamStream::Tcp),
        #[cfg(unix)]
        UpstreamTarget::Unix(path) => unix_connect_checked(path)
            .await
            .map(UpstreamStream::Unix),
    }
}

async fn probe_upstream_ready(target: &UpstreamTarget, host: &str) -> bool {
    let run = async {
        let stream = connect_upstream(target).await.ok()?;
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
    let Some(settings) = app.config.t3_bridge.as_ref() else {
        if !code_routes::started_by_person(&id) {
            return person_session_required_response();
        }
        if id.user.role != server_auth::Role::Admin {
            return error_json(
                StatusCode::FORBIDDEN,
                "This requires an administrator account.",
                "forbidden",
            );
        }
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
        apply_single_plain_security_headers(res.headers_mut());
        return res;
    };
    if let Err(res) = require_person_session(&id, &settings.allowed_accounts) {
        return *res;
    }
    if crate::hermes_diary_bridge::diary_egress_tainted_for_ctx(app, &id.user.id).await {
        if let Some(ctx) = egress::current_context() {
            ctx.mark_refused();
        }
        return crate::hermes_diary_bridge::diary_tainted_refused_response();
    }
    let ready = probe_upstream_ready(&settings.upstream_target, &settings.upstream_host).await;
    let payload = if let Some(origin) = settings.frame_origin.as_deref() {
        if settings.top_level {
            json!({
                "enabled": true,
                "ready": ready,
                "basePath": BASE_PATH,
                "origin": origin,
                "handoverPath": HANDOVER_PATH,
                "authMode": "noevia-handover",
                "modes": settings.modes,
                "topLevel": true
            })
        } else {
            json!({
                "enabled": true,
                "ready": ready,
                "basePath": BASE_PATH,
                "origin": origin,
                "handoverPath": HANDOVER_PATH,
                "authMode": "noevia-handover",
                "modes": settings.modes
            })
        }
    } else {
        json!({
            "enabled": true,
            "ready": ready,
            "basePath": BASE_PATH,
            "authMode": "noevia-session",
            "modes": settings.modes
        })
    };
    let mut res = reply::json(StatusCode::OK, &payload, true);
    apply_single_plain_security_headers(res.headers_mut());
    res
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HandoverMintRequest {
    target_path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HandoverExchangeRequest {
    ticket: String,
}

fn app_public_origin(app: &App) -> Option<&str> {
    app.config
        .auth
        .as_ref()
        .ok()
        .map(|a| a.public_origin.as_str())
        .filter(|s| !s.is_empty())
}

fn validate_handover_target_path(raw: &str) -> Result<String, Box<Response<Body>>> {
    if contains_diary_target(raw) {
        return Err(Box::new(diary_forbidden_response()));
    }
    if raw.is_empty() || raw.len() > MAX_TARGET_PATH_LEN {
        return Err(Box::new(bad_path_response()));
    }
    let normalized = if raw == BASE_PATH {
        PREFIX.to_owned()
    } else {
        raw.to_owned()
    };
    if !normalized.starts_with(PREFIX)
        || normalized.contains('#')
        || normalized.contains("..")
        || normalized.contains('\\')
        || normalized.contains("//")
        || normalized.contains("://")
        || normalized.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err(Box::new(bad_path_response()));
    }
    let path_part = normalized.split('?').next().unwrap_or(normalized.as_str());
    if path_part == FRAME_HANDOVER_PATH
        || path_part
            .strip_prefix(FRAME_HANDOVER_PATH)
            .is_some_and(|rest| rest.starts_with('/'))
    {
        return Err(Box::new(bad_path_response()));
    }
    if path_part.split('/').any(|seg| seg == "." || seg == "..") {
        return Err(Box::new(bad_path_response()));
    }
    let uri: Uri = normalized
        .parse()
        .map_err(|_| Box::new(bad_path_response()))?;
    let (_, _) = strip_and_validate_t3_path(&uri)?;
    Ok(normalized)
}

fn is_json_content_type(headers: &HeaderMap) -> bool {
    single_header(headers, "content-type")
        .ok()
        .flatten()
        .and_then(|ct| ct.split(';').next())
        .is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json"))
}

fn header_origin_equals(headers: &HeaderMap, expected: &str, required: bool) -> bool {
    match single_header(headers, "origin") {
        Ok(Some(v)) => !v.eq_ignore_ascii_case("null") && v.eq_ignore_ascii_case(expected),
        Ok(None) => !required,
        Err(()) => false,
    }
}

fn sec_fetch_site_same_origin_or_absent(headers: &HeaderMap) -> bool {
    matches!(
        single_header(headers, "sec-fetch-site"),
        Ok(None) | Ok(Some("same-origin"))
    )
}

fn set_frame_cookie_header(res: &mut Response<Body>, value: &str, clear: bool) {
    let raw = if clear {
        format!("{FRAME_COOKIE}=; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=0")
    } else {
        format!("{FRAME_COOKIE}={value}; HttpOnly; Secure; SameSite=Lax; Path=/")
    };
    if let Ok(mut hv) = HeaderValue::from_str(&raw) {
        hv.set_sensitive(true);
        res.headers_mut().append(header::SET_COOKIE, hv);
    }
}

fn unauthorized_clear_frame_cookie() -> Response<Body> {
    let mut res = unauthorized_response();
    set_frame_cookie_header(&mut res, "", true);
    res
}

fn accept_wants_html(headers: &HeaderMap) -> bool {
    headers.get_all(header::ACCEPT).iter().any(|hv| {
        hv.to_str().ok().is_some_and(|raw| {
            raw.split(',').any(|item| {
                let mut parts = item.split(';');
                let Some(media) = parts.next().map(str::trim) else {
                    return false;
                };
                if !media.eq_ignore_ascii_case("text/html") {
                    return false;
                }
                !parts.any(|param| {
                    param.split_once('=').is_some_and(|(k, v)| {
                        k.trim().eq_ignore_ascii_case("q")
                            && v.trim().parse::<f32>().is_ok_and(|q| q <= 0.0)
                    })
                })
            })
        })
    })
}

fn redirect_to_next_clear_frame_cookie(public_origin: &str) -> Response<Body> {
    let location = format!("{public_origin}/next");
    let Ok(location_hv) = HeaderValue::from_str(&location) else {
        return unauthorized_clear_frame_cookie();
    };
    let mut res = Response::new(Body::empty());
    *res.status_mut() = StatusCode::FOUND;
    let headers = res.headers_mut();
    headers.insert(header::LOCATION, location_hv);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    apply_single_plain_security_headers(headers);
    headers.insert(header::VARY, HeaderValue::from_static("Accept, Cookie"));
    set_frame_cookie_header(&mut res, "", true);
    res
}

fn build_frame_handover_html_response(public_origin: &str) -> Response<Body> {
    let hash_b64 = B64_STANDARD.encode(Sha256::digest(FRAME_HANDOVER_SCRIPT.as_bytes()));
    let ancestors = if public_origin.is_empty() {
        "'none'"
    } else {
        public_origin
    };
    let csp = format!(
        "default-src 'none'; script-src 'sha256-{hash_b64}'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors {ancestors}"
    );
    let html = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Loading</title><body><script>{FRAME_HANDOVER_SCRIPT}</script></body>"
    );
    let mut res = Response::new(Body::from(html));
    *res.status_mut() = StatusCode::OK;
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    res.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    res.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    res.headers_mut().insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    res.headers_mut().insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    res.headers_mut().insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static(reply::PERMISSIONS_POLICY),
    );
    res.headers_mut().insert(
        header::STRICT_TRANSPORT_SECURITY,
        HeaderValue::from_static(reply::HSTS),
    );
    if let Ok(hv) = HeaderValue::from_str(&csp) {
        res.headers_mut()
            .insert(header::CONTENT_SECURITY_POLICY, hv);
    }
    res
}

/// `POST /api/t3/handover` on `PUBLIC_ORIGIN` (Option C).
/// Mints a single-use 20s ticket for the dedicated `NOEVIA_T3_FRAME_ORIGIN`.
pub async fn serve_handover(app: &Arc<App>, req: Request<Body>) -> Response<Body> {
    let (Some(settings), Some(state)) = (app.config.t3_bridge.as_ref(), app.t3_bridge.as_ref()) else {
        return not_found_response();
    };
    let Some(frame_origin) = settings.frame_origin.as_deref() else {
        return not_found_response();
    };
    if req.method() != Method::POST {
        return error_json(
            StatusCode::METHOD_NOT_ALLOWED,
            "Method not allowed.",
            "method_not_allowed",
        );
    }
    if has_duplicate_noevia_auth_cookie(req.headers()) {
        return unauthorized_response();
    }
    if !sec_fetch_site_same_origin_or_absent(req.headers()) {
        return error_json(StatusCode::FORBIDDEN, "Origin or fetch metadata check failed.", "forbidden");
    }
    if let Some(pub_origin) = app_public_origin(app) {
        if !header_origin_equals(req.headers(), pub_origin, false) {
            return error_json(StatusCode::FORBIDDEN, "Origin or fetch metadata check failed.", "forbidden");
        }
    }
    let creds = Creds::from_headers(
        req.method().as_str(),
        req.headers().iter().map(|(k, v)| (k.as_str(), v.as_bytes())),
    );
    let layer = Arc::clone(&app.identity);
    let now_ms = identity::now_ms();
    let auth_result = tokio::task::spawn_blocking(move || {
        let Some(auth) = layer.authenticator() else {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        };
        let Ok(store) = layer.store_blocking() else {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        };
        let Ok(Some(id)) = auth.authenticate(&store, &creds, now_ms) else {
            return Err(StatusCode::UNAUTHORIZED);
        };
        let csrf_ok = auth.csrf_valid(&creds, &id);
        Ok((id, csrf_ok))
    })
    .await;
    let (id, csrf_ok) = match auth_result {
        Ok(Ok(pair)) => pair,
        Ok(Err(StatusCode::UNAUTHORIZED)) => return unauthorized_response(),
        _ => {
            return error_json(
                StatusCode::SERVICE_UNAVAILABLE,
                "Sign-in is unavailable right now.",
                "auth_unavailable",
            );
        }
    };
    if !csrf_ok {
        return error_json(
            StatusCode::FORBIDDEN,
            "Origin or CSRF check failed.",
            "forbidden",
        );
    }
    let (user_id, session_id_hash, credential_epoch) =
        match require_person_session(&id, &settings.allowed_accounts) {
            Ok(triple) => triple,
            Err(res) => return *res,
        };
    if state.is_session_revoked(&session_id_hash) {
        return unauthorized_response();
    }
    if crate::hermes_diary_bridge::diary_egress_tainted_for_ctx(app, &user_id).await {
        if let Some(ctx) = egress::current_context() {
            ctx.mark_refused();
        }
        return crate::hermes_diary_bridge::diary_tainted_refused_response();
    }
    if !is_json_content_type(req.headers()) {
        return error_json(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "JSON body required.",
            "unsupported_media_type",
        );
    }
    let collected = match Limited::new(req.into_body(), MAX_HANDOVER_MINT_BODY).collect().await {
        Ok(c) => c.to_bytes(),
        Err(_) => {
            return error_json(StatusCode::BAD_REQUEST, "Invalid handover request.", "bad_request");
        }
    };
    let parsed: HandoverMintRequest = match serde_json::from_slice(&collected) {
        Ok(p) => p,
        Err(_) => {
            return error_json(StatusCode::BAD_REQUEST, "Invalid handover request.", "bad_request");
        }
    };
    let target_path = match validate_handover_target_path(&parsed.target_path) {
        Ok(p) => p,
        Err(res) => return *res,
    };
    if !probe_upstream_ready(&settings.upstream_target, &settings.upstream_host).await {
        return error_json(
            StatusCode::SERVICE_UNAVAILABLE,
            "T3 upstream unavailable.",
            "upstream_unavailable",
        );
    }
    let ticket = random_token();
    let ticket_hash = sha256_bytes(ticket.as_str());
    let mint_now = identity::now_ms();
    let expires_at_ms = mint_now.saturating_add(HANDOVER_TICKET_TTL_MS);
    {
        let Ok(mut reg) = state.ws_registry.lock() else {
            return error_json(
                StatusCode::SERVICE_UNAVAILABLE,
                "Handover unavailable.",
                "unavailable",
            );
        };
        if reg.is_revoked(&session_id_hash, mint_now) {
            return unauthorized_response();
        }
        reg.prune_handover_tickets(mint_now);
        if reg.handover_tickets.len() >= MAX_PENDING_HANDOVER_TICKETS {
            return error_json(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many pending handover requests.",
                "rate_limited",
            );
        }
        reg.handover_tickets.insert(
            ticket_hash,
            HandoverTicket {
                user_id,
                session_id_hash,
                credential_epoch,
                target_path,
                expires_at_ms,
            },
        );
    }
    let handover_url = format!("{frame_origin}{FRAME_HANDOVER_PATH}#{}", ticket.as_str());
    let mut res = reply::json(
        StatusCode::OK,
        &json!({
            "handoverUrl": handover_url,
            "frameOrigin": frame_origin,
            "expiresInSec": HANDOVER_TICKET_TTL_S,
            "expiresAtMs": expires_at_ms
        }),
        true,
    );
    apply_single_plain_security_headers(res.headers_mut());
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

fn try_serve_local_asset(
    root: &Path,
    upstream_path: &str,
    head_only: bool,
    csp: &str,
    remove_xfo: bool,
) -> AssetLookup {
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
    let Ok(rel_resolved) = resolved.strip_prefix(&canon_root) else {
        return AssetLookup::Refused(not_found_response());
    };
    let Some(rel_str) = rel_resolved.to_str() else {
        return AssetLookup::Refused(diary_forbidden_response());
    };
    if text_targets_diary(rel_str) {
        return AssetLookup::Refused(diary_forbidden_response());
    }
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
    apply_response_security_headers(res.headers_mut(), csp, true, cache);
    if remove_xfo {
        res.headers_mut().remove(header::X_FRAME_OPTIONS);
    }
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
    if settings.frame_origin.is_some() {
        return not_found_response();
    }
    if !method_allowed(req.method()) {
        return error_json(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed.", "method_not_allowed");
    }
    let raw_path = req.uri().path();
    let raw_query = req.uri().query();
    // 1. Hard Diary wall BEFORE touching upstream or filesystem.
    if is_diary_target(raw_path, raw_query) {
        return diary_forbidden_response();
    }
    if headers_target_diary(req.headers()) {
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
    let (user_id, session_id_hash, credential_epoch) =
        match require_person_session(&id, &settings.allowed_accounts) {
            Ok(triple) => triple,
            Err(res) => return *res,
        };
    if state.is_session_revoked(&session_id_hash) {
        return unauthorized_response();
    }
    if upstream_path == NOVIE_STATUS_UPSTREAM_PATH {
        return serve_novie_status(app, req.method(), upstream_query.as_deref(), &user_id).await;
    }
    if is_ws {
        return serve_ws(
            app,
            settings,
            state,
            req,
            &upstream_path,
            upstream_query.as_deref(),
            &user_id,
            &session_id_hash,
            credential_epoch,
        )
        .await;
    }
    // Optional local static asset serving (non-API, GET/HEAD only).
    if let Some(assets_dir) = settings.assets_dir.as_ref() {
        if matches!(*req.method(), Method::GET | Method::HEAD)
            && !upstream_path.starts_with("/api/")
            && upstream_path != "/ws"
            && !upstream_path.starts_with("/ws/")
            && upstream_path != "/.well-known/t3/environment"
        {
            let head_only = *req.method() == Method::HEAD;
            match try_serve_local_asset(assets_dir, &upstream_path, head_only, BRIDGE_CSP, false) {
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
        "'self'",
        false,
    )
    .await
}

/// Host-scoped entry point for Option C (`Host == frame_host`).
pub async fn serve_frame_host(app: &Arc<App>, req: Request<Body>) -> Response<Body> {
    let (Some(settings), Some(state)) = (app.config.t3_bridge.as_ref(), app.t3_bridge.as_ref()) else {
        return not_found_response();
    };
    let Some(frame_origin) = settings.frame_origin.as_deref() else {
        return not_found_response();
    };
    let public_origin = app_public_origin(app).unwrap_or("");
    let raw_path = req.uri().path();
    let raw_query = req.uri().query();
    if is_diary_target(raw_path, raw_query) || headers_target_diary(req.headers()) {
        return diary_forbidden_response();
    }
    if raw_path == FRAME_HANDOVER_PATH {
        return match *req.method() {
            Method::GET => build_frame_handover_html_response(public_origin),
            Method::POST => serve_frame_handover_exchange(app, settings, state, frame_origin, req).await,
            _ => error_json(
                StatusCode::METHOD_NOT_ALLOWED,
                "Method not allowed.",
                "method_not_allowed",
            ),
        };
    }
    if raw_path
        .strip_prefix(FRAME_HANDOVER_PATH)
        .is_some_and(|rest| rest.starts_with('/'))
    {
        return not_found_response();
    }
    if !method_allowed(req.method()) {
        return error_json(
            StatusCode::METHOD_NOT_ALLOWED,
            "Method not allowed.",
            "method_not_allowed",
        );
    }
    let (upstream_path, upstream_query) = match strip_and_validate_t3_path(req.uri()) {
        Ok(pair) => pair,
        Err(res) => return *res,
    };
    let is_ws = raw_path == WS_PATH || wants_upgrade(req.headers());
    if is_ws && raw_path != WS_PATH {
        return not_found_response();
    }
    if is_ws && !header_origin_equals(req.headers(), frame_origin, true) {
        return error_json(
            StatusCode::FORBIDDEN,
            "Cross-origin WebSocket refused.",
            "bad_origin",
        );
    }
    if !is_ws
        && !matches!(*req.method(), Method::GET | Method::HEAD)
        && (!header_origin_equals(req.headers(), frame_origin, true)
            || !sec_fetch_site_same_origin_or_absent(req.headers()))
    {
        return error_json(
            StatusCode::FORBIDDEN,
            "Cross-origin state-changing request refused.",
            "bad_origin",
        );
    }
    let unauth_redirect = settings.top_level
        && !is_ws
        && *req.method() == Method::GET
        && !upstream_path.starts_with("/api/")
        && upstream_path != "/api"
        && !public_origin.is_empty()
        && accept_wants_html(req.headers());
    let unauth_resp = || {
        if unauth_redirect {
            redirect_to_next_clear_frame_cookie(public_origin)
        } else {
            unauthorized_clear_frame_cookie()
        }
    };
    let token = match single_cookie_value(req.headers(), FRAME_COOKIE) {
        Ok(Some(t)) if decode_canonical_b64url_32(&t).is_some() => t,
        _ => return unauth_resp(),
    };
    let token_hash = sha256_bytes(&token);
    let now_ms = identity::now_ms();
    let (user_id, session_id_hash, credential_epoch) = {
        let Ok(mut reg) = state.ws_registry.lock() else {
            return unauthorized_clear_frame_cookie();
        };
        reg.prune_revoked(now_ms);
        let Some(fs) = reg.frame_sessions.get(&token_hash) else {
            return unauth_resp();
        };
        if fs.expires_at_ms <= now_ms || reg.revoked_sessions.contains_key(&fs.session_id_hash) {
            reg.frame_sessions.remove(&token_hash);
            return unauth_resp();
        }
        (
            fs.user_id.clone(),
            fs.session_id_hash.clone(),
            fs.credential_epoch,
        )
    };
    let liveness = {
        let (a, s, u, aa) = (
            Arc::clone(app),
            session_id_hash.clone(),
            user_id.clone(),
            settings.allowed_accounts.clone(),
        );
        tokio::task::spawn_blocking(move || {
            query_session_liveness(&a, &s, &u, credential_epoch, &aa)
        })
        .await
    };
    if !matches!(liveness, Ok(Ok(Some(_)))) {
        if let Ok(mut reg) = state.ws_registry.lock() {
            reg.frame_sessions.remove(&token_hash);
        }
        return unauth_resp();
    }
    if crate::hermes_diary_bridge::diary_egress_tainted_for_ctx(app, &user_id).await {
        if let Some(ctx) = egress::current_context() {
            ctx.mark_refused();
        }
        return crate::hermes_diary_bridge::diary_tainted_refused_response();
    }
    if upstream_path == NOVIE_STATUS_UPSTREAM_PATH {
        return serve_novie_status(app, req.method(), upstream_query.as_deref(), &user_id).await;
    }
    if is_ws {
        return serve_ws(
            app,
            settings,
            state,
            req,
            &upstream_path,
            upstream_query.as_deref(),
            &user_id,
            &session_id_hash,
            credential_epoch,
        )
        .await;
    }
    let csp_ancestors = if public_origin.is_empty() || public_origin == "*" {
        "'none'"
    } else {
        public_origin
    };
    let csp = build_frame_csp(public_origin, &[]);
    if let Some(assets_dir) = settings.assets_dir.as_ref() {
        if matches!(*req.method(), Method::GET | Method::HEAD)
            && !upstream_path.starts_with("/api/")
            && upstream_path != "/ws"
            && !upstream_path.starts_with("/ws/")
            && upstream_path != "/.well-known/t3/environment"
        {
            let head_only = *req.method() == Method::HEAD;
            match try_serve_local_asset(assets_dir, &upstream_path, head_only, &csp, true) {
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
        csp_ancestors,
        true,
    )
    .await
}

async fn serve_frame_handover_exchange(
    app: &Arc<App>,
    settings: &Settings,
    state: &Arc<State>,
    frame_origin: &str,
    req: Request<Body>,
) -> Response<Body> {
    if !header_origin_equals(req.headers(), frame_origin, true)
        || !sec_fetch_site_same_origin_or_absent(req.headers())
        || !matches!(single_header(req.headers(), FRAME_HANDOVER_HEADER), Ok(Some("1")))
    {
        return error_json(
            StatusCode::FORBIDDEN,
            "Origin or handover header check failed.",
            "forbidden",
        );
    }
    if !is_json_content_type(req.headers()) {
        return error_json(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "JSON body required.",
            "unsupported_media_type",
        );
    }
    let collected = match Limited::new(req.into_body(), MAX_HANDOVER_EXCHANGE_BODY)
        .collect()
        .await
    {
        Ok(c) => c.to_bytes(),
        Err(_) => {
            return error_json(StatusCode::BAD_REQUEST, "Invalid handover request.", "bad_request");
        }
    };
    let parsed: HandoverExchangeRequest = match serde_json::from_slice(&collected) {
        Ok(p) => p,
        Err(_) => {
            return error_json(StatusCode::BAD_REQUEST, "Invalid handover request.", "bad_request");
        }
    };
    if decode_canonical_b64url_32(&parsed.ticket).is_none() {
        return unauthorized_response();
    }
    let ticket_hash = sha256_bytes(&parsed.ticket);
    let now_ms = identity::now_ms();
    let ticket = {
        let Ok(mut reg) = state.ws_registry.lock() else {
            return unauthorized_response();
        };
        reg.prune_revoked(now_ms);
        let Some(t) = reg.handover_tickets.remove(&ticket_hash) else {
            return unauthorized_response();
        };
        if now_ms > t.expires_at_ms || reg.revoked_sessions.contains_key(&t.session_id_hash) {
            return unauthorized_response();
        }
        t
    };
    let liveness = {
        let (a, s, u, aa) = (
            Arc::clone(app),
            ticket.session_id_hash.clone(),
            ticket.user_id.clone(),
            settings.allowed_accounts.clone(),
        );
        tokio::task::spawn_blocking(move || {
            query_session_liveness(&a, &s, &u, ticket.credential_epoch, &aa)
        })
        .await
    };
    let parent_exp_ms = match liveness {
        Ok(Ok(Some(exp))) if exp > now_ms => exp,
        _ => return unauthorized_response(),
    };
    if let Some(ctx) = egress::current_context() {
        ctx.set_tenant(&ticket.user_id);
        ctx.set_credential_scope(egress::CredentialScope::BrowserSession);
    }
    if crate::hermes_diary_bridge::diary_egress_tainted_for_ctx(app, &ticket.user_id).await {
        if let Some(ctx) = egress::current_context() {
            ctx.mark_refused();
        }
        return crate::hermes_diary_bridge::diary_tainted_refused_response();
    }
    let frame_token = random_token();
    let frame_hash = sha256_bytes(frame_token.as_str());
    let insert_now = identity::now_ms();
    let inserted = {
        let Ok(mut reg) = state.ws_registry.lock() else {
            return unauthorized_response();
        };
        if reg.is_revoked(&ticket.session_id_hash, insert_now) || parent_exp_ms <= insert_now {
            false
        } else {
            reg.prune_frame_sessions(insert_now);
            if reg.frame_sessions.len() >= MAX_FRAME_SESSIONS {
                if let Some(old_k) = reg
                    .frame_sessions
                    .iter()
                    .min_by_key(|(_, s)| s.expires_at_ms)
                    .map(|(k, _)| *k)
                {
                    reg.frame_sessions.remove(&old_k);
                }
            }
            reg.frame_sessions.insert(
                frame_hash,
                FrameSession {
                    user_id: ticket.user_id,
                    session_id_hash: ticket.session_id_hash,
                    credential_epoch: ticket.credential_epoch,
                    expires_at_ms: parent_exp_ms,
                },
            );
            true
        }
    };
    if !inserted {
        return unauthorized_response();
    }
    let mut res = reply::json(
        StatusCode::OK,
        &json!({ "ok": true, "redirectTo": ticket.target_path }),
        true,
    );
    apply_single_plain_security_headers(res.headers_mut());
    set_frame_cookie_header(&mut res, frame_token.as_str(), false);
    res
}

fn origin_form_uri(path: &str, query: Option<&str>) -> Option<Uri> {
    let combined = match query {
        Some(q) if !q.is_empty() => format!("{path}?{q}"),
        _ => path.to_owned(),
    };
    combined.parse::<Uri>().ok()
}

#[allow(clippy::too_many_arguments)]
async fn serve_http_proxy(
    settings: &Settings,
    state: &Arc<State>,
    req: Request<Body>,
    upstream_path: &str,
    upstream_query: Option<&str>,
    user_id: &str,
    session_id_hash: &str,
    csp_ancestors: &str,
    remove_xfo: bool,
) -> Response<Body> {
    let Ok(Ok(slot)) = timeout(HTTP_ACQUIRE_TIMEOUT, Arc::clone(&state.http_slots).acquire_owned()).await else {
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
    let stream = match timeout(CONNECT_TIMEOUT, connect_upstream(&settings.upstream_target)).await {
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
    if sanitize_bridge_response_headers(&mut rparts.headers, rparts.status, upstream_path, has_query, csp_ancestors, remove_xfo).is_err() {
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
    app: &Arc<App>,
    settings: &Settings,
    state: &Arc<State>,
    mut req: Request<Body>,
    upstream_path: &str,
    upstream_query: Option<&str>,
    user_id: &str,
    session_id_hash: &str,
    credential_epoch: Option<i64>,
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
    let stream = match timeout(CONNECT_TIMEOUT, connect_upstream(&settings.upstream_target)).await {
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
    let app_c = Arc::clone(app);
    let state_c = Arc::clone(state);
    let sid_c = session_id_hash.to_owned();
    let uid_c = user_id.to_owned();
    let allowed_c = settings.allowed_accounts.clone();
    let relay = egress::spawn_in_context(async move {
        let _permit = permit;
        let _driver = driver_guard;
        let Ok(_live_guard) = guard_rx.await else {
            return;
        };
        let initial_exp = {
            let (a, s, u, aa) = (
                Arc::clone(&app_c),
                sid_c.clone(),
                uid_c.clone(),
                allowed_c.clone(),
            );
            match tokio::task::spawn_blocking(move || {
                query_session_liveness(&a, &s, &u, credential_epoch, &aa)
            })
            .await
            {
                Ok(Ok(Some(exp))) => exp,
                _ => return,
            }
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
        let liveness_guard = run_ws_liveness_guard(
            state_c,
            sid_c.clone(),
            WS_RECHECK_INTERVAL,
            WS_HARD_CUT,
            Some(initial_exp),
            move || {
                let (a, s, u, aa) = (
                    Arc::clone(&app_c),
                    sid_c.clone(),
                    uid_c.clone(),
                    allowed_c.clone(),
                );
                tokio::task::spawn_blocking(move || {
                    session_still_live_sync(&a, &s, &u, credential_epoch, &aa).unwrap_or(false)
                })
            },
        );
        tokio::select! {
            () = c2u => {}
            () = u2c => {}
            _ = liveness_guard => {}
        }
    });
    let Some(live_guard) = state.register_ws(session_id_hash, user_id, credential_epoch, relay.abort_handle()) else {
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

/// Captures currently active `/t3/ws` sessions before `DELETE /api/auth/sessions/*`,
/// `PUT /api/admin/users/*/disabled`, or `POST /api/auth/recovery/complete`.
pub fn before_sessions_ended(app: &Arc<App>) -> Option<Vec<ActiveWsSession>> {
    let state = app.t3_bridge.as_ref()?;
    let sessions = state.active_sessions();
    (!sessions.is_empty()).then_some(sessions)
}

/// Cuts any `/t3/ws` stream whose Noevia session is no longer live (deleted, disabled,
/// expired, idle, credential_epoch changed, or role/allowlist revoked).
pub async fn after_sessions_ended(app: &Arc<App>, before: Vec<ActiveWsSession>) {
    let Some(state) = app.t3_bridge.as_ref() else {
        return;
    };
    let allowed = app
        .config
        .t3_bridge
        .as_ref()
        .map(|s| s.allowed_accounts.clone())
        .unwrap_or_default();
    let app_c = Arc::clone(app);
    let before_c = before.clone();
    let alive: HashSet<String> = tokio::task::spawn_blocking(move || {
        let mut kept = HashSet::new();
        for entry in &before_c {
            if matches!(
                session_still_live_sync(
                    &app_c,
                    &entry.session_id_hash,
                    &entry.user_id,
                    entry.credential_epoch,
                    &allowed,
                ),
                Ok(true)
            ) {
                kept.insert(entry.session_id_hash.clone());
            }
        }
        kept
    })
    .await
    .unwrap_or_default();
    for entry in before {
        if !alive.contains(&entry.session_id_hash) {
            state.cut_session_streams(&entry.session_id_hash);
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
        build_fixture_with_extra(enabled, upstream_origin, assets_dir, &[])
    }

    fn build_fixture_with_extra(
        enabled: bool,
        upstream_origin: Option<&str>,
        assets_dir: Option<&Path>,
        extra_env: &[(&str, &str)],
    ) -> Fixture {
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
            if !extra_env.iter().any(|(k, _)| *k == UPSTREAM_UNIX_ENV) {
                env.insert(
                    UPSTREAM_ORIGIN_ENV.into(),
                    upstream_origin.unwrap_or("http://127.0.0.1:3773").to_owned(),
                );
            }
            env.insert(SIGNING_KEY_FILE_ENV.into(), key_file);
            if let Some(ad) = assets_dir {
                env.insert(ASSETS_DIR_ENV.into(), ad.display().to_string());
            }
        }
        for (k, v) in extra_env {
            env.insert((*k).to_owned(), (*v).to_owned());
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
        let on = build_fixture_with_extra(
            true,
            Some(&format!("http://{addr}")),
            None,
            &[(ALLOWED_ACCOUNTS_ENV, OWNER_ID)],
        );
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
        let fx = build_fixture_with_extra(
            true,
            Some(&format!("http://{addr}")),
            None,
            &[(ALLOWED_ACCOUNTS_ENV, OWNER_ID)],
        );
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
        let fx = build_fixture_with_extra(
            true,
            Some(&format!("http://{addr}")),
            None,
            &[(ALLOWED_ACCOUNTS_ENV, OWNER_ID)],
        );
        for diary_uri in [
            "/t3/diary",
            "/t3/api/diary/entries",
            "/t3/api/journal",
            "/t3/api/myjournal",
            "/t3/api/files?path=/var/lib/noevia-diary/secret",
            "/t3/api/files?path=%2fvar%2flib%2fnoevia-diary",
            "/t3/api/files?path=%252fvar%252flib%252fnoevia-diary",
            "/t3/api/files?path=%5cvar%5clib%5cdiaryro",
            "/t3/api/files?path=/foo/../diary/secret",
            "/t3/api/search?q=d%E2%80%8Biary",
            "/t3/api/search?q=%EF%BC%A4%EF%BC%A9%EF%BC%A1%EF%BC%B2%EF%BC%B9",
            "/t3/api/search?q=%ZZ",
            "/t3/api/search?q=abc%2",
            "/t3/api/search?q=%FF",
            "/t3/api/search?q=%252525252525252561",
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

        // Verify 8-round harmless encoding is allowed while 9-round fails closed.
        assert!(!is_diary_target("/t3/api/search", Some("q=%2525252525252561")));
        assert!(is_diary_target("/t3/api/search", Some("q=%252525252525252561")));
        assert!(!is_diary_target("/t3/api/search", Some("q=hello%20world")));

        // Diary-targeting request headers fail closed before upstream.
        for (hdr, val) in [
            ("referer", "https://noevia.example.test/diary/entries"),
            ("x-original-url", "/var/lib/noevia-diary/secret"),
            ("x-forwarded-uri", "/api/journal/1"),
            ("x-forwarded-prefix", "/diary"),
            ("x-rewrite-url", "/notes%20to%20check"),
            ("location", "/diary"),
        ] {
            let (st, _, body) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/api/auth/session")
                    .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                    .header("sec-fetch-site", "same-origin")
                    .header(hdr, val)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "hdr={hdr} val={val} body={body}");
            let v: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(v["code"], "diary_forbidden", "hdr={hdr} val={val}");
        }

        // Non-UTF-8 value in a Diary-inspected header fails closed.
        let mut non_utf8_headers = HeaderMap::new();
        non_utf8_headers.insert(
            header::REFERER,
            HeaderValue::from_bytes(b"\xff\xfe").unwrap(),
        );
        assert!(headers_target_diary(&non_utf8_headers));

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

        let fx = build_fixture_with_extra(
            true,
            Some(&format!("http://{up_addr}")),
            None,
            &[(ALLOWED_ACCOUNTS_ENV, OWNER_ID)],
        );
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
        std::fs::write(root.path().join("diary.txt"), "PRIVATE").unwrap();
        std::os::unix::fs::symlink(root.path().join("diary.txt"), root.path().join("alias.js")).unwrap();
        std::os::unix::fs::symlink(&secret, root.path().join("escape.txt")).unwrap();

        assert!(matches!(
            try_serve_local_asset(root.path(), "/index.html", false, BRIDGE_CSP, false),
            AssetLookup::Served(res) if res.status() == StatusCode::OK
        ));
        assert!(matches!(
            try_serve_local_asset(root.path(), "/.env", false, BRIDGE_CSP, false),
            AssetLookup::Refused(res) if res.status() == StatusCode::NOT_FOUND
        ));
        assert!(matches!(
            try_serve_local_asset(root.path(), "/escape.txt", false, BRIDGE_CSP, false),
            AssetLookup::Refused(res) if res.status() == StatusCode::NOT_FOUND
        ));
        assert!(matches!(
            try_serve_local_asset(root.path(), "/alias.js", false, BRIDGE_CSP, false),
            AssetLookup::Refused(res) if res.status() == StatusCode::FORBIDDEN
        ));
    }

    #[test]
    fn config_mutual_exclusion_with_fork_door_and_allowlist() {
        let dir = tempfile::tempdir().unwrap();
        let key_file = write_key_file(dir.path());
        let data = dir.path().join("data");
        let web = dir.path().join("web");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&web).unwrap();

        // Both NOEVIA_T3_UNIFIED_BRIDGE=1 and NOEVIA_FORK_DOOR=1 refused by Settings::read.
        let both_env: HashMap<&str, String> = HashMap::from([
            (ENABLE_ENV, "1".into()),
            (crate::fork_door::ENABLE_ENV, "1".into()),
            (UPSTREAM_ORIGIN_ENV, "http://127.0.0.1:3773".into()),
            (SIGNING_KEY_FILE_ENV, key_file.clone()),
        ]);
        let err = Settings::read(&|k| both_env.get(k).cloned()).unwrap_err();
        assert!(err.contains(ENABLE_ENV) && err.contains(crate::fork_door::ENABLE_ENV), "err={err}");

        // Both refused by full Config::from_lookup as well.
        let cfg_env: HashMap<String, String> = HashMap::from([
            ("NOEVIA_LEGACY_UPSTREAM".into(), "http://127.0.0.1:9".into()),
            ("UI_DATA_DIR".into(), data.display().to_string()),
            ("NOEVIA_WEB_DIST".into(), web.display().to_string()),
            ("NOEVIA_FRONT_ONLY".into(), "1".into()),
            ("PUBLIC_ORIGIN".into(), "https://noevia.example.test".into()),
            ("TRUST_PROXY".into(), "true".into()),
            (ENABLE_ENV.into(), "1".into()),
            (crate::fork_door::ENABLE_ENV.into(), "1".into()),
            (UPSTREAM_ORIGIN_ENV.into(), "http://127.0.0.1:3773".into()),
            (SIGNING_KEY_FILE_ENV.into(), key_file.clone()),
        ]);
        let cfg_err = crate::config::Config::from_lookup(|k| cfg_env.get(k).cloned()).unwrap_err();
        assert!(
            cfg_err.contains(ENABLE_ENV) && cfg_err.contains(crate::fork_door::ENABLE_ENV),
            "cfg_err={cfg_err}"
        );

        // Allowlist parsing: valid dedup + reject empty/bad entries.
        let good_env: HashMap<&str, String> = HashMap::from([
            (ENABLE_ENV, "1".into()),
            (UPSTREAM_ORIGIN_ENV, "http://127.0.0.1:3773".into()),
            (SIGNING_KEY_FILE_ENV, key_file.clone()),
            (ALLOWED_ACCOUNTS_ENV, "user-a, user-b ,user-a".into()),
        ]);
        let parsed = Settings::read(&|k| good_env.get(k).cloned()).unwrap().unwrap();
        assert_eq!(parsed.allowed_accounts, vec!["user-a", "user-b"]);

        for bad in ["user-a,,user-b", "bad id", "user/slash", ","] {
            let bad_env: HashMap<&str, String> = HashMap::from([
                (ENABLE_ENV, "1".into()),
                (UPSTREAM_ORIGIN_ENV, "http://127.0.0.1:3773".into()),
                (SIGNING_KEY_FILE_ENV, key_file.clone()),
                (ALLOWED_ACCOUNTS_ENV, bad.into()),
            ]);
            assert!(
                Settings::read(&|k| bad_env.get(k).cloned()).is_err(),
                "expected rejection for allowlist={bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn non_admin_member_refused_unless_allowlisted() {
        const MEMBER_ID: &str = "00000000-0000-4000-8000-000000000002";
        const MEMBER_SESSION: &str = "t3-member-session-token-02";
        const MEMBER_CSRF: &str = "t3-member-csrf-token-02";

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hit_count = Arc::new(AtomicUsize::new(0));
        let hit_c = Arc::clone(&hit_count);
        let srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                hit_c.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}")
                    .await;
            }
        });

        let add_member = |fx: &Fixture| {
            let db = Connection::open(db_path(&fx._dir.path().join("data"))).unwrap();
            let now = identity::now_ms();
            db.execute(
                "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) \
                 VALUES(?1,'member','member','Member','member','unused','wa-member',?2,?2)",
                (MEMBER_ID, now),
            )
            .unwrap();
            db.execute(
                "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip) \
                 VALUES(?1,?2,?3,?4,?4,?5,'test-ua','127.0.0.1')",
                (digest(MEMBER_SESSION), MEMBER_ID, digest(MEMBER_CSRF), now, now + 3_600_000),
            )
            .unwrap();
        };

        // Default (no allowlist): member is refused 403 on status, HTTP proxy, and WS.
        let fx_default = build_fixture(true, Some(&format!("http://{addr}")), None);
        add_member(&fx_default);
        for uri in [STATUS_PATH, "/t3/api/auth/session"] {
            let (st, _, body) = send_oneshot(
                &fx_default.app,
                Request::builder()
                    .method(Method::GET)
                    .uri(uri)
                    .header(header::COOKIE, format!("__Host-noevia_session={MEMBER_SESSION}"))
                    .header("sec-fetch-site", "same-origin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "uri={uri} body={body}");
            let v: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(v["code"], "forbidden", "uri={uri}");
        }
        let (st, _, body) = send_oneshot(
            &fx_default.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/ws")
                .header(header::ORIGIN, fx_default.origin.as_str())
                .header("sec-fetch-site", "same-origin")
                .header(header::COOKIE, format!("__Host-noevia_session={MEMBER_SESSION}"))
                .header(header::CONNECTION, "Upgrade")
                .header(header::UPGRADE, "websocket")
                .header("sec-websocket-version", "13")
                .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "ws body={body}");
        assert_eq!(hit_count.load(Ordering::SeqCst), 0, "upstream touched for refused member");

        // Explicitly allowlisted member is accepted.
        let fx_allowed = build_fixture_with_extra(
            true,
            Some(&format!("http://{addr}")),
            None,
            &[(ALLOWED_ACCOUNTS_ENV, MEMBER_ID)],
        );
        add_member(&fx_allowed);
        let (st, _, body) = send_oneshot(
            &fx_allowed.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/auth/session")
                .header(header::COOKIE, format!("__Host-noevia_session={MEMBER_SESSION}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "allowlisted member body={body}");
        assert_eq!(hit_count.load(Ordering::SeqCst), 1);

        srv.abort();
    }

    #[tokio::test]
    async fn ws_liveness_guard_cuts_disabled_and_revoked_session() {
        let fx = build_fixture(true, Some("http://127.0.0.1:3773"), None);
        let sid_hash = digest(OWNER_SESSION);

        let allowed_owner = vec![OWNER_ID.to_owned()];
        assert_eq!(
            session_still_live_sync(&fx.app, &sid_hash, OWNER_ID, Some(0), &allowed_owner),
            Ok(true)
        );
        assert_eq!(
            session_still_live_sync(&fx.app, &sid_hash, OWNER_ID, Some(0), &[]),
            Ok(false)
        );
        assert_eq!(
            session_still_live_sync(&fx.app, &sid_hash, OWNER_ID, Some(99), &allowed_owner),
            Ok(false)
        );

        // Start guard loop against real SQLite session; disable user out-of-band and verify cut.
        let app_c = Arc::clone(&fx.app);
        let sid_c = sid_hash.clone();
        let state_c = Arc::clone(fx.app.t3_bridge.as_ref().unwrap());
        let allowed_c = allowed_owner.clone();
        let guard_task = tokio::spawn(async move {
            run_ws_liveness_guard(
                state_c,
                sid_c.clone(),
                Duration::from_millis(25),
                Duration::from_millis(500),
                None,
                move || {
                    let (a, s, aa) = (Arc::clone(&app_c), sid_c.clone(), allowed_c.clone());
                    tokio::task::spawn_blocking(move || {
                        session_still_live_sync(&a, &s, OWNER_ID, Some(0), &aa).unwrap_or(false)
                    })
                },
            )
            .await
        });
        tokio::time::sleep(Duration::from_millis(40)).await;
        {
            let db = Connection::open(db_path(&fx._dir.path().join("data"))).unwrap();
            db.execute(
                "UPDATE users SET disabled_at=?1 WHERE id=?2",
                (identity::now_ms(), OWNER_ID),
            )
            .unwrap();
        }
        let reason = timeout(Duration::from_secs(2), guard_task).await.unwrap().unwrap();
        assert_eq!(reason, "closed_recheck");
        assert_eq!(
            session_still_live_sync(&fx.app, &sid_hash, OWNER_ID, Some(0), &allowed_owner),
            Ok(false)
        );

        // Hard cut fires if check_fn hangs.
        let hard_reason = run_ws_liveness_guard(
            Arc::new(State::new()),
            "hang-sid".into(),
            Duration::from_millis(10),
            Duration::from_millis(60),
            None,
            || tokio::spawn(async { std::future::pending::<bool>().await }),
        )
        .await;
        assert_eq!(hard_reason, "closed_hard_cut");

        // Expired TTL cuts immediately.
        let exp_reason = run_ws_liveness_guard(
            Arc::new(State::new()),
            "exp-sid".into(),
            Duration::from_secs(15),
            Duration::from_secs(30),
            Some(identity::now_ms() - 1000),
            || tokio::spawn(async { true }),
        )
        .await;
        assert_eq!(exp_reason, "session_expired");
    }

    #[tokio::test]
    async fn ws_cut_on_disable_and_recovery_hooks() {
        const ADMIN2_ID: &str = "00000000-0000-4000-8000-000000000003";
        const ADMIN2_SESSION: &str = "t3-admin2-session-token-03";
        const ADMIN2_CSRF: &str = "t3-admin2-csrf-token-03";

        let up_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let up_addr = up_listener.local_addr().unwrap();
        let up_task = tokio::spawn(async move {
            while let Ok((mut sock, _)) = up_listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let Ok(n) = sock.read(&mut buf).await else { return };
                    let req_text = String::from_utf8_lossy(&buf[..n]);
                    let Some(key) = req_text.lines().find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("sec-websocket-key").then(|| v.trim().to_owned())
                    }) else {
                        return;
                    };
                    let accept = screen_view::accept_key(key.as_bytes());
                    let resp = format!(
                        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                    );
                    if sock.write_all(resp.as_bytes()).await.is_err() {
                        return;
                    }
                    let mut sink = [0u8; 64];
                    while matches!(sock.read(&mut sink).await, Ok(r) if r > 0) {}
                });
            }
        });

        let allowed_both = format!("{OWNER_ID},{ADMIN2_ID}");
        let fx = build_fixture_with_extra(
            true,
            Some(&format!("http://{up_addr}")),
            None,
            &[(ALLOWED_ACCOUNTS_ENV, &allowed_both)],
        );
        {
            let db = Connection::open(db_path(&fx._dir.path().join("data"))).unwrap();
            let now = identity::now_ms();
            db.execute(
                "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) \
                 VALUES(?1,'admin2','admin2','Admin2','admin','unused','wa-admin2',?2,?2)",
                (ADMIN2_ID, now),
            )
            .unwrap();
            db.execute(
                "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip) \
                 VALUES(?1,?2,?3,?4,?4,?5,'test-ua','127.0.0.1')",
                (digest(ADMIN2_SESSION), ADMIN2_ID, digest(ADMIN2_CSRF), now, now + 3_600_000),
            )
            .unwrap();
        }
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

        async fn open_ws(front_addr: SocketAddr, session: &str, origin: &str) -> TcpStream {
            let mut client = TcpStream::connect(front_addr).await.unwrap();
            let req = format!(
                "GET /t3/ws HTTP/1.1\r\nHost: noevia.example.test\r\nOrigin: {origin}\r\nSec-Fetch-Site: same-origin\r\nCookie: __Host-noevia_session={session}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
            );
            client.write_all(req.as_bytes()).await.unwrap();
            let mut buf = vec![0u8; 1024];
            let n = client.read(&mut buf).await.unwrap();
            assert!(
                String::from_utf8_lossy(&buf[..n]).starts_with("HTTP/1.1 101 Switching Protocols"),
                "unexpected ws resp"
            );
            client
        }

        // 1. Disabling ADMIN2 via PUT /api/admin/users/{id}/disabled cuts live /t3/ws immediately.
        let mut admin2_ws = open_ws(front_addr, ADMIN2_SESSION, &fx.origin).await;
        let admin2_sid = digest(ADMIN2_SESSION);
        assert_eq!(fx.app.t3_bridge.as_ref().unwrap().active_ws_count(&admin2_sid), 1);

        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/admin/users/{ADMIN2_ID}/disabled"))
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, fx.origin.as_str())
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", OWNER_CSRF)
                .header(
                    header::COOKIE,
                    format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}"),
                )
                .body(Body::from("{\"disabled\":true}"))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "disable body={body}");
        let mut after_buf = [0u8; 16];
        let closed = timeout(Duration::from_secs(2), admin2_ws.read(&mut after_buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(closed, 0, "live /t3/ws was not cut on PUT /api/admin/users/:id/disabled");
        assert_eq!(fx.app.t3_bridge.as_ref().unwrap().active_ws_count(&admin2_sid), 0);

        // 2. Credential epoch bump (as performed by POST /api/auth/recovery/complete) cuts live /t3/ws
        // via before_sessions_ended/after_sessions_ended even if the session row still exists.
        let mut owner_ws = open_ws(front_addr, OWNER_SESSION, &fx.origin).await;
        let owner_sid = digest(OWNER_SESSION);
        assert_eq!(fx.app.t3_bridge.as_ref().unwrap().active_ws_count(&owner_sid), 1);
        let before = before_sessions_ended(&fx.app).expect("active ws session");
        {
            let db = Connection::open(db_path(&fx._dir.path().join("data"))).unwrap();
            db.execute(
                "UPDATE users SET credential_epoch = credential_epoch + 1 WHERE id=?1",
                [OWNER_ID],
            )
            .unwrap();
        }
        after_sessions_ended(&fx.app, before).await;
        let closed = timeout(Duration::from_secs(2), owner_ws.read(&mut after_buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(closed, 0, "live /t3/ws was not cut after credential_epoch bump");
        assert_eq!(fx.app.t3_bridge.as_ref().unwrap().active_ws_count(&owner_sid), 0);

        up_task.abort();
        front_task.abort();
    }

    #[test]
    fn modes_allowlist_defaults_dedups_and_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let key_file = write_key_file(dir.path());

        let base_env = |modes: Option<&str>| -> HashMap<&'static str, String> {
            let mut env = HashMap::from([
                (ENABLE_ENV, "1".into()),
                (UPSTREAM_ORIGIN_ENV, "http://127.0.0.1:3773".into()),
                (SIGNING_KEY_FILE_ENV, key_file.clone()),
            ]);
            if let Some(m) = modes {
                env.insert(MODES_ENV, m.to_owned());
            }
            env
        };

        // Default when unset or empty -> Step 1 backward-compatible ["code"].
        let unset = Settings::read(&|k| base_env(None).get(k).cloned())
            .unwrap()
            .unwrap();
        assert_eq!(unset.modes, vec!["code"]);

        let empty = Settings::read(&|k| base_env(Some("")).get(k).cloned())
            .unwrap()
            .unwrap();
        assert_eq!(empty.modes, vec!["code"]);

        // Valid subsets, dedup, whitespace trimming, case-folding, and canonical allowlist order.
        for (raw, expected) in [
            ("code", vec!["code"]),
            ("code,chat", vec!["code", "chat"]),
            ("chat, code, chat", vec!["code", "chat"]),
            ("CODE, Chat", vec!["code", "chat"]),
            ("chat", vec!["chat"]),
            ("code,chat,settings,tasks", vec!["code", "chat", "settings", "tasks"]),
            ("tasks, settings, chat, code", vec!["code", "chat", "settings", "tasks"]),
        ] {
            let parsed = Settings::read(&|k| base_env(Some(raw)).get(k).cloned())
                .unwrap()
                .unwrap();
            assert_eq!(parsed.modes, expected, "raw={raw:?}");
        }

        // Fail closed on forbidden tokens, empty segments, whitespace-only, control chars, unknowns.
        for bad in [
            "diary",
            "code,diary",
            "DIARY",
            "journal",
            "novie",
            "admin",
            "*",
            "code,,chat",
            ",code",
            "code,",
            ",",
            "   ",
            "\t",
            "\u{00a0}",
            "code\nchat",
            "code\r\n",
            "code\0chat",
            "unknown",
        ] {
            let env = base_env(Some(bad));
            assert!(
                Settings::read(&|k| env.get(k).cloned()).is_err(),
                "expected fail-closed rejection for modes={bad:?}"
            );
            assert!(
                parse_modes(bad).is_err(),
                "expected parse_modes rejection for modes={bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn status_surfaces_configured_modes() {
        for (raw_modes, expected) in [
            ("chat, code, chat", json!(["code", "chat"])),
            (
                "code,chat,settings,tasks",
                json!(["code", "chat", "settings", "tasks"]),
            ),
        ] {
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
            let fx = build_fixture_with_extra(
                true,
                Some(&format!("http://{addr}")),
                None,
                &[(MODES_ENV, raw_modes), (ALLOWED_ACCOUNTS_ENV, OWNER_ID)],
            );
            let (st, _, body) = send_oneshot(
                &fx.app,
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
            assert_eq!(st, StatusCode::OK, "raw_modes={raw_modes} body={body}");
            let v: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(v["enabled"], true);
            assert_eq!(v["ready"], true);
            assert_eq!(v["basePath"], "/t3");
            assert_eq!(v["authMode"], "noevia-session");
            assert_eq!(v["modes"], expected, "raw_modes={raw_modes}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn unix_upstream_config_and_path_validation() {
        let dir = tempfile::tempdir().unwrap();
        let key_file = write_key_file(dir.path());

        // 1. Valid NOEVIA_T3_UPSTREAM_UNIX
        let unix_env: HashMap<&str, String> = HashMap::from([
            (ENABLE_ENV, "1".into()),
            (UPSTREAM_UNIX_ENV, "/run/t3-bridge/t3.sock".into()),
            (SIGNING_KEY_FILE_ENV, key_file.clone()),
        ]);
        let parsed = Settings::read(&|k| unix_env.get(k).cloned()).unwrap().unwrap();
        assert_eq!(
            parsed.upstream_target,
            UpstreamTarget::Unix(PathBuf::from("/run/t3-bridge/t3.sock"))
        );
        assert_eq!(parsed.upstream_origin, "unix:///run/t3-bridge/t3.sock");
        assert_eq!(parsed.upstream_host, "127.0.0.1");

        // 2. Valid unix:// scheme in NOEVIA_T3_UPSTREAM_ORIGIN
        let scheme_env: HashMap<&str, String> = HashMap::from([
            (ENABLE_ENV, "1".into()),
            (UPSTREAM_ORIGIN_ENV, "unix:///run/t3-bridge/t3.sock".into()),
            (SIGNING_KEY_FILE_ENV, key_file.clone()),
        ]);
        let parsed_scheme = Settings::read(&|k| scheme_env.get(k).cloned()).unwrap().unwrap();
        assert_eq!(parsed_scheme.upstream_target, parsed.upstream_target);
        assert_eq!(parsed_scheme.upstream_origin, parsed.upstream_origin);
        assert_eq!(parsed_scheme.upstream_host, "127.0.0.1");

        // 3. Exact 104-byte path accepted; 105-byte path rejected.
        let exact_104 = format!("/{}", "a".repeat(103));
        assert_eq!(exact_104.len(), 104);
        assert!(parse_unix_upstream_path(&exact_104).is_ok());
        let too_long_105 = format!("/{}", "a".repeat(104));
        assert_eq!(too_long_105.len(), 105);
        assert!(parse_unix_upstream_path(&too_long_105).is_err());

        // 4. Mutual exclusion when both TCP origin and NOEVIA_T3_UPSTREAM_UNIX are set.
        let both_tcp_unix: HashMap<&str, String> = HashMap::from([
            (ENABLE_ENV, "1".into()),
            (UPSTREAM_ORIGIN_ENV, "http://127.0.0.1:3773".into()),
            (UPSTREAM_UNIX_ENV, "/run/t3-bridge/t3.sock".into()),
            (SIGNING_KEY_FILE_ENV, key_file.clone()),
        ]);
        let err = Settings::read(&|k| both_tcp_unix.get(k).cloned()).unwrap_err();
        assert!(
            err.contains(UPSTREAM_ORIGIN_ENV) && err.contains(UPSTREAM_UNIX_ENV),
            "err={err}"
        );

        let both_unix: HashMap<&str, String> = HashMap::from([
            (ENABLE_ENV, "1".into()),
            (UPSTREAM_ORIGIN_ENV, "unix:///run/a.sock".into()),
            (UPSTREAM_UNIX_ENV, "/run/b.sock".into()),
            (SIGNING_KEY_FILE_ENV, key_file.clone()),
        ]);
        assert!(Settings::read(&|k| both_unix.get(k).cloned()).is_err());

        // 5. Reject malformed, relative, traversal, encoded, and Diary/Novie/OpenCloud paths.
        for bad in [
            "",
            "/",
            "run/t3.sock",
            "/run/t3.sock/",
            "/run//t3.sock",
            "/run/./t3.sock",
            "/run/../tmp/t3.sock",
            "/run/%2f/t3.sock",
            "/run/%61/t3.sock",
            "/run/t3\0.sock",
            "/run/t3\n.sock",
            "/run/t3 sock",
            "/run/t3.sock ",
            "/run/t3\\sock",
            "/run/t3.sock?x=1",
            "/run/t3.sock#frag",
            "/var/lib/noevia-diary/t3.sock",
            "/var/lib/diaryro/t3.sock",
            "/tmp/diary/t3.sock",
            "/tmp/DIARY/t3.sock",
            "/tmp/journal/t3.sock",
            "/tmp/novie/t3.sock",
            "/tmp/novie-home/t3.sock",
            "/tmp/OpenCloud-Drive/t3.sock",
            "/tmp/opencloud/t3.sock",
        ] {
            assert!(
                parse_unix_upstream_path(bad).is_err(),
                "expected rejection for unix path {bad:?}"
            );
            let env: HashMap<&str, String> = HashMap::from([
                (ENABLE_ENV, "1".into()),
                (UPSTREAM_UNIX_ENV, bad.to_owned()),
                (SIGNING_KEY_FILE_ENV, key_file.clone()),
            ]);
            if !bad.is_empty() {
                assert!(
                    Settings::read(&|k| env.get(k).cloned()).is_err(),
                    "expected Settings::read rejection for {bad:?}"
                );
            }
        }
        for bad_origin in [
            "unix://run/t3.sock",
            "unix://localhost/run/t3.sock",
            "unix:////run/t3.sock",
            "unix:///tmp/diary/t3.sock",
        ] {
            let env: HashMap<&str, String> = HashMap::from([
                (ENABLE_ENV, "1".into()),
                (UPSTREAM_ORIGIN_ENV, bad_origin.to_owned()),
                (SIGNING_KEY_FILE_ENV, key_file.clone()),
            ]);
            assert!(
                Settings::read(&|k| env.get(k).cloned()).is_err(),
                "expected rejection for origin {bad_origin:?}"
            );
        }

        // 6. Reject symlink leaf AND symlink parent resolving into a forbidden area.
        let sock_dir = tempfile::tempdir().unwrap();
        let real_sock = sock_dir.path().join("real.sock");
        std::fs::write(&real_sock, b"").unwrap();
        let leaf_link = sock_dir.path().join("link.sock");
        std::os::unix::fs::symlink(&real_sock, &leaf_link).unwrap();
        assert!(
            parse_unix_upstream_path(&leaf_link.to_string_lossy()).is_err(),
            "symlink socket leaf must be rejected"
        );

        let diary_dir = sock_dir.path().join("diary");
        std::fs::create_dir_all(&diary_dir).unwrap();
        let parent_link = sock_dir.path().join("innocent-alias");
        std::os::unix::fs::symlink(&diary_dir, &parent_link).unwrap();
        let via_parent = parent_link.join("nested").join("t3.sock");
        assert!(
            parse_unix_upstream_path(&via_parent.to_string_lossy()).is_err(),
            "parent symlink resolving into forbidden area must be rejected"
        );

        // 7. Reject dangling parent symlink.
        let dangling = sock_dir.path().join("dangling");
        std::os::unix::fs::symlink(sock_dir.path().join("missing-target"), &dangling).unwrap();
        assert!(
            parse_unix_upstream_path(&dangling.join("t3.sock").to_string_lossy()).is_err(),
            "dangling symlink parent must be rejected"
        );
    }

    #[test]
    fn percent_encoded_route_obfuscation_rejected() {
        for bad in [
            "/t3/%61pi/auth/session",
            "/t3/api/%61uth/session",
            "/t3/%77s",
            "/t3/api/%2e%2e/secret",
            "/t3/api/%2fsecret",
            "/t3/api/%5csecret",
            "/t3/api/test%00.js",
            "/t3/api/%252e%252e",
            "/t3/api/%ZZ",
        ] {
            let uri: Uri = bad.parse().unwrap();
            assert!(
                strip_and_validate_t3_path(&uri).is_err(),
                "expected rejection for encoded uri {bad}"
            );
        }
        // Valid non-unreserved percent encoding (space) stays allowed.
        let ok_uri: Uri = "/t3/assets/my%20file.js".parse().unwrap();
        assert_eq!(
            strip_and_validate_t3_path(&ok_uri).ok(),
            Some(("/assets/my%20file.js".to_owned(), None))
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unix_socket_end_to_end_status_proxy_walls_and_ws() {
        let sock_dir = tempfile::tempdir().unwrap();
        let sock_path = sock_dir.path().join("t3.sock");
        assert!(
            sock_path.to_string_lossy().len() <= MAX_UNIX_SOCKET_PATH_LEN,
            "temp unix socket path exceeds 104 bytes: {}",
            sock_path.display()
        );
        let listener = tokio::net::UnixListener::bind(&sock_path).unwrap();

        // Symlink to the live socket and regular file must both fail connect-time verification.
        let leaf_link = sock_dir.path().join("alias.sock");
        std::os::unix::fs::symlink(&sock_path, &leaf_link).unwrap();
        assert!(verify_unix_socket_nofollow(&leaf_link).await.is_err());
        let regular_file = sock_dir.path().join("not-a-sock");
        std::fs::write(&regular_file, b"nope").unwrap();
        assert!(verify_unix_socket_nofollow(&regular_file).await.is_err());

        let hit_count = Arc::new(AtomicUsize::new(0));
        let hit_c = Arc::clone(&hit_count);
        let captured_reqs = Arc::new(Mutex::new(Vec::<String>::new()));
        let reqs_c = Arc::clone(&captured_reqs);

        let srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let hit_inner = Arc::clone(&hit_c);
                let reqs_inner = Arc::clone(&reqs_c);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let Ok(n) = sock.read(&mut buf).await else { return };
                    if n == 0 {
                        return;
                    }
                    let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                    hit_inner.fetch_add(1, Ordering::SeqCst);
                    reqs_inner.lock().unwrap().push(req_text.clone());

                    if req_text.starts_with("GET /api/health HTTP/1.1\r\n") {
                        let _ = sock
                            .write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                            )
                            .await;
                        return;
                    }
                    if req_text.starts_with("GET /ws HTTP/1.1\r\n") {
                        let Some(key) = req_text.lines().find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.eq_ignore_ascii_case("sec-websocket-key")
                                .then(|| v.trim().to_owned())
                        }) else {
                            return;
                        };
                        let accept = screen_view::accept_key(key.as_bytes());
                        let proto_hdr = req_text
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("sec-websocket-protocol")
                                    .then(|| format!("Sec-WebSocket-Protocol: {}\r\n", v.trim()))
                            })
                            .unwrap_or_default();
                        let resp = format!(
                            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n{proto_hdr}\r\n"
                        );
                        if sock.write_all(resp.as_bytes()).await.is_err() {
                            return;
                        }
                        let mut frame = vec![0u8; 1024];
                        if let Ok(rn) = sock.read(&mut frame).await {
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
                        }
                        let mut sink = [0u8; 64];
                        while matches!(sock.read(&mut sink).await, Ok(r) if r > 0) {}
                        return;
                    }
                    let reply = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: t3_unix=evil; Path=/\r\nContent-Length: 20\r\nConnection: close\r\n\r\n{\"transport\":\"unix\"}";
                    let _ = sock.write_all(reply).await;
                });
            }
        });

        let sock_str = sock_path.to_string_lossy().into_owned();
        let fx = build_fixture_with_extra(
            true,
            None,
            None,
            &[(UPSTREAM_UNIX_ENV, &sock_str), (ALLOWED_ACCOUNTS_ENV, OWNER_ID)],
        );

        // 1. Fail-closed checks BEFORE touching the Unix socket.
        let (st, _, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/auth/session")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/auth/session")
                .header(header::AUTHORIZATION, format!("Bearer {DEVICE_TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "device body={body}");

        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/auth/session")
                .header(header::AUTHORIZATION, format!("Bearer {SERVICE_TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "service body={body}");

        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/diary/entries")
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "diary body={body}");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&body).unwrap()["code"], "diary_forbidden");

        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/%64iary")
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "encoded diary body={body}");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&body).unwrap()["code"], "diary_forbidden");

        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/%61pi/auth/session")
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "encoded api body={body}");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&body).unwrap()["code"], "bad_path");

        assert_eq!(
            hit_count.load(Ordering::SeqCst),
            0,
            "Unix socket was touched on refused requests!"
        );

        // 2. GET /api/t3/status -> enabled: true, ready: true over real Unix socket.
        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri(STATUS_PATH)
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "status body={body}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["enabled"], true);
        assert_eq!(v["ready"], true);
        assert_eq!(v["basePath"], "/t3");
        assert_eq!(v["authMode"], "noevia-session");

        // 3. Authenticated HTTP proxy over Unix socket with Ed25519 assertion & header stripping.
        let (st, hdrs, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/auth/session")
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header(header::AUTHORIZATION, "Bearer spoofed")
                .header("x-noevia-door-assertion", "spoofed.sig")
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "proxy body={body}");
        assert_eq!(body, "{\"transport\":\"unix\"}");
        assert!(hdrs.get(header::SET_COOKIE).is_none());

        let expected_sid = URL_SAFE_NO_PAD.encode(sha256_bytes(&format!(
            "t3:{OWNER_ID}:{}",
            digest(OWNER_SESSION)
        )));
        {
            let reqs = captured_reqs.lock().unwrap();
            assert!(reqs[0].to_ascii_lowercase().contains("host: 127.0.0.1\r\n"));
            let proxy_req = &reqs[1];
            assert!(proxy_req.starts_with("GET /api/auth/session HTTP/1.1\r\n"));
            assert!(proxy_req.to_ascii_lowercase().contains("host: 127.0.0.1\r\n"));
            assert!(!proxy_req.to_ascii_lowercase().contains("spoofed"));
            assert!(!proxy_req.to_ascii_lowercase().contains("\ncookie:"));
            let assertion = proxy_req
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case(ASSERTION_HEADER).then(|| v.trim())
                })
                .expect("missing assertion on unix HTTP proxy");
            verify_assertion_header(assertion, DEFAULT_AUD, OWNER_ID, &expected_sid);
        }

        // 4. WebSocket /t3/ws over real Unix socket + frame echo + instant cut on revocation.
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
        let ws_req = format!(
            "GET /t3/ws HTTP/1.1\r\nHost: noevia.example.test\r\nOrigin: {}\r\nSec-Fetch-Site: same-origin\r\nCookie: __Host-noevia_session={OWNER_SESSION}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: t3.v1\r\n\r\n",
            fx.origin
        );
        client.write_all(ws_req.as_bytes()).await.unwrap();
        let mut resp_buf = vec![0u8; 1024];
        let n = client.read(&mut resp_buf).await.unwrap();
        let resp_text = String::from_utf8_lossy(&resp_buf[..n]);
        assert!(resp_text.starts_with("HTTP/1.1 101 Switching Protocols"), "got: {resp_text}");
        assert!(resp_text.to_ascii_lowercase().contains("sec-websocket-protocol: t3.v1"));

        let mask = [0x37u8, 0xfa, 0x21, 0x3d];
        let out_frame = [
            0x81u8,
            0x82,
            mask[0],
            mask[1],
            mask[2],
            mask[3],
            b'h' ^ mask[0],
            b'i' ^ mask[1],
        ];
        client.write_all(&out_frame).await.unwrap();
        let mut echo_buf = [0u8; 16];
        let en = timeout(Duration::from_secs(3), client.read(&mut echo_buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&echo_buf[..en], b"\x81\x02hi");

        {
            let reqs = captured_reqs.lock().unwrap();
            let ws_up_req = &reqs[2];
            assert!(ws_up_req.starts_with("GET /ws HTTP/1.1\r\n"));
            assert!(ws_up_req.to_ascii_lowercase().contains("host: 127.0.0.1\r\n"));
            let ws_assertion = ws_up_req
                .lines()
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.eq_ignore_ascii_case(ASSERTION_HEADER).then(|| v.trim())
                })
                .expect("missing assertion on unix WS proxy");
            verify_assertion_header(ws_assertion, DEFAULT_AUD, OWNER_ID, &expected_sid);
        }

        let sid_hash = digest(OWNER_SESSION);
        assert_eq!(fx.app.t3_bridge.as_ref().unwrap().active_ws_count(&sid_hash), 1);
        assert_eq!(
            fx.app.t3_bridge.as_ref().unwrap().cut_session_streams(&sid_hash),
            1
        );
        let mut after_buf = [0u8; 16];
        let closed = timeout(Duration::from_secs(2), client.read(&mut after_buf))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(closed, 0, "unix ws stream was not cut on revocation");

        front_task.abort();
        srv.abort();
    }

    // -------------------------------------------------------------------------
    // H51a: Admin allowlist bypass fix + Option C cross-origin frame handover
    // -------------------------------------------------------------------------

    #[test]
    fn frame_origin_validation_accepts_valid_and_rejects_bad_configs() {
        let dir = tempfile::tempdir().unwrap();
        let key_file = write_key_file(dir.path());
        let mk_env = |frame: Option<&str>, public: &str| -> HashMap<&'static str, String> {
            let mut env = HashMap::from([
                (ENABLE_ENV, "1".into()),
                (UPSTREAM_ORIGIN_ENV, "http://127.0.0.1:3773".into()),
                (SIGNING_KEY_FILE_ENV, key_file.clone()),
                ("PUBLIC_ORIGIN", public.to_owned()),
            ]);
            if let Some(f) = frame {
                env.insert(FRAME_ORIGIN_ENV, f.to_owned());
            }
            env
        };

        // Unset / empty -> backward-compatible None.
        let unset = Settings::read(&|k| mk_env(None, "https://noevia.example.test").get(k).cloned())
            .unwrap()
            .unwrap();
        assert_eq!(unset.frame_origin, None);
        assert_eq!(unset.frame_host, None);
        let empty = Settings::read(&|k| mk_env(Some(""), "https://noevia.example.test").get(k).cloned())
            .unwrap()
            .unwrap();
        assert_eq!(empty.frame_origin, None);

        // Valid https origin (canonical lowercase + strip default :443).
        let valid_https = Settings::read(&|k| {
            mk_env(Some("HTTPS://NEXT.EXAMPLE.TEST:443"), "https://noevia.example.test")
                .get(k)
                .cloned()
        })
        .unwrap()
        .unwrap();
        assert_eq!(valid_https.frame_origin.as_deref(), Some("https://next.example.test"));
        assert_eq!(valid_https.frame_host.as_deref(), Some("next.example.test"));

        // Valid https origin with non-default port.
        let valid_port = Settings::read(&|k| {
            mk_env(Some("https://next.example.test:8443"), "https://noevia.example.test")
                .get(k)
                .cloned()
        })
        .unwrap()
        .unwrap();
        assert_eq!(valid_port.frame_origin.as_deref(), Some("https://next.example.test:8443"));
        assert_eq!(valid_port.frame_host.as_deref(), Some("next.example.test:8443"));

        // Valid loopback http for tests.
        for ok_loop in ["http://127.0.0.1:4444", "http://localhost:4444", "http://127.0.0.1"] {
            let parsed = Settings::read(&|k| {
                mk_env(Some(ok_loop), "https://noevia.example.test")
                    .get(k)
                    .cloned()
            })
            .unwrap()
            .unwrap();
            assert_eq!(parsed.frame_origin.as_deref(), Some(ok_loop));
        }

        // Reject same host as PUBLIC_ORIGIN, path, query, hash, userinfo, whitespace, control chars, non-loopback http.
        for bad in [
            "https://noevia.example.test",
            "https://noevia.example.test:8443",
            "https://NOEVIA.EXAMPLE.TEST",
            "https://next.example.test/",
            "https://next.example.test/t3",
            "https://next.example.test?x=1",
            "https://next.example.test#frag",
            "https://user@next.example.test",
            "https://user:pass@next.example.test",
            "https://next.example.test ",
            " https://next.example.test",
            "   ",
            "https://next.example.test\n",
            "https://next.example.test\r",
            "https://next.example.test\0",
            "https://next.example.test:0",
            "https://next.example.test\\foo",
            "http://next.example.test",
            "http://192.168.1.5:4444", // host-hygiene: allow private-ipv4 -- negative test verifying non-loopback LAN IP rejection
            "ftp://next.example.test",
            "ws://next.example.test",
        ] {
            let env = mk_env(Some(bad), "https://noevia.example.test");
            assert!(
                Settings::read(&|k| env.get(k).cloned()).is_err(),
                "expected rejection for frame_origin={bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn admin_without_allowlist_entry_refused_everywhere() {
        const OTHER_ID: &str = "00000000-0000-4000-8000-000000000099";
        const FRAME_ORIGIN: &str = "https://next.example.test";

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hit_count = Arc::new(AtomicUsize::new(0));
        let hit_c = Arc::clone(&hit_count);
        let srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                hit_c.fetch_add(1, Ordering::SeqCst);
                let _ = sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").await;
            }
        });

        let sid_hash = digest(OWNER_SESSION);

        // Case A: EMPTY allowlist (legacy mode, NOEVIA_T3_FRAME_ORIGIN unset).
        let fx_empty_legacy = build_fixture_with_extra(
            true,
            Some(&format!("http://{addr}")),
            None,
            &[],
        );
        assert_eq!(
            session_still_live_sync(&fx_empty_legacy.app, &sid_hash, OWNER_ID, Some(0), &[]),
            Ok(false)
        );
        for uri in [STATUS_PATH, "/t3/api/ping"] {
            let (st, _, body) = send_oneshot(
                &fx_empty_legacy.app,
                Request::builder()
                    .method(Method::GET)
                    .uri(uri)
                    .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                    .header("sec-fetch-site", "same-origin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "empty legacy uri={uri} body={body}");
        }

        // Case B: EMPTY allowlist (Option C mode, NOEVIA_T3_FRAME_ORIGIN set).
        let fx_empty_optc = build_fixture_with_extra(
            true,
            Some(&format!("http://{addr}")),
            None,
            &[(FRAME_ORIGIN_ENV, FRAME_ORIGIN)],
        );
        let (st, _, body) = send_oneshot(
            &fx_empty_optc.app,
            Request::builder()
                .method(Method::GET)
                .uri(STATUS_PATH)
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "empty optc status body={body}");
        let (st, _, body) = send_oneshot(
            &fx_empty_optc.app,
            Request::builder()
                .method(Method::POST)
                .uri(HANDOVER_PATH)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, fx_empty_optc.origin.as_str())
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", OWNER_CSRF)
                .header(
                    header::COOKIE,
                    format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}"),
                )
                .body(Body::from(r#"{"targetPath":"/t3/"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "empty optc handover body={body}");

        // Case C: Non-empty allowlist containing OTHER_ID only (admin OWNER_ID not listed).
        let fx_other_only = build_fixture_with_extra(
            true,
            Some(&format!("http://{addr}")),
            None,
            &[
                (ALLOWED_ACCOUNTS_ENV, OTHER_ID),
                (FRAME_ORIGIN_ENV, FRAME_ORIGIN),
            ],
        );
        assert_eq!(
            session_still_live_sync(
                &fx_other_only.app,
                &sid_hash,
                OWNER_ID,
                Some(0),
                &[OTHER_ID.to_owned()]
            ),
            Ok(false)
        );
        let (st, _, body) = send_oneshot(
            &fx_other_only.app,
            Request::builder()
                .method(Method::GET)
                .uri(STATUS_PATH)
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "other-only status body={body}");
        let (st, _, body) = send_oneshot(
            &fx_other_only.app,
            Request::builder()
                .method(Method::POST)
                .uri(HANDOVER_PATH)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, fx_other_only.origin.as_str())
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", OWNER_CSRF)
                .header(
                    header::COOKIE,
                    format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}"),
                )
                .body(Body::from(r#"{"targetPath":"/t3/"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "other-only handover body={body}");

        // Legacy mode with non-empty allowlist excluding admin also refuses /t3/*.
        let fx_other_legacy = build_fixture_with_extra(
            true,
            Some(&format!("http://{addr}")),
            None,
            &[(ALLOWED_ACCOUNTS_ENV, OTHER_ID)],
        );
        let (st, _, body) = send_oneshot(
            &fx_other_legacy.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/ping")
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "other-only legacy /t3/* body={body}");

        assert_eq!(hit_count.load(Ordering::SeqCst), 0, "upstream touched for refused admin");
        srv.abort();
    }

    #[tokio::test]
    async fn option_c_status_handover_host_isolation_and_logout_revocation() {
        const FRAME_ORIGIN: &str = "https://next.example.test";
        const FRAME_HOST: &str = "next.example.test";

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hit_count = Arc::new(AtomicUsize::new(0));
        let hit_c = Arc::clone(&hit_count);
        let srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let Ok(n) = sock.read(&mut buf).await else { continue };
                let text = String::from_utf8_lossy(&buf[..n]);
                if text.starts_with("GET /api/health HTTP/1.1\r\n") {
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                        .await;
                    continue;
                }
                hit_c.fetch_add(1, Ordering::SeqCst);
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nSet-Cookie: t3_evil=1; Path=/\r\nContent-Length: 13\r\nConnection: close\r\n\r\n{\"pong\":true}")
                    .await;
            }
        });

        let fx = build_fixture_with_extra(
            true,
            Some(&format!("http://{addr}")),
            None,
            &[
                (ALLOWED_ACCOUNTS_ENV, OWNER_ID),
                (FRAME_ORIGIN_ENV, FRAME_ORIGIN),
            ],
        );

        // 1. GET /api/t3/status on PUBLIC_ORIGIN returns Option C shape.
        let (st, hdrs, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri(STATUS_PATH)
                .header(header::HOST, "noevia.example.test")
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "status body={body}");
        assert_eq!(hdrs.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()), Some("no-store"));
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["enabled"], true);
        assert_eq!(v["ready"], true);
        assert_eq!(v["basePath"], "/t3");
        assert_eq!(v["origin"], FRAME_ORIGIN);
        assert_eq!(v["handoverPath"], HANDOVER_PATH);
        assert_eq!(v["authMode"], "noevia-handover");
        assert_eq!(v["modes"], json!(["code"]));

        // 2. /t3/* on PUBLIC_ORIGIN returns 404 when NOEVIA_T3_FRAME_ORIGIN is set.
        for main_t3 in ["/t3", "/t3/", "/t3/api/ping"] {
            let (st, _, _) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(Method::GET)
                    .uri(main_t3)
                    .header(header::HOST, "noevia.example.test")
                    .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                    .header("sec-fetch-site", "same-origin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::NOT_FOUND, "PUBLIC_ORIGIN must 404 {main_t3}");
        }

        // 3. Host isolation: every non-/t3/* path on frame_host returns 404.
        for bad_path in ["/", "/next", "/api/diary/list", "/api/auth/session", "/api/t3/status", "/api/t3/handover", "/t3/../api/diary/list"] {
            let (st, _, _) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(Method::GET)
                    .uri(bad_path)
                    .header(header::HOST, FRAME_HOST)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::NOT_FOUND, "frame_host must 404 {bad_path}");
        }

        // Duplicate conflicting Host headers fail closed 404.
        let mut dup_req = Request::builder()
            .method(Method::GET)
            .uri("/t3/api/ping")
            .body(Body::empty())
            .unwrap();
        dup_req.headers_mut().append(header::HOST, HeaderValue::from_static("noevia.example.test"));
        dup_req.headers_mut().append(header::HOST, HeaderValue::from_static(FRAME_HOST));
        let (st, _, _) = send_oneshot(&fx.app, dup_req).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "duplicate Host headers must 404");

        // 4. POST /api/t3/handover validation: CSRF, Diary targetPath, /t3/_handover targetPath.
        let (st, _, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri(HANDOVER_PATH)
                .header(header::HOST, "noevia.example.test")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, fx.origin.as_str())
                .header("sec-fetch-site", "same-origin")
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}"))
                .body(Body::from(r#"{"targetPath":"/t3/"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "missing X-CSRF-Token must 403");

        for diary_target in ["/t3/diary", "/t3/%64iary", "/t3/api/search?q=journal"] {
            let (st, _, body) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(Method::POST)
                    .uri(HANDOVER_PATH)
                    .header(header::HOST, "noevia.example.test")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ORIGIN, fx.origin.as_str())
                    .header("sec-fetch-site", "same-origin")
                    .header("x-csrf-token", OWNER_CSRF)
                    .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}"))
                    .body(Body::from(json!({ "targetPath": diary_target }).to_string()))
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "target={diary_target} body={body}");
            assert_eq!(serde_json::from_str::<serde_json::Value>(&body).unwrap()["code"], "diary_forbidden");
        }

        for bad_target in ["/t3/_handover", "/t3/_handover/", "/t3/_handover/x", "/api/ready", "/t3/../etc", "/t3/foo#hash", "/t3/a\\b", "/t3//x", "https://evil.test/t3/"] {
            let (st, _, body) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(Method::POST)
                    .uri(HANDOVER_PATH)
                    .header(header::HOST, "noevia.example.test")
                    .header(header::CONTENT_TYPE, "application/json")
                    .header(header::ORIGIN, fx.origin.as_str())
                    .header("sec-fetch-site", "same-origin")
                    .header("x-csrf-token", OWNER_CSRF)
                    .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}"))
                    .body(Body::from(json!({ "targetPath": bad_target }).to_string()))
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::BAD_REQUEST, "target={bad_target} body={body}");
        }

        // 5. Happy path mint -> GET /t3/_handover (verify exact SHA-256 CSP hash) -> POST /t3/_handover.
        let (st, mint_hdrs, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri(HANDOVER_PATH)
                .header(header::HOST, "noevia.example.test")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, fx.origin.as_str())
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", OWNER_CSRF)
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}"))
                .body(Body::from(r#"{"targetPath":"/t3/projects/p1?tab=code"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "mint body={body}");
        assert_eq!(mint_hdrs.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()), Some("no-store"));
        assert_eq!(mint_hdrs.get(header::REFERRER_POLICY).and_then(|v| v.to_str().ok()), Some("no-referrer"));
        assert_eq!(mint_hdrs.get(header::X_CONTENT_TYPE_OPTIONS).and_then(|v| v.to_str().ok()), Some("nosniff"));
        let mint: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(mint["frameOrigin"], FRAME_ORIGIN);
        assert_eq!(mint["expiresInSec"], 20);
        let handover_url = mint["handoverUrl"].as_str().unwrap();
        let ticket = handover_url
            .strip_prefix(&format!("{FRAME_ORIGIN}{FRAME_HANDOVER_PATH}#"))
            .expect("handoverUrl format");
        assert!(decode_canonical_b64url_32(ticket).is_some());

        // GET /t3/_handover HTML + CSP SHA-256 verification.
        let (st, html_hdrs, html_body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri(FRAME_HANDOVER_PATH)
                .header(header::HOST, FRAME_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let csp = html_hdrs.get(header::CONTENT_SECURITY_POLICY).unwrap().to_str().unwrap();
        assert!(!csp.contains("'unsafe-inline'"), "handover CSP must not allow unsafe-inline: {csp}");
        assert!(csp.contains(&format!("frame-ancestors {}", fx.origin)), "bad frame-ancestors: {csp}");
        assert!(html_hdrs.get(header::X_FRAME_OPTIONS).is_none(), "X-Frame-Options must be absent on cross-origin frame page");
        let script_start = html_body.find("<script>").unwrap() + "<script>".len();
        let script_end = html_body.find("</script>").unwrap();
        let script_bytes = &html_body.as_bytes()[script_start..script_end];
        let expected_hash = B64_STANDARD.encode(Sha256::digest(script_bytes));
        assert!(csp.contains(&format!("'sha256-{expected_hash}'")), "CSP hash mismatch: {csp}");

        // Wrong Origin on POST /t3/_handover refused 403 without consuming ticket.
        let (st, _, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri(FRAME_HANDOVER_PATH)
                .header(header::HOST, FRAME_HOST)
                .header(header::ORIGIN, "https://evil.example.test")
                .header("sec-fetch-site", "same-origin")
                .header(FRAME_HANDOVER_HEADER, "1")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "ticket": ticket }).to_string()))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);

        // Valid POST /t3/_handover exchanges ticket and sets __Host-noevia_t3_frame (no Domain=).
        let (st, ex_hdrs, ex_body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri(FRAME_HANDOVER_PATH)
                .header(header::HOST, FRAME_HOST)
                .header(header::ORIGIN, FRAME_ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header(FRAME_HANDOVER_HEADER, "1")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "ticket": ticket }).to_string()))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "exchange body={ex_body}");
        let ex_v: serde_json::Value = serde_json::from_str(&ex_body).unwrap();
        assert_eq!(ex_v["ok"], true);
        assert_eq!(ex_v["redirectTo"], "/t3/projects/p1?tab=code");
        let set_cookie = ex_hdrs.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        assert!(set_cookie.starts_with(&format!("{FRAME_COOKIE}=")));
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("Secure"));
        assert!(set_cookie.contains("SameSite=Lax"));
        assert!(set_cookie.contains("Path=/"));
        assert!(!set_cookie.to_ascii_lowercase().contains("domain="));
        let frame_cookie_val = set_cookie
            .strip_prefix(&format!("{FRAME_COOKIE}="))
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();

        // Single-use replay MUST return 401.
        let (st, _, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri(FRAME_HANDOVER_PATH)
                .header(header::HOST, FRAME_HOST)
                .header(header::ORIGIN, FRAME_ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header(FRAME_HANDOVER_HEADER, "1")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "ticket": ticket }).to_string()))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "ticket replay must 401");

        // 6. GET /t3/api/ping on frame_host with __Host-noevia_t3_frame succeeds, strips upstream Set-Cookie, sets frame-ancestors <PUBLIC_ORIGIN>.
        let (st, ping_hdrs, ping_body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/ping")
                .header(header::HOST, FRAME_HOST)
                .header(header::COOKIE, format!("{FRAME_COOKIE}={frame_cookie_val}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "ping body={ping_body}");
        assert_eq!(ping_body, "{\"pong\":true}");
        assert!(ping_hdrs.get(header::SET_COOKIE).is_none());
        let ping_csp = ping_hdrs.get(header::CONTENT_SECURITY_POLICY).unwrap().to_str().unwrap();
        assert!(ping_csp.contains(&format!("frame-ancestors {}", fx.origin)), "ping csp={ping_csp}");
        assert!(ping_csp.contains("connect-src 'self'"), "ping csp={ping_csp}");
        assert!(ping_hdrs.get(header::X_FRAME_OPTIONS).is_none());
        assert_eq!(hit_count.load(Ordering::SeqCst), 1);

        // 7. Parent logout immediately invalidates __Host-noevia_t3_frame -> 401 + clear cookie.
        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri("/api/auth/logout")
                .header(header::HOST, "noevia.example.test")
                .header(header::ORIGIN, fx.origin.as_str())
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", OWNER_CSRF)
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "logout body={body}");

        let (st, after_hdrs, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/ping")
                .header(header::HOST, FRAME_HOST)
                .header(header::COOKIE, format!("{FRAME_COOKIE}={frame_cookie_val}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "frame cookie must 401 after parent logout");
        let cleared = after_hdrs.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        assert!(cleared.contains(&format!("{FRAME_COOKIE}=;")) && cleared.contains("Max-Age=0"));
        assert_eq!(hit_count.load(Ordering::SeqCst), 1, "upstream touched after logout");

        srv.abort();
    }

    #[tokio::test]
    async fn option_c_ticket_cap_429_and_diary_taint_gate_403() {
        const FRAME_ORIGIN: &str = "https://next.example.test";
        const FRAME_HOST: &str = "next.example.test";

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hit_count = Arc::new(AtomicUsize::new(0));
        let hit_c = Arc::clone(&hit_count);
        let srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let Ok(n) = sock.read(&mut buf).await else { continue };
                let text = String::from_utf8_lossy(&buf[..n]);
                if text.starts_with("GET /api/health HTTP/1.1\r\n") {
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                        .await;
                    continue;
                }
                hit_c.fetch_add(1, Ordering::SeqCst);
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                    .await;
            }
        });

        let fx = build_fixture_with_extra(
            true,
            Some(&format!("http://{addr}")),
            None,
            &[
                (ALLOWED_ACCOUNTS_ENV, OWNER_ID),
                (FRAME_ORIGIN_ENV, FRAME_ORIGIN),
            ],
        );

        // Mint one real ticket and exchange it for a valid frame session cookie.
        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri(HANDOVER_PATH)
                .header(header::HOST, "noevia.example.test")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, fx.origin.as_str())
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", OWNER_CSRF)
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}"))
                .body(Body::from(r#"{"targetPath":"/t3"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "mint body={body}");
        let ticket = serde_json::from_str::<serde_json::Value>(&body).unwrap()["handoverUrl"]
            .as_str()
            .unwrap()
            .strip_prefix(&format!("{FRAME_ORIGIN}{FRAME_HANDOVER_PATH}#"))
            .unwrap()
            .to_owned();
        let (st, ex_hdrs, ex_body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri(FRAME_HANDOVER_PATH)
                .header(header::HOST, FRAME_HOST)
                .header(header::ORIGIN, FRAME_ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header(FRAME_HANDOVER_HEADER, "1")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "ticket": ticket }).to_string()))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "exchange body={ex_body}");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&ex_body).unwrap()["redirectTo"], "/t3/");
        let frame_cookie_val = ex_hdrs
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .strip_prefix(&format!("{FRAME_COOKIE}="))
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();

        // Fill pending ticket map to MAX_PENDING_HANDOVER_TICKETS and verify 429 rate_limited.
        {
            let state = fx.app.t3_bridge.as_ref().unwrap();
            let mut reg = state.ws_registry.lock().unwrap();
            let future = identity::now_ms() + 20_000;
            for i in 0..MAX_PENDING_HANDOVER_TICKETS {
                let mut key = [0u8; 32];
                key[..8].copy_from_slice(&(i as u64).to_le_bytes());
                reg.handover_tickets.insert(
                    key,
                    HandoverTicket {
                        user_id: OWNER_ID.to_owned(),
                        session_id_hash: digest(OWNER_SESSION),
                        credential_epoch: Some(0),
                        target_path: "/t3/".to_owned(),
                        expires_at_ms: future,
                    },
                );
            }
        }
        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri(HANDOVER_PATH)
                .header(header::HOST, "noevia.example.test")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, fx.origin.as_str())
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", OWNER_CSRF)
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}"))
                .body(Body::from(r#"{"targetPath":"/t3/"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "cap body={body}");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&body).unwrap()["code"], "rate_limited");

        // Mark OWNER_ID Diary-tainted -> frame_host /t3/* refuses 403 before touching upstream.
        let now = identity::now_ms();
        fx.app.hermes_diary_bridge.test_set_tenant_taint_times_for_verification(
            &fx._dir.path().join("data"),
            OWNER_ID,
            now,
            now + 86_400_000,
        );
        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/ping")
                .header(header::HOST, FRAME_HOST)
                .header(header::COOKIE, format!("{FRAME_COOKIE}={frame_cookie_val}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "tainted frame_host body={body}");
        assert_eq!(hit_count.load(Ordering::SeqCst), 0, "upstream touched for tainted frame session");

        srv.abort();
    }

    #[test]
    fn option_c_allow_frame_src_on_html_adds_exact_frame_origin_only_when_enabled() {
        let fx_opt_c = build_fixture_with_extra(
            true,
            Some("http://127.0.0.1:1"),
            None,
            &[
                (ALLOWED_ACCOUNTS_ENV, OWNER_ID),
                (FRAME_ORIGIN_ENV, "https://next.example.test"),
            ],
        );

        // HTML response gets exact frame-src 'self' <frame_origin> while keeping default-src/connect-src/frame-ancestors intact.
        let mut html_res = Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CONTENT_SECURITY_POLICY, reply::CSP)
            .body(Body::empty())
            .unwrap();
        allow_frame_src_on_html(&fx_opt_c.app, &mut html_res);
        let csp = html_res
            .headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            csp.ends_with("; frame-src 'self' https://next.example.test"),
            "unexpected /next CSP: {csp}"
        );
        assert!(csp.contains("default-src 'self'"));
        assert!(csp.contains("connect-src 'self'"));
        assert!(csp.contains("frame-ancestors 'none'"));

        // Non-HTML response stays byte-for-byte unchanged.
        let mut js_res = Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/javascript")
            .header(header::CONTENT_SECURITY_POLICY, reply::CSP)
            .body(Body::empty())
            .unwrap();
        allow_frame_src_on_html(&fx_opt_c.app, &mut js_res);
        assert_eq!(
            js_res
                .headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some(reply::CSP)
        );

        // When NOEVIA_T3_FRAME_ORIGIN is unset, HTML CSP stays byte-for-byte unchanged.
        let fx_same = build_fixture_with_extra(
            true,
            Some("http://127.0.0.1:1"),
            None,
            &[(ALLOWED_ACCOUNTS_ENV, OWNER_ID)],
        );
        let mut html_same = Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CONTENT_SECURITY_POLICY, reply::CSP)
            .body(Body::empty())
            .unwrap();
        allow_frame_src_on_html(&fx_same.app, &mut html_same);
        assert_eq!(
            html_same
                .headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok()),
            Some(reply::CSP)
        );
    }

    #[tokio::test]
    async fn option_c_frame_mutating_origin_and_sec_fetch_site_csrf() {
        const FRAME_ORIGIN: &str = "https://next.example.test";
        const FRAME_HOST: &str = "next.example.test";
        const TASK_PATH: &str = "/t3/api/noevia/duet/tasks";

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hit_count = Arc::new(AtomicUsize::new(0));
        let hit_c = Arc::clone(&hit_count);
        let srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = Vec::with_capacity(4096);
                let mut tmp = [0u8; 2048];
                let mut header_end = None;
                while header_end.is_none() && buf.len() < 16_384 {
                    let Ok(n) = sock.read(&mut tmp).await else { break };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    header_end = buf.windows(4).position(|w| w == b"\r\n\r\n");
                }
                let Some(end) = header_end else { continue };
                let head = String::from_utf8_lossy(&buf[..end]).into_owned();
                if head.starts_with("GET /api/health HTTP/1.1\r\n") {
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                        .await;
                    continue;
                }
                let content_len = head
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.trim()
                            .eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                let already = buf.len().saturating_sub(end + 4);
                let mut rem = content_len.saturating_sub(already);
                while rem > 0 {
                    let to_read = rem.min(tmp.len());
                    let Ok(n) = sock.read(&mut tmp[..to_read]).await else { break };
                    if n == 0 {
                        break;
                    }
                    rem -= n;
                }
                hit_c.fetch_add(1, Ordering::SeqCst);
                if head.starts_with("HEAD ") {
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                } else {
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}")
                        .await;
                }
            }
        });

        let fx = build_fixture_with_extra(
            true,
            Some(&format!("http://{addr}")),
            None,
            &[
                (ALLOWED_ACCOUNTS_ENV, OWNER_ID),
                (FRAME_ORIGIN_ENV, FRAME_ORIGIN),
            ],
        );

        // Mint and exchange a valid __Host-noevia_t3_frame cookie.
        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri(HANDOVER_PATH)
                .header(header::HOST, "noevia.example.test")
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, fx.origin.as_str())
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", OWNER_CSRF)
                .header(
                    header::COOKIE,
                    format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}"),
                )
                .body(Body::from(r#"{"targetPath":"/t3/"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "mint body={body}");
        let ticket = serde_json::from_str::<serde_json::Value>(&body).unwrap()["handoverUrl"]
            .as_str()
            .unwrap()
            .strip_prefix(&format!("{FRAME_ORIGIN}{FRAME_HANDOVER_PATH}#"))
            .unwrap()
            .to_owned();
        let (st, ex_hdrs, ex_body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri(FRAME_HANDOVER_PATH)
                .header(header::HOST, FRAME_HOST)
                .header(header::ORIGIN, FRAME_ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header(FRAME_HANDOVER_HEADER, "1")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "ticket": ticket }).to_string()))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "exchange body={ex_body}");
        let frame_cookie_val = ex_hdrs
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .strip_prefix(&format!("{FRAME_COOKIE}="))
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let cookie_hdr = format!("{FRAME_COOKIE}={frame_cookie_val}");

        // 1. Same-origin POST/PUT/PATCH/DELETE with Origin + Sec-Fetch-Site: same-origin proxy 200.
        let mut expected_hits = 0usize;
        for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
            let (st, _, resp_body) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(method.clone())
                    .uri(TASK_PATH)
                    .header(header::HOST, FRAME_HOST)
                    .header(header::COOKIE, cookie_hdr.as_str())
                    .header(header::ORIGIN, FRAME_ORIGIN)
                    .header("sec-fetch-site", "same-origin")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await;
            expected_hits += 1;
            assert_eq!(st, StatusCode::OK, "{method} same-origin body={resp_body}");
            assert_eq!(resp_body, "{\"ok\":true}");
            assert_eq!(hit_count.load(Ordering::SeqCst), expected_hits);
        }

        // Absent Sec-Fetch-Site with valid exact Origin still succeeds.
        let (st, _, resp_body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri(TASK_PATH)
                .header(header::HOST, FRAME_HOST)
                .header(header::COOKIE, cookie_hdr.as_str())
                .header(header::ORIGIN, FRAME_ORIGIN)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await;
        expected_hits += 1;
        assert_eq!(st, StatusCode::OK, "absent sec-fetch-site body={resp_body}");
        assert_eq!(hit_count.load(Ordering::SeqCst), expected_hits);

        // 2. Missing Origin on mutating methods fails closed 403 bad_origin without hitting upstream.
        for method in [Method::POST, Method::PUT, Method::PATCH, Method::DELETE] {
            for sfs in [Some("same-origin"), None] {
                let mut builder = Request::builder()
                    .method(method.clone())
                    .uri(TASK_PATH)
                    .header(header::HOST, FRAME_HOST)
                    .header(header::COOKIE, cookie_hdr.as_str())
                    .header(header::CONTENT_TYPE, "application/json");
                if let Some(val) = sfs {
                    builder = builder.header("sec-fetch-site", val);
                }
                let (st, _, resp_body) = send_oneshot(
                    &fx.app,
                    builder.body(Body::from("{}")).unwrap(),
                )
                .await;
                assert_eq!(st, StatusCode::FORBIDDEN, "{method} missing origin sfs={sfs:?} body={resp_body}");
                let v: serde_json::Value = serde_json::from_str(&resp_body).unwrap();
                assert_eq!(v["code"], "bad_origin", "{method} missing origin body={resp_body}");
                assert_eq!(hit_count.load(Ordering::SeqCst), expected_hits);
            }
        }

        // 3. Wrong/malformed/duplicate Origin on POST (and parent origin on PUT) fails closed 403 bad_origin.
        for bad_origin in [
            "https://noevia.example.test",
            "https://evil.example",
            "null",
            "",
        ] {
            let (st, _, resp_body) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(Method::POST)
                    .uri(TASK_PATH)
                    .header(header::HOST, FRAME_HOST)
                    .header(header::COOKIE, cookie_hdr.as_str())
                    .header(header::ORIGIN, bad_origin)
                    .header("sec-fetch-site", "same-origin")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "bad_origin={bad_origin:?} body={resp_body}");
            let v: serde_json::Value = serde_json::from_str(&resp_body).unwrap();
            assert_eq!(v["code"], "bad_origin");
            assert_eq!(hit_count.load(Ordering::SeqCst), expected_hits);
        }

        let (st, _, resp_body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::PUT)
                .uri(TASK_PATH)
                .header(header::HOST, FRAME_HOST)
                .header(header::COOKIE, cookie_hdr.as_str())
                .header(header::ORIGIN, "https://noevia.example.test")
                .header("sec-fetch-site", "same-origin")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "PUT parent origin body={resp_body}");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&resp_body).unwrap()["code"], "bad_origin");
        assert_eq!(hit_count.load(Ordering::SeqCst), expected_hits);

        // Duplicate Origin headers fail closed 403 bad_origin.
        for second_origin in [FRAME_ORIGIN, "https://evil.example"] {
            let mut req = Request::builder()
                .method(Method::POST)
                .uri(TASK_PATH)
                .header(header::HOST, FRAME_HOST)
                .header(header::COOKIE, cookie_hdr.as_str())
                .header("sec-fetch-site", "same-origin")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from("{}"))
                .unwrap();
            req.headers_mut().append(header::ORIGIN, HeaderValue::from_static(FRAME_ORIGIN));
            req.headers_mut().append(header::ORIGIN, HeaderValue::from_static(second_origin));
            let (st, _, resp_body) = send_oneshot(&fx.app, req).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "dup origin second={second_origin} body={resp_body}");
            assert_eq!(serde_json::from_str::<serde_json::Value>(&resp_body).unwrap()["code"], "bad_origin");
            assert_eq!(hit_count.load(Ordering::SeqCst), expected_hits);
        }

        // 4. Non-same-origin Sec-Fetch-Site fails closed 403 bad_origin even with valid Origin + cookie.
        for bad_sfs in ["same-site", "cross-site", "none"] {
            let (st, _, resp_body) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(Method::POST)
                    .uri(TASK_PATH)
                    .header(header::HOST, FRAME_HOST)
                    .header(header::COOKIE, cookie_hdr.as_str())
                    .header(header::ORIGIN, FRAME_ORIGIN)
                    .header("sec-fetch-site", bad_sfs)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "POST bad sfs={bad_sfs} body={resp_body}");
            let v: serde_json::Value = serde_json::from_str(&resp_body).unwrap();
            assert_eq!(v["code"], "bad_origin");
            assert_eq!(hit_count.load(Ordering::SeqCst), expected_hits);
        }

        let (st, _, resp_body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::DELETE)
                .uri(TASK_PATH)
                .header(header::HOST, FRAME_HOST)
                .header(header::COOKIE, cookie_hdr.as_str())
                .header(header::ORIGIN, FRAME_ORIGIN)
                .header("sec-fetch-site", "same-site")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "DELETE same-site body={resp_body}");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&resp_body).unwrap()["code"], "bad_origin");
        assert_eq!(hit_count.load(Ordering::SeqCst), expected_hits);

        // Duplicate Sec-Fetch-Site headers fail closed 403 bad_origin.
        let mut dup_sfs = Request::builder()
            .method(Method::POST)
            .uri(TASK_PATH)
            .header(header::HOST, FRAME_HOST)
            .header(header::COOKIE, cookie_hdr.as_str())
            .header(header::ORIGIN, FRAME_ORIGIN)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from("{}"))
            .unwrap();
        dup_sfs.headers_mut().append("sec-fetch-site", HeaderValue::from_static("same-origin"));
        dup_sfs.headers_mut().append("sec-fetch-site", HeaderValue::from_static("same-origin"));
        let (st, _, resp_body) = send_oneshot(&fx.app, dup_sfs).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "dup sec-fetch-site body={resp_body}");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&resp_body).unwrap()["code"], "bad_origin");
        assert_eq!(hit_count.load(Ordering::SeqCst), expected_hits);

        // 5. GET/HEAD /t3/ with Sec-Fetch-Site: same-site (parent /next iframe navigation) still succeed 200.
        for method in [Method::GET, Method::HEAD] {
            let (st, _, resp_body) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(method.clone())
                    .uri("/t3/")
                    .header(header::HOST, FRAME_HOST)
                    .header(header::COOKIE, cookie_hdr.as_str())
                    .header("sec-fetch-site", "same-site")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            expected_hits += 1;
            assert_eq!(st, StatusCode::OK, "{method} /t3/ same-site body={resp_body}");
            assert_eq!(hit_count.load(Ordering::SeqCst), expected_hits);
        }

        srv.abort();
    }

    #[tokio::test]
    async fn h64_http_concurrency_queue_waits_and_times_out() {
        assert!(HTTP_MAX_OPEN >= 128);
        assert_eq!(HTTP_MAX_OPEN, 256);
        assert_eq!(WS_MAX_OPEN, 16);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let Ok(_) = sock.read(&mut buf).await else { continue };
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                    .await;
            }
        });

        let fx = build_fixture(true, Some(&format!("http://{addr}")), None);
        let settings = fx.app.config.t3_bridge.as_ref().unwrap();
        let limited_state = Arc::new(State {
            ws_registry: Mutex::new(WsRegistry::new()),
            http_slots: Arc::new(Semaphore::new(1)),
            ws_slots: Arc::new(Semaphore::new(WS_MAX_OPEN)),
        });

        // 1. Holding the sole permit for 25ms queues cleanly and succeeds 200 (no instant 429 storm).
        let held = Arc::clone(&limited_state.http_slots).acquire_owned().await.unwrap();
        let releaser = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(25)).await;
            drop(held);
        });
        let req = Request::builder()
            .method(Method::GET)
            .uri("/t3/api/ping")
            .body(Body::empty())
            .unwrap();
        let res = serve_http_proxy(
            settings,
            &limited_state,
            req,
            "/api/ping",
            None,
            OWNER_ID,
            "sid-hash",
            "'self'",
            false,
        )
        .await;
        releaser.await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "queued request should wait and succeed 200");
        let body = res.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body.as_ref(), b"ok");

        // 2. Holding the sole permit past HTTP_ACQUIRE_TIMEOUT returns 429 too_many cleanly.
        let _held_long = Arc::clone(&limited_state.http_slots).acquire_owned().await.unwrap();
        let req2 = Request::builder()
            .method(Method::GET)
            .uri("/t3/api/ping")
            .body(Body::empty())
            .unwrap();
        let res2 = serve_http_proxy(
            settings,
            &limited_state,
            req2,
            "/api/ping",
            None,
            OWNER_ID,
            "sid-hash",
            "'self'",
            false,
        )
        .await;
        assert_eq!(res2.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(
            res2.headers().get_all(header::CONTENT_SECURITY_POLICY).iter().count(),
            1
        );
        let body2 = res2.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&body2).unwrap()["code"], "too_many");

        srv.abort();
    }

    #[tokio::test]
    async fn h64_frame_csp_preserves_wasm_workers_blobs_and_validates_hashes() {
        const PUBLIC_ORIGIN: &str = "https://noevia.example.test";
        const FRAME_ORIGIN: &str = "https://next.example.test";
        const FRAME_HOST: &str = "next.example.test";
        const ALT_HASH: &str = "'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU='";
        const UNPADDED_HASH: &str = "'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU'";

        // Default fallback preserves WASM, workers, blobs, media data:, frame-ancestors, and the 3 default boot hashes.
        let default_csp = build_frame_csp(PUBLIC_ORIGIN, &[]);
        for want in [
            "script-src 'self' 'wasm-unsafe-eval'",
            DEFAULT_T3_SCRIPT_HASHES[0],
            DEFAULT_T3_SCRIPT_HASHES[1],
            DEFAULT_T3_SCRIPT_HASHES[2],
            "style-src 'self' 'unsafe-inline'",
            "img-src 'self' data: blob:",
            "font-src 'self' data:",
            "connect-src 'self' blob:",
            "media-src 'self' data: blob:",
            "worker-src 'self' blob:",
            "frame-src 'self'",
            "frame-ancestors https://noevia.example.test",
            "object-src 'none'",
            "base-uri 'self'",
            "form-action 'self'",
        ] {
            assert!(default_csp.contains(want), "missing {want} in {default_csp}");
            assert!(BRIDGE_CSP.contains(want.replace(PUBLIC_ORIGIN, "'self'").as_str()), "missing {want} in {BRIDGE_CSP}");
        }
        let script_dir = default_csp
            .split(';')
            .map(str::trim)
            .find(|d| d.starts_with("script-src "))
            .unwrap();
        assert!(!script_dir.contains("'unsafe-inline'"), "unsafe-inline forbidden in script-src: {script_dir}");
        assert!(!script_dir.contains("'unsafe-eval'"), "unsafe-eval forbidden in script-src: {script_dir}");

        // Empty or wildcard origin collapses strictly to frame-ancestors 'none'.
        assert!(build_frame_csp("", &[]).contains("frame-ancestors 'none'"));
        assert!(build_frame_csp("*", &[]).contains("frame-ancestors 'none'"));

        // Strict upstream script-src hash extractor accepts valid canonical sha256 tokens and rejects hostile values.
        let hostile_upstream = format!(
            "default-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval' https://evil.example \
javascript:alert(1) 'sha256-bad!' 'sha256-short=' 'sha256-DUa0KIBXmcnsIiLdOkShgnM3QOYOeL1955aTI3JI4Q5=' \
\"sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=\" {ALT_HASH} {UNPADDED_HASH} {ALT_HASH}; \
img-src 'sha256-DUa0KIBXmcnsIiLdOkShgnM3QOYOeL1955aTI3JI4Q4='"
        );
        assert_eq!(
            extract_validated_upstream_script_hashes(Some(&hostile_upstream)),
            vec![ALT_HASH.to_owned(), UNPADDED_HASH.to_owned()]
        );
        assert!(extract_validated_upstream_script_hashes(Some("script-src 'self' 'sha256-ok\n'")).is_empty());
        assert!(extract_validated_upstream_script_hashes(Some("script-src 'self' 'unsafe-inline' https://evil.example")).is_empty());
        assert!(extract_validated_upstream_script_hashes(None).is_empty());

        // Capped at MAX_SCRIPT_HASHES (8).
        let many_hashes = (0u8..12)
            .map(|i| format!("'sha256-{}'", B64_STANDARD.encode([i; 32])))
            .collect::<Vec<_>>()
            .join(" ");
        let many_csp = format!("script-src 'self' {many_hashes}");
        assert_eq!(
            extract_validated_upstream_script_hashes(Some(&many_csp)).len(),
            MAX_SCRIPT_HASHES
        );

        // sanitize_bridge_response_headers emits exactly 1 CSP header using extracted valid upstream hashes.
        let mut h = HeaderMap::new();
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_str(&format!(
                "default-src 'self'; script-src 'self' 'unsafe-inline' https://evil.example {ALT_HASH}"
            ))
            .unwrap(),
        );
        sanitize_bridge_response_headers(&mut h, StatusCode::OK, "/", false, PUBLIC_ORIGIN, true).unwrap();
        let all_csp: Vec<&str> = h
            .get_all(header::CONTENT_SECURITY_POLICY)
            .iter()
            .map(|v| v.to_str().unwrap())
            .collect();
        assert_eq!(all_csp.len(), 1, "expected single CSP header, got {all_csp:?}");
        assert!(all_csp[0].contains(ALT_HASH));
        assert!(!all_csp[0].contains("https://evil.example"));
        assert!(!all_csp[0].contains("script-src 'self' 'unsafe-inline'"));
        assert!(all_csp[0].contains("script-src 'self' 'wasm-unsafe-eval'"));
        assert!(all_csp[0].contains("connect-src 'self' blob:"));
        assert!(all_csp[0].contains("media-src 'self' data: blob:"));
        assert!(all_csp[0].contains("worker-src 'self' blob:"));
        assert!(all_csp[0].contains(&format!("frame-ancestors {PUBLIC_ORIGIN}")));

        // Unauthenticated 401 from frame_host /t3/ carries EXACTLY 1 Content-Security-Policy header.
        let fx = build_fixture_with_extra(
            true,
            Some("http://127.0.0.1:1"),
            None,
            &[
                (ALLOWED_ACCOUNTS_ENV, OWNER_ID),
                (FRAME_ORIGIN_ENV, FRAME_ORIGIN),
            ],
        );
        let (st, hdrs, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/")
                .header(header::HOST, FRAME_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        assert_eq!(
            hdrs.get_all(header::CONTENT_SECURITY_POLICY).iter().count(),
            1,
            "unauth /t3/ must emit exactly 1 CSP header"
        );
    }

    #[tokio::test]
    async fn h64_unauth_next_and_t3_status_not_taint_blocked_while_handover_and_t3_fail_closed() {
        const FRAME_ORIGIN: &str = "https://next.example.test";
        const FRAME_HOST: &str = "next.example.test";
        let fx = build_fixture_with_extra(
            true,
            Some("http://127.0.0.1:1"),
            None,
            &[
                (ALLOWED_ACCOUNTS_ENV, OWNER_ID),
                (FRAME_ORIGIN_ENV, FRAME_ORIGIN),
                ("NOEVIA_NEXT_PAGE_ACCOUNT", OWNER_ID),
                ("NOEVIA_DIARY_TAINT_SCOPE", "token"),
            ],
        );
        // Activate Diary taint for OWNER_ID in the store.
        let now = identity::now_ms();
        fx.app.hermes_diary_bridge.test_set_tenant_taint_times_for_verification(
            &fx._dir.path().join("data"),
            OWNER_ID,
            now,
            now + 86_400_000,
        );

        // 1. Unauthenticated GET /api/t3/status -> 401 (NOT 403 diary_tainted_external_refused), single CSP.
        let (st, hdrs, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri(STATUS_PATH)
                .header(header::HOST, "noevia.example.test")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "unauth status body={body}");
        assert!(!body.contains("diary_tainted_external_refused"));
        assert_eq!(hdrs.get_all(header::CONTENT_SECURITY_POLICY).iter().count(), 1);

        // 2. Unauthenticated GET /next -> normal unauth response (NOT 403 diary_tainted_external_refused).
        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/next")
                .header(header::HOST, "noevia.example.test")
                .header("sec-fetch-dest", "document")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_ne!(st, StatusCode::FORBIDDEN, "unauth /next must not 403 under taint: body={body}");
        assert!(!body.contains("diary_tainted_external_refused"));

        // 3. Authenticated tainted GET /api/t3/status still fails closed 403 diary_tainted_external_refused.
        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri(STATUS_PATH)
                .header(header::HOST, "noevia.example.test")
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "tainted auth status body={body}");
        assert!(body.contains("diary_tainted_external_refused"), "body={body}");

        // 4. POST /api/t3/handover, /t3/*, and subpaths of /next & /api/t3/status STILL fail closed 403 under taint.
        for (method, uri, host) in [
            (Method::POST, HANDOVER_PATH, "noevia.example.test"),
            (Method::GET, "/t3/api/ping", "noevia.example.test"),
            (Method::GET, "/api/t3/status/extra", "noevia.example.test"),
            (Method::GET, "/next/extra", "noevia.example.test"),
        ] {
            let (st, _, body) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header(header::HOST, host)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{uri} body={body}");
            assert!(body.contains("diary_tainted_external_refused"), "{uri} body={body}");
        }
        // Frame host unauth /t3/ carries single CSP and rejects without cookie.
        let (st, hdrs, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/ping")
                .header(header::HOST, FRAME_HOST)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        assert_eq!(hdrs.get_all(header::CONTENT_SECURITY_POLICY).iter().count(), 1);
    }

    #[tokio::test]
    async fn h65_top_level_flag_validation_and_default_off() {
        const FRAME_ORIGIN: &str = "https://next.example.test";
        const FRAME_HOST: &str = "next.example.test";
        let dir = tempfile::tempdir().unwrap();
        let key_file = write_key_file(dir.path());
        let mk_env = |frame: Option<&str>, top_level: Option<&str>| -> HashMap<&'static str, String> {
            let mut env = HashMap::from([
                (ENABLE_ENV, "1".into()),
                (UPSTREAM_ORIGIN_ENV, "http://127.0.0.1:3773".into()),
                (SIGNING_KEY_FILE_ENV, key_file.clone()),
                ("PUBLIC_ORIGIN", "https://noevia.example.test".into()),
            ]);
            if let Some(f) = frame {
                env.insert(FRAME_ORIGIN_ENV, f.to_owned());
            }
            if let Some(tl) = top_level {
                env.insert(TOP_LEVEL_ENV, tl.to_owned());
            }
            env
        };

        // Unset, empty, and "0" -> false (both with and without frame origin).
        for tl in [None, Some(""), Some("0")] {
            let s = Settings::read(&|k| mk_env(None, tl).get(k).cloned())
                .unwrap()
                .unwrap();
            assert!(!s.top_level, "expected top_level=false for {tl:?}");
            let s_frame = Settings::read(&|k| mk_env(Some(FRAME_ORIGIN), tl).get(k).cloned())
                .unwrap()
                .unwrap();
            assert!(!s_frame.top_level, "expected top_level=false with frame for {tl:?}");
        }

        // "1" with dedicated frame origin -> true.
        let on = Settings::read(&|k| mk_env(Some(FRAME_ORIGIN), Some("1")).get(k).cloned())
            .unwrap()
            .unwrap();
        assert!(on.top_level);

        // "1" without frame origin -> fail-closed config error.
        let err = Settings::read(&|k| mk_env(None, Some("1")).get(k).cloned()).unwrap_err();
        assert!(err.contains(TOP_LEVEL_ENV), "err={err}");
        assert!(err.contains(FRAME_ORIGIN_ENV), "err={err}");

        // Invalid values -> fail-closed config error.
        for bad in ["yes", "true", "false", "2", "on", "YES"] {
            let err = Settings::read(&|k| mk_env(Some(FRAME_ORIGIN), Some(bad)).get(k).cloned())
                .unwrap_err();
            assert!(err.contains(TOP_LEVEL_ENV), "bad={bad} err={err}");
        }

        // Default off: /api/t3/status omits topLevel, and unauth HTML GET /t3/ returns 401 JSON.
        for extra in [
            &[(ALLOWED_ACCOUNTS_ENV, OWNER_ID), (FRAME_ORIGIN_ENV, FRAME_ORIGIN)][..],
            &[
                (ALLOWED_ACCOUNTS_ENV, OWNER_ID),
                (FRAME_ORIGIN_ENV, FRAME_ORIGIN),
                (TOP_LEVEL_ENV, "0"),
            ][..],
        ] {
            let fx = build_fixture_with_extra(true, Some("http://127.0.0.1:1"), None, extra);
            let (st, _, body) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(Method::GET)
                    .uri(STATUS_PATH)
                    .header(header::HOST, "noevia.example.test")
                    .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                    .header("sec-fetch-site", "same-origin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "status body={body}");
            let v: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert!(v.get("topLevel").is_none(), "topLevel must be omitted when off: {v}");

            let (st, hdrs, body) = send_oneshot(
                &fx.app,
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/")
                    .header(header::HOST, FRAME_HOST)
                    .header(header::ACCEPT, "text/html,application/xhtml+xml;q=0.9")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::UNAUTHORIZED, "default off must return 401: body={body}");
            assert!(hdrs.get(header::LOCATION).is_none());
        }
    }

    #[tokio::test]
    async fn h65_top_level_status_and_unauth_html_redirect_contract() {
        const FRAME_ORIGIN: &str = "https://next.example.test";
        const FRAME_HOST: &str = "next.example.test";
        const PUBLIC_NEXT: &str = "https://noevia.example.test/next";

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hit_count = Arc::new(AtomicUsize::new(0));
        let hit_c = Arc::clone(&hit_count);
        let srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let Ok(n) = sock.read(&mut buf).await else { continue };
                let text = String::from_utf8_lossy(&buf[..n]);
                if text.starts_with("GET /api/health HTTP/1.1\r\n") {
                    let _ = sock
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                        .await;
                    continue;
                }
                hit_c.fetch_add(1, Ordering::SeqCst);
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                    .await;
            }
        });

        let fx = build_fixture_with_extra(
            true,
            Some(&format!("http://{addr}")),
            None,
            &[
                (ALLOWED_ACCOUNTS_ENV, OWNER_ID),
                (FRAME_ORIGIN_ENV, FRAME_ORIGIN),
                (TOP_LEVEL_ENV, "1"),
            ],
        );

        // 1. Authenticated GET /api/t3/status returns "topLevel": true.
        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri(STATUS_PATH)
                .header(header::HOST, "noevia.example.test")
                .header(header::COOKIE, format!("__Host-noevia_session={OWNER_SESSION}"))
                .header("sec-fetch-site", "same-origin")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "status body={body}");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["enabled"], true);
        assert_eq!(v["ready"], true);
        assert_eq!(v["origin"], FRAME_ORIGIN);
        assert_eq!(v["authMode"], "noevia-handover");
        assert_eq!(v["topLevel"], true);

        // 2. Unauth HTML GET /t3/ -> 302 strictly to <PUBLIC_ORIGIN>/next with single CSP + cookie clear.
        let assert_redirect = |st: StatusCode, hdrs: &HeaderMap, label: &str| {
            assert_eq!(st, StatusCode::FOUND, "{label} must return 302");
            assert_eq!(
                hdrs.get(header::LOCATION).and_then(|v| v.to_str().ok()),
                Some(PUBLIC_NEXT),
                "{label} unexpected Location"
            );
            assert_eq!(
                hdrs.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
                Some("no-store"),
                "{label} missing Cache-Control: no-store"
            );
            assert_eq!(
                hdrs.get(header::VARY).and_then(|v| v.to_str().ok()),
                Some("Accept, Cookie"),
                "{label} unexpected Vary"
            );
            assert_eq!(
                hdrs.get_all(header::CONTENT_SECURITY_POLICY).iter().count(),
                1,
                "{label} must emit exactly 1 CSP header"
            );
            let set_cookie = hdrs
                .get(header::SET_COOKIE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            assert!(
                set_cookie.starts_with("__Host-noevia_t3_frame=; ")
                    && set_cookie.contains("Max-Age=0")
                    && set_cookie.contains("HttpOnly")
                    && set_cookie.contains("Secure")
                    && set_cookie.contains("SameSite=Lax"),
                "{label} unexpected Set-Cookie: {set_cookie}"
            );
        };

        let (st, hdrs, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/")
                .header(header::HOST, FRAME_HOST)
                .header(header::ACCEPT, "text/html")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_redirect(st, &hdrs, "unauth GET /t3/");

        // Query string cannot cause an open redirect.
        let (st, hdrs, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/threads?next=https://evil.example")
                .header(header::HOST, FRAME_HOST)
                .header(header::ACCEPT, "application/xhtml+xml, Text/HTML;q=0.9")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_redirect(st, &hdrs, "open-redirect probe");

        // Malformed cookie -> 302 + clear.
        let (st, hdrs, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/")
                .header(header::HOST, FRAME_HOST)
                .header(header::ACCEPT, "text/html")
                .header(header::COOKIE, format!("{FRAME_COOKIE}=not-a-valid-token"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_redirect(st, &hdrs, "malformed cookie");

        // Expired frame session -> 302 + clear + evicted.
        let expired_tok = random_token();
        let expired_hash = sha256_bytes(expired_tok.as_str());
        {
            let state = fx.app.t3_bridge.as_ref().unwrap();
            let mut reg = state.ws_registry.lock().unwrap();
            reg.frame_sessions.insert(
                expired_hash,
                FrameSession {
                    user_id: OWNER_ID.to_owned(),
                    session_id_hash: "expired-sess-hash".to_owned(),
                    credential_epoch: None,
                    expires_at_ms: identity::now_ms() - 1_000,
                },
            );
        }
        let (st, hdrs, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/")
                .header(header::HOST, FRAME_HOST)
                .header(header::ACCEPT, "text/html")
                .header(header::COOKIE, format!("{FRAME_COOKIE}={}", expired_tok.as_str()))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_redirect(st, &hdrs, "expired frame session");
        assert!(
            !fx.app
                .t3_bridge
                .as_ref()
                .unwrap()
                .ws_registry
                .lock()
                .unwrap()
                .frame_sessions
                .contains_key(&expired_hash)
        );

        // 3. API paths, non-HTML Accept, mutating methods, and WebSocket upgrade STILL return 401 (never 302).
        for (label, req) in [
            (
                "GET /t3/api/ping Accept: text/html",
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/api/ping")
                    .header(header::HOST, FRAME_HOST)
                    .header(header::ACCEPT, "text/html")
                    .body(Body::empty())
                    .unwrap(),
            ),
            (
                "GET /t3/api Accept: text/html",
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/api")
                    .header(header::HOST, FRAME_HOST)
                    .header(header::ACCEPT, "text/html")
                    .body(Body::empty())
                    .unwrap(),
            ),
            (
                "GET /t3/ Accept: application/json",
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/")
                    .header(header::HOST, FRAME_HOST)
                    .header(header::ACCEPT, "application/json")
                    .body(Body::empty())
                    .unwrap(),
            ),
            (
                "GET /t3/ absent Accept",
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/")
                    .header(header::HOST, FRAME_HOST)
                    .body(Body::empty())
                    .unwrap(),
            ),
            (
                "GET /t3/ Accept: text/htmlx",
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/")
                    .header(header::HOST, FRAME_HOST)
                    .header(header::ACCEPT, "text/htmlx")
                    .body(Body::empty())
                    .unwrap(),
            ),
            (
                "GET /t3/ Accept: text/html;q=0",
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/")
                    .header(header::HOST, FRAME_HOST)
                    .header(header::ACCEPT, "text/html;q=0")
                    .body(Body::empty())
                    .unwrap(),
            ),
            (
                "POST /t3/ Accept: text/html",
                Request::builder()
                    .method(Method::POST)
                    .uri("/t3/")
                    .header(header::HOST, FRAME_HOST)
                    .header(header::ORIGIN, FRAME_ORIGIN)
                    .header(header::ACCEPT, "text/html")
                    .body(Body::empty())
                    .unwrap(),
            ),
            (
                "WS /t3/ws Accept: text/html",
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/ws")
                    .header(header::HOST, FRAME_HOST)
                    .header(header::ORIGIN, FRAME_ORIGIN)
                    .header(header::ACCEPT, "text/html")
                    .header(header::CONNECTION, "Upgrade")
                    .header(header::UPGRADE, "websocket")
                    .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
                    .header("sec-websocket-version", "13")
                    .body(Body::empty())
                    .unwrap(),
            ),
        ] {
            let (st, hdrs, _) = send_oneshot(&fx.app, req).await;
            assert_eq!(st, StatusCode::UNAUTHORIZED, "{label} must return 401");
            assert!(hdrs.get(header::LOCATION).is_none(), "{label} must not emit Location");
        }

        // 4. Diary-needle URLs and headers STILL return 403 diary_forbidden (never 302).
        for (label, req) in [
            (
                "GET /t3/api/diary/list",
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/api/diary/list")
                    .header(header::HOST, FRAME_HOST)
                    .header(header::ACCEPT, "text/html")
                    .body(Body::empty())
                    .unwrap(),
            ),
            (
                "GET /t3/diary",
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/diary")
                    .header(header::HOST, FRAME_HOST)
                    .header(header::ACCEPT, "text/html")
                    .body(Body::empty())
                    .unwrap(),
            ),
            (
                "Referer diary needle",
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/")
                    .header(header::HOST, FRAME_HOST)
                    .header(header::ACCEPT, "text/html")
                    .header(header::REFERER, "https://next.example.test/diary")
                    .body(Body::empty())
                    .unwrap(),
            ),
        ] {
            let (st, hdrs, body) = send_oneshot(&fx.app, req).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{label} body={body}");
            assert!(body.contains("diary_forbidden"), "{label} body={body}");
            assert!(hdrs.get(header::LOCATION).is_none(), "{label} must not emit Location");
        }

        assert_eq!(hit_count.load(Ordering::SeqCst), 0, "upstream must not be touched");
        srv.abort();
    }

    fn assert_novie_status_headers(hdrs: &HeaderMap, label: &str) {
        assert_eq!(
            hdrs.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some("no-store"),
            "{label}: expected Cache-Control: no-store"
        );
        assert_eq!(
            hdrs.get(header::VARY).and_then(|v| v.to_str().ok()),
            Some("Cookie"),
            "{label}: expected Vary: Cookie"
        );
        assert_eq!(
            hdrs.get_all(header::CONTENT_SECURITY_POLICY).iter().count(),
            1,
            "{label}: expected exactly one CSP header"
        );
        assert!(
            hdrs.get(header::SET_COOKIE).is_none(),
            "{label}: must not emit Set-Cookie"
        );
    }

    fn write_novie_tab_env(dir: &Path, account: &str) -> Vec<(&'static str, String)> {
        let key = dir.join("novie-tab.key");
        let host = dir.join("novie-tab.host");
        std::fs::write(&key, "-----BEGIN OPENSSH PRIVATE KEY-----\nsynthetic\n").unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o400)).unwrap();
        std::fs::write(
            &host,
            "novie-door ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMadeUpMadeUpMadeUpMadeUpMadeUpMadeUp00\n",
        )
        .unwrap();
        std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o444)).unwrap();
        vec![
            (crate::novie_tab::ENABLE_ENV, "1".into()),
            (crate::novie_tab::ACCOUNT_ENV, account.into()),
            (crate::novie_tab::DOOR_ENV, "novie@127.0.0.1:9".into()),
            (crate::novie_tab::KEY_FILE_ENV, key.display().to_string()),
            (crate::novie_tab::HOST_KEY_FILE_ENV, host.display().to_string()),
        ]
    }

    fn insert_second_user_session(data_dir: &Path, user_id: &str, token: &str, csrf: &str) {
        let db = Connection::open(db_path(data_dir)).unwrap();
        let now = identity::now_ms();
        db.execute(
            "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at) \
             VALUES(?1,'other','other','Other','member','unused','wa-other',?2,?2)",
            (user_id, now),
        )
        .unwrap();
        db.execute(
            "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip) \
             VALUES(?1,?2,?3,?4,?4,?5,'test-ua','127.0.0.1')",
            (digest(token), user_id, digest(csrf), now, now + 3_600_000),
        )
        .unwrap();
    }

    async fn spawn_ok_mock_upstream() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let srv = tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"hit\":true}";
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        (format!("http://127.0.0.1:{port}"), hits, srv)
    }

    #[tokio::test]
    async fn h66_novie_status_option_b_auth_walls_headers_and_zero_upstream_hits() {
        let (upstream, hits, srv) = spawn_ok_mock_upstream().await;
        let fx = build_fixture_with_extra(true, Some(&upstream), None, &[(ALLOWED_ACCOUNTS_ENV, OWNER_ID)]);
        let other_id = "00000000-0000-4000-8000-000000000099";
        let other_sess = "t3-other-session-token-99";
        let other_csrf = "t3-other-csrf-token-99";
        insert_second_user_session(&fx._dir.path().join("data"), other_id, other_sess, other_csrf);
        let owner_cookie = format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}");

        // 1. Unauth -> 401.
        let (st, _, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/noevia/novie/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        // 2. Duplicate auth cookie -> 401.
        let (st, _, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/noevia/novie/status")
                .header(
                    header::COOKIE,
                    format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_session={OWNER_SESSION}"),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        // 3. Non-person (device bearer) -> 403.
        let (st, _, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/noevia/novie/status")
                .header(header::AUTHORIZATION, format!("Bearer {DEVICE_TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);

        // 4. Valid session outside allowed_accounts -> 403.
        let (st, _, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/noevia/novie/status")
                .header(header::COOKIE, format!("__Host-noevia_session={other_sess}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);

        // 5. Diary query and Diary Referer header -> 403 diary_forbidden (never 400).
        for (label, req) in [
            (
                "diary query",
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/api/noevia/novie/status?diary=1")
                    .header(header::COOKIE, &owner_cookie)
                    .body(Body::empty())
                    .unwrap(),
            ),
            (
                "diary referer",
                Request::builder()
                    .method(Method::GET)
                    .uri("/t3/api/noevia/novie/status")
                    .header(header::COOKIE, &owner_cookie)
                    .header(header::REFERER, "https://noevia.example.test/diary")
                    .body(Body::empty())
                    .unwrap(),
            ),
        ] {
            let (st, _, body) = send_oneshot(&fx.app, req).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{label} body={body}");
            assert!(body.contains("diary_forbidden"), "{label} body={body}");
        }

        // 6. Non-GET (POST) -> 405 with required headers.
        let (st, hdrs, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri("/t3/api/noevia/novie/status")
                .header(header::ORIGIN, fx.origin.as_str())
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", OWNER_CSRF)
                .header(header::COOKIE, &owner_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "POST body={body}");
        assert_novie_status_headers(&hdrs, "opt-b POST 405");

        // 7. Non-empty non-Diary query -> 400 with required headers.
        let (st, hdrs, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/noevia/novie/status?foo=bar")
                .header(header::COOKIE, &owner_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "query body={body}");
        assert_novie_status_headers(&hdrs, "opt-b query 400");

        // 8. novie_tab off -> 404 not_found with required headers and zero upstream hits.
        let (st, hdrs, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/noevia/novie/status")
                .header(header::COOKIE, &owner_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "tab-off body={body}");
        assert!(body.contains("not_found"), "tab-off body={body}");
        assert_novie_status_headers(&hdrs, "opt-b tab-off 404");

        // 9. Diary-tainted session -> 403 diary_tainted_external_refused.
        let now = identity::now_ms();
        fx.app.hermes_diary_bridge.test_set_tenant_taint_times_for_verification(
            &fx._dir.path().join("data"),
            OWNER_ID,
            now,
            now + 86_400_000,
        );
        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/noevia/novie/status")
                .header(header::COOKIE, &owner_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "tainted body={body}");
        assert!(body.contains("diary_tainted_external_refused"), "tainted body={body}");

        // 10. novie_tab configured for a DIFFERENT account -> 404 not_found (never calls door or upstream).
        let tab_dir = tempfile::tempdir().unwrap();
        let tab_owned = write_novie_tab_env(tab_dir.path(), "different-account-id");
        let mut extra: Vec<(&str, &str)> = vec![(ALLOWED_ACCOUNTS_ENV, OWNER_ID)];
        for (k, v) in &tab_owned {
            extra.push((*k, v.as_str()));
        }
        let fx_wrong = build_fixture_with_extra(true, Some(&upstream), None, &extra);
        let (st, hdrs, body) = send_oneshot(
            &fx_wrong.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/noevia/novie/status")
                .header(header::COOKIE, &owner_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "wrong-account body={body}");
        assert!(body.contains("not_found"), "wrong-account body={body}");
        assert_novie_status_headers(&hdrs, "opt-b wrong-account 404");

        assert_eq!(hits.load(Ordering::SeqCst), 0, "upstream must never be touched for novie status");
        srv.abort();
    }

    #[tokio::test]
    async fn h66_novie_status_option_c_frame_host_walls_headers_and_zero_upstream_hits() {
        const FRAME_ORIGIN: &str = "https://next.example.test";
        const FRAME_HOST: &str = "next.example.test";
        let (upstream, hits, srv) = spawn_ok_mock_upstream().await;
        let tab_dir = tempfile::tempdir().unwrap();
        let tab_owned = write_novie_tab_env(tab_dir.path(), "different-account-id");
        let mut extra: Vec<(&str, &str)> = vec![
            (ALLOWED_ACCOUNTS_ENV, OWNER_ID),
            (FRAME_ORIGIN_ENV, FRAME_ORIGIN),
            (TOP_LEVEL_ENV, "1"),
        ];
        for (k, v) in &tab_owned {
            extra.push((*k, v.as_str()));
        }
        let fx = build_fixture_with_extra(true, Some(&upstream), None, &extra);

        // 1. Unauth (even with Accept: text/html + TOP_LEVEL=1) -> 401 (never 302).
        let (st, hdrs, _) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/noevia/novie/status")
                .header(header::HOST, FRAME_HOST)
                .header(header::ACCEPT, "text/html")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        assert!(hdrs.get(header::LOCATION).is_none());

        // Mint valid frame cookie.
        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri(HANDOVER_PATH)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, fx.origin.as_str())
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", OWNER_CSRF)
                .header(
                    header::COOKIE,
                    format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}"),
                )
                .body(Body::from(r#"{"targetPath":"/t3/"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "handover mint body={body}");
        let mint: serde_json::Value = serde_json::from_str(&body).unwrap();
        let handover_url = mint["handoverUrl"].as_str().unwrap();
        let ticket = handover_url
            .strip_prefix(&format!("{FRAME_ORIGIN}{FRAME_HANDOVER_PATH}#"))
            .expect("handoverUrl format")
            .to_owned();
        let (st, hdrs, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri(FRAME_HANDOVER_PATH)
                .header(header::HOST, FRAME_HOST)
                .header(header::ORIGIN, FRAME_ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header(header::CONTENT_TYPE, "application/json")
                .header(FRAME_HANDOVER_HEADER, "1")
                .body(Body::from(json!({"ticket": ticket}).to_string()))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "handover exchange body={body}");
        let set_cookie = hdrs.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        let frame_cookie_val = set_cookie
            .split(';')
            .next()
            .unwrap()
            .strip_prefix(&format!("{FRAME_COOKIE}="))
            .unwrap()
            .to_owned();
        let frame_cookie_hdr = format!("{FRAME_COOKIE}={frame_cookie_val}");
        // Record baseline hits after handover reachability probe; novie status must add 0 hits.
        let hits_after_handover = hits.load(Ordering::SeqCst);

        // 2. Diary query -> 403 diary_forbidden.
        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/noevia/novie/status?diary=1")
                .header(header::HOST, FRAME_HOST)
                .header(header::COOKIE, &frame_cookie_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "frame diary query body={body}");
        assert!(body.contains("diary_forbidden"), "frame diary query body={body}");

        // 3. Non-GET (POST) with matching frame Origin -> 405 + headers.
        let (st, hdrs, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::POST)
                .uri("/t3/api/noevia/novie/status")
                .header(header::HOST, FRAME_HOST)
                .header(header::ORIGIN, FRAME_ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header(header::COOKIE, &frame_cookie_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "frame POST body={body}");
        assert_novie_status_headers(&hdrs, "opt-c POST 405");

        // 4. Non-empty query -> 400 + headers.
        let (st, hdrs, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/noevia/novie/status?x=1")
                .header(header::HOST, FRAME_HOST)
                .header(header::COOKIE, &frame_cookie_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "frame query body={body}");
        assert_novie_status_headers(&hdrs, "opt-c query 400");

        // 5. Wrong novie_tab account -> 404 not_found + headers + zero upstream hits.
        let (st, hdrs, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/noevia/novie/status")
                .header(header::HOST, FRAME_HOST)
                .header(header::COOKIE, &frame_cookie_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "frame wrong-account body={body}");
        assert!(body.contains("not_found"), "frame wrong-account body={body}");
        assert_novie_status_headers(&hdrs, "opt-c wrong-account 404");

        // 6. Diary-tainted frame session -> 403 diary_tainted_external_refused.
        let now = identity::now_ms();
        fx.app.hermes_diary_bridge.test_set_tenant_taint_times_for_verification(
            &fx._dir.path().join("data"),
            OWNER_ID,
            now,
            now + 86_400_000,
        );
        let (st, _, body) = send_oneshot(
            &fx.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/api/noevia/novie/status")
                .header(header::HOST, FRAME_HOST)
                .header(header::COOKIE, &frame_cookie_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "frame tainted body={body}");
        assert!(body.contains("diary_tainted_external_refused"), "frame tainted body={body}");

        assert_eq!(
            hits.load(Ordering::SeqCst),
            hits_after_handover,
            "upstream must never be touched for novie status"
        );
        srv.abort();
    }

    #[tokio::test]
    async fn assets_dir_proxies_exact_wellknown_environment_and_blocks_other_dotfiles() {
        const FRAME_ORIGIN: &str = "https://next.example.test";
        const FRAME_HOST: &str = "next.example.test";
        let assets = tempfile::tempdir().unwrap();
        std::fs::write(assets.path().join("index.html"), "<!doctype html><title>T3</title>").unwrap();
        std::fs::write(assets.path().join(".env"), "SECRET=1").unwrap();
        std::fs::create_dir_all(assets.path().join(".git")).unwrap();
        std::fs::write(assets.path().join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::create_dir_all(assets.path().join(".well-known/t3")).unwrap();
        std::fs::write(assets.path().join(".well-known/other"), "no").unwrap();
        std::fs::write(assets.path().join(".well-known/t3/environment"), "{\"disk\":true}").unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let upstream = format!("http://127.0.0.1:{port}");
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        let srv = tokio::spawn(async move {
            const PAYLOAD: &str = "{\"upstream\":true}";
            while let Ok((mut sock, _)) = listener.accept().await {
                hits_srv.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    PAYLOAD.len(),
                    PAYLOAD,
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        let owner_cookie = format!("__Host-noevia_session={OWNER_SESSION}; __Host-noevia_csrf={OWNER_CSRF}");

        // 1. Same-origin Option B (`serve_bridge`) with assets_dir configured.
        let fx_b = build_fixture_with_extra(
            true,
            Some(&upstream),
            Some(assets.path()),
            &[(ALLOWED_ACCOUNTS_ENV, OWNER_ID)],
        );
        let hits_before_b = hits.load(Ordering::SeqCst);
        let (st, _, body) = send_oneshot(
            &fx_b.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/.well-known/t3/environment")
                .header(header::COOKIE, &owner_cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "same-origin well-known body={body}");
        assert_eq!(body, "{\"upstream\":true}", "must proxy upstream, never serve from disk");
        assert_eq!(hits.load(Ordering::SeqCst), hits_before_b + 1);

        let hits_after_ok_b = hits.load(Ordering::SeqCst);
        for blocked in [
            "/t3/.env",
            "/t3/.git/HEAD",
            "/t3/.well-known/other",
            "/t3/.well-known/t3/environment/extra",
            "/t3/.well-known/t3/environment/",
        ] {
            let (st, _, body) = send_oneshot(
                &fx_b.app,
                Request::builder()
                    .method(Method::GET)
                    .uri(blocked)
                    .header(header::COOKIE, &owner_cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::NOT_FOUND, "same-origin {blocked} body={body}");
            assert!(body.contains("not_found"), "same-origin {blocked} body={body}");
        }
        assert_eq!(
            hits.load(Ordering::SeqCst),
            hits_after_ok_b,
            "blocked dotfiles must incur zero upstream hits on same-origin"
        );

        // 2. Option C (`serve_frame_host`) with assets_dir configured.
        let fx_c = build_fixture_with_extra(
            true,
            Some(&upstream),
            Some(assets.path()),
            &[
                (ALLOWED_ACCOUNTS_ENV, OWNER_ID),
                (FRAME_ORIGIN_ENV, FRAME_ORIGIN),
            ],
        );
        let (st, _, body) = send_oneshot(
            &fx_c.app,
            Request::builder()
                .method(Method::POST)
                .uri(HANDOVER_PATH)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::ORIGIN, fx_c.origin.as_str())
                .header("sec-fetch-site", "same-origin")
                .header("x-csrf-token", OWNER_CSRF)
                .header(header::COOKIE, &owner_cookie)
                .body(Body::from(r#"{"targetPath":"/t3/"}"#))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "handover mint body={body}");
        let mint: serde_json::Value = serde_json::from_str(&body).unwrap();
        let ticket = mint["handoverUrl"]
            .as_str()
            .unwrap()
            .strip_prefix(&format!("{FRAME_ORIGIN}{FRAME_HANDOVER_PATH}#"))
            .expect("handoverUrl format")
            .to_owned();
        let (st, hdrs, body) = send_oneshot(
            &fx_c.app,
            Request::builder()
                .method(Method::POST)
                .uri(FRAME_HANDOVER_PATH)
                .header(header::HOST, FRAME_HOST)
                .header(header::ORIGIN, FRAME_ORIGIN)
                .header("sec-fetch-site", "same-origin")
                .header(header::CONTENT_TYPE, "application/json")
                .header(FRAME_HANDOVER_HEADER, "1")
                .body(Body::from(json!({"ticket": ticket}).to_string()))
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "handover exchange body={body}");
        let frame_cookie_val = hdrs
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .strip_prefix(&format!("{FRAME_COOKIE}="))
            .unwrap()
            .to_owned();
        let frame_cookie_hdr = format!("{FRAME_COOKIE}={frame_cookie_val}");

        let hits_before_c = hits.load(Ordering::SeqCst);
        let (st, _, body) = send_oneshot(
            &fx_c.app,
            Request::builder()
                .method(Method::GET)
                .uri("/t3/.well-known/t3/environment")
                .header(header::HOST, FRAME_HOST)
                .header(header::COOKIE, &frame_cookie_hdr)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "frame host well-known body={body}");
        assert_eq!(body, "{\"upstream\":true}", "must proxy upstream, never serve from disk");
        assert_eq!(hits.load(Ordering::SeqCst), hits_before_c + 1);

        let hits_after_ok_c = hits.load(Ordering::SeqCst);
        for blocked in [
            "/t3/.env",
            "/t3/.git/HEAD",
            "/t3/.well-known/other",
            "/t3/.well-known/t3/environment/extra",
            "/t3/.well-known/t3/environment/",
        ] {
            let (st, _, body) = send_oneshot(
                &fx_c.app,
                Request::builder()
                    .method(Method::GET)
                    .uri(blocked)
                    .header(header::HOST, FRAME_HOST)
                    .header(header::COOKIE, &frame_cookie_hdr)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(st, StatusCode::NOT_FOUND, "frame host {blocked} body={body}");
            assert!(body.contains("not_found"), "frame host {blocked} body={body}");
        }
        assert_eq!(
            hits.load(Ordering::SeqCst),
            hits_after_ok_c,
            "blocked dotfiles must incur zero upstream hits on frame host"
        );
        srv.abort();
    }
}
