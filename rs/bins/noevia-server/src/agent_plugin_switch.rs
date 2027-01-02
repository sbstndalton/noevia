//! Thin, generic external agent-plugin Unix-socket switch (strictly **OFF** by default).
//!
//! Contains **zero** autonomy, heartbeat, dreaming, or persona logic. When
//! `NOEVIA_AGENT_PLUGIN_SOCKET` is unset or empty, this module performs zero I/O, owns zero routes,
//! and changes zero behavior.
//!
//! Security invariants:
//! - Unix domain socket only (`<= 103` bytes, absolute, normalized, no `..`, no symlinks/control
//!   chars, never inside Diary, Novie home, OpenCloud, or system roots).
//! - Pre-provisioned shared bearer token file (`NOEVIA_AGENT_PLUGIN_TOKEN_FILE`): ancestor-walked
//!   via `openat(..., O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)`, regular non-symlink file, `nlink == 1`,
//!   exact mode in `{0400, 0440, 0600, 0640}`, `32..=256` printable ASCII bytes held in
//!   [`Zeroizing<String>`] without unzeroized copies.
//! - On Linux, `NOEVIA_AGENT_PLUGIN_PEER_UID` (`SO_PEERCRED`) is **required** when
//!   `NOEVIA_AGENT_PLUGIN_SOCKET` is set, and verified immediately after `connect()` **before**
//!   constructing or sending the bearer token header or any request bytes.
//! - Server-side auth, role, Origin/CSRF, `Credential::Session`-only manual owner check (for trait
//!   decisions), `gate_embedded_blocking` (for `/app/novies-place*`), and Diary/temporary-session
//!   fences (duplicate headers, percent-decoded query, non-UTF-8 rejection, JSON escape decoding,
//!   and ambient taint) run in `noevia-server` BEFORE touching the socket.
//! - Sandboxing CSP applied on proxied HTML and JSON responses; `Transfer-Encoding: chunked`
//!   rejected and `Content-Length` verified.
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
/// Expected Linux peer UID (`SO_PEERCRED`) env var (required on Linux when [`SOCKET_ENV`] is set).
pub const PEER_UID_ENV: &str = "NOEVIA_AGENT_PLUGIN_PEER_UID";

/// Maximum Unix socket path length (`sun_path` usable bytes across Linux & BSD/macOS).
const MAX_SOCKET_PATH_BYTES: usize = 103;
/// Maximum token file size accepted (4 KiB).
const MAX_TOKEN_FILE_BYTES: u64 = 4_096;
/// Minimum bearer token length (bytes).
pub const MIN_TOKEN_BYTES: usize = 32;
/// Maximum bearer token length (bytes).
pub const MAX_TOKEN_BYTES: usize = 256;
/// Maximum query string length accepted on proxied routes.
const MAX_QUERY_BYTES: usize = 2_048;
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

/// Strict sandboxing CSP matching `novies_place_routes.rs` for proxied HTML.
const CSP_HTML_SANDBOX: &str =
    "sandbox; default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";
/// Strict CSP for proxied JSON API responses.
const CSP_JSON: &str = "default-src 'none'; frame-ancestors 'none'";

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
    /// Whether `NOEVIA_NPU_ATTENTION_HOOK_V1=1` is active (forwarded as `x-noevia-npu-hook-enabled`).
    pub npu_hook_enabled: bool,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentPluginConfig")
            .field("socket_path", &self.socket_path)
            .field("token", &"[REDACTED]")
            .field("expected_peer_uid", &self.expected_peer_uid)
            .field("npu_hook_enabled", &self.npu_hook_enabled)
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
            npu_hook_enabled: false,
        }
    }

    /// Return a copy with [`Self::npu_hook_enabled`] set (forwarded via `x-noevia-npu-hook-enabled`).
    #[must_use]
    pub fn with_npu_hook_enabled(mut self, enabled: bool) -> Self {
        self.npu_hook_enabled = enabled;
        self
    }

    /// Parse from an env lookup closure. Returns `Ok(None)` when [`SOCKET_ENV`] is unset/empty.
    ///
    /// On Linux, [`PEER_UID_ENV`] is **required** whenever [`SOCKET_ENV`] is configured so
    /// `SO_PEERCRED` always authenticates the peer UID before any bearer token bytes leave `web`.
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
            None => {
                #[cfg(target_os = "linux")]
                {
                    return Err(format!("{SOCKET_ENV} requires {PEER_UID_ENV}"));
                }
                #[cfg(not(target_os = "linux"))]
                {
                    None
                }
            }
            Some(raw) => {
                let uid = raw
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| format!("{PEER_UID_ENV}: invalid uid"))?;
                Some(uid)
            }
        };
        let npu_hook_enabled = crate::node_presence::parse_strict(
            crate::config::NPU_ATTENTION_HOOK_V1,
            get(crate::config::NPU_ATTENTION_HOOK_V1).as_deref(),
        )?;
        Ok(Some(Self {
            socket_path,
            token,
            expected_peer_uid,
            npu_hook_enabled,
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
        "noevia_diary",
        "/diary",
        "/state/diary",
        "/backup-src/diary",
        "/api/diary",
        "diary-reader",
        "diary_ro",
        "diary.db",
        "diaryro",
        "diary-private",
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
        "/bin",
        "/sbin",
        "/lib",
        "/lib64",
        "/boot",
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
        "/bin/",
        "/sbin/",
        "/lib/",
        "/lib64/",
        "/boot/",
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

/// Validate the plugin Unix domain socket path (`<= 103` bytes, absolute, non-forbidden).
pub fn validate_socket_path(raw: &str) -> Result<PathBuf, &'static str> {
    validate_abs_normalized_path(raw, MAX_SOCKET_PATH_BYTES)
}

/// Walk every directory component from `/` strictly via `openat(..., O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)`
/// so ancestor symlinks cannot redirect opens to forbidden files or sockets.
#[cfg(unix)]
fn open_dir_nofollow_walk(dir_path: &Path) -> Result<std::os::fd::OwnedFd, &'static str> {
    use nix::fcntl::{open, openat, OFlag};
    use nix::sys::stat::{fstat, Mode, SFlag};

    let mut cur = open(
        "/",
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .map_err(|_| "open_root_failed")?;
    for comp in dir_path.components() {
        match comp {
            Component::RootDir | Component::CurDir => {}
            Component::Normal(seg) => {
                let next = openat(
                    &cur,
                    seg,
                    OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
                    Mode::empty(),
                )
                .map_err(|_| "ancestor_symlink_or_unreadable")?;
                let st = fstat(&next).map_err(|_| "ancestor_stat_failed")?;
                if (SFlag::from_bits_truncate(st.st_mode) & SFlag::S_IFMT) != SFlag::S_IFDIR {
                    return Err("ancestor_not_dir");
                }
                cur = next;
            }
            _ => return Err("invalid_path_component"),
        }
    }
    Ok(cur)
}

/// Verify via `openat` + `O_NOFOLLOW` ancestor walk that the socket leaf is a real Unix socket.
#[cfg(unix)]
fn verify_socket_nofollow(socket_path: &Path) -> Result<(), &'static str> {
    use nix::sys::stat::{fstatat, SFlag};
    use nix::fcntl::AtFlags;

    let parent = socket_path.parent().ok_or("socket_no_parent")?;
    let leaf = socket_path.file_name().ok_or("socket_no_leaf")?;
    let parent_fd = open_dir_nofollow_walk(parent)?;
    let st = fstatat(&parent_fd, leaf, AtFlags::AT_SYMLINK_NOFOLLOW)
        .map_err(|_| "socket_unavailable")?;
    if (SFlag::from_bits_truncate(st.st_mode) & SFlag::S_IFMT) != SFlag::S_IFSOCK {
        return Err("not_a_socket");
    }
    Ok(())
}

/// Read and validate the shared bearer token file into [`Zeroizing<String>`].
///
/// Ancestor-walks from `/` with `O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`, requires a non-symlink
/// regular file with `st_nlink == 1`, exact mode in `{0400, 0440, 0600, 0640}`, size `<= 4096`
/// bytes, and trimmed printable ASCII content of length `32..=256`.
pub fn read_token_file(raw_path: &str) -> Result<Zeroizing<String>, &'static str> {
    use std::io::Read as _;

    let normalized = validate_abs_normalized_path(raw_path, 256)?;

    #[cfg(unix)]
    let file = {
        use nix::fcntl::{openat, OFlag};
        use nix::sys::stat::{fstat, Mode, SFlag};

        let parent = normalized.parent().ok_or("invalid_token_path")?;
        let leaf = normalized.file_name().ok_or("invalid_token_path")?;
        let parent_fd = open_dir_nofollow_walk(parent).map_err(|_| "unreadable_token_file")?;
        let fd = openat(
            &parent_fd,
            leaf,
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
        // Strict allowlist: no execute, no setuid/setgid/sticky, no group-write, no world bits.
        if !matches!(st.st_mode & 0o7777, 0o400 | 0o440 | 0o600 | 0o640) {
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
    // Move bytes without leaving an unzeroized Vec copy on error (L2).
    let moved = std::mem::take(&mut *buf);
    let raw = Zeroizing::new(
        String::from_utf8(moved).map_err(|_| "invalid_token_chars")?,
    );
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
    requires_agents_allowlist: bool,
    requires_admin: bool,
    requires_manual_owner: bool,
    is_embedded_place: bool,
    max_reply_bytes: usize,
    is_html: bool,
}

/// Wire header carrying whether `NOEVIA_NPU_ATTENTION_HOOK_V1=1` is enabled.
const NPU_HOOK_HEADER: &str = "x-noevia-npu-hook-enabled";

fn npu_hook_header_value(enabled: bool) -> &'static str {
    if enabled {
        "1"
    } else {
        "0"
    }
}

/// Fail-closed hidden `404` response matching in-tree `agents_routes::not_found()` with strict
/// anti-framing and `default-src 'none'` CSP headers.
fn hidden_not_found() -> Response<Body> {
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::X_FRAME_OPTIONS, "DENY")
        .header(header::CONTENT_SECURITY_POLICY, CSP_JSON)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::REFERRER_POLICY, "no-referrer")
        .body(Body::from(r#"{"error":"not found"}"#))
        .unwrap_or_else(|_| reply::error(StatusCode::NOT_FOUND, "not found", true))
}

/// Match in-tree `agents_routes::serve`: fail-closed check against `agents.store.admin().allows(&user)`.
/// Returns `false` when `app.agents` is absent, store lookup fails, or `user` is not allowlisted
/// (including non-allowlisted admins).
async fn user_allowed_for_agents(app: &Arc<App>, user_id: &str) -> bool {
    let Some(svc) = app.agents.clone() else {
        return false;
    };
    let uid = user_id.to_owned();
    tokio::task::spawn_blocking(move || svc.store.admin().map(|a| a.allows(&uid)).unwrap_or(false))
        .await
        .unwrap_or(false)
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
        || low.contains("%00")
        || low.contains("%2e")
        || low.contains("%2f")
        || low.contains("%5c")
        || raw.contains('\\')
        || raw.contains('\0')
        || has_control_chars(raw)
}

/// Repeatedly percent-decode (up to 3 rounds) to catch single/double-encoded markers.
fn percent_decode_bounded(raw: &str) -> String {
    let mut cur = raw.to_owned();
    for _ in 0..3 {
        let bytes = cur.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut changed = false;
        let mut i = 0;
        while let Some(&b) = bytes.get(i) {
            if b == b'%' {
                if let (Some(&b1), Some(&b2)) = (bytes.get(i + 1), bytes.get(i + 2)) {
                    if let (Some(hi), Some(lo)) = (hex_val(b1), hex_val(b2)) {
                        out.push((hi << 4) | lo);
                        i += 3;
                        changed = true;
                        continue;
                    }
                }
            }
            out.push(b);
            i += 1;
        }
        if !changed {
            break;
        }
        cur = String::from_utf8_lossy(&out).into_owned();
    }
    cur
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Normalize JSON `\u00xx` and `\/` escapes so obfuscated Diary markers are caught.
fn decode_simple_json_escapes(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if b == b'\\' {
            if let Some(&next) = bytes.get(i + 1) {
                if next == b'/' {
                    out.push('/');
                    i += 2;
                    continue;
                }
                if next == b'u' {
                    if let Some(hex_bytes) = bytes.get(i + 2..i + 6) {
                        if let Ok(hex) = std::str::from_utf8(hex_bytes) {
                            if let Ok(code) = u32::from_str_radix(hex, 16) {
                                if let Some(ch) = char::from_u32(code) {
                                    out.push(ch);
                                    i += 6;
                                    continue;
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(ch) = raw.get(i..).and_then(|s| s.chars().next()) {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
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
            requires_agents_allowlist: true,
            requires_admin: false,
            requires_manual_owner: false,
            is_embedded_place: false,
            max_reply_bytes: MAX_JSON_REPLY_BYTES,
            is_html: false,
        }),
        (
            &Method::POST,
            ["api", "agents", "waiting-room", id, act @ ("promote" | "dismiss" | "defer")],
        ) if id_ok(id) => Some(MappedRoute {
            plugin_path: format!("/v1/waiting-room/{id}/{act}"),
            requires_agents_allowlist: true,
            requires_admin: false,
            requires_manual_owner: false,
            is_embedded_place: false,
            max_reply_bytes: MAX_JSON_REPLY_BYTES,
            is_html: false,
        }),
        (&Method::GET, ["api", "agents", "memory"]) => Some(MappedRoute {
            plugin_path: "/v1/memory".to_owned(),
            requires_agents_allowlist: true,
            requires_admin: false,
            requires_manual_owner: false,
            is_embedded_place: false,
            max_reply_bytes: MAX_JSON_REPLY_BYTES,
            is_html: false,
        }),
        (&Method::GET, ["api", "agents", "identity"]) => Some(MappedRoute {
            plugin_path: "/v1/identity".to_owned(),
            requires_agents_allowlist: true,
            requires_admin: false,
            requires_manual_owner: false,
            is_embedded_place: false,
            max_reply_bytes: MAX_JSON_REPLY_BYTES,
            is_html: false,
        }),
        (
            &Method::POST,
            ["api", "agents", "identity", "traits", id, act @ ("approve" | "reject")],
        ) if id_ok(id) => Some(MappedRoute {
            plugin_path: format!("/v1/identity/traits/{id}/{act}"),
            requires_agents_allowlist: true,
            requires_admin: false,
            requires_manual_owner: true,
            is_embedded_place: false,
            max_reply_bytes: MAX_JSON_REPLY_BYTES,
            is_html: false,
        }),
        (
            &Method::GET,
            ["api", "brain", "harness", leaf @ ("now" | "feed" | "mind" | "memories" | "who" | "tick")],
        ) => Some(MappedRoute {
            plugin_path: format!("/v1/harness/{leaf}"),
            requires_agents_allowlist: false,
            requires_admin: true,
            requires_manual_owner: false,
            is_embedded_place: false,
            max_reply_bytes: MAX_JSON_REPLY_BYTES,
            is_html: false,
        }),
        (&Method::GET | &Method::HEAD, ["app", "novies-place"] | ["app", "novies-place", ""]) => {
            Some(MappedRoute {
                plugin_path: "/app/novies-place/".to_owned(),
                requires_agents_allowlist: false,
                requires_admin: true,
                requires_manual_owner: false,
                is_embedded_place: true,
                max_reply_bytes: MAX_HTML_REPLY_BYTES,
                is_html: true,
            })
        }
        (&Method::GET | &Method::HEAD, ["app", "novies-place", "meta"]) => Some(MappedRoute {
            plugin_path: "/app/novies-place/meta".to_owned(),
            requires_agents_allowlist: false,
            requires_admin: true,
            requires_manual_owner: false,
            is_embedded_place: true,
            max_reply_bytes: MAX_JSON_REPLY_BYTES,
            is_html: false,
        }),
        _ => None,
    }
}

/// Returns `true` when `path` belongs to the external agent-plugin route surface.
#[must_use]
pub fn owns(path: &str) -> bool {
    path == "/api/agents/waiting-room"
        || path.starts_with("/api/agents/waiting-room/")
        || path == "/api/agents/memory"
        || path == "/api/agents/identity"
        || path.starts_with("/api/agents/identity/")
        || HARNESS_PATHS.contains(&path)
        || path == "/app/novies-place"
        || path == "/app/novies-place/"
        || path == "/app/novies-place/meta"
}

/// Returns raw `text` plus up to 3 rounds of bounded JSON-escape and percent-decoded variants.
fn decoded_candidates(text: &str) -> Vec<String> {
    let mut cur = text.to_owned();
    let mut candidates = Vec::with_capacity(4);
    candidates.push(cur.clone());
    for _ in 0..3 {
        let next = percent_decode_bounded(&decode_simple_json_escapes(&cur));
        if next == cur {
            break;
        }
        candidates.push(next.clone());
        cur = next;
    }
    candidates
}

/// Returns `true` when `text` (or its decoded JSON/percent form) carries any Diary/temp marker.
fn touches_diary_or_temp(text: &str) -> bool {
    let candidates = decoded_candidates(text);
    for candidate in &candidates {
        let low = candidate.to_ascii_lowercase();
        for marker in [
            "noevia-diary",
            "noevia_diary",
            "/diary",
            "/state/diary",
            "/backup-src/diary",
            "/api/diary",
            "diary-reader",
            "diary_ro",
            "diary.db",
            "diaryro",
            "diary_private",
            "diaryprivate",
            "diary-private",
            "temporarynorecord",
            "temporary-no-record",
            "temporary_no_record",
            "opencloud-drive",
            "notes to check",
        ] {
            if low.contains(marker) {
                return true;
            }
        }
    }
    false
}

/// Verify **all** values of Diary/temporary/privacy headers before connecting to the plugin socket.
///
/// `x-noevia-privacy` uses a strict **fail-closed allowlist**: only empty or standard non-private
/// labels (`normal`, `standard`, `default`, `public`) are permitted; every unknown value,
/// comma-separated list, or non-UTF-8 byte sequence is rejected.
fn header_is_diary_or_temp(parts: &axum::http::request::Parts) -> bool {
    for name in ["x-noevia-diary", "x-noevia-temporary", "x-diary-private"] {
        for val in parts.headers.get_all(name) {
            match val.to_str() {
                Ok(s) => {
                    if !s.is_empty() && s != "0" && !s.eq_ignore_ascii_case("false") {
                        return true;
                    }
                }
                Err(_) => return true,
            }
        }
    }
    for val in parts.headers.get_all("x-noevia-privacy") {
        match val.to_str() {
            Ok(s) => {
                let low = s.trim().to_ascii_lowercase();
                if !matches!(
                    low.as_str(),
                    "" | "normal" | "standard" | "default" | "public"
                ) {
                    return true;
                }
            }
            Err(_) => return true,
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
    if !path_and_query.starts_with('/')
        || has_control_chars(path_and_query)
        || path_and_query.bytes().any(|b| b.is_ascii_whitespace())
    {
        return Err("invalid_plugin_path");
    }
    if body.len() > MAX_REQUEST_BODY_BYTES {
        return Err("request_too_large");
    }
    for (k, v) in extra_headers {
        if has_control_chars(k) || has_control_chars(v) {
            return Err("invalid_header");
        }
    }

    let sock_for_check = cfg.socket_path.clone();
    let fut = async {
        // L1 + H2: Ancestor-walk socket verification runs inside spawn_blocking AND timeout.
        tokio::task::spawn_blocking(move || verify_socket_nofollow(&sock_for_check))
            .await
            .map_err(|_| "socket_check_join_failed")??;

        let mut stream = tokio::net::UnixStream::connect(&cfg.socket_path)
            .await
            .map_err(|_| "connect_failed")?;

        // H2: Verify Linux SO_PEERCRED BEFORE constructing or transmitting the bearer token header.
        verify_peer_uid(&stream, cfg.expected_peer_uid)?;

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
            head.push_str(k);
            head.push_str(": ");
            head.push_str(v);
            head.push_str("\r\n");
        }
        head.push_str("\r\n");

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
            raw.extend_from_slice(chunk.get(..n).ok_or("read_failed")?);
        }
        parse_http_response(&raw, max_reply_bytes, method == "HEAD")
    };

    tokio::time::timeout(timeout, fut)
        .await
        .map_err(|_| "plugin_timeout")?
}

fn parse_http_response(
    raw: &[u8],
    max_body_bytes: usize,
    is_head: bool,
) -> Result<PluginHttpResponse, &'static str> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("malformed_response")?;
    let head_bytes = raw.get(..split).ok_or("malformed_response")?;
    let head = std::str::from_utf8(head_bytes).map_err(|_| "malformed_headers")?;
    let body = raw.get(split + 4..).ok_or("malformed_response")?;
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
    if !(200..600).contains(&status) {
        return Err("invalid_status");
    }
    let mut content_type = "application/json".to_owned();
    let mut content_length: Option<usize> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let name = k.trim();
            let val = v.trim();
            // L3: Reject chunked transfer encoding and duplicate Content-Length headers.
            if name.eq_ignore_ascii_case("transfer-encoding") {
                return Err("chunked_encoding_forbidden");
            }
            if name.eq_ignore_ascii_case("content-length") {
                if content_length.is_some() {
                    return Err("duplicate_content_length");
                }
                let parsed = val.parse::<usize>().map_err(|_| "invalid_content_length")?;
                content_length = Some(parsed);
            }
            if name.eq_ignore_ascii_case("content-type")
                && !has_control_chars(val)
                && val.len() <= 128
            {
                content_type = val.to_owned();
            }
        }
    }
    if is_head {
        if !body.is_empty() {
            return Err("truncated_or_extra_body");
        }
    } else if let Some(expected_len) = content_length {
        if body.len() != expected_len {
            return Err("truncated_or_extra_body");
        }
    }
    Ok(PluginHttpResponse {
        status,
        content_type,
        body: body.to_vec(),
    })
}

/// Sanitize and truncate a wire-format string field for `decide_flow` (no autonomy logic).
fn sanitize_hook_field(raw: &str, max_chars: usize, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.chars().take(max_chars).collect()
    } else {
        trimmed.chars().take(max_chars).collect()
    }
}

/// Compute lowercase 64-hex SHA-256 digest for `decide_flow`'s `world_state_hash` wire field.
fn sha256_hex(input: &[u8]) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(input);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Build the flat JSON wire payload expected by `POST /v1/hooks/decide-flow`.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn decide_flow_payload(
    channel: &str,
    family: &str,
    target_id: &str,
    signature: &str,
    title: &str,
    body_text: &str,
    kind: &str,
    is_brief: bool,
    local_minute_of_day: u32,
) -> Value {
    let mut hash_input = Vec::with_capacity(title.len() + 1 + body_text.len());
    hash_input.extend_from_slice(title.as_bytes());
    hash_input.push(0);
    hash_input.extend_from_slice(body_text.as_bytes());
    let title_clean = sanitize_hook_field(title, 160, "Update");
    let summary_clean = sanitize_hook_field(body_text, 400, &title_clean);
    let rationale_clean = sanitize_hook_field(&format!("{title_clean}: {summary_clean}"), 512, &title_clean);
    json!({
        "channel": sanitize_hook_field(channel, 64, "proactive"),
        "family": sanitize_hook_field(family, 64, "thread_followup"),
        "target_id": sanitize_hook_field(target_id, 128, "item"),
        "signature": sanitize_hook_field(signature, 128, "event"),
        "world_state_hash": sha256_hex(&hash_input),
        "rationale": rationale_clean,
        "title": title_clean,
        "summary": summary_clean,
        "kind": sanitize_hook_field(kind, 32, "update"),
        "is_brief": is_brief,
        "local_minute_of_day": local_minute_of_day.min(1439),
    })
}

/// Readiness probe (`GET /v1/health`, strict `<= 150 ms` deadline).
#[cfg(unix)]
pub async fn health(cfg: &Config) -> bool {
    let npu_hook_hdr = npu_hook_header_value(cfg.npu_hook_enabled);
    round_trip(
        cfg,
        "GET",
        "/v1/health",
        &[(NPU_HOOK_HEADER, npu_hook_hdr)],
        &[],
        HOOK_DEADLINE,
        4096,
    )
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
    if !id_ok(user_id) || touches_diary_or_temp(channel) || touches_diary_or_temp(family) {
        return None;
    }
    let body_val = match payload {
        Value::Object(mut map) => {
            map.insert("schemaVersion".to_owned(), json!(1));
            map.insert("channel".to_owned(), json!(channel));
            map.insert("family".to_owned(), json!(family));
            Value::Object(map)
        }
        other => json!({
            "schemaVersion": 1,
            "userId": user_id,
            "channel": channel,
            "family": family,
            "payload": other,
        }),
    };
    let encoded = serde_json::to_vec(&body_val).ok()?;
    if encoded.len() > MAX_REQUEST_BODY_BYTES {
        return None;
    }
    // M3 defense-in-depth: never send Diary/temporary markers inside hook payload.
    let encoded_str = std::str::from_utf8(&encoded).ok()?;
    if touches_diary_or_temp(encoded_str) {
        return None;
    }
    let npu_hook_hdr = npu_hook_header_value(cfg.npu_hook_enabled);
    let resp = round_trip(
        cfg,
        "POST",
        "/v1/hooks/decide-flow",
        &[
            ("content-type", "application/json"),
            ("x-noevia-user", user_id),
            (NPU_HOOK_HEADER, npu_hook_hdr),
        ],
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
    parsed.get("allow").and_then(Value::as_bool).or_else(|| {
        match parsed.get("decision").and_then(Value::as_str) {
            Some("notify_owner") => Some(true),
            Some("silent" | "defer_to_waiting_room") => Some(false),
            _ => None,
        }
    })
}

/// Returns `true` when `text` (or its decoded JSON/percent form) carries any Diary/temp marker
/// or canonical free-text Diary/privacy-lock phrase (`autorouter::npu_tool_gate::is_privacy_locked_message`).
fn is_privacy_locked_or_diary(text: &str) -> bool {
    if touches_diary_or_temp(text) {
        return true;
    }
    decoded_candidates(text)
        .iter()
        .any(|c| autorouter::npu_tool_gate::is_privacy_locked_message(c))
}

/// Optional generic local NPU S1 classification helper for callers paired with a
/// `network_mode: none` external agent plugin (`NOEVIA_NPU_ATTENTION_HOOK_V1=1` +
/// `NOEVIA_AGENT_PLUGIN_SOCKET`, with local waiting room OFF).
///
/// Fails closed to `None` when disabled, when `is_diary_or_temp` is true, when ambient Diary
/// taint is active, when `text` carries any Diary/temporary marker or free-text privacy-lock
/// phrase (including percent-/JSON-escaped forms), or when the local NPU S1 `/classify` call
/// fails origin/CIDR validation, times out, or returns invalid data.
/// Contains **zero** attention-waiting-room, own-will, or heartbeat logic and performs zero
/// network access from the plugin sidecar.
#[cfg(unix)]
pub async fn local_npu_classify_hint(
    enabled: bool,
    s1_base_url: &str,
    allowed_cidrs: &[crate::npu_tool_gate::NpuS1Cidr],
    text: &str,
    is_diary_or_temp: bool,
    timeout_ms: u64,
) -> Option<crate::npu_tool_gate::GenericNpuClassification> {
    if !enabled
        || is_diary_or_temp
        || crate::egress::is_current_context_tainted_async().await
        || is_privacy_locked_or_diary(text)
    {
        return None;
    }
    crate::npu_tool_gate::classify_s1_generic(s1_base_url, allowed_cidrs, text, timeout_ms)
        .await
        .ok()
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
    let npu_hook_hdr = npu_hook_header_value(cfg.npu_hook_enabled);
    let resp = round_trip(
        cfg,
        "GET",
        "/v1/hooks/brief-line",
        &[("x-noevia-user", user_id), (NPU_HOOK_HEADER, npu_hook_hdr)],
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
    let line = parsed
        .get("line")
        .and_then(Value::as_str)
        .or_else(|| {
            parsed
                .get("lines")
                .and_then(Value::as_array)
                .and_then(|arr| arr.iter().find_map(Value::as_str))
        })?
        .trim();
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

    // L6: Authenticate FIRST before route matching so unauthenticated probes can't enumerate routes.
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
    let is_embedded = path == "/app/novies-place"
        || path == "/app/novies-place/"
        || path == "/app/novies-place/meta";
    let layer = Arc::clone(&app.identity);
    let now = identity::now_ms();
    let auth_path = path.clone();
    // M4: Use gate_embedded_blocking (requires Session + Sec-Fetch-Site) for /app/novies-place*.
    let gated = tokio::task::spawn_blocking(move || {
        if is_embedded {
            layer.gate_embedded_blocking(&creds, now)
        } else {
            layer.gate_blocking(&creds, &auth_path, now)
        }
    })
    .await;
    let account = match gated {
        Ok(Ok(account)) => account,
        Ok(Err(rejection)) => return rejection.into_response(),
        Err(_) => return identity::Rejection::Unavailable.into_response(),
    };

    if let Some(q) = parts.uri.query() {
        if q.len() > MAX_QUERY_BYTES || path_has_forbidden_encoding(q) || touches_diary_or_temp(q) {
            return reply::error(StatusCode::BAD_REQUEST, "invalid query", true);
        }
    }
    let Some(mapped) = map_route(&parts.method, &path) else {
        return hidden_not_found();
    };

    // Match in-tree agents_routes::serve allowlist hide rule BEFORE checking roles, taint, body,
    // or touching the plugin Unix socket: non-allowlisted users (including admins) get 404.
    if mapped.requires_agents_allowlist && !user_allowed_for_agents(app, &account.user.id).await {
        return hidden_not_found();
    }

    let is_admin = account.user.role == server_auth::Role::Admin
        && account.account_role == server_auth::Role::Admin;
    // M1: Strictly require Credential::Session (never Legacy UI_AUTH_TOKEN, service, or device token).
    let is_session = matches!(account.credential, server_auth::Credential::Session { .. });
    if mapped.is_embedded_place && (!is_admin || !is_session) {
        return reply::error(StatusCode::FORBIDDEN, "owner only", true);
    }
    if mapped.requires_admin && !is_admin {
        return reply::error(StatusCode::FORBIDDEN, "Administrator required", true);
    }
    let is_manual = is_session && account.user.role == account.account_role;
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
        // M2: Reject non-UTF-8 request bodies instead of silently skipping the Diary marker scan.
        let Ok(text) = std::str::from_utf8(&body_bytes) else {
            return reply::error(StatusCode::BAD_REQUEST, "Body must be valid UTF-8", true);
        };
        if touches_diary_or_temp(text) {
            return reply::error(
                StatusCode::FORBIDDEN,
                "Diary or temporary content cannot be forwarded to external plugins.",
                true,
            );
        }
    }

    let target = match parts.uri.query() {
        Some(q) if !q.is_empty() => format!("{}?{q}", mapped.plugin_path),
        _ => mapped.plugin_path.clone(),
    };
    let role_str = if is_admin { "admin" } else { "member" };
    let trigger_str = if is_manual {
        "manual"
    } else if account.is_service() {
        "service"
    } else {
        "token"
    };
    let npu_hook_hdr = npu_hook_header_value(app.config.npu_attention_hook_v1);
    let mut headers: Vec<(&str, &str)> = vec![
        ("x-noevia-user", account.user.id.as_str()),
        ("x-noevia-role", role_str),
        ("x-noevia-trigger", trigger_str),
        (NPU_HOOK_HEADER, npu_hook_hdr),
    ];
    if is_session {
        headers.push(("x-noevia-credential", "session"));
    }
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
            let status = StatusCode::from_u16(resp.status).unwrap_or(StatusCode::BAD_GATEWAY);
            // H1: Always apply strict sandboxing CSP on HTML and strict CSP on JSON responses.
            let (out_ct, csp) = if mapped.is_html && resp.content_type.starts_with("text/html") {
                ("text/html; charset=utf-8", CSP_HTML_SANDBOX)
            } else {
                ("application/json", CSP_JSON)
            };
            let mut builder = Response::builder()
                .status(status)
                .header(header::CONTENT_TYPE, out_ct)
                .header(header::CACHE_CONTROL, "no-store")
                .header("content-security-policy", csp)
                .header("x-content-type-options", "nosniff")
                .header("referrer-policy", "no-referrer");
            if mapped.is_html {
                builder = builder
                    .header("permissions-policy", "camera=(), microphone=(), geolocation=()");
            }
            builder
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
        let exec_tok = write_token(dir.path(), "exec.tok", 0o750, TEST_TOKEN);
        let world_tok = write_token(dir.path(), "world.tok", 0o644, TEST_TOKEN);
        let group_w_tok = write_token(dir.path(), "gw.tok", 0o660, TEST_TOKEN);
        let short_tok = write_token(dir.path(), "short.tok", 0o600, "too-short");
        assert!(read_token_file(good_tok.to_str().unwrap()).is_ok());
        assert_eq!(
            read_token_file(exec_tok.to_str().unwrap()),
            Err("insecure_token_mode")
        );
        assert_eq!(
            read_token_file(world_tok.to_str().unwrap()),
            Err("insecure_token_mode")
        );
        assert_eq!(
            read_token_file(group_w_tok.to_str().unwrap()),
            Err("insecure_token_mode")
        );
        assert_eq!(read_token_file(short_tok.to_str().unwrap()), Err("weak_token"));

        // Symlink token file rejected.
        let sym_tok = dir.path().join("sym.tok");
        std::os::unix::fs::symlink(&good_tok, &sym_tok).unwrap();
        assert!(read_token_file(sym_tok.to_str().unwrap()).is_err());

        // Forbidden paths rejected (including system roots & Diary markers).
        for bad in [
            "relative/plugin.sock",
            "/tmp/../etc/plugin.sock",
            "/var/lib/noevia-diary/plugin.sock",
            "/var/lib/noevia_diary/plugin.sock",
            "/state/diary/plugin.sock",
            "/home/novie/plugin.sock", // host-hygiene: allow home-path -- synthetic forbidden-path refusal test
            "/tmp/OpenCloud-Drive/plugin.sock",
            "/etc/plugin.sock",
            "/bin/plugin.sock",
            "/boot/plugin.sock",
        ] {
            assert!(
                validate_socket_path(bad).is_err(),
                "expected refusal for {bad}"
            );
        }

        // Socket requires token file.
        let err = Config::from_lookup(&|k| match k {
            SOCKET_ENV => Some("/tmp/synthetic-plugin.sock".into()),
            _ => None,
        })
        .unwrap_err();
        assert!(err.contains(TOKEN_FILE_ENV));

        // On Linux, socket also requires NOEVIA_AGENT_PLUGIN_PEER_UID (H2).
        #[cfg(target_os = "linux")]
        {
            let err_uid = Config::from_lookup(&|k| match k {
                SOCKET_ENV => Some("/tmp/synthetic-plugin.sock".into()),
                TOKEN_FILE_ENV => Some(good_tok.to_str().unwrap().to_owned()),
                _ => None,
            })
            .unwrap_err();
            assert!(err_uid.contains(PEER_UID_ENV));
        }
    }

    #[test]
    fn diary_fence_catches_percent_encoded_json_escaped_and_duplicate_headers() {
        assert!(touches_diary_or_temp("noevia%2ddiary"));
        assert!(touches_diary_or_temp("%64iary_private"));
        assert!(touches_diary_or_temp(r#"{"x":"noevia\u002ddiary"}"#));
        assert!(touches_diary_or_temp(r#"{"x":"\/diary\/2027"}"#));
        assert!(touches_diary_or_temp("temporary%6eorecord"));
        assert!(touches_diary_or_temp("diary-reader"));
        assert!(!touches_diary_or_temp("ordinary tasks summary"));

        let req = Request::builder()
            .uri("/api/agents/waiting-room")
            .header("x-noevia-diary", "0")
            .header("x-noevia-diary", "1")
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();
        assert!(header_is_diary_or_temp(&parts));

        let priv_req = Request::builder()
            .uri("/api/agents/waiting-room")
            .header("x-noevia-privacy", "diary")
            .body(())
            .unwrap();
        let (priv_parts, _) = priv_req.into_parts();
        assert!(header_is_diary_or_temp(&priv_parts));
    }

    #[test]
    fn parse_http_response_rejects_chunked_and_truncated_bodies() {
        let chunked = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
        assert_eq!(
            parse_http_response(chunked, 4096, false).unwrap_err(),
            "chunked_encoding_forbidden"
        );
        let truncated = b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\nshort";
        assert_eq!(
            parse_http_response(truncated, 4096, false).unwrap_err(),
            "truncated_or_extra_body"
        );
        let head_ok = b"HTTP/1.1 200 OK\r\nContent-Length: 42\r\n\r\n";
        assert_eq!(parse_http_response(head_ok, 4096, true).unwrap().status, 200);
        let head_bad = b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nbody";
        assert_eq!(
            parse_http_response(head_bad, 4096, true).unwrap_err(),
            "truncated_or_extra_body"
        );
        let dup_cl = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\nok";
        assert_eq!(
            parse_http_response(dup_cl, 4096, false).unwrap_err(),
            "duplicate_content_length"
        );
        let info_status = b"HTTP/1.1 100 Continue\r\n\r\n";
        assert_eq!(
            parse_http_response(info_status, 4096, false).unwrap_err(),
            "invalid_status"
        );
    }

    #[test]
    fn privacy_header_allowlist_and_json_percent_decode_ordering() {
        for bad in ["diary", "diary-private", "temporarynorecord", "ephemeral", "incognito", "normal, diary"] {
            let req = Request::builder()
                .uri("/api/agents/memory")
                .header("x-noevia-privacy", bad)
                .body(())
                .unwrap();
            let (parts, _) = req.into_parts();
            assert!(header_is_diary_or_temp(&parts), "expected refusal for {bad}");
        }
        for ok in ["", "normal", "Standard", "default", "public"] {
            let req = Request::builder()
                .uri("/api/agents/memory")
                .header("x-noevia-privacy", ok)
                .body(())
                .unwrap();
            let (parts, _) = req.into_parts();
            assert!(!header_is_diary_or_temp(&parts), "expected allow for {ok}");
        }
        assert!(touches_diary_or_temp(r#"noevia\u00252ddiary"#));
        assert!(touches_diary_or_temp(r#"\u002564iary_private"#));
        assert!(touches_diary_or_temp("temporary-no-record"));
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
        assert_eq!(np.plugin_path, "/app/novies-place/");
        assert!(np.requires_admin && np.is_embedded_place && np.is_html);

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
                let authorized = req.lines().any(|l| {
                    l.eq_ignore_ascii_case(&format!("authorization: bearer {TEST_TOKEN}"))
                });
                let (status, body) = if !authorized {
                    ("401 Unauthorized", r#"{"error":"unauthorized"}"#)
                } else if req.starts_with("GET /v1/health ") {
                    ("200 OK", r#"{"ok":true}"#)
                } else if req.starts_with("POST /v1/hooks/decide-flow ") {
                    let has_user = req
                        .lines()
                        .any(|l| l.eq_ignore_ascii_case("x-noevia-user: user-1"));
                    if !has_user {
                        ("400 Bad Request", r#"{"error":"missing_user"}"#)
                    } else if req.contains("silent-check") {
                        ("200 OK", r#"{"ok":true,"decision":"silent"}"#)
                    } else {
                        ("200 OK", r#"{"ok":true,"decision":"notify_owner"}"#)
                    }
                } else if req.starts_with("GET /v1/hooks/brief-line ") {
                    ("200 OK", r#"{"ok":true,"lines":["One queued update ready."]}"#)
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
        // Scope a clean untainted EgressContext so parallel taint tests cannot poison this test.
        let clean_dir = tempfile::tempdir().unwrap();
        let clean_bridge = Arc::new(crate::hermes_diary_bridge::BridgeState::new());
        let clean_src = crate::egress::TaintSource::from_bridge(
            clean_bridge,
            Some(clean_dir.path().to_path_buf()),
            "default".into(),
            None,
            Vec::new(),
        );
        let clean_ctx = crate::egress::EgressContext::for_source(clean_src, Some("user-1".into()));

        crate::egress::scope_context(clean_ctx, async {
            // 1. Health, decide_flow (decision string + x-noevia-user), and brief_line (lines[0]) work on clean inputs.
            assert!(health(&cfg).await);
            assert_eq!(
                decide_flow(
                    &cfg,
                    "user-1",
                    "tasks",
                    "flow",
                    false,
                    decide_flow_payload(
                        "tasks",
                        "flow",
                        "t1",
                        "sig",
                        "Hello",
                        "World",
                        "update",
                        false,
                        720,
                    ),
                )
                .await,
                Some(true)
            );
            assert_eq!(
                brief_line(&cfg, "user-1", false).await.as_deref(),
                Some("One queued update ready.")
            );

            // 2. Diary/temporary inputs AND Diary payloads short-circuit BEFORE touching the socket.
            assert_eq!(
                decide_flow(&cfg, "user-1", "diary", "flow", true, json!({})).await,
                None
            );
            assert_eq!(
                decide_flow(
                    &cfg,
                    "user-1",
                    "tasks",
                    "flow",
                    false,
                    json!({"note": "noevia%2ddiary"})
                )
                .await,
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
        })
        .await;
    }

    #[tokio::test]
    async fn local_npu_classify_hint_is_generic_diary_fenced_and_fail_closed() {
        use axum::{extract::State, http::StatusCode, routing::post, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::net::TcpListener;

        let calls = Arc::new(AtomicUsize::new(0));
        let app = Router::new()
            .route(
                "/classify",
                post(|State(cnt): State<Arc<AtomicUsize>>| async move {
                    cnt.fetch_add(1, Ordering::SeqCst);
                    (
                        StatusCode::OK,
                        r#"{"category":"planning","category_p":0.88,"flags":{"needs_tools":0.2,"needs_vision":0.0}}"#,
                    )
                }),
            )
            .with_state(Arc::clone(&calls));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        // Disabled, Diary/temp flag, path markers, and free-text privacy phrases (plain,
        // percent-encoded, and JSON-escaped) make 0 HTTP calls.
        for blocked in [
            "noevia%2ddiary note",
            "my sealed diary entry",
            "personal journal notes",
            "my%20personal%20journal",
            r#"my\u0020local\u0020only note"#,
            "do not send to external server",
        ] {
            assert!(
                local_npu_classify_hint(true, &url, &[], blocked, false, 150)
                    .await
                    .is_none(),
                "expected refusal for {blocked:?}"
            );
        }
        assert!(local_npu_classify_hint(false, &url, &[], "Plan tomorrow", false, 150)
            .await
            .is_none());
        assert!(local_npu_classify_hint(true, &url, &[], "Plan tomorrow", true, 150)
            .await
            .is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        // Active ambient Diary taint makes 0 HTTP calls even for clean text on loopback.
        let taint_dir = tempfile::tempdir().unwrap();
        let bridge = Arc::new(crate::hermes_diary_bridge::BridgeState::new());
        let uid = "00000000-0000-4000-8000-0000000000b1";
        let now = 1_700_000_000_000i64;
        bridge.test_set_tenant_taint_times_for_verification(
            taint_dir.path(),
            uid,
            now,
            now + crate::hermes_diary_bridge::MIN_TAINT_CLEAR_WAIT_MS,
        );
        let src = crate::egress::TaintSource::from_bridge(
            Arc::clone(&bridge),
            Some(taint_dir.path().to_path_buf()),
            "default".into(),
            None,
            Vec::new(),
        );
        let ctx = crate::egress::EgressContext::for_source(src, Some(uid.into()));
        let tainted_res = crate::egress::scope_context(ctx, async {
            local_npu_classify_hint(true, &url, &[], "Plan tomorrow", false, 150).await
        })
        .await;
        assert!(tainted_res.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        // Clean enabled call returns generic classification result without plugin network access.
        let got = local_npu_classify_hint(true, &url, &[], "Plan tomorrow", false, 150)
            .await
            .expect("clean enabled call must succeed");
        assert_eq!(got.category, "planning");
        assert!((got.confidence - 0.88).abs() < 1e-5);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Disallowed URL, CIDR allowlist mismatch, and zero timeout fail closed without hitting the server.
        let cgnat_allow =
            crate::npu_tool_gate::parse_allowed_cidrs(Some("100.64.1.2/32")).unwrap(); // host-hygiene: allow cgnat-tailnet -- synthetic CGNAT allowlist test
        assert!(local_npu_classify_hint(true, &url, &cgnat_allow, "Plan tomorrow", false, 150)
            .await
            .is_none());
        assert!(local_npu_classify_hint(
            true,
            "http://s1-router.local:18096", // host-hygiene: allow local-hostname -- synthetic hostname refusal test
            &[],
            "Plan tomorrow",
            false,
            150,
        )
        .await
        .is_none());
        assert!(local_npu_classify_hint(true, &url, &[], "Plan tomorrow", false, 0)
            .await
            .is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        srv.abort();
    }

    fn seed_test_app_with_agents(
        sock: &Path,
        tok_path: &Path,
        npu_hook_on: bool,
        allowed_users: &[&str],
    ) -> (tempfile::TempDir, Arc<App>, Config) {
        let dir = tempfile::tempdir().unwrap();
        let db =
            server_store::rusqlite::Connection::open(server_store::db_path(dir.path())).unwrap();
        db.execute_batch(include_str!(
            "../../../crates/server-store/tests/fixtures/node-schema.sql"
        ))
        .unwrap();
        let now = identity::now_ms();
        for (uid, uname, role, sess, csrf) in [
            (
                "u-admin-denied",
                "admindenied",
                "admin",
                "sess-admin-denied",
                "csrf-admin-denied",
            ),
            (
                "u-admin-allowed",
                "adminallowed",
                "admin",
                "sess-admin-allowed",
                "csrf-admin-allowed",
            ),
            (
                "u-member-denied",
                "memberdenied",
                "member",
                "sess-member-denied",
                "csrf-member-denied",
            ),
        ] {
            db.execute(
                "INSERT INTO users(id,username,username_norm,display_name,role,password_hash,webauthn_user_id,created_at,updated_at)
                 VALUES(?1,?2,?2,?2,?3,'unused',?1,?4,?4)",
                (uid, uname, role, now),
            )
            .unwrap();
            db.execute(
                "INSERT INTO sessions(id_hash,user_id,csrf_hash,created_at,last_seen_at,expires_at,user_agent,ip)
                 VALUES(?1,?2,?3,?4,?4,?5,'qa','127.0.0.1')",
                (
                    server_auth::js::digest(sess),
                    uid,
                    server_auth::js::digest(csrf),
                    now,
                    now + 3_600_000,
                ),
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO settings(key,value) VALUES('public_origin','https://noevia.example.test')",
            [],
        )
        .unwrap();
        drop(db);

        let data_str = dir.path().to_string_lossy().into_owned();
        let sock_str = sock.to_string_lossy().into_owned();
        let tok_str = tok_path.to_string_lossy().into_owned();
        let uid_str = {
            use std::os::unix::fs::MetadataExt as _;
            std::fs::metadata(tok_path).unwrap().uid().to_string()
        };
        let npu_val = if npu_hook_on { "1" } else { "0" };
        let app_cfg = crate::config::Config::from_lookup(|k| match k {
            "NOEVIA_LEGACY_UPSTREAM" => Some("http://127.0.0.1:9".into()),
            "UI_DATA_DIR" => Some(data_str.clone()),
            "NOEVIA_START_ID" => Some("11111111111111111111111111111111".into()),
            "PUBLIC_ORIGIN" => Some("https://noevia.example.test".into()),
            "NOEVIA_AGENTS_FEED" => Some("1".into()),
            "NOEVIA_AGENT_PLUGIN_SOCKET" => Some(sock_str.clone()),
            "NOEVIA_AGENT_PLUGIN_TOKEN_FILE" => Some(tok_str.clone()),
            "NOEVIA_AGENT_PLUGIN_PEER_UID" => Some(uid_str.clone()),
            "NOEVIA_NPU_ATTENTION_HOOK_V1" => Some(npu_val.into()),
            "NOEVIA_NPU_S1_URL" => Some("http://127.0.0.1:18096".into()),
            _ => None,
        })
        .unwrap();
        let plugin_cfg = app_cfg.agent_plugin.clone().unwrap();
        let app = App::new(app_cfg);
        let svc = app.agents.as_ref().expect("agents service enabled");
        svc.store
            .put_admin(&server_agents::Admin {
                enabled: true,
                allowed_users: allowed_users.iter().map(|s| (*s).to_owned()).collect(),
                ..Default::default()
            })
            .unwrap();
        (dir, app, plugin_cfg)
    }

    async fn spawn_capturing_plugin(
        sock: PathBuf,
        max_conns: usize,
    ) -> tokio::task::JoinHandle<Vec<String>> {
        let listener = UnixListener::bind(&sock).unwrap();
        tokio::spawn(async move {
            let mut seen = Vec::new();
            for _ in 0..max_conns {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = Vec::new();
                let _ = stream.read_to_end(&mut buf).await;
                let req = String::from_utf8_lossy(&buf).into_owned();
                seen.push(req);
                let body = r#"{"ok":true}"#;
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
            seen
        })
    }

    fn cookie_req(method: Method, uri: &str, sess: &str, csrf: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(header::ORIGIN, "https://noevia.example.test")
            .header("x-csrf-token", csrf)
            .header(
                header::COOKIE,
                format!("__Host-noevia_session={sess}; __Host-noevia_csrf={csrf}"),
            )
            .body(Body::empty())
            .unwrap()
    }

    async fn scoped_serve(
        app: &Arc<App>,
        cfg: &Config,
        req: Request<Body>,
        path: &str,
        tenant: &str,
    ) -> Response<Body> {
        let ctx = crate::egress::EgressContext::for_source(
            Arc::clone(&app.egress_source),
            Some(tenant.into()),
        );
        crate::egress::scope_context(ctx, serve(app, cfg, req, path.to_owned())).await
    }

    #[tokio::test]
    async fn serve_enforces_agents_allowlist_404_and_forwards_npu_hook_header() {
        let sock_dir = tempfile::tempdir().unwrap();
        let sock = sock_dir.path().join("plugin.sock");
        let tok_path = write_token(sock_dir.path(), "plugin.tok", 0o600, &format!("{TEST_TOKEN}\n"));

        // Scenario A: npu_attention_hook_v1 = 1
        let (_dir_on, app_on, cfg_on) =
            seed_test_app_with_agents(&sock, &tok_path, true, &["u-admin-allowed"]);
        assert!(cfg_on.npu_hook_enabled);
        let srv_on = spawn_capturing_plugin(sock.clone(), 5).await;

        // Non-allowed admin gets hidden 404 with strict security headers and 0 socket hits!
        for (method, path) in [
            (Method::GET, "/api/agents/memory"),
            (Method::GET, "/api/agents/identity"),
            (Method::POST, "/api/agents/identity/traits/tr_1/approve"),
            (Method::GET, "/api/agents/waiting-room"),
            (Method::POST, "/api/agents/waiting-room/wr_1/promote"),
        ] {
            let res = scoped_serve(
                &app_on,
                &cfg_on,
                cookie_req(method, path, "sess-admin-denied", "csrf-admin-denied"),
                path,
                "u-admin-denied",
            )
            .await;
            assert_eq!(res.status(), StatusCode::NOT_FOUND, "path={path}");
            assert_eq!(
                res.headers()
                    .get(header::CACHE_CONTROL)
                    .and_then(|v| v.to_str().ok()),
                Some("no-store")
            );
            assert_eq!(
                res.headers()
                    .get(header::X_FRAME_OPTIONS)
                    .and_then(|v| v.to_str().ok()),
                Some("DENY")
            );
            let csp = res
                .headers()
                .get(header::CONTENT_SECURITY_POLICY)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default();
            assert!(csp.contains("default-src 'none'"), "csp={csp}");
        }

        // Non-allowed member also gets hidden 404 on /api/agents/memory.
        let mem_member = scoped_serve(
            &app_on,
            &cfg_on,
            cookie_req(
                Method::GET,
                "/api/agents/memory",
                "sess-member-denied",
                "csrf-member-denied",
            ),
            "/api/agents/memory",
            "u-member-denied",
        )
        .await;
        assert_eq!(mem_member.status(), StatusCode::NOT_FOUND);

        // Allowed user is proxied on /api/agents/memory and /api/agents/waiting-room,
        // and receives x-noevia-npu-hook-enabled: 1!
        let mem_ok = scoped_serve(
            &app_on,
            &cfg_on,
            cookie_req(
                Method::GET,
                "/api/agents/memory",
                "sess-admin-allowed",
                "csrf-admin-allowed",
            ),
            "/api/agents/memory",
            "u-admin-allowed",
        )
        .await;
        assert_eq!(mem_ok.status(), StatusCode::OK);

        let wr_ok = scoped_serve(
            &app_on,
            &cfg_on,
            cookie_req(
                Method::GET,
                "/api/agents/waiting-room",
                "sess-admin-allowed",
                "csrf-admin-allowed",
            ),
            "/api/agents/waiting-room",
            "u-admin-allowed",
        )
        .await;
        assert_eq!(wr_ok.status(), StatusCode::OK);

        // Helper hooks also carry x-noevia-npu-hook-enabled: 1 when enabled.
        let hook_ctx = crate::egress::EgressContext::for_source(
            Arc::clone(&app_on.egress_source),
            Some("u-admin-allowed".into()),
        );
        crate::egress::scope_context(hook_ctx, async {
            assert!(health(&cfg_on).await);
            assert!(brief_line(&cfg_on, "u-admin-allowed", false).await.is_none()); // mock returns {"ok":true}
            assert!(
                decide_flow(&cfg_on, "u-admin-allowed", "tasks", "flow", false, json!({}))
                    .await
                    .is_none()
            ); // mock returns {"ok":true}
        })
        .await;
        let seen_on = srv_on.await.unwrap();
        assert_eq!(seen_on.len(), 5, "denied users must never touch the plugin socket");
        for req_txt in &seen_on {
            assert!(
                req_txt
                    .lines()
                    .any(|l| l.eq_ignore_ascii_case("x-noevia-npu-hook-enabled: 1")),
                "expected x-noevia-npu-hook-enabled: 1 in:\n{req_txt}"
            );
        }

        // Scenario B: npu_attention_hook_v1 = 0 -> x-noevia-npu-hook-enabled: 0
        let _ = std::fs::remove_file(&sock);
        let (_dir_off, app_off, cfg_off) =
            seed_test_app_with_agents(&sock, &tok_path, false, &["u-admin-allowed"]);
        assert!(!cfg_off.npu_hook_enabled);
        let srv_off = spawn_capturing_plugin(sock, 2).await;

        let wr_off = scoped_serve(
            &app_off,
            &cfg_off,
            cookie_req(
                Method::GET,
                "/api/agents/waiting-room",
                "sess-admin-allowed",
                "csrf-admin-allowed",
            ),
            "/api/agents/waiting-room",
            "u-admin-allowed",
        )
        .await;
        assert_eq!(wr_off.status(), StatusCode::OK);
        assert!(health(&cfg_off).await);
        let seen_off = srv_off.await.unwrap();
        assert_eq!(seen_off.len(), 2);
        for req_txt in &seen_off {
            assert!(
                req_txt
                    .lines()
                    .any(|l| l.eq_ignore_ascii_case("x-noevia-npu-hook-enabled: 0")),
                "expected x-noevia-npu-hook-enabled: 0 in:\n{req_txt}"
            );
        }
    }
}
