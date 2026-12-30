//! Second-host fork door: 4 structural rules across 6 modules plus `ws_guard.rs`.
//! Off by default (`NOEVIA_FORK_DOOR` unset, empty, or `0`).

mod handover;
mod headers;
mod session;
mod settings;
mod wire;
pub mod ws_guard;

#[cfg(test)]
mod tests;

pub use handover::{
    after_passkey_sign_in, after_sessions_ended, after_sign_out, before_sessions_ended,
    before_sign_out, build_desktop_handoff_html,
    desktop_handoff_csp, exchange_origin_ok, is_valid_pkce_verifier, parse_desktop_ticket_form,
    parse_exchange_form, DesktopTicketForm, PendingDesktopTicket,
};
pub use headers::{
    apply_plain_security_headers, apply_response_security_headers, classify_upstream_set_cookie,
    is_immutable_t3_asset, is_safe_relative_location, sanitize_request_headers,
    sanitize_response_headers, strictest_x_frame_options, strip_csp_report_directives,
    UpstreamCookieAction, ALLOWED_REQUEST_HEADERS, ALLOWED_RESPONSE_HEADERS,
};
pub use settings::{
    build_door_csp, check_route_mode, classify_host, decode_canonical_b64url_32,
    generate_signing_key_file, is_home_ip, normalize_host, sign_door_assertion, HostRoute,
    RouteMode, Settings, SignedOutMode, ACCOUNT_ENV, ASSERTION_MAX_BYTES, ASSERTION_PREFIX,
    ASSERTION_TTL_S, AUD_ENV, CLIENT_IP_HEADER_ENV, CONTINUE_HASH_PATH, CSP_FRAMES_ENV,
    CSP_SCRIPT_HASHES_ENV, CSP_WASM_ENV, CUT_MS_ENV, DESKTOP_CALLBACK_MIN_PORT,
    DESKTOP_EXCHANGE_PATH, DESKTOP_HANDOFF_SCRIPT, DESKTOP_HANDOFF_SCRIPT_SHA256,
    DESKTOP_TICKET_HASH_PREFIX, DESKTOP_TICKET_PATH, DESKTOP_TICKET_PURPOSE, DESKTOP_TICKET_TTL_MS,
    DOOR_AUTH_FIRST_RETRY_MS, DOOR_AUTH_RETRY_MS,
    DOOR_COOKIE, ENABLE_ENV, EXCHANGE_CONTINUE_HTML, EXCHANGE_PAGE_CSP, EXCHANGE_PATH, HOST_ALIAS,
    HOST_ENV, HOST_KEY_FILE_ENV, KEY_FILE_ENV,
    LOGOUT_PATH, MAIN_ORIGIN_ENV, MAX_DESKTOP_BODY, MAX_PASSKEY_SESSIONS, NONCE_COOKIE,
    NONCE_COOKIE_MAX_AGE_S, ORIGIN_ENV, PASSKEY_VERIFY_PATH,
    RATE_EXCHANGE_TOTAL_PER_MIN, RATE_SIGNED_OUT_TOTAL_PER_MIN, RATE_START_TOTAL_PER_MIN,
    RATE_WINDOW_MS, RECHECK_MS_ENV, ROUTE_MODE_ENV, SIGNED_OUT_ENV, SIGNING_KEY_FILE_ENV,
    SESSIONS_END_PREFIX, SIGN_OUT_PATH, SSH_ENV, START_PATH, T3_DOOR_SESSION_PATH, TICKET_PATH, TICKET_TTL_MS,
    TRUSTED_PROXY_ENV, ALLOWED_WS_PATHS, VOICE_WS_PATH, MAX_URI_LEN,
};
pub use session::vault_or_delete_t3_cookie;
#[cfg(test)]
use {
    handover::start_origin_ok,
    headers::is_t3_session_cookie_name,
    session::{run_guard_loop, CutOnGuardExit, DoorAuthClock, DoorSession, LiveSet},
    settings::{decode_canonical_b64url_64, UPSTREAM_HOST},
    wire::{is_ws_handshake, ws_origin_ok},
};

use crate::{identity, novie_tab, reply, serve, App};
use axum::body::Body;
use axum::http::{header, HeaderValue, Request, Response, StatusCode};
use js_json::{wtf16, JValue};
use rand_core::RngCore;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

const BACKOFF_MAX_ENTRIES: usize = 1024;
const BACKOFF_FREE_FAILURES: u32 = 3;
const BACKOFF_STALE_MS: i64 = 300_000;

/// Rule 3: plain fixed-window total counter (NEVER evicted by 10,000 rotating IPs).
pub struct TotalCounter {
    window_limit: u64,
    state: Mutex<(i64, u64)>, // (window_start_ms, count)
}

impl TotalCounter {
    pub fn new(window_limit: u64) -> Self {
        Self { window_limit, state: Mutex::new((identity::now_ms(), 0)) }
    }

    pub fn limited_at(&self, now_ms: i64) -> bool {
        let Ok(mut st) = self.state.lock() else { return true; };
        if now_ms.saturating_sub(st.0) >= RATE_WINDOW_MS {
            *st = (now_ms, 0);
        }
        st.1 = st.1.saturating_add(1);
        st.1 > self.window_limit
    }
}

struct FailureBackoff {
    entries: HashMap<String, (u32, i64, i64)>, // (fails, last_fail_ms, blocked_until_ms)
}

impl FailureBackoff {
    fn new() -> Self { Self { entries: HashMap::new() } }
    fn is_blocked(&mut self, key: &str, now_ms: i64) -> bool {
        let Some((fails, last_fail, until)) = self.entries.get(key).copied() else { return false; };
        if until > now_ms { return true; }
        let ref_ms = until.max(last_fail);
        if fails == 0 || now_ms.saturating_sub(ref_ms) > BACKOFF_STALE_MS { self.entries.remove(key); }
        false
    }
    fn record_failure(&mut self, key: &str, now_ms: i64) {
        if !self.entries.contains_key(key) && self.entries.len() >= BACKOFF_MAX_ENTRIES {
            self.entries.retain(|_, (_, lf, u)| (*u).max(*lf) + BACKOFF_STALE_MS > now_ms);
            if self.entries.len() >= BACKOFF_MAX_ENTRIES {
                if let Some(old) = self.entries.iter().min_by_key(|(_, (_, lf, u))| (*u).max(*lf)).map(|(k, _)| k.clone()) {
                    self.entries.remove(&old);
                }
            }
        }
        let e = self.entries.entry(key.to_owned()).or_insert((0, now_ms, 0));
        e.0 = e.0.saturating_add(1);
        e.1 = now_ms;
        if e.0 >= BACKOFF_FREE_FAILURES {
            let exp = (e.0 - BACKOFF_FREE_FAILURES).min(6);
            e.2 = now_ms.saturating_add(1_000i64.saturating_mul(1i64 << exp));
        }
    }
    fn record_success(&mut self, key: &str) { self.entries.remove(key); }
}

/// Separate failure backoff for `/_door/desktop/exchange`.
struct DesktopFailureBackoff {
    entries: HashMap<String, (u32, i64, i64)>, // (fails, last_fail_ms, blocked_until_ms)
}

impl DesktopFailureBackoff {
    fn new() -> Self { Self { entries: HashMap::new() } }
    fn is_blocked(&mut self, key: &str, now_ms: i64) -> bool {
        let Some((fails, last_fail, until)) = self.entries.get(key).copied() else { return false; };
        if until > now_ms { return true; }
        let ref_ms = until.max(last_fail);
        if fails == 0 || now_ms.saturating_sub(ref_ms) > BACKOFF_STALE_MS {
            self.entries.remove(key);
        }
        false
    }
    fn record_failure(&mut self, key: &str, now_ms: i64) {
        if !self.entries.contains_key(key) && self.entries.len() >= BACKOFF_MAX_ENTRIES {
            self.entries.retain(|_, (_, lf, u)| (*u).max(*lf) + BACKOFF_STALE_MS > now_ms);
            if self.entries.len() >= BACKOFF_MAX_ENTRIES {
                if let Some(old) = self.entries.iter().min_by_key(|(_, (_, lf, u))| (*u).max(*lf)).map(|(k, _)| k.clone()) {
                    self.entries.remove(&old);
                }
            }
        }
        let e = self.entries.entry(key.to_owned()).or_insert((0, now_ms, 0));
        e.0 = e.0.saturating_add(1);
        e.1 = now_ms;
        if e.0 >= BACKOFF_FREE_FAILURES {
            let exp = (e.0 - BACKOFF_FREE_FAILURES).min(6);
            e.2 = now_ms.saturating_add(1_000i64.saturating_mul(1i64 << exp));
        }
    }
    fn record_success(&mut self, key: &str) { self.entries.remove(key); }
}

pub struct State {
    pub tickets: Mutex<HashMap<[u8; 32], handover::PendingTicket>>,
    pub desktop_ticket: Mutex<Option<handover::PendingDesktopTicket>>,
    pub passkey_sessions: Mutex<HashMap<String, i64>>,
    pub spent_nonces: Mutex<HashMap<[u8; 32], i64>>,
    pub revoked_mains: Mutex<HashMap<String, i64>>,
    pub sessions: Mutex<HashMap<[u8; 32], Arc<session::DoorSession>>>,
    rates: Mutex<server_account::rate::RateLimiter>,
    ticket_total: TotalCounter,
    desktop_ticket_total: TotalCounter,
    start_total: TotalCounter,
    exchange_total: TotalCounter,
    desktop_exchange_total: TotalCounter,
    signed_out_total: TotalCounter,
    backoff: Mutex<FailureBackoff>,
    /// Its own table: any stranger path writes here, and must not push out sign-in entries.
    signed_out_backoff: Mutex<FailureBackoff>,
    desktop_backoff: Mutex<DesktopFailureBackoff>,
    pub http_slots: Arc<Semaphore>,
    pub ws_slots: Arc<Semaphore>,
    down_since_ms: AtomicI64,
    pub disabled: AtomicBool,
}

impl Default for State {
    fn default() -> Self { Self::new() }
}

impl State {
    pub fn new() -> Self {
        Self {
            tickets: Mutex::new(HashMap::new()),
            desktop_ticket: Mutex::new(None),
            passkey_sessions: Mutex::new(HashMap::new()),
            spent_nonces: Mutex::new(HashMap::new()),
            revoked_mains: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
            rates: Mutex::new(server_account::rate::RateLimiter::new(identity::now_ms())),
            ticket_total: TotalCounter::new(settings::RATE_TICKET_OWNER_PER_MIN),
            desktop_ticket_total: TotalCounter::new(settings::RATE_TICKET_OWNER_PER_MIN),
            start_total: TotalCounter::new(RATE_START_TOTAL_PER_MIN),
            exchange_total: TotalCounter::new(RATE_EXCHANGE_TOTAL_PER_MIN),
            desktop_exchange_total: TotalCounter::new(RATE_EXCHANGE_TOTAL_PER_MIN),
            signed_out_total: TotalCounter::new(RATE_SIGNED_OUT_TOTAL_PER_MIN),
            backoff: Mutex::new(FailureBackoff::new()),
            signed_out_backoff: Mutex::new(FailureBackoff::new()),
            desktop_backoff: Mutex::new(DesktopFailureBackoff::new()),
            http_slots: Arc::new(Semaphore::new(settings::HTTP_MAX_OPEN)),
            ws_slots: Arc::new(Semaphore::new(settings::WS_MAX_OPEN)),
            down_since_ms: AtomicI64::new(0),
            disabled: AtomicBool::new(false),
        }
    }

    pub fn rate_limited(&self, bucket: &str, limit: u64) -> bool {
        self.rates.lock().map_or(true, |mut r| r.limited(bucket, limit, RATE_WINDOW_MS, identity::now_ms()))
    }
    pub fn ticket_total_limited(&self) -> bool { self.ticket_total.limited_at(identity::now_ms()) }
    pub fn desktop_ticket_total_limited(&self) -> bool { self.desktop_ticket_total.limited_at(identity::now_ms()) }
    pub fn start_total_limited(&self) -> bool { self.start_total.limited_at(identity::now_ms()) }
    pub fn exchange_total_limited(&self) -> bool { self.exchange_total.limited_at(identity::now_ms()) }
    pub fn desktop_exchange_total_limited(&self) -> bool { self.desktop_exchange_total.limited_at(identity::now_ms()) }
    pub fn signed_out_total_limited(&self) -> bool { self.signed_out_total.limited_at(identity::now_ms()) }
    pub fn backoff_blocked(&self, key: &str) -> bool { self.backoff.lock().map_or(true, |mut b| b.is_blocked(key, identity::now_ms())) }
    pub fn record_failure(&self, key: &str) { if let Ok(mut b) = self.backoff.lock() { b.record_failure(key, identity::now_ms()); } }
    pub fn record_success(&self, key: &str) { if let Ok(mut b) = self.backoff.lock() { b.record_success(key); } }
    pub fn signed_out_backoff_blocked(&self, key: &str) -> bool { self.signed_out_backoff.lock().map_or(true, |mut b| b.is_blocked(key, identity::now_ms())) }
    pub fn record_signed_out_failure(&self, key: &str) { if let Ok(mut b) = self.signed_out_backoff.lock() { b.record_failure(key, identity::now_ms()); } }
    pub fn desktop_backoff_blocked(&self, key: &str) -> bool { self.desktop_backoff.lock().map_or(true, |mut b| b.is_blocked(key, identity::now_ms())) }
    pub fn record_desktop_failure(&self, key: &str) { if let Ok(mut b) = self.desktop_backoff.lock() { b.record_failure(key, identity::now_ms()); } }
    pub fn record_desktop_success(&self, key: &str) { if let Ok(mut b) = self.desktop_backoff.lock() { b.record_success(key); } }
    pub fn mark_down(&self) { let _ = self.down_since_ms.compare_exchange(0, identity::now_ms(), Ordering::AcqRel, Ordering::Acquire); }
    pub fn mark_up(&self) { self.down_since_ms.store(0, Ordering::Release); }
    pub fn down_since_rfc3339(&self) -> String {
        let ms = self.down_since_ms.load(Ordering::Acquire);
        chrono::DateTime::from_timestamp_millis(if ms > 0 { ms } else { identity::now_ms() })
            .map_or_else(|| "unknown".into(), |dt| dt.to_rfc3339())
    }

    /// Used by `suite_2` integration tests as well as runtime switch-off paths.
    #[doc(hidden)]
    pub fn disable_all(&self, settings: Option<&Settings>) {
        self.disabled.store(true, Ordering::Release);
        if let Ok(mut t) = self.tickets.lock() { t.clear(); }
        if let Ok(mut dt) = self.desktop_ticket.lock() { *dt = None; }
        if let Ok(mut ps) = self.passkey_sessions.lock() { ps.clear(); }
        if let Ok(mut n) = self.spent_nonces.lock() { n.clear(); }
        let victims: Vec<Arc<session::DoorSession>> = self.sessions.lock()
            .map(|mut m| m.drain().map(|(_, s)| s).collect()).unwrap_or_default();
        for s in victims { s.cut(settings, None, "closed_disable"); }
    }
}

/// Rule 2: single neutral "not there" reply for every stranger (never emits `Set-Cookie`).
pub fn not_found_response() -> Response<Body> {
    let mut res = Response::new(Body::from("Not found\n"));
    *res.status_mut() = StatusCode::NOT_FOUND;
    apply_plain_security_headers(res.headers_mut());
    res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    res
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn plain_down_response(status: StatusCode, message: &str, since: Option<&str>, json_reply: bool) -> Response<Body> {
    let mut res = if json_reply {
        let body = serde_json::json!({ "error": message, "down_since": since }).to_string();
        let mut r = Response::new(Body::from(body));
        r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
        r
    } else {
        let msg_e = html_escape(message);
        let since_html = since.map(|s| format!("<p>Down since: {}</p>", html_escape(s))).unwrap_or_default();
        let mut r = Response::new(Body::from(format!(
            "<!doctype html><meta charset=utf-8><title>{msg_e}</title><h1>{msg_e}</h1>{since_html}"
        )));
        r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
        r
    };
    *res.status_mut() = status;
    apply_plain_security_headers(res.headers_mut());
    res
}

pub fn classify_request(app: &App, req: &Request<Body>) -> Option<HostRoute> {
    let settings = app.config.fork_door.as_ref()?;
    match classify_host(settings, req) {
        HostRoute::NotDoor => None,
        other => Some(other),
    }
}

pub fn is_main_host_door_route(app: &App, req: &Request<Body>) -> bool {
    if app.config.fork_door.is_none() { return false; }
    let raw = req.uri().path();
    let norm = identity::whatwg_pathname_of(req.uri());
    matches!(raw, TICKET_PATH | DESKTOP_TICKET_PATH)
        || matches!(norm.as_deref(), Some(TICKET_PATH | DESKTOP_TICKET_PATH))
}

pub async fn serve_main_host_endpoint(app: &Arc<App>, req: Request<Body>) -> Response<Body> {
    let (Some(settings), Some(state)) = (app.config.fork_door.as_ref(), app.fork_door.as_ref()) else {
        return not_found_response();
    };
    if state.disabled.load(Ordering::Acquire) { return not_found_response(); }
    let raw = req.uri().path();
    let norm = identity::whatwg_pathname_of(req.uri());
    if raw == TICKET_PATH && norm.as_deref() == Some(TICKET_PATH) {
        handover::serve_ticket(app, settings, state, req).await
    } else if raw == DESKTOP_TICKET_PATH && norm.as_deref() == Some(DESKTOP_TICKET_PATH) {
        handover::serve_desktop_ticket(app, settings, state, req).await
    } else {
        not_found_response()
    }
}

pub async fn serve_door(app: &Arc<App>, conn: serve::Conn, req: Request<Body>) -> Response<Body> {
    let (Some(settings), Some(state)) = (app.config.fork_door.as_ref(), app.fork_door.as_ref()) else {
        return not_found_response();
    };
    if state.disabled.load(Ordering::Acquire) { return not_found_response(); }
    let Some(rate_key) = check_route_mode(settings, conn.peer.ip(), req.headers()) else {
        return not_found_response();
    };
    let raw_path = req.uri().path().to_owned();
    let Some(norm_path) = identity::whatwg_pathname_of(req.uri()) else {
        return not_found_response();
    };
    let raw_lower = raw_path.to_ascii_lowercase();
    let norm_lower = norm_path.to_ascii_lowercase();
    if raw_path.len() > MAX_URI_LEN
        || !path_is_plain(&raw_path)
        || norm_path != raw_path
        || req.uri().to_string().len() > MAX_URI_LEN
        || raw_lower == TICKET_PATH
        || raw_lower.starts_with("/api/continue/")
        || norm_lower.starts_with("/api/continue/")
        || raw_lower.starts_with("/api/auth/door-")
        || norm_lower.starts_with("/api/auth/door-")
    {
        return not_found_response();
    }
    match raw_path.as_str() {
        START_PATH => handover::serve_start(settings, state, &rate_key, req),
        EXCHANGE_PATH => handover::serve_exchange(app, settings, state, &rate_key, req).await,
        DESKTOP_EXCHANGE_PATH => handover::serve_desktop_exchange(app, settings, state, &rate_key, req).await,
        LOGOUT_PATH => handover::serve_logout(settings, state, &req),
        _ => wire::serve_proxied(app, settings, state, &rate_key, req).await,
    }
}

pub fn with_feature(enabled: bool, settings: Option<&Settings>, method: &str, path: &str, res: server_account::Reply) -> server_account::Reply {
    if !enabled || method != "GET" || path != "/api/features" || res.status != 200 { return res; }
    let Some(s) = settings else { return res; };
    let Ok(mut doc) = wtf16::parse(&res.body) else { return res; };
    let JValue::Obj(top) = &mut doc else { return res; };
    wtf16::set(top, "continue", JValue::obj([("origin", JValue::from(s.door_origin.as_str()))]));
    match wtf16::stringify(&doc) {
        Some(body) => server_account::Reply { body, ..res },
        None => res,
    }
}

pub fn allow_form_action_on_html(app: &App, res: &mut Response<Body>) {
    let Some(settings) = app.config.fork_door.as_ref() else { return; };
    let is_html = res.headers().get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("text/html"));
    if !is_html { return; }
    if let Ok(hv) = HeaderValue::from_str(&reply::csp_with_form_action(&settings.door_origin)) {
        res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, hv);
    }
}

pub fn random_token() -> Zeroizing<String> {
    let mut b = Zeroizing::new([0u8; 32]);
    rand_core::OsRng.fill_bytes(&mut *b);
    Zeroizing::new(base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, b.as_slice()))
}

pub fn sha256_bytes(s: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(&Sha256::digest(s.as_bytes()));
    out
}

pub fn sha256_prefixed(prefix: &[u8], s: &str) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(prefix);
    hasher.update(s.as_bytes());
    let mut out = [0u8; 32];
    out.copy_from_slice(&hasher.finalize());
    out
}

pub fn ct_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn path_is_plain(path: &str) -> bool {
    if !path.starts_with('/')
        || path.len() > MAX_URI_LEN
        || path.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\\')
        || path.contains("//")
    {
        return false;
    }
    if path.split('/').any(|s| s == "." || s == "..") {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    !["%2e", "%2f", "%5c", "%00", "%25"].iter().any(|e| lower.contains(e))
}
