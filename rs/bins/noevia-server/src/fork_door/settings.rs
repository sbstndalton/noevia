//! Configuration, Ed25519 signing, CSP builder, host classification, and tunnel IP extraction.

use crate::novie_tab;
use axum::body::Body;
use axum::http::{header, HeaderMap, Request};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use rand_core::RngCore;
use serde_json::json;
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub const ENABLE_ENV: &str = "NOEVIA_FORK_DOOR";
pub const ACCOUNT_ENV: &str = "NOEVIA_FORK_DOOR_ACCOUNT";
pub const HOST_ENV: &str = "NOEVIA_FORK_DOOR_HOST";
pub const ORIGIN_ENV: &str = "NOEVIA_FORK_DOOR_ORIGIN";
pub const MAIN_ORIGIN_ENV: &str = "NOEVIA_FORK_DOOR_MAIN_ORIGIN";
pub const SSH_ENV: &str = "NOEVIA_FORK_DOOR_SSH";
pub const KEY_FILE_ENV: &str = "NOEVIA_FORK_DOOR_KEY_FILE";
pub const HOST_KEY_FILE_ENV: &str = "NOEVIA_FORK_DOOR_HOST_KEY_FILE";
pub const RECHECK_MS_ENV: &str = "NOEVIA_FORK_DOOR_RECHECK_MS";
pub const CUT_MS_ENV: &str = "NOEVIA_FORK_DOOR_CUT_MS";
pub const ROUTE_MODE_ENV: &str = "NOEVIA_FORK_DOOR_ROUTE_MODE";
pub const TRUSTED_PROXY_ENV: &str = "NOEVIA_FORK_DOOR_TRUSTED_PROXY";
pub const CLIENT_IP_HEADER_ENV: &str = "NOEVIA_FORK_DOOR_CLIENT_IP_HEADER";
pub const CSP_SCRIPT_HASHES_ENV: &str = "NOEVIA_FORK_DOOR_CSP_SCRIPT_HASHES";
pub const CSP_WASM_ENV: &str = "NOEVIA_FORK_DOOR_CSP_WASM";
pub const CSP_FRAMES_ENV: &str = "NOEVIA_FORK_DOOR_CSP_FRAMES";
pub const SIGNED_OUT_ENV: &str = "NOEVIA_FORK_DOOR_SIGNED_OUT";
pub const SIGNING_KEY_FILE_ENV: &str = "NOEVIA_FORK_DOOR_SIGNING_KEY_FILE";
pub const AUD_ENV: &str = "NOEVIA_FORK_DOOR_AUD";

pub const ASSERTION_PREFIX: &[u8] = b"noevia-fork-door-v1\n";
pub const ASSERTION_TTL_S: i64 = 20;
pub const ASSERTION_MAX_BYTES: usize = 1024;
pub const T3_DOOR_SESSION_PATH: &str = "/api/auth/door-session";
pub const HOST_ALIAS: &str = "fork-door";
pub const UPSTREAM_HOST: &str = "127.0.0.1";
pub const CONTINUE_HASH_PATH: &str = "/#/continue";
pub const TICKET_PATH: &str = "/api/continue/ticket";
pub const DESKTOP_TICKET_PATH: &str = "/api/continue/desktop/ticket";
pub const START_PATH: &str = "/_door/start";
pub const EXCHANGE_PATH: &str = "/_door/exchange";
pub const DESKTOP_EXCHANGE_PATH: &str = "/_door/desktop/exchange";
pub const LOGOUT_PATH: &str = "/_door/logout";
pub const SIGN_OUT_PATH: &str = "/api/auth/logout";
/// `DELETE` under here ends sign-ins by hand: one (`{id}`) or all the others (`others`).
pub const SESSIONS_END_PREFIX: &str = "/api/auth/sessions/";
pub const VOICE_WS_PATH: &str = "/ws/voice";
pub const ALLOWED_WS_PATHS: &[&str] = &["/ws", VOICE_WS_PATH];
pub const DOOR_COOKIE: &str = "__Host-fork_door";
pub const NONCE_COOKIE: &str = "__Host-fork_nonce";

pub const TICKET_TTL_MS: i64 = 30_000;
pub const DESKTOP_TICKET_TTL_MS: i64 = 60_000;
pub const DESKTOP_TICKET_PURPOSE: &str = "noevia-fork-door-desktop-v1";
pub const DESKTOP_TICKET_HASH_PREFIX: &[u8] = b"noevia-fork-door-desktop-v1\n";
pub const NONCE_COOKIE_MAX_AGE_S: i64 = 300;
pub const DOOR_SESSION_TTL_MS: i64 = 12 * 3600 * 1000;
pub const MAX_PENDING_TICKETS: usize = 16;
pub const MAX_SPENT_NONCES: usize = 64;
pub const MAX_DOOR_SESSIONS: usize = 16;
pub const MAX_UPSTREAM_COOKIES: usize = 4;
pub const MAX_COOKIE_VALUE_LEN: usize = 4096;
pub const MAX_CONTROL_BODY: usize = 4096;
pub const MAX_REQ_BODY: usize = 50 * 1024 * 1024;
pub const MAX_WS_FRAME_BYTES: u64 = 4 * 1024 * 1024;
pub const POOL_MAX_CONNS: usize = 6;
/// Global cap on idle keep-alive SSH pipes across ALL `DoorSession`s combined so multiple
/// concurrent owner sessions (up to `MAX_DOOR_SESSIONS = 16`) cannot accumulate `6 * 16 = 96`
/// idle SSH processes against remote `TasksMax=128`.
pub const GLOBAL_POOL_MAX_IDLE: usize = 6;
/// Strictly caps concurrent in-flight upstream HTTP/SSE SSH sessions (at ~4 tasks/session on the
/// remote door slice, 10 HTTP + 8 WS = 18 max active sessions stays well below `TasksMax=128`).
/// Matches the live-verified `max_conns_per_host 10` cap inside the door instead of relying on Caddy.
pub const HTTP_MAX_OPEN: usize = 10;
/// Sub-cap for long-lived `text/event-stream` responses inside `HTTP_MAX_OPEN`, keeping at least
/// `HTTP_MAX_OPEN - SSE_MAX_OPEN` (6) HTTP slots free so SSE streams cannot starve normal requests.
pub const SSE_MAX_OPEN: usize = 4;
/// Bounded wait queue for HTTP requests while all `HTTP_MAX_OPEN` slots are busy. Sized to let a
/// cold ~144-file Vite load drain cleanly while failing closed with `429` beyond `HTTP_MAX_ADMITTED`.
pub const HTTP_MAX_QUEUE: usize = 160;
/// Total active + queued HTTP requests admitted simultaneously (`HTTP_MAX_OPEN + HTTP_MAX_QUEUE`).
pub const HTTP_MAX_ADMITTED: usize = HTTP_MAX_OPEN + HTTP_MAX_QUEUE;
pub const WS_MAX_OPEN: usize = 8;
pub const MAX_URI_LEN: usize = 2048;
pub const HTTP_QUEUE_TIMEOUT: Duration = Duration::from_secs(15);
pub const TOO_MANY_RETRY_AFTER: &str = "2";
pub const IDLE_CONN_TTL: Duration = Duration::from_secs(60);
pub const DEFAULT_RECHECK_MS: u64 = 15_000;
pub const DEFAULT_HARD_CUT_MS: u64 = 30_000;
pub const DOOR_AUTH_FIRST_RETRY_MS: i64 = 6_000;
pub const DOOR_AUTH_RETRY_MS: i64 = 60_000;
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub const T3_SIGNOUT_TIMEOUT: Duration = Duration::from_secs(3);
pub const RESPONSE_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
pub const RATE_WINDOW_MS: i64 = 60_000;
pub const RATE_TICKET_OWNER_PER_MIN: u64 = 20;
pub const RATE_START_PER_MIN: u64 = 30;
pub const RATE_START_TOTAL_PER_MIN: u64 = 3_000;
pub const RATE_EXCHANGE_PER_MIN: u64 = 20;
pub const RATE_EXCHANGE_TOTAL_PER_MIN: u64 = 3_000;
pub const RATE_SIGNED_OUT_PER_MIN: u64 = 60;
pub const RATE_SIGNED_OUT_TOTAL_PER_MIN: u64 = 300;
pub const REJECT_WS_BINARY: bool = true;
pub const PLAIN_CSP: &str =
    "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";
pub const EXCHANGE_PAGE_CSP: &str =
    "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";
pub const EXCHANGE_CONTINUE_HTML: &str =
    "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<meta name=\"referrer\" content=\"no-referrer\">\
<meta http-equiv=\"refresh\" content=\"0;url=/\">\
<title>Continuing</title></head>\
<body><p><a href=\"/\">Continue</a></p></body></html>";
pub const IMMUTABLE_CACHE_CONTROL: &str = "private, max-age=31536000, immutable";
const FORWARDING_HEADERS: &[&str] = &[
    "x-forwarded-for", "x-forwarded-host", "x-forwarded-proto", "x-forwarded-port",
    "forwarded", "x-real-ip", "x-original-url", "x-rewrite-url",
    "cf-connecting-ip", "true-client-ip", "cf-ray", "cf-ipcountry", "cf-visitor",
    "via", "x-client-ip", "fastly-client-ip",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteMode {
    Home,
    Tunnel { trusted_proxy: IpAddr },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignedOutMode {
    NotThere,
    Start,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostRoute {
    NotDoor,
    Door,
    Ambiguous,
}

#[derive(Clone)]
pub struct DoorAuth {
    pub signing_key: Arc<SigningKey>,
    pub aud: String,
}

#[derive(Clone)]
pub struct Settings {
    pub account: String,
    pub door_host: String,
    pub door_host_only: String,
    pub door_origin: String,
    pub door_ws_origin: String,
    pub door_default_port: Option<u16>,
    pub main_host: String,
    pub main_origin: String,
    pub main_default_port: Option<u16>,
    pub line: novie_tab::door::Line,
    pub recheck_interval: Duration,
    pub hard_cut: Duration,
    pub route_mode: RouteMode,
    pub client_ip_header: String,
    pub signed_out_mode: SignedOutMode,
    pub door_csp: String,
    pub allow_same_origin_frames: bool,
    pub door_auth: Option<DoorAuth>,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("fork_door::Settings(..)")
    }
}

/// Logs only fixed words and elapsed ms (never headers, cookies, paths, queries, or payloads).
pub fn note(area: &'static str, word: &'static str, since: Instant) {
    eprintln!("[fork-door] {area} {word} ms={}", since.elapsed().as_millis());
}

impl Settings {
    pub fn read(
        get: &dyn Fn(&str) -> Option<String>,
        novie: Option<&novie_tab::Settings>,
    ) -> Result<Option<Self>, String> {
        let val = |k: &str| get(k).map(|s| s.trim().to_owned()).unwrap_or_default();
        match val(ENABLE_ENV).as_str() {
            "" | "0" => return Ok(None),
            "1" => {}
            _ => return Err(format!("{ENABLE_ENV}: must be 0, 1, or unset")),
        }
        let account = val(ACCOUNT_ENV);
        if account.is_empty() || !account.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
            return Err(format!("{ACCOUNT_ENV}: required account id"));
        }
        let (door_origin, door_host, door_scheme) = parse_origin(&val(ORIGIN_ENV))
            .ok_or_else(|| format!("{ORIGIN_ENV}: expected exact https:// (or loopback http://) origin"))?;
        let door_default_port = default_port_for_scheme(door_scheme);
        let door_host_cfg = normalize_host(&val(HOST_ENV), door_default_port)
            .ok_or_else(|| format!("{HOST_ENV}: expected exact host[:port]"))?;
        if door_host_cfg != door_host {
            return Err(format!("{ORIGIN_ENV}: must match host of {HOST_ENV}"));
        }
        let door_host_only = strip_port(&door_host).to_owned();
        let ws_scheme = if door_scheme == "https" { "wss" } else { "ws" };
        let door_ws_origin = format!("{ws_scheme}://{door_host}");
        let main_raw = { let m = val(MAIN_ORIGIN_ENV); if m.is_empty() { val("PUBLIC_ORIGIN") } else { m } };
        let (main_origin, main_host, main_scheme) = parse_origin(&main_raw)
            .ok_or_else(|| format!("{MAIN_ORIGIN_ENV}: expected exact https:// (or loopback http://) origin"))?;
        let main_default_port = default_port_for_scheme(main_scheme);
        if door_host_only == strip_port(&main_host) {
            return Err(format!("{HOST_ENV}: must differ from main origin host"));
        }
        let line = novie_tab::line(
            &val,
            [SSH_ENV, KEY_FILE_ENV, HOST_KEY_FILE_ENV],
            HOST_ALIAS,
            get("PATH"),
        )?;
        if novie.is_some_and(|n| n.conflicts_with(&line.key_file, &line.user, line.at)) {
            return Err(format!("{KEY_FILE_ENV}: must not share key or SSH endpoint with novie-tab"));
        }
        let recheck_ms = parse_ms(&val(RECHECK_MS_ENV), 50, DEFAULT_RECHECK_MS, DEFAULT_RECHECK_MS, RECHECK_MS_ENV)?;
        let hard_cut_ms = parse_ms(&val(CUT_MS_ENV), 100, DEFAULT_HARD_CUT_MS, DEFAULT_HARD_CUT_MS, CUT_MS_ENV)?;
        if hard_cut_ms < recheck_ms {
            return Err(format!("{CUT_MS_ENV}: hard cut must be >= {RECHECK_MS_ENV}"));
        }
        let route_mode = match val(ROUTE_MODE_ENV).as_str() {
            "" | "home" => RouteMode::Home,
            "tunnel" => {
                let ip: IpAddr = val(TRUSTED_PROXY_ENV).parse().map_err(|_| {
                    format!("{TRUSTED_PROXY_ENV}: required private/loopback IP literal for tunnel mode")
                })?;
                if !is_home_ip(ip) {
                    return Err(format!("{TRUSTED_PROXY_ENV}: must be loopback or private IP"));
                }
                RouteMode::Tunnel { trusted_proxy: ip }
            }
            _ => return Err(format!("{ROUTE_MODE_ENV}: must be home or tunnel")),
        };
        let client_ip_header = {
            let h = val(CLIENT_IP_HEADER_ENV).to_ascii_lowercase();
            if matches!(route_mode, RouteMode::Tunnel { .. }) && h.is_empty() {
                return Err(format!("{CLIENT_IP_HEADER_ENV}: required explicitly in tunnel mode"));
            }
            if !h.is_empty()
                && (h.len() > 64 || !h.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
            {
                return Err(format!("{CLIENT_IP_HEADER_ENV}: invalid header name"));
            }
            h
        };
        let signed_out_mode = match val(SIGNED_OUT_ENV).as_str() {
            "" | "start" => SignedOutMode::Start,
            "not_there" => SignedOutMode::NotThere,
            _ => return Err(format!("{SIGNED_OUT_ENV}: must be not_there or start")),
        };
        let script_hashes = parse_script_hashes(&val(CSP_SCRIPT_HASHES_ENV))?;
        let allow_wasm = match val(CSP_WASM_ENV).as_str() {
            "" | "0" => false,
            "1" => true,
            _ => return Err(format!("{CSP_WASM_ENV}: must be 0 or 1")),
        };
        let allow_same_origin_frames = match val(CSP_FRAMES_ENV).as_str() {
            "" | "none" => false,
            "self" => true,
            _ => return Err(format!("{CSP_FRAMES_ENV}: must be none or self")),
        };
        let door_csp = build_door_csp(&door_ws_origin, &script_hashes, allow_wasm, allow_same_origin_frames);
        let door_auth = read_door_auth(&val)?;
        Ok(Some(Self {
            account, door_host, door_host_only, door_origin, door_ws_origin, door_default_port,
            main_host, main_origin, main_default_port, line,
            recheck_interval: Duration::from_millis(recheck_ms),
            hard_cut: Duration::from_millis(hard_cut_ms),
            route_mode, client_ip_header, signed_out_mode, door_csp, allow_same_origin_frames, door_auth,
        }))
    }
}

fn parse_ms(raw: &str, min: u64, max: u64, default: u64, name: &str) -> Result<u64, String> {
    if raw.is_empty() { return Ok(default); }
    match raw.parse::<u64>() {
        Ok(ms) if (min..=max).contains(&ms) => Ok(ms),
        _ => Err(format!("{name}: want {min}..={max} ms")),
    }
}

fn default_port_for_scheme(scheme: &str) -> Option<u16> {
    match scheme { "https" => Some(443), "http" => Some(80), _ => None }
}

pub fn strip_port(host_port: &str) -> &str {
    if let Some(rest) = host_port.strip_prefix('[') {
        if let Some(end) = rest.find(']') { return &host_port[..=end + 1]; }
    }
    host_port.rsplit_once(':').map_or(host_port, |(h, _)| h)
}

pub fn normalize_host(raw: &str, default_port: Option<u16>) -> Option<String> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.len() > 255
        || lower.contains(['/', '?', '#', '@', '\\', ' ', '*', '\t', '\r', '\n']) {
        return None;
    }
    let (raw_host, port) = if let Some(rest) = lower.strip_prefix('[') {
        let (addr, tail) = rest.split_once(']')?;
        addr.parse::<std::net::Ipv6Addr>().ok()?;
        let port = if tail.is_empty() { None } else {
            let n: u16 = tail.strip_prefix(':')?.parse().ok()?;
            if n == 0 { return None; } Some(n)
        };
        (format!("[{addr}]"), port)
    } else if let Some((h, p)) = lower.rsplit_once(':') {
        let n: u16 = p.parse().ok()?;
        if n == 0 { return None; }
        (h.to_owned(), Some(n))
    } else {
        (lower, None)
    };
    let host = raw_host.strip_suffix('.').unwrap_or(&raw_host);
    if host.is_empty() || host.ends_with('.') || host.contains("..") { return None; }
    let ok = if let Some(inner) = host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        inner.parse::<std::net::Ipv6Addr>().is_ok()
    } else if host.parse::<std::net::Ipv4Addr>().is_ok() {
        true
    } else {
        // Allow `_` for internal Docker/container service names (e.g. `noevia_web:3000`).
        host.split('.').all(|label| {
            !label.is_empty() && label.len() <= 63 && !label.starts_with('-') && !label.ends_with('-')
                && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        })
    };
    if !ok { return None; }
    let kept = match (port, default_port) { (Some(p), Some(dp)) if p == dp => None, (other, _) => other };
    Some(match kept { Some(p) => format!("{host}:{p}"), None => host.to_owned() })
}

fn parse_origin(raw: &str) -> Option<(String, String, &'static str)> {
    let t = raw.trim();
    let (scheme, rest) = if let Some(r) = t.strip_prefix("https://") { ("https", r) }
    else { ("http", t.strip_prefix("http://")?) };
    let host = normalize_host(rest, default_port_for_scheme(scheme))?;
    if scheme == "http" && !matches!(strip_port(&host), "127.0.0.1" | "[::1]" | "localhost") {
        return None;
    }
    Some((format!("{scheme}://{host}"), host, scheme))
}

/// HTTP/1.1-only host classifier (no h2 `:authority` path). Any port on `door_host_only` maps to
/// `Door`; duplicate/missing `Host` or mismatched absolute-form URI returns `Ambiguous`.
pub fn classify_host(settings: &Settings, req: &Request<Body>) -> HostRoute {
    let mut hosts = req.headers().get_all(header::HOST).iter();
    let (Some(first), None) = (hosts.next(), hosts.next()) else {
        return HostRoute::Ambiguous;
    };
    let Ok(raw) = first.to_str() else { return HostRoute::Ambiguous; };
    let Some(host_norm) = normalize_host(raw, settings.door_default_port) else {
        return HostRoute::Ambiguous;
    };
    if let Some(auth) = req.uri().authority() {
        if normalize_host(auth.as_str(), settings.door_default_port).as_deref() != Some(host_norm.as_str()) {
            return HostRoute::Ambiguous;
        }
    }
    if strip_port(&host_norm) == settings.door_host_only {
        return HostRoute::Door;
    }
    for hdr in ["x-forwarded-host", "forwarded"] {
        for val in req.headers().get_all(hdr) {
            let Ok(s) = val.to_str() else { return HostRoute::Ambiguous; };
            if s.to_ascii_lowercase().contains(&settings.door_host_only) {
                return HostRoute::Ambiguous;
            }
        }
    }
    HostRoute::NotDoor
}

pub fn is_home_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
        IpAddr::V6(v6) => v6.to_ipv4_mapped()
            .map_or(v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
                |m| m.is_loopback() || m.is_private()),
    }
}

/// Rule 3: behind tunnel, reads ONLY the single configured header once. Missing, duplicate,
/// comma-separated list, or invalid IP all collapse into the single `"unknown"` bucket.
pub fn check_route_mode(settings: &Settings, peer_ip: IpAddr, headers: &HeaderMap) -> Option<String> {
    match settings.route_mode {
        RouteMode::Home => {
            if !is_home_ip(peer_ip) || headers.keys().any(|n| FORWARDING_HEADERS.contains(&n.as_str())) {
                return None;
            }
            Some(peer_ip.to_string())
        }
        RouteMode::Tunnel { trusted_proxy } => {
            if peer_ip != trusted_proxy { return None; }
            let ip = super::headers::single_header(headers, &settings.client_ip_header)
                .ok().flatten()
                .filter(|v| !v.contains(','))
                .and_then(|v| v.trim().parse::<IpAddr>().ok());
            Some(ip.map_or_else(|| "unknown".to_owned(), |a| a.to_string()))
        }
    }
}

fn decode_canonical_b64url<const N: usize>(s: &str) -> Option<[u8; N]> {
    let want_len = (N * 8).div_ceil(6);
    if s.len() != want_len || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return None;
    }
    let out: [u8; N] = URL_SAFE_NO_PAD.decode(s).ok()?.try_into().ok()?;
    (URL_SAFE_NO_PAD.encode(out) == s).then_some(out)
}

pub fn decode_canonical_b64url_32(s: &str) -> Option<[u8; 32]> {
    decode_canonical_b64url::<32>(s)
}

#[cfg(test)]
pub fn decode_canonical_b64url_64(s: &str) -> Option<[u8; 64]> {
    decode_canonical_b64url::<64>(s)
}

pub fn sign_door_assertion(
    signing_key: &SigningKey,
    aud: &str,
    sid_b64: &str,
    jti_b64: &str,
    iat_s: i64,
) -> Result<Zeroizing<String>, &'static str> {
    if decode_canonical_b64url_32(sid_b64).is_none() || decode_canonical_b64url_32(jti_b64).is_none() {
        return Err("non_canonical_id");
    }
    let payload = json!({
        "v": 1, "aud": aud, "sid": sid_b64, "jti": jti_b64,
        "iat": iat_s, "exp": iat_s.saturating_add(ASSERTION_TTL_S),
    });
    let payload_b64 = URL_SAFE_NO_PAD.encode(payload.to_string().as_bytes());
    let mut msg = Zeroizing::new(Vec::with_capacity(ASSERTION_PREFIX.len() + payload_b64.len()));
    msg.extend_from_slice(ASSERTION_PREFIX);
    msg.extend_from_slice(payload_b64.as_bytes());
    let sig_b64 = URL_SAFE_NO_PAD.encode(signing_key.sign(&msg).to_bytes());
    let assertion = Zeroizing::new(format!("{payload_b64}.{sig_b64}"));
    if assertion.len() > ASSERTION_MAX_BYTES { return Err("assertion_too_large"); }
    Ok(assertion)
}

fn read_door_auth(value: &impl Fn(&str) -> String) -> Result<Option<DoorAuth>, String> {
    let key_path = value(SIGNING_KEY_FILE_ENV);
    let aud = value(AUD_ENV);
    if key_path.is_empty() && aud.is_empty() { return Ok(None); }
    if key_path.is_empty() { return Err(format!("{SIGNING_KEY_FILE_ENV}: required with {AUD_ENV}")); }
    if aud.is_empty() || aud.len() > 64
        || !aud.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) {
        return Err(format!("{AUD_ENV}: required box audience (1..=64 [A-Za-z0-9._-])"));
    }
    let p = Path::new(&key_path);
    if !p.is_absolute() { return Err(format!("{SIGNING_KEY_FILE_ENV}: must be absolute")); }
    use std::io::Read;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    let file = std::fs::OpenOptions::new().read(true).custom_flags(flags.bits() as i32).open(p)
        .map_err(|_| format!("{SIGNING_KEY_FILE_ENV}: cannot read key file"))?;
    let meta = file.metadata().map_err(|_| format!("{SIGNING_KEY_FILE_ENV}: cannot stat key file"))?;
    if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 {
        return Err(format!("{SIGNING_KEY_FILE_ENV}: must be a regular 0400 file"));
    }
    let mut raw = Zeroizing::new(Vec::with_capacity(128));
    file.take(128).read_to_end(&mut raw).map_err(|_| format!("{SIGNING_KEY_FILE_ENV}: unreadable"))?;
    let text = Zeroizing::new(String::from_utf8(std::mem::take(&mut *raw))
        .map_err(|_| format!("{SIGNING_KEY_FILE_ENV}: must be UTF-8 hex"))?);
    let sk = crate::owner_loop::parse_signing_key_hex(text.trim())
        .map_err(|_| format!("{SIGNING_KEY_FILE_ENV}: expected 64 lowercase hex seed"))?;
    Ok(Some(DoorAuth { signing_key: Arc::new(sk), aud }))
}

pub fn generate_signing_key_file(path: &Path) -> Result<String, String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if !path.is_absolute() { return Err("path must be absolute".into()); }
    let mut seed = Zeroizing::new([0u8; 32]);
    rand_core::OsRng.fill_bytes(&mut *seed);
    let sk = SigningKey::from_bytes(&seed);
    let mut hex_line = Zeroizing::new(String::with_capacity(65));
    for b in seed.iter() { let _ = std::fmt::Write::write_fmt(&mut *hex_line, format_args!("{b:02x}")); }
    hex_line.push('\n');
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o400)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32).open(path)
        .map_err(|_| "cannot create key file (must not already exist)".to_owned())?;
    file.write_all(hex_line.as_bytes()).map_err(|_| "cannot write key file".to_owned())?;
    file.sync_all().map_err(|_| "cannot sync key file".to_owned())?;
    Ok(URL_SAFE_NO_PAD.encode(sk.verifying_key().to_bytes()))
}

fn parse_script_hashes(raw: &str) -> Result<Vec<String>, String> {
    if raw.is_empty() { return Ok(Vec::new()); }
    let mut out = Vec::new();
    for entry in raw.split(',') {
        let t = entry.trim().trim_matches('\'');
        if t.is_empty() { continue; }
        let b64 = t.strip_prefix("sha256-")
            .ok_or_else(|| format!("{CSP_SCRIPT_HASHES_ENV}: each entry must be sha256-<base64>"))?;
        if b64.len() != 44 || !b64.ends_with('=')
            || !b64.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')) {
            return Err(format!("{CSP_SCRIPT_HASHES_ENV}: invalid base64 SHA-256 digest"));
        }
        out.push(format!("'sha256-{b64}'"));
    }
    if out.len() > 16 { return Err(format!("{CSP_SCRIPT_HASHES_ENV}: at most 16 hashes allowed")); }
    Ok(out)
}

pub fn build_door_csp(
    door_ws_origin: &str,
    script_hashes: &[String],
    allow_wasm: bool,
    allow_same_origin_frames: bool,
) -> String {
    let mut script_src = String::from("'self'");
    if allow_wasm { script_src.push_str(" 'wasm-unsafe-eval'"); }
    for h in script_hashes { script_src.push(' '); script_src.push_str(h); }
    let frame_src = if allow_same_origin_frames { "'self'" } else { "'none'" };
    format!(
        "default-src 'self'; script-src {script_src}; style-src 'self' 'unsafe-inline'; \
img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self' {door_ws_origin}; \
media-src 'self' blob:; worker-src 'self'; frame-src {frame_src}; frame-ancestors 'none'; \
object-src 'none'; base-uri 'self'; form-action 'self'"
    )
}
