//! Thin, generic external agent-plugin Unix-socket switch (strictly **OFF** by default).
//!
//! Contains **zero** autonomy, heartbeat, dreaming, or persona logic. When
//! `NOEVIA_AGENT_PLUGIN_SOCKET` is unset or empty, this module performs zero I/O, owns zero routes,
//! and changes zero behavior.
//!
//! Security invariants:
//! - Unix domain socket only (`<= 104` bytes, absolute, normalized, no `..`, no symlinks/control
//!   chars, never inside Diary, Novie home, OpenCloud, or system roots).
//! - Pre-provisioned shared bearer token file (`NOEVIA_AGENT_PLUGIN_TOKEN_FILE`): regular
//!   non-symlink file, `nlink == 1`, mode `<= 0o640` (`mode & 0o027 == 0`), `32..=256` printable
//!   ASCII bytes held in [`Zeroizing<String>`].
//! - Optional Linux `SO_PEERCRED` UID verification (`NOEVIA_AGENT_PLUGIN_PEER_UID`) immediately
//!   after `connect()` and BEFORE sending any request headers or token bytes.
//! - Server-side auth, role, Origin/CSRF, manual-owner requirement (for trait decisions), and
//!   Diary/temporary-session fences run in `noevia-server` BEFORE touching the socket.
//! - Bounded request/response sizes and strict timeouts (`150 ms` for helper hooks `decide_flow`,
//!   `brief_line`, and `health`; `5 s` for proxied control/page routes).

use crate::{identity, reply, App};
use axum::{
    body::Body,
    http::{header, Method, Request, Response, StatusCode},
    response::IntoResponse,
};
use serde_json::{json, Value};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use zeroize::Zeroizing;

/// Env var enabling the external agent-plugin Unix socket (unset/empty = OFF).
pub const SOCKET_ENV: &str = "NOEVIA_AGENT_PLUGIN_SOCKET";
/// Required token file env var when [`SOCKET_ENV`] is set.
pub const TOKEN_FILE_ENV: &str = "NOEVIA_AGENT_PLUGIN_TOKEN_FILE";
/// Optional expected Linux peer UID (`SO_PEERCRED`) env var.
pub const PEER_UID_ENV: &str = "NOEVIA_AGENT_PLUGIN_PEER_UID";

/// Maximum Unix socket path length (`sun_path` limit on Linux/BSD).
const MAX_SOCKET_PATH_BYTES: usize = 104;
/// Maximum token file size accepted (4 KiB).
const MAX_TOKEN_FILE_BYTES: u64 = 4_096;
/// Minimum bearer token length (bytes).
pub const MIN_TOKEN_BYTES: usize = 32;
/// Maximum bearer token length (bytes).
pub const MAX_TOKEN_BYTES: usize = 256;
/// Hard deadline for synchronous helper hooks (`decide_flow`, `brief_line`, `health`).
pub const HOOK_DEADLINE: Duration = Duration::from_millis(150);
/// Hard deadline for proxied HTTP control/page requests.
const PROXY_DEADLINE: Duration = Duration::from_secs(5);
/// Maximum request body forwarded to the plugin (64 KiB).
const MAX_REQUEST_BODY_BYTES: usize = 64 * 1024;
/// Maximum response bytes accepted for JSON API/hook replies (64 KiB).
const MAX_JSON_REPLY_BYTES: usize = 64 * 1024;
/// Maximum response bytes accepted for `/app/novies-place/` HTML replies (256 KiB).
const MAX_HTML_REPLY_BYTES: usize = 256 * 1024;
/// Maximum brief summary line length accepted from `brief_line`.
const MAX_BRIEF_LINE_CHARS: usize = 240;

const HARNESS_PATHS: [&str; 6] = [
    "/api/brain/harness/now",
    "/api/brain/harness/feed",
    "/api/brain/harness/mind",
    "/api/brain/harness/memories",
    "/api/brain/harness/who",
    "/api/brain/harness/tick",
];

/// Validated configuration for the external agent-plugin Unix socket.
#[derive(Clone)]
pub struct Config {
    pub socket_path: PathBuf,
    token: Zeroizing<String>,
    pub expected_peer_uid: Option<u32>,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentPluginConfig")
            .field("socket_path", &self.socket_path)
            .field("token", &"[REDACTED]")
            .field("expected_peer_uid", &self.expected_peer_uid)
            .finish()
    }
}

impl Config {
    /// Construct a validated config from already-validated values (tests & server startup).
    #[must_use]
    pub fn new(
        socket_path: PathBuf,
        token: Zeroizing<String>,
        expected_peer_uid: Option<u32>,
    ) -> Self {
        Self {
            socket_path,
            token,
            expected_peer_uid,
        }
    }

    /// Parse from an env lookup closure. Returns `Ok(None)` when [`SOCKET_ENV`] is unset/empty.
    pub fn from_lookup<F>(get: &F) -> Result<Option<Self>, String>
    where
        F: Fn(&str) -> Option<String>,
    {
        let Some(raw_sock) = get(SOCKET_ENV).filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        let socket_path = validate_socket_path(&raw_sock)
            .map_err(|code| format!("{SOCKET_ENV}: {code}"))?;
        let raw_tok_path = get(TOKEN_FILE_ENV)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("{SOCKET_ENV} requires {TOKEN_FILE_ENV}"))?;
        let token = read_token_file(&raw_tok_path)
            .map_err(|code| format!("{TOKEN_FILE_ENV}: {code}"))?;
        let expected_peer_uid = match get(PEER_UID_ENV).filter(|s| !s.is_empty()) {
            None => None,
            Some(raw) => {
                let uid = raw
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| format!("{PEER_UID_ENV}: invalid uid"))?;
                Some(uid)
            }
        };
        Ok(Some(Self {
            socket_path,
            token,
            expected_peer_uid,
        }))
    }
}

/// Returns `true` when `raw` contains ASCII/Unicode control characters.
fn has_control_chars(s: &str) -> bool {
    s.chars().any(char::is_control)
}

/// Reject Diary, Novie-home, OpenCloud, and forbidden system root paths.
fn is_forbidden_root(path_str: &str) -> bool {
    let trimmed = path_str.trim_end_matches('/');
    if trimmed.is_empty() {
        return true;
    }
    let low = trimmed.to_ascii_lowercase();
    for marker in [
        "noevia-diary",
        "/diary",
        "diaryro",
        "opencloud-drive",
        "/home/novie", // host-hygiene: allow home-path -- fail-closed forbidden root deny list
        "novie-home",
        "notes to check",
    ] {
        if low.contains(marker) {
            return true;
        }
    }
    for exact in [
        "/var",
        "/var/lib",
        "/private",
        "/private/var",
        "/private/var/lib",
        "/home",
        "/etc",
        "/opt",
        "/usr",
        "/root",
        "/proc",
        "/sys",
        "/dev",
    ] {
        if low == exact {
            return true;
        }
    }
    for prefix in [
        "/etc/",
        "/private/etc/",
        "/proc/",
        "/sys/",
        "/dev/",
        "/root/",
        "/var/log/",
        "/private/var/log/",
    ] {
        if low.starts_with(prefix) {
            return true;
        }
    }
    false
}

fn validate_abs_normalized_path(raw: &str, max_bytes: usize) -> Result<PathBuf, &'static str> {
    if raw.is_empty()
        || raw.len() > max_bytes
        || !raw.starts_with('/')
        || has_control_chars(raw)
        || is_forbidden_root(raw)
    {
        return Err("invalid_path");
    }
    let mut normalized = PathBuf::new();
    for comp in Path::new(raw).components() {
        match comp {
            Component::RootDir => normalized.push("/"),
            Component::CurDir => {}
            Component::ParentDir | Component::Prefix(_) => return Err("parent_dir_forbidden"),
            Component::Normal(seg) => {
                let s = seg.to_str().ok_or("non_utf8_path")?;
                if s.is_empty() || has_control_chars(s) {
                    return Err("invalid_path_segment");
                }
                normalized.push(s);
            }
        }
    }
    let norm_str = normalized.to_str().ok_or("non_utf8_path")?;
    if norm_str == "/" || is_forbidden_root(norm_str) || norm_str.len() > max_bytes {
        return Err("forbidden_path");
    }
    Ok(normalized)
}

/// Validate the plugin Unix domain socket path (`<= 104` bytes, absolute, non-forbidden).
pub fn validate_socket_path(raw: &str) -> Result<PathBuf, &'static str> {
    validate_abs_normalized_path(raw, MAX_SOCKET_PATH_BYTES)
}

/// Read and validate the shared bearer token file into [`Zeroizing<String>`].
///
/// Requires a non-symlink regular file with `st_nlink == 1`, mode `<= 0o640` (`st_mode & 0o027 == 0`),
/// size `<= 4096` bytes, and trimmed printable ASCII content of length `32..=256`.
pub fn read_token_file(raw_path: &str) -> Result<Zeroizing<String>, &'static str> {
    use std::io::Read as _;

    let normalized = validate_abs_normalized_path(raw_path, 256)?;

    #[cfg(unix)]
    let file = {
        use nix::fcntl::{open, OFlag};
        use nix::sys::stat::{fstat, Mode, SFlag};

        let fd = open(
            &normalized,
            OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK,
            Mode::empty(),
        )
        .map_err(|_| "unreadable_token_file")?;
        let st = fstat(&fd).map_err(|_| "unreadable_token_file")?;
        let ftype = SFlag::from_bits_truncate(st.st_mode) & SFlag::S_IFMT;
        if ftype != SFlag::S_IFREG {
            return Err("invalid_token_file_type");
        }
        if st.st_nlink > 1 {
            return Err("hardlinked_token_file");
        }
        // Require mode <= 0640 (no group-write, no world bits).
        if (st.st_mode & 0o027) != 0 {
            return Err("insecure_token_mode");
        }
        if st.st_size < 0 || (st.st_size as u64) > MAX_TOKEN_FILE_BYTES {
            return Err("token_file_too_large");
        }
        std::fs::File::from(fd)
    };
    #[cfg(not(unix))]
    let file = {
        let meta = std::fs::symlink_metadata(&normalized).map_err(|_| "unreadable_token_file")?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err("invalid_token_file_type");
        }
        if meta.len() > MAX_TOKEN_FILE_BYTES {
            return Err("token_file_too_large");
        }
        std::fs::File::open(&normalized).map_err(|_| "unreadable_token_file")?
    };

    let mut buf = Zeroizing::new(Vec::new());
    file.take(MAX_TOKEN_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|_| "unreadable_token_file")?;
    if (buf.len() as u64) > MAX_TOKEN_FILE_BYTES {
        return Err("token_file_too_large");
    }
    let raw = Zeroizing::new(String::from_utf8(buf.to_vec()).map_err(|_| "invalid_token_chars")?);
    let trimmed = raw.trim();
    if trimmed.len() < MIN_TOKEN_BYTES || trimmed.len() > MAX_TOKEN_BYTES {
        return Err("weak_token");
    }
    if !trimmed.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("invalid_token_chars");
    }
    Ok(Zeroizing::new(trimmed.to_owned()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MappedRoute {
    plugin_path: String,
    requires_admin: bool,
    requires_manual_owner: bool,
    max_reply_bytes: usize,
    is_html: bool,
}

fn id_ok(seg: &str) -> bool {
    !seg.is_empty()
        && seg.len() <= 128
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn path_has_forbidden_encoding(raw: &str) -> bool {
    let low = raw.to_ascii_lowercase();
    low.contains("..")
        || low.contains("%2e")
        || low.contains("%2f")
        || low.contains("%5c")
        || raw.contains('\\')
        || raw.contains('\0')
        || has_control_chars(raw)
}

/// Map a public request `(method, path)` onto its plugin path and policy requirements.
fn map_route(method: &Method, path: &str) -> Option<MappedRoute> {
    if path_has_forbidden_encoding(path) {
        return None;
    }
    let segs: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    match (method, segs.as_slice()) {
        (&Method::GET, ["api", "agents", "waiting-room"]) => Some(MappedRoute {
            plugin_path: "/v1/waiting-room".to_owned(),
            requires_admin: false,
            requires_manual_owner: false,
            max_reply_bytes: MAX_JSON_REPLY_BYTES,
            is_html: false,
        }),
        (&Method::POST, ["api", "agents", "waiting-room", id, act @ ("promote" | "dismiss" | "defer")])
            if id_ok(id) =>
        {
            Some(MappedRoute {
                plugin_path: format!("/v1/waiting-room/{id}/{act}"),
                requires_admin: false,
                requires_manual_owner: false,
                max_reply_bytes: MAX_JSON_REPLY_BYTES,
                is_html: false,
            })
        }
        (&Method::GET, ["api", "agents", "memory"]) => Some(MappedRoute {
            plugin_path: "/v1/memory".to_owned(),
            requires_admin: false,
            requires_manual_owner: false,
            max_reply_bytes: MAX_JSON_REPLY_BYTES,
            is_html: false,
        }),
        (&Method::GET, ["api", "agents", "identity"]) => Some(MappedRoute {
            plugin_path: "/v1/identity".to_owned(),
            requires_admin: false,
            requires_manual_owner: false,
            max_reply_bytes: MAX_JSON_REPLY_BYTES,
            is_html: false,
        }),
        (&Method::POST, ["api", "agents", "identity", "traits", id, act @ ("approve" | "reject")])
            if id_ok(id) =>
        {
            Some(MappedRoute {
                plugin_path: format!("/v1/identity/traits/{id}/{act}"),
                requires_admin: false,
                requires_manual_owner: true,
                max_reply_bytes: MAX_JSON_REPLY_BYTES,
                is_html: false,
            })
        }
        (&Method::GET, ["api", "brain", "harness", leaf @ ("now" | "feed" | "mind" | "memories" | "who" | "tick")]) => {
            Some(MappedRoute {
                plugin_path: format!("/v1/harness/{leaf}"),
                requires_admin: true,
                requires_manual_owner: false,
                max_reply_bytes: MAX_JSON_REPLY_BYTES,
                is_html: false,
            })
        }
        (&Method::GET | &Method::HEAD, ["app", "novies-place"] | ["app", "novies-place", ""]) => {
            Some(MappedRoute {
                plugin_path: "/v1/place/".to_owned(),
                requires_admin: true,
                requires_manual_owner: false,
                max_reply_bytes: MAX_HTML_REPLY_BYTES,
                is_html: true,
            })
        }
        (&Method::GET | &Method::HEAD, ["app", "novies-place", "meta"]) => Some(MappedRoute {
            plugin_path: "/v1/place/meta".to_owned(),
            requires_admin: true,
            requires_manual_owner: false,
            max_reply_bytes: MAX_JSON_REPLY_BYTES,
            is_html: false,
        }),
        _ => None,
    }
}

/// Returns `true` when `path` belongs to the external agent-plugin route surface.
#[must_use]
pub fn owns(path: &str) -> bool {
    if path == "/api/agents/waiting-room"
        || path.starts_with("/api/agents/waiting-room/")
        || path == "/api/agents/memory"
        || path == "/api/agents/identity"
        || path.starts_with("/api/agents/identity/")
        || HARNESS_PATHS.contains(&path)
        || path == "/app/novies-place"
        || path == "/app/novies-place/"
        || path == "/app/novies-place/meta"
    {
        return true;
    }
    false
}

/// True if `text` carries any Diary/temporary marker that must never leave `noevia-server`.
fn touches_diary_or_temp(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    low.contains("noevia-diary")
        || low.contains("/diary")
        || low.contains("diary_private")
        || low.contains("diaryprivate")
        || low.contains("temporarynorecord")
        || low.contains("opencloud-drive")
        || low.contains("notes to check")
}

/// Verify the request has no Diary/temporary headers before connecting to the plugin socket.
fn header_is_diary_or_temp(parts: &axum::http::request::Parts) -> bool {
    for name in ["x-noevia-diary", "x-noevia-temporary", "x-diary-private"] {
        if let Some(val) = parts.headers.get(name) {
            if let Ok(s) = val.to_str() {
                if !s.is_empty() && s != "0" && !s.eq_ignore_ascii_case("false") {
                    return true;
                }
            } else {
                return true;
            }
        }
    }
    false
}

fn verify_peer_uid(
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
    stream: &tokio::net::UnixStream,
    expected: Option<u32>,
) -> Result<(), &'static str> {
    let Some(want_uid) = expected else {
        return Ok(());
    };
    #[cfg(target_os = "linux")]
    {
        let ucred = stream.peer_cred().map_err(|_| "peer_cred_failed")?;
        if ucred.uid() != want_uid {
            return Err("peer_uid_mismatch");
        }
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = want_uid;
        Err("peer_cred_unsupported_os")
    }
}

#[derive(Debug)]
struct PluginHttpResponse {
    status: u16,
    content_type: String,
    body: Vec<u8>,
}

/// Execute a single bounded HTTP/1.1 request over the plugin Unix domain socket.
#[cfg(unix)]
async fn round_trip(
    cfg: &Config,
    method: &str,
    path_and_query: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
    timeout: Duration,
    max_reply_bytes: usize,
) -> Result<PluginHttpResponse, &'static str> {
    if !path_and_query.starts_with('/') || has_control_chars(path_and_query) {
        return Err("invalid_plugin_path");
    }
    if body.len() > MAX_REQUEST_BODY_BYTES {
        return Err("request_too_large");
    }
    // Check socket metadata (never follow symlinks).
    let meta = std::fs::symlink_metadata(&cfg.socket_path).map_err(|_| "socket_unavailable")?;
    if meta.file_type().is_symlink() {
        return Err("socket_symlink_forbidden");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt as _;
        if !meta.file_type().is_socket() {
            return Err("not_a_socket");
        }
    }

    let auth_header = Zeroizing::new(format!("Bearer {}", cfg.token.as_str()));
    let mut head = Zeroizing::new(format!(
        "{method} {path_and_query} HTTP/1.1\r\n\
         Host: localhost\r\n\
         Connection: close\r\n\
         Authorization: {}\r\n\
         Content-Length: {}\r\n",
        auth_header.as_str(),
        body.len()
    ));
    for (k, v) in extra_headers {
        if has_control_chars(k) || has_control_chars(v) {
            return Err("invalid_header");
        }
        head.push_str(k);
        head.push_str(": ");
        head.push_str(v);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");

    let fut = async {
        let mut stream = tokio::net::UnixStream::connect(&cfg.socket_path)
            .await
            .map_err(|_| "connect_failed")?;
        // Verify Linux SO_PEERCRED BEFORE transmitting a single byte (including the bearer token).
        verify_peer_uid(&stream, cfg.expected_peer_uid)?;
        stream
            .write_all(head.as_bytes())
            .await
            .map_err(|_| "write_failed")?;
        if !body.is_empty() {
            stream.write_all(body).await.map_err(|_| "write_failed")?;
        }
        stream.shutdown().await.map_err(|_| "shutdown_failed")?;

        let cap = max_reply_bytes.saturating_add(8_192);
        let mut raw = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            let n = stream.read(&mut chunk).await.map_err(|_| "read_failed")?;
            if n == 0 {
                break;
            }
            if raw.len().saturating_add(n) > cap {
                return Err("reply_too_large");
            }
            raw.extend_from_slice(&chunk[..n]);
        }
        parse_http_response(&raw, max_reply_bytes)
    };

    tokio::time::timeout(timeout, fut)
        .await
        .map_err(|_| "plugin_timeout")?
}

fn parse_http_response(raw: &[u8], max_body_bytes: usize) -> Result<PluginHttpResponse, &'static str> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("malformed_response")?;
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| "malformed_headers")?;
    let body = &raw[split + 4..];
    if body.len() > max_body_bytes {
        return Err("reply_too_large");
    }
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or("missing_status")?;
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or("invalid_status")?;
    let mut content_type = "application/json".to_owned();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-type") {
                let ct = v.trim();
                if !has_control_chars(ct) && ct.len() <= 128 {
                    content_type = ct.to_owned();
                }
            }
        }
    }
    Ok(PluginHttpResponse {
        status,
        content_type,
        body: body.to_vec(),
    })
}

/// Readiness probe (`GET /v1/health`, strict `<= 150 ms` deadline).
#[cfg(unix)]
pub async fn health(cfg: &Config) -> bool {
    round_trip(cfg, "GET", "/v1/health", &[], &[], HOOK_DEADLINE, 4096)
        .await
        .is_ok_and(|r| (200..300).contains(&r.status))
}

/// Bounded (`<= 150 ms`) flow-notification decision hook (`POST /v1/hooks/decide-flow`).
///
/// Returns `Some(true)` to emit, `Some(false)` to suppress, or `None` on timeout/error/privacy fence
/// (never transmits Diary or temporary-session data).
#[cfg(unix)]
pub async fn decide_flow(
    cfg: &Config,
    user_id: &str,
    channel: &str,
    family: &str,
    is_diary_or_temp: bool,
    payload: Value,
) -> Option<bool> {
    if is_diary_or_temp || crate::egress::is_current_context_tainted_async().await {
        return None;
    }
    let body_val = json!({
        "schemaVersion": 1,
        "userId": user_id,
        "channel": channel,
        "family": family,
        "payload": payload,
    });
    let encoded = serde_json::to_vec(&body_val).ok()?;
    if encoded.len() > MAX_REQUEST_BODY_BYTES {
        return None;
    }
    let resp = round_trip(
        cfg,
        "POST",
        "/v1/hooks/decide-flow",
        &[("content-type", "application/json")],
        &encoded,
        HOOK_DEADLINE,
        4096,
    )
    .await
    .ok()?;
    if !(200..300).contains(&resp.status) {
        return None;
    }
    let parsed: Value = serde_json::from_slice(&resp.body).ok()?;
    parsed.get("allow").and_then(Value::as_bool)
}

/// Bounded (`<= 150 ms`) optional single-line brief hook (`GET /v1/hooks/brief-line`).
///
/// Returns `None` on timeout/error/privacy fence or empty line. Control chars are rejected and the
/// returned text is capped at 240 chars.
#[cfg(unix)]
pub async fn brief_line(cfg: &Config, user_id: &str, is_diary_or_temp: bool) -> Option<String> {
    if is_diary_or_temp || crate::egress::is_current_context_tainted_async().await {
        return None;
    }
    if !id_ok(user_id) {
        return None;
    }
    let resp = round_trip(
        cfg,
        "GET",
        "/v1/hooks/brief-line",
        &[("x-noevia-user", user_id)],
        &[],
        HOOK_DEADLINE,
        4096,
    )
    .await
    .ok()?;
    if !(200..300).contains(&resp.status) {
        return None;
    }
    let parsed: Value = serde_json::from_slice(&resp.body).ok()?;
    let line = parsed.get("line").and_then(Value::as_str)?.trim();
    if line.is_empty() || has_control_chars(line) || touches_diary_or_temp(line) {
        return None;
    }
    Some(line.chars().take(MAX_BRIEF_LINE_CHARS).collect())
}

/// Proxy an authenticated, fenced HTTP request onto the configured external agent plugin socket.
#[cfg(unix)]
pub async fn serve(app: &Arc<App>, cfg: &Config, req: Request<Body>, path: String) -> Response<Body> {
    let (parts, body) = req.into_parts();
    if header_is_diary_or_temp(&parts) {
        return reply::error(
            StatusCode::FORBIDDEN,
            "Diary and temporary sessions cannot be forwarded to external plugins.",
            true,
        );
    }
    if let Some(q) = parts.uri.query() {
        if path_has_forbidden_encoding(q) || touches_diary_or_temp(q) {
            return reply::error(StatusCode::BAD_REQUEST, "invalid query", true);
        }
    }
    let Some(mapped) = map_route(&parts.method, &path) else {
        return reply::error(StatusCode::NOT_FOUND, "Not found", true);
    };

    let creds = identity::creds_of(&parts);
    let allow_old = app
        .identity
        .authenticator()
        .is_none_or(|a| a.config().old_cookie_names);
    if app.identity.authenticator().is_some()
        && !server_auth::request::could_authenticate_with(&creds, allow_old)
    {
        return identity::Rejection::Refused(server_auth::Refusal::Unauthorized).into_response();
    }
    let layer = Arc::clone(&app.identity);
    let now = identity::now_ms();
    let auth_path = path.clone();
    let gated =
        tokio::task::spawn_blocking(move || layer.gate_blocking(&creds, &auth_path, now)).await;
    let account = match gated {
        Ok(Ok(account)) => account,
        Ok(Err(rejection)) => return rejection.into_response(),
        Err(_) => return identity::Rejection::Unavailable.into_response(),
    };

    let is_admin = account.user.role == server_auth::Role::Admin
        && account.account_role == server_auth::Role::Admin;
    if mapped.requires_admin && !is_admin {
        return reply::error(StatusCode::FORBIDDEN, "Administrator required", true);
    }
    // Only an interactive human session (never service or device tokens) may approve/reject traits.
    let is_manual = !account.is_service()
        && !account.is_device()
        && account.user.role == account.account_role;
    if mapped.requires_manual_owner && !is_manual {
        return reply::json(
            StatusCode::FORBIDDEN,
            &json!({
                "error": "Interactive owner session required.",
                "code": "interactive_owner_required",
            }),
            true,
        );
    }
    // Enforce ambient Diary taint fence before forwarding any byte.
    if crate::egress::is_current_context_tainted_async().await {
        return reply::error(
            StatusCode::FORBIDDEN,
            "Diary-tainted contexts cannot be forwarded to external plugins.",
            true,
        );
    }

    let body_bytes = match axum::body::to_bytes(body, MAX_REQUEST_BODY_BYTES).await {
        Ok(b) => b,
        Err(_) => return reply::error(StatusCode::PAYLOAD_TOO_LARGE, "Request too large", true),
    };
    if !body_bytes.is_empty() {
        if let Ok(text) = std::str::from_utf8(&body_bytes) {
            if touches_diary_or_temp(text) {
                return reply::error(
                    StatusCode::FORBIDDEN,
                    "Diary or temporary content cannot be forwarded to external plugins.",
                    true,
                );
            }
        }
    }

    let target = match parts.uri.query() {
        Some(q) if !q.is_empty() => format!("{}?{q}", mapped.plugin_path),
        _ => mapped.plugin_path.clone(),
    };
    let role_str = if is_admin { "admin" } else { "member" };
    let trigger_str = if is_manual { "manual" } else { "token" };
    let mut headers: Vec<(&str, &str)> = vec![
        ("x-noevia-user", account.user.id.as_str()),
        ("x-noevia-role", role_str),
        ("x-noevia-trigger", trigger_str),
    ];
    if let Some(ct) = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
    {
        if !has_control_chars(ct) && ct.len() <= 128 {
            headers.push(("content-type", ct));
        }
    }

    let method_str = parts.method.as_str();
    match round_trip(
        cfg,
        method_str,
        &target,
        &headers,
        &body_bytes,
        PROXY_DEADLINE,
        mapped.max_reply_bytes,
    )
    .await
    {
        Ok(resp) => {
            let status =
                StatusCode::from_u16(resp.status).unwrap_or(StatusCode::BAD_GATEWAY);
            let out_ct = if mapped.is_html && resp.content_type.starts_with("text/html") {
                "text/html; charset=utf-8"
            } else {
                "application/json"
            };
            Response::builder()
                .status(status)
                .header(header::CONTENT_TYPE, out_ct)
                .header(header::CACHE_CONTROL, "no-store")
                .header("x-content-type-options", "nosniff")
                .body(if parts.method == Method::HEAD {
                    Body::empty()
                } else {
                    Body::from(resp.body)
                })
                .unwrap_or_else(|_| {
                    reply::error(StatusCode::INTERNAL_SERVER_ERROR, "Internal error", true)
                })
        }
        Err(_) => reply::error(
            StatusCode::SERVICE_UNAVAILABLE,
            "External agent plugin unavailable.",
            true,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::os::unix::fs::PermissionsExt as _;
    use tokio::net::UnixListener;

    const TEST_TOKEN: &str = "synthetic-agent-plugin-token-0123456789abcdef";

    fn write_token(dir: &Path, name: &str, mode: u32, content: &str) -> PathBuf {
        let p = dir.join(name);
        let mut f = std::fs::File::create(&p).unwrap();
        f.write_all(content.as_bytes()).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        p
    }

    #[test]
    fn config_is_none_when_socket_unset_or_empty() {
        assert!(Config::from_lookup(&|_| None).unwrap().is_none());
        assert!(Config::from_lookup(&|k| (k == SOCKET_ENV).then(|| String::new()))
            .unwrap()
            .is_none());
    }

    #[test]
    fn socket_path_and_token_file_guards_fail_closed() {
        let dir = tempfile::tempdir().unwrap();
        let good_tok = write_token(dir.path(), "ok.tok", 0o640, &format!("{TEST_TOKEN}\n"));
        let world_tok = write_token(dir.path(), "world.tok", 0o644, TEST_TOKEN);
        let group_w_tok = write_token(dir.path(), "gw.tok", 0o660, TEST_TOKEN);
        let short_tok = write_token(dir.path(), "short.tok", 0o600, "too-short");
        assert!(read_token_file(good_tok.to_str().unwrap()).is_ok());
        assert_eq!(read_token_file(world_tok.to_str().unwrap()), Err("insecure_token_mode"));
        assert_eq!(read_token_file(group_w_tok.to_str().unwrap()), Err("insecure_token_mode"));
        assert_eq!(read_token_file(short_tok.to_str().unwrap()), Err("weak_token"));

        // Symlink token file rejected.
        let sym_tok = dir.path().join("sym.tok");
        std::os::unix::fs::symlink(&good_tok, &sym_tok).unwrap();
        assert!(read_token_file(sym_tok.to_str().unwrap()).is_err());

        // Forbidden paths rejected.
        for bad in [
            "relative/plugin.sock",
            "/tmp/../etc/plugin.sock",
            "/var/lib/noevia-diary/plugin.sock",
            "/home/novie/plugin.sock", // host-hygiene: allow home-path -- synthetic forbidden-path refusal test
            "/tmp/OpenCloud-Drive/plugin.sock",
            "/etc/plugin.sock",
        ] {
            assert!(validate_socket_path(bad).is_err(), "expected refusal for {bad}");
        }

        // Socket requires token file.
        let err = Config::from_lookup(&|k| match k {
            SOCKET_ENV => Some("/tmp/synthetic-plugin.sock".into()),
            _ => None,
        })
        .unwrap_err();
        assert!(err.contains(TOKEN_FILE_ENV));
    }

    #[test]
    fn route_mapping_enforces_exact_contract_and_blocks_traversal() {
        let wr = map_route(&Method::GET, "/api/agents/waiting-room").unwrap();
        assert_eq!(wr.plugin_path, "/v1/waiting-room");
        assert!(!wr.requires_admin && !wr.requires_manual_owner);

        let tr = map_route(&Method::POST, "/api/agents/identity/traits/tr_1/approve").unwrap();
        assert_eq!(tr.plugin_path, "/v1/identity/traits/tr_1/approve");
        assert!(tr.requires_manual_owner);

        let bh = map_route(&Method::GET, "/api/brain/harness/tick").unwrap();
        assert_eq!(bh.plugin_path, "/v1/harness/tick");
        assert!(bh.requires_admin);

        let np = map_route(&Method::GET, "/app/novies-place/").unwrap();
        assert_eq!(np.plugin_path, "/v1/place/");
        assert!(np.requires_admin && np.is_html);

        assert!(map_route(&Method::GET, "/api/agents/waiting-room/../secret").is_none());
        assert!(map_route(&Method::POST, "/api/agents/identity/traits/bad%2fid/approve").is_none());
        assert!(map_route(&Method::GET, "/api/agents/other").is_none());
    }

    async fn spawn_mock_plugin(
        sock: PathBuf,
        delay_ms: u64,
    ) -> tokio::task::JoinHandle<Vec<String>> {
        let listener = UnixListener::bind(&sock).unwrap();
        tokio::spawn(async move {
            let mut seen = Vec::new();
            for _ in 0..4 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = Vec::new();
                let _ = stream.read_to_end(&mut buf).await;
                let req = String::from_utf8_lossy(&buf).into_owned();
                seen.push(req.clone());
                if delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
                let authorized = req
                    .lines()
                    .any(|l| l.eq_ignore_ascii_case(&format!("authorization: bearer {TEST_TOKEN}")));
                let (status, body) = if !authorized {
                    ("401 Unauthorized", r#"{"error":"unauthorized"}"#)
                } else if req.starts_with("GET /v1/health ") {
                    ("200 OK", r#"{"ok":true}"#)
                } else if req.starts_with("POST /v1/hooks/decide-flow ") {
                    ("200 OK", r#"{"allow":true}"#)
                } else if req.starts_with("GET /v1/hooks/brief-line ") {
                    ("200 OK", r#"{"line":"One queued update ready."}"#)
                } else {
                    ("404 Not Found", r#"{"error":"not_found"}"#)
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
            seen
        })
    }

    #[tokio::test]
    async fn hooks_roundtrip_auth_privacy_fence_and_150ms_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("plugin.sock");
        let cfg = Config::new(sock.clone(), Zeroizing::new(TEST_TOKEN.to_owned()), None);
        let server = spawn_mock_plugin(sock.clone(), 0).await;

        // 1. Health, decide_flow, and brief_line work on clean inputs.
        assert!(health(&cfg).await);
        assert_eq!(
            decide_flow(&cfg, "user-1", "tasks", "flow", false, json!({"ok": true})).await,
            Some(true)
        );
        assert_eq!(
            brief_line(&cfg, "user-1", false).await.as_deref(),
            Some("One queued update ready.")
        );

        // 2. Diary/temporary inputs short-circuit BEFORE touching the socket.
        assert_eq!(
            decide_flow(&cfg, "user-1", "diary", "flow", true, json!({})).await,
            None
        );
        assert_eq!(brief_line(&cfg, "user-1", true).await, None);

        // 3. Wrong token fails closed.
        let bad_cfg = Config::new(
            sock,
            Zeroizing::new("wrong-token-value-0123456789abcdef0123456789".to_owned()),
            None,
        );
        assert!(!health(&bad_cfg).await);
        let seen = server.await.unwrap();
        assert_eq!(seen.len(), 4, "diary/temp calls must never hit the socket");

        // 4. Slow plugin (>150ms) times out fail-closed.
        let slow_sock = dir.path().join("slow.sock");
        let slow_cfg = Config::new(slow_sock.clone(), Zeroizing::new(TEST_TOKEN.to_owned()), None);
        let slow_srv = spawn_mock_plugin(slow_sock, 300).await;
        assert!(!health(&slow_cfg).await);
        assert_eq!(
            decide_flow(&slow_cfg, "user-1", "tasks", "flow", false, json!({})).await,
            None
        );
        assert_eq!(brief_line(&slow_cfg, "user-1", false).await, None);
        slow_srv.abort();

        // 5. Wrong expected_peer_uid fails closed on Linux.
        #[cfg(target_os = "linux")]
        {
            let uid_sock = dir.path().join("uid.sock");
            let wrong_uid = u32::MAX - 1;
            let uid_cfg = Config::new(
                uid_sock.clone(),
                Zeroizing::new(TEST_TOKEN.to_owned()),
                Some(wrong_uid),
            );
            let uid_srv = spawn_mock_plugin(uid_sock, 0).await;
            assert!(!health(&uid_cfg).await);
            uid_srv.abort();
        }
    }
}
