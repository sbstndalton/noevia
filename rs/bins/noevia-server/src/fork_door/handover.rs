//! Neutral handover (`/_door/start` → `/#/continue?n=` → `POST /api/continue/ticket` →
//! `POST /_door/exchange`), `POST /_door/logout` (auth first!), and signed-out responses.
//! Rule 2: strangers receive the single `not_found_response()` (no `Set-Cookie`) before any limit,
//! method, or content-type check.

use super::headers::{apply_plain_security_headers, apply_response_security_headers, has_duplicate_noevia_auth_cookie, single_cookie, single_header};
use super::session::{
    extract_issued_session_id_hash, account_session_ids, gate_main_session, session_still_live_sync, DoorSession,
};
use super::settings::{
    decode_canonical_b64url_32, normalize_host, note, SignedOutMode, Settings,
    CONTINUE_HASH_PATH, DESKTOP_CALLBACK_MIN_PORT, DESKTOP_HANDOFF_SCRIPT,
    DESKTOP_HANDOFF_SCRIPT_SHA256, DESKTOP_TICKET_HASH_PREFIX, DESKTOP_TICKET_PATH,
    DESKTOP_TICKET_PURPOSE, DESKTOP_TICKET_TTL_MS, DOOR_COOKIE, DOOR_SESSION_TTL_MS,
    EXCHANGE_CONTINUE_HTML, EXCHANGE_PAGE_CSP, MAX_CONTROL_BODY, MAX_DESKTOP_BODY,
    MAX_DOOR_SESSIONS, MAX_PASSKEY_SESSIONS, MAX_PENDING_TICKETS, MAX_SPENT_NONCES, NONCE_COOKIE,
    NONCE_COOKIE_MAX_AGE_S, RATE_EXCHANGE_PER_MIN, RATE_SIGNED_OUT_PER_MIN, RATE_START_PER_MIN,
    SIGN_OUT_PATH, START_PATH, TICKET_PATH, TICKET_TTL_MS,
};
use super::{ct_eq_32, not_found_response, random_token, sha256_bytes, sha256_prefixed, State};
use crate::{identity, reply, App};
use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Method, Request, Response, StatusCode, Uri};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use http_body_util::{BodyExt, Limited};
use serde::Deserialize;
use serde_json::json;
use server_auth::{Credential, Creds, Role};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub struct PendingTicket {
    pub main_session_id_hash: String,
    pub credential_epoch: Option<i64>,
    pub account_id: String,
    pub origin: String,
    pub nonce_hash: [u8; 32],
    pub expires_at_ms: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TicketRequest {
    nonce_hash: String,
}

pub fn is_top_level_doc_nav(method: &Method, headers: &HeaderMap) -> bool {
    *method == Method::GET
        && matches!(single_header(headers, "sec-fetch-mode"), Ok(Some("navigate")))
        && matches!(single_header(headers, "sec-fetch-dest"), Ok(Some("document")))
}

/// The bare door address opened as a page: `GET /` as a top-level document, with no query
/// (an empty `?` counts as a query).
pub fn is_bare_root_nav(method: &Method, uri: &Uri, headers: &HeaderMap) -> bool {
    uri.path() == "/" && uri.query().is_none() && is_top_level_doc_nav(method, headers)
}

pub fn origin_equals(headers: &HeaderMap, expected: &str) -> bool {
    matches!(single_header(headers, "origin"), Ok(Some(v))
        if !v.eq_ignore_ascii_case("null") && v.eq_ignore_ascii_case(expected))
}

pub fn same_origin_ok(headers: &HeaderMap, expected: &str, require_origin: bool) -> bool {
    match single_header(headers, "sec-fetch-site") {
        Ok(Some("same-origin")) => {}
        _ => return false,
    }
    match single_header(headers, "origin") {
        Ok(Some(v)) => !v.eq_ignore_ascii_case("null") && v.eq_ignore_ascii_case(expected),
        Ok(None) => !require_origin,
        Err(()) => false,
    }
}

pub fn exchange_origin_ok(headers: &HeaderMap, main_origin: &str) -> bool {
    matches!(single_header(headers, "sec-fetch-site"), Ok(Some("same-site")))
        && origin_equals(headers, main_origin)
}

pub(super) fn start_origin_ok(headers: &HeaderMap, settings: &Settings) -> bool {
    match single_header(headers, "origin") {
        Ok(None) => true,
        Ok(Some(v)) if !v.eq_ignore_ascii_case("null") => {
            v.eq_ignore_ascii_case(&settings.main_origin) || v.eq_ignore_ascii_case(&settings.door_origin)
        }
        _ => false,
    }
}

pub fn parse_exchange_form(body: &[u8]) -> Option<Zeroizing<String>> {
    let text = std::str::from_utf8(body).ok()?;
    if text.is_empty() || text.contains('&') { return None; }
    let (k, v) = text.split_once('=')?;
    (k == "ticket" && !v.is_empty() && v.len() <= 128 && !v.contains('%'))
        .then(|| Zeroizing::new(v.to_owned()))
}

fn write_cookie(res: &mut Response<Body>, name: &str, value: &str, max_age_s: i64) {
    if let Ok(mut v) = HeaderValue::from_str(&format!(
        "{name}={value}; Path=/; Max-Age={max_age_s}; HttpOnly; Secure; SameSite=Strict"
    )) {
        v.set_sensitive(true);
        res.headers_mut().append(header::SET_COOKIE, v);
    }
}

/// Stateless start: keeps ZERO server memory.
pub fn serve_start(settings: &Settings, state: &State, rate_key: &str, req: Request<Body>) -> Response<Body> {
    let since = Instant::now();
    if state.backoff_blocked(&format!("start:{rate_key}"))
        || state.rate_limited(&format!("start:{rate_key}"), RATE_START_PER_MIN)
        || state.start_total_limited()
    {
        note("start", "rate_limited", since);
        return not_found_response();
    }
    if req.uri().query().is_some() || !is_top_level_doc_nav(req.method(), req.headers()) || !start_origin_ok(req.headers(), settings) {
        state.record_failure(&format!("start:{rate_key}"));
        note("start", "refused", since);
        return not_found_response();
    }
    let nonce = random_token();
    let nonce_hash = URL_SAFE_NO_PAD.encode(sha256_bytes(nonce.as_str()));
    let target = format!("{}{CONTINUE_HASH_PATH}?n={nonce_hash}", settings.main_origin);
    let mut res = Response::new(Body::empty());
    *res.status_mut() = StatusCode::SEE_OTHER;
    apply_plain_security_headers(res.headers_mut());
    if let Ok(loc) = HeaderValue::from_str(&target) {
        res.headers_mut().insert(header::LOCATION, loc);
    } else {
        return not_found_response();
    }
    write_cookie(&mut res, NONCE_COOKIE, nonce.as_str(), NONCE_COOKIE_MAX_AGE_S);
    note("start", "ok", since);
    res
}

/// Rule 2: verify owner identity FIRST before any rate limit, method, or content-type check.
pub async fn serve_ticket(app: &Arc<App>, settings: &Settings, state: &State, req: Request<Body>) -> Response<Body> {
    let since = Instant::now();
    let host_ok = single_header(req.headers(), "host").ok().flatten()
        .and_then(|h| normalize_host(h, settings.main_default_port))
        .is_some_and(|h| h == settings.main_host);
    if !host_ok || has_duplicate_noevia_auth_cookie(req.headers()) {
        return not_found_response();
    }
    let creds = Creds::from_headers(
        req.method().as_str(),
        req.headers().iter().map(|(k, v)| (k.as_str(), v.as_bytes())),
    );
    let app_c = Arc::clone(app);
    let who = match tokio::task::spawn_blocking(move || gate_main_session(&app_c, &creds, TICKET_PATH)).await {
        Ok(Ok(id)) => id,
        _ => return not_found_response(),
    };
    if who.user.id != settings.account || who.user.role != Role::Admin || who.account_role != Role::Admin {
        note("ticket", "wrong_account", since);
        return not_found_response();
    }
    let Credential::Session { id_hash, credential_epoch, .. } = who.credential else {
        return not_found_response();
    };
    // Only AFTER the owner is known do we check method, origin, rate limit, and content type.
    if req.method() != Method::POST || req.uri().query().is_some()
        || !same_origin_ok(req.headers(), &settings.main_origin, true)
    {
        return not_found_response();
    }
    if state.ticket_total_limited() {
        return reply::error(StatusCode::TOO_MANY_REQUESTS, "Too many requests", true);
    }
    let ct_ok = single_header(req.headers(), "content-type").ok().flatten()
        .is_some_and(|ct| ct.split(';').next().is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json")));
    if !ct_ok { return reply::error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "JSON required", true); }
    let Ok(collected) = Limited::new(req.into_body(), MAX_CONTROL_BODY).collect().await else {
        return reply::error(StatusCode::BAD_REQUEST, "Invalid request", true);
    };
    let Ok(parsed) = serde_json::from_slice::<TicketRequest>(&collected.to_bytes()) else {
        return reply::error(StatusCode::BAD_REQUEST, "Invalid request", true);
    };
    let Some(nonce_hash) = decode_canonical_b64url_32(&parsed.nonce_hash) else {
        return reply::error(StatusCode::BAD_REQUEST, "Invalid request", true);
    };
    let now_ms = identity::now_ms();
    match state.mint_ticket_at(id_hash, credential_epoch, settings.account.clone(), settings.door_origin.clone(), nonce_hash, now_ms) {
        Ok(ticket) => {
            note("ticket", "ok", since);
            let mut res = reply::json(StatusCode::OK, &json!({ "ticket": ticket.as_str(), "expires_in": TICKET_TTL_MS / 1000 }), true);
            res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            res
        }
        Err("nonce_spent") => {
            note("ticket", "nonce_spent", since);
            reply::error(StatusCode::BAD_REQUEST, "Invalid request", true)
        }
        Err("full") => reply::error(StatusCode::TOO_MANY_REQUESTS, "Too many pending tickets", true),
        Err(_) => reply::error(StatusCode::SERVICE_UNAVAILABLE, "Unavailable", true),
    }
}

/// Rule 2: no `Set-Cookie` on 404 refusals. Live owner tickets bypass stranger rate/backoff.
pub async fn serve_exchange(app: &Arc<App>, settings: &Settings, state: &Arc<State>, rate_key: &str, req: Request<Body>) -> Response<Body> {
    let since = Instant::now();
    let bk = format!("exchange:{rate_key}");
    let now_ms = identity::now_ms();
    if req.method() != Method::POST || req.uri().query().is_some() {
        state.record_failure(&bk);
        return not_found_response();
    }
    let origin_ok = exchange_origin_ok(req.headers(), &settings.main_origin);
    let ct_ok = single_header(req.headers(), "content-type").ok().flatten()
        .is_some_and(|ct| ct.split(';').next().is_some_and(|m| m.trim().eq_ignore_ascii_case("application/x-www-form-urlencoded")));
    let presented_nonce = single_cookie(req.headers(), NONCE_COOKIE).ok().flatten().map(Zeroizing::new);
    let Ok(collected) = Limited::new(req.into_body(), MAX_CONTROL_BODY).collect().await else {
        let _ = state.rate_limited(&bk, RATE_EXCHANGE_PER_MIN);
        let _ = state.exchange_total_limited();
        state.record_failure(&bk);
        return not_found_response();
    };
    let ticket_opt = parse_exchange_form(&collected.to_bytes())
        .filter(|t| decode_canonical_b64url_32(t.as_str()).is_some());
    let has_live = ticket_opt.as_deref().is_some_and(|t| state.has_pending_ticket(t, now_ms));
    if !has_live && (state.backoff_blocked(&bk) || state.rate_limited(&bk, RATE_EXCHANGE_PER_MIN) || state.exchange_total_limited()) {
        state.record_failure(&bk);
        note("exchange", "rate_limited", since);
        return not_found_response();
    }
    let Some(ticket_str) = ticket_opt else {
        state.record_failure(&bk);
        return not_found_response();
    };
    let cookie_nonce = presented_nonce.as_deref().map(String::as_str).unwrap_or("");
    let bad_precheck = !origin_ok || !ct_ok || decode_canonical_b64url_32(cookie_nonce).is_none();
    if bad_precheck {
        if has_live {
            let _ = state.consume_ticket_at(ticket_str.as_str(), "", "", "", now_ms);
        }
        state.record_failure(&bk);
        note("exchange", "bad_precheck", since);
        return not_found_response();
    }
    let ticket = match state.consume_ticket_at(ticket_str.as_str(), cookie_nonce, &settings.door_origin, &settings.account, now_ms) {
        Ok(t) => t,
        Err(reason) => {
            state.record_failure(&bk);
            note("exchange", reason, since);
            return not_found_response();
        }
    };
    let app_c = Arc::clone(app);
    let sid_c = ticket.main_session_id_hash.clone();
    let acc_c = ticket.account_id.clone();
    let ep = ticket.credential_epoch;
    let alive = tokio::time::timeout(
        settings.hard_cut.min(Duration::from_secs(5)),
        tokio::task::spawn_blocking(move || session_still_live_sync(&app_c, &sid_c, &acc_c, ep).unwrap_or(false)),
    ).await.is_ok_and(|r| r.unwrap_or(false));
    if !alive {
        state.record_failure(&bk);
        note("exchange", "session_dead", since);
        return not_found_response();
    }
    let door_token = match issue_door_session(
        app,
        settings,
        state,
        ticket.main_session_id_hash,
        ticket.account_id,
        ticket.credential_epoch,
        now_ms,
    ) {
        Ok(tok) => tok,
        Err(reason) => {
            note("exchange", reason, since);
            return not_found_response();
        }
    };
    state.record_success(&bk);
    note("exchange", "ok", since);
    let mut res = Response::new(Body::from(EXCHANGE_CONTINUE_HTML));
    *res.status_mut() = StatusCode::OK;
    apply_response_security_headers(res.headers_mut(), EXCHANGE_PAGE_CSP, false, "no-store");
    res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    write_cookie(&mut res, DOOR_COOKIE, door_token.as_str(), DOOR_SESSION_TTL_MS / 1000);
    write_cookie(&mut res, NONCE_COOKIE, "", 0);
    res
}

/// Shared session creation for BOTH browser (`/_door/exchange`) and desktop (`/_door/desktop/exchange`)
/// so both produce the exact same `DoorSession` object owned by the same guard loop and sign-out cut.
fn issue_door_session(
    app: &Arc<App>,
    settings: &Settings,
    state: &Arc<State>,
    main_session_id_hash: String,
    account_id: String,
    credential_epoch: Option<i64>,
    now_ms: i64,
) -> Result<Zeroizing<String>, &'static str> {
    let door_token = random_token();
    let token_hash = sha256_bytes(door_token.as_str());
    let sid_input = Zeroizing::new(format!("door:{}", door_token.as_str()));
    let sid_b64 = URL_SAFE_NO_PAD.encode(sha256_bytes(sid_input.as_str()));
    let sid_check = main_session_id_hash.clone();
    let session = DoorSession::spawn(
        Arc::clone(app),
        settings.clone(),
        Arc::clone(state),
        token_hash,
        main_session_id_hash,
        sid_b64,
        account_id,
        credential_epoch,
        now_ms.saturating_add(DOOR_SESSION_TTL_MS),
    );
    let inserted = if let Ok(mut map) = state.sessions.lock() {
        let blocked = state.disabled.load(Ordering::Acquire)
            || state.revoked_mains.lock().is_ok_and(|mut r| {
                r.retain(|_, e| *e > now_ms);
                r.contains_key(&sid_check)
            });
        if blocked {
            false
        } else {
            if map.len() >= MAX_DOOR_SESSIONS {
                if let Some(old_k) = map.iter().min_by_key(|(_, s)| s.expires_at_ms).map(|(k, _)| *k) {
                    if let Some(old) = map.remove(&old_k) {
                        old.cut(Some(settings), None, "evicted");
                    }
                }
            }
            map.insert(token_hash, Arc::clone(&session));
            true
        }
    } else {
        false
    };
    if !inserted {
        session.cut(Some(settings), None, "race_signout");
        return Err("race_signout");
    }
    Ok(door_token)
}

/// Rule 2: strangers get bare `not_found_response()` (no 200, no Set-Cookie, no rate leak).
pub fn serve_logout(settings: &Settings, state: &State, req: &Request<Body>) -> Response<Body> {
    let Some(token) = single_cookie(req.headers(), DOOR_COOKIE).ok().flatten()
        .filter(|t| decode_canonical_b64url_32(t).is_some()) else {
        return not_found_response();
    };
    let hash = sha256_bytes(&token);
    let session = state.sessions.lock().ok().and_then(|m| m.get(&hash).cloned());
    let Some(session) = session else { return not_found_response(); };
    if req.method() != Method::POST || !same_origin_ok(req.headers(), &settings.door_origin, true) {
        return not_found_response();
    }
    session.cut(Some(settings), Some(state), "closed_logout");
    let mut res = reply::json(StatusCode::OK, &json!({ "ok": true }), true);
    apply_plain_security_headers(res.headers_mut());
    write_cookie(&mut res, DOOR_COOKIE, "", 0);
    write_cookie(&mut res, NONCE_COOKIE, "", 0);
    res
}

/// No valid door session. The bare address (`is_bare_root_nav`) goes to the fixed relative
/// `START_PATH`, limited per address, in total and by backoff; everything else is not found.
pub fn signed_out_response(settings: &Settings, state: &State, rate_key: &str, bare_root_nav: bool) -> Response<Body> {
    let allowed = settings.signed_out_mode == SignedOutMode::Start
        && bare_root_nav
        && !state.signed_out_backoff_blocked(&format!("signed_out:{rate_key}"))
        && !state.rate_limited(&format!("signed_out:{rate_key}"), RATE_SIGNED_OUT_PER_MIN)
        && !state.signed_out_total_limited();
    if allowed {
        let mut r = Response::new(Body::empty());
        *r.status_mut() = StatusCode::SEE_OTHER;
        apply_plain_security_headers(r.headers_mut());
        r.headers_mut().insert(header::LOCATION, HeaderValue::from_static(START_PATH));
        return r;
    }
    if settings.signed_out_mode == SignedOutMode::Start {
        state.record_signed_out_failure(&format!("signed_out:{rate_key}"));
    }
    not_found_response()
}

pub async fn before_sign_out(app: &Arc<App>, creds: &Creds) -> Option<String> {
    let settings = app.config.fork_door.as_ref()?;
    let app_c = Arc::clone(app);
    let creds = creds.clone();
    let who = tokio::task::spawn_blocking(move || gate_main_session(&app_c, &creds, SIGN_OUT_PATH)).await.ok()?.ok()?;
    if who.user.id != settings.account { return None; }
    match who.credential { Credential::Session { id_hash, .. } => Some(id_hash), _ => None }
}

/// Before sign-ins are ended by hand: the sign-ins the door account has now.
pub async fn before_sessions_ended(app: &Arc<App>) -> Option<Vec<String>> {
    let account = app.config.fork_door.as_ref()?.account.clone();
    let app_c = Arc::clone(app);
    tokio::task::spawn_blocking(move || account_session_ids(&app_c, &account))
        .await
        .ok()?
        .ok()
}

/// Afterwards: each of them that is gone is cut like a sign-out. If they cannot be read again,
/// all of them are cut.
pub async fn after_sessions_ended(app: &Arc<App>, before: Vec<String>) {
    let Some(account) = app.config.fork_door.as_ref().map(|s| s.account.clone()) else {
        return;
    };
    let app_c = Arc::clone(app);
    let left = tokio::task::spawn_blocking(move || account_session_ids(&app_c, &account)).await;
    let left: std::collections::HashSet<String> =
        left.ok().and_then(Result::ok).unwrap_or_default().into_iter().collect();
    for id in before.into_iter().filter(|id| !left.contains(id)) {
        after_sign_out(app, id);
    }
}

pub fn after_sign_out(app: &Arc<App>, main_session_id_hash: String) {
    if let Some(state) = app.fork_door.as_ref() {
        let now_ms = identity::now_ms();
        let victims: Vec<Arc<DoorSession>> = state.sessions.lock()
            .map(|mut map| {
                // Record main_session_id_hash under sessions lock BEFORE draining so a concurrent
                // serve_exchange cannot slip in between DB check and sessions.insert.
                if let Ok(mut rev) = state.revoked_mains.lock() {
                    rev.retain(|_, e| *e > now_ms);
                    if rev.len() >= MAX_SPENT_NONCES * 2 {
                        if let Some(old) = rev.iter().min_by_key(|(_, e)| *e).map(|(k, _)| k.clone()) { rev.remove(&old); }
                    }
                    rev.insert(main_session_id_hash.clone(), now_ms.saturating_add(60_000));
                }
                let keys: Vec<[u8; 32]> = map.iter()
                    .filter(|(_, s)| s.main_session_id_hash == main_session_id_hash)
                    .map(|(k, _)| *k).collect();
                keys.into_iter().filter_map(|k| map.remove(&k)).collect()
            }).unwrap_or_default();
        for s in victims { s.cut(app.config.fork_door.as_ref(), None, "closed_signout"); }
        if let Ok(mut tickets) = state.tickets.lock() {
            tickets.retain(|_, t| t.main_session_id_hash != main_session_id_hash);
        }
        if let Ok(mut dt) = state.desktop_ticket.lock() {
            if dt.as_ref().is_some_and(|t| t.main_session_id_hash == main_session_id_hash) {
                *dt = None;
            }
        }
        if let Ok(mut ps) = state.passkey_sessions.lock() {
            ps.remove(&main_session_id_hash);
        }
        note("signout", "revoked", Instant::now());
    }
}

impl State {
    pub fn is_nonce_spent(&self, nonce_hash: &[u8; 32], now_ms: i64) -> bool {
        self.spent_nonces.lock().map_or(true, |mut m| { m.retain(|_, e| *e > now_ms); m.contains_key(nonce_hash) })
    }

    pub fn mark_nonce_spent(&self, nonce_hash: [u8; 32], now_ms: i64) {
        if let Ok(mut m) = self.spent_nonces.lock() {
            m.retain(|_, e| *e > now_ms);
            if m.len() >= MAX_SPENT_NONCES {
                if let Some(old) = m.iter().min_by_key(|(_, e)| *e).map(|(k, _)| *k) { m.remove(&old); }
            }
            m.insert(nonce_hash, now_ms.saturating_add(NONCE_COOKIE_MAX_AGE_S.saturating_mul(1000)));
        }
    }

    pub fn mint_ticket_at(
        &self,
        main_session_id_hash: String,
        credential_epoch: Option<i64>,
        account_id: String,
        origin: String,
        nonce_hash: [u8; 32],
        now_ms: i64,
    ) -> Result<Zeroizing<String>, &'static str> {
        if self.is_nonce_spent(&nonce_hash, now_ms) { return Err("nonce_spent"); }
        let ticket = random_token();
        let mut tickets = self.tickets.lock().map_err(|_| "unavailable")?;
        tickets.retain(|_, t| t.expires_at_ms > now_ms);
        if tickets.len() >= MAX_PENDING_TICKETS { return Err("full"); }
        tickets.insert(sha256_bytes(ticket.as_str()), PendingTicket {
            main_session_id_hash, credential_epoch, account_id, origin, nonce_hash,
            expires_at_ms: now_ms.saturating_add(TICKET_TTL_MS),
        });
        Ok(ticket)
    }

    pub fn has_pending_ticket(&self, ticket_str: &str, now_ms: i64) -> bool {
        self.tickets.lock().is_ok_and(|m| m.get(&sha256_bytes(ticket_str)).is_some_and(|t| t.expires_at_ms > now_ms))
    }

    pub fn consume_ticket_at(
        &self,
        ticket_str: &str,
        cookie_nonce: &str,
        expected_origin: &str,
        expected_account: &str,
        now_ms: i64,
    ) -> Result<PendingTicket, &'static str> {
        let ticket = self.tickets.lock().ok().and_then(|mut m| m.remove(&sha256_bytes(ticket_str)))
            .ok_or("unknown_or_replayed")?;
        let was_spent = self.is_nonce_spent(&ticket.nonce_hash, now_ms);
        self.mark_nonce_spent(ticket.nonce_hash, now_ms);
        if was_spent { return Err("nonce_spent"); }
        if ticket.expires_at_ms <= now_ms { return Err("expired"); }
        if ticket.origin != expected_origin || ticket.account_id != expected_account
            || !ct_eq_32(&ticket.nonce_hash, &sha256_bytes(cookie_nonce)) {
            return Err("mismatch");
        }
        Ok(ticket)
    }

    pub fn record_passkey_session_at(&self, main_session_id_hash: String, now_ms: i64) {
        if let Ok(mut ps) = self.passkey_sessions.lock() {
            ps.retain(|_, exp| *exp > now_ms);
            if !ps.contains_key(&main_session_id_hash) && ps.len() >= MAX_PASSKEY_SESSIONS {
                if let Some(old) = ps.iter().min_by_key(|(_, e)| *e).map(|(k, _)| k.clone()) {
                    ps.remove(&old);
                }
            }
            ps.insert(main_session_id_hash, now_ms.saturating_add(DOOR_SESSION_TTL_MS));
        }
    }

    pub fn is_passkey_session(&self, main_session_id_hash: &str, now_ms: i64) -> bool {
        self.passkey_sessions.lock().is_ok_and(|mut ps| {
            ps.retain(|_, exp| *exp > now_ms);
            ps.get(main_session_id_hash).is_some_and(|exp| *exp > now_ms)
        })
    }

    pub fn mint_desktop_ticket_at(
        &self,
        main_session_id_hash: String,
        credential_epoch: Option<i64>,
        account_id: String,
        origin: String,
        code_challenge: [u8; 32],
        now_ms: i64,
    ) -> Result<Zeroizing<String>, &'static str> {
        let ticket = random_token();
        let ticket_hash = sha256_prefixed(DESKTOP_TICKET_HASH_PREFIX, ticket.as_str());
        let mut slot = self.desktop_ticket.lock().map_err(|_| "unavailable")?;
        // DX2: one outstanding pending desktop ticket; starting a new sign-in invalidates the prior one.
        *slot = Some(PendingDesktopTicket {
            ticket_hash,
            purpose: DESKTOP_TICKET_PURPOSE,
            main_session_id_hash,
            credential_epoch,
            account_id,
            origin,
            code_challenge,
            expires_at_ms: now_ms.saturating_add(DESKTOP_TICKET_TTL_MS),
        });
        Ok(ticket)
    }

    pub fn consume_desktop_ticket_at(
        &self,
        ticket_str: &str,
        code_verifier: &str,
        expected_origin: &str,
        expected_account: &str,
        now_ms: i64,
    ) -> Result<PendingDesktopTicket, &'static str> {
        let presented_hash = sha256_prefixed(DESKTOP_TICKET_HASH_PREFIX, ticket_str);
        let computed_challenge = sha256_bytes(code_verifier);
        let taken = {
            let mut slot = self.desktop_ticket.lock().map_err(|_| "unavailable")?;
            let matched = slot.as_ref().is_some_and(|p| ct_eq_32(&p.ticket_hash, &presented_hash));
            if matched { slot.take() } else { None }
        };
        let Some(ticket) = taken else {
            // Constant-time work even when no ticket matched.
            let _ = ct_eq_32(&[0u8; 32], &computed_challenge);
            return Err("unknown_or_replayed");
        };
        let challenge_ok = ct_eq_32(&ticket.code_challenge, &computed_challenge);
        if ticket.expires_at_ms <= now_ms {
            return Err("expired");
        }
        if ticket.purpose != DESKTOP_TICKET_PURPOSE
            || ticket.origin != expected_origin
            || ticket.account_id != expected_account
            || !challenge_ok
        {
            return Err("mismatch");
        }
        Ok(ticket)
    }
}

#[derive(Clone)]
pub struct PendingDesktopTicket {
    pub ticket_hash: [u8; 32],
    pub purpose: &'static str,
    pub main_session_id_hash: String,
    pub credential_epoch: Option<i64>,
    pub account_id: String,
    pub origin: String,
    pub code_challenge: [u8; 32],
    pub expires_at_ms: i64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct DesktopTicketForm {
    pub code_challenge: [u8; 32],
    pub port: u16,
    pub state: String,
    pub csrf_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DesktopExchangeRequest {
    ticket: String,
    code_verifier: String,
}

pub fn is_valid_pkce_verifier(verifier: &str) -> bool {
    (43..=128).contains(&verifier.len())
        && verifier
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

fn extract_form_csrf(body: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(body).ok()?;
    let mut found: Option<String> = None;
    for part in text.split('&') {
        let (k, v) = part.split_once('=')?;
        if k == "csrf_token" {
            if found.is_some() || v.is_empty() || v.len() > 128
                || !v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return None;
            }
            found = Some(v.to_owned());
        }
    }
    found
}

pub fn parse_desktop_ticket_form(body: &[u8]) -> Option<DesktopTicketForm> {
    let text = std::str::from_utf8(body).ok()?;
    if text.is_empty() || text.contains('%') { return None; }
    let mut challenge_raw: Option<&str> = None;
    let mut method: Option<&str> = None;
    let mut port_raw: Option<&str> = None;
    let mut state_raw: Option<&str> = None;
    let mut csrf_token: Option<String> = None;
    for part in text.split('&') {
        let (k, v) = part.split_once('=')?;
        match k {
            "code_challenge" => {
                if challenge_raw.replace(v).is_some() { return None; }
            }
            "code_challenge_method" => {
                if method.replace(v).is_some() { return None; }
            }
            "port" => {
                if port_raw.replace(v).is_some() { return None; }
            }
            "state" => {
                if state_raw.replace(v).is_some() { return None; }
            }
            "csrf_token" => {
                if csrf_token.is_some() || v.is_empty() || v.len() > 128
                    || !v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    return None;
                }
                csrf_token = Some(v.to_owned());
            }
            _ => return None,
        }
    }
    if method != Some("S256") { return None; }
    let code_challenge = decode_canonical_b64url_32(challenge_raw?)?;
    let ps = port_raw?;
    if !(4..=5).contains(&ps.len()) || ps.starts_with('0') || !ps.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u16 = ps.parse().ok()?;
    if port < DESKTOP_CALLBACK_MIN_PORT { return None; }
    let st = state_raw?;
    decode_canonical_b64url_32(st)?;
    Some(DesktopTicketForm {
        code_challenge,
        port,
        state: st.to_owned(),
        csrf_token,
    })
}

pub fn desktop_handoff_csp(port: u16) -> String {
    format!(
        "default-src 'none'; script-src {DESKTOP_HANDOFF_SCRIPT_SHA256}; \
         frame-ancestors 'none'; base-uri 'none'; form-action http://127.0.0.1:{port}"
    )
}

pub fn build_desktop_handoff_html(port: u16, ticket: &str, state: &str) -> String {
    format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"referrer\" content=\"no-referrer\">\
         <title>Continuing</title></head>\
         <body><form method=\"POST\" action=\"http://127.0.0.1:{port}/callback\">\
         <input type=\"hidden\" name=\"ticket\" value=\"{ticket}\">\
         <input type=\"hidden\" name=\"state\" value=\"{state}\">\
         <noscript><button type=\"submit\">Continue</button></noscript>\
         </form><script>{DESKTOP_HANDOFF_SCRIPT}</script></body></html>"
    )
}

pub fn after_passkey_sign_in(app: &Arc<App>, set_cookies: &[String]) {
    let Some(state) = app.fork_door.as_ref() else { return; };
    if let Some(id_hash) = extract_issued_session_id_hash(set_cookies) {
        state.record_passkey_session_at(id_hash, identity::now_ms());
    }
}

/// Main-host page step (`POST /api/continue/desktop/ticket`):
/// verifies owner + full passkey session FIRST (Rule 2), validates PKCE S256 + loopback port + state,
/// mints one 60 s single-use desktop ticket (replacing any prior pending ticket), and returns a
/// `no-referrer`/`no-store` auto-submit HTML form targeting `http://127.0.0.1:<port>/callback`.
pub async fn serve_desktop_ticket(
    app: &Arc<App>,
    settings: &Settings,
    state: &State,
    req: Request<Body>,
) -> Response<Body> {
    let since = Instant::now();
    let host_ok = single_header(req.headers(), "host").ok().flatten()
        .and_then(|h| normalize_host(h, settings.main_default_port))
        .is_some_and(|h| h == settings.main_host);
    if !host_ok || has_duplicate_noevia_auth_cookie(req.headers()) {
        return not_found_response();
    }
    let (parts, body) = req.into_parts();
    let Ok(collected) = Limited::new(body, MAX_DESKTOP_BODY).collect().await else {
        return not_found_response();
    };
    let body_bytes = collected.to_bytes();
    let ct_form = single_header(&parts.headers, "content-type").ok().flatten()
        .is_some_and(|ct| ct.split(';').next().is_some_and(|m| m.trim().eq_ignore_ascii_case("application/x-www-form-urlencoded")));
    let mut creds = Creds::from_headers(
        parts.method.as_str(),
        parts.headers.iter().map(|(k, v)| (k.as_str(), v.as_bytes())),
    );
    if creds.csrf.is_none() && ct_form {
        creds.csrf = extract_form_csrf(&body_bytes);
    }
    let app_c = Arc::clone(app);
    let who = match tokio::task::spawn_blocking(move || gate_main_session(&app_c, &creds, DESKTOP_TICKET_PATH)).await {
        Ok(Ok(id)) => id,
        _ => return not_found_response(),
    };
    if who.user.id != settings.account || who.user.role != Role::Admin || who.account_role != Role::Admin { // desktop_owner_gate
        note("desktop_ticket", "wrong_account", since);
        return not_found_response();
    }
    let Credential::Session { id_hash, credential_epoch, .. } = who.credential else {
        return not_found_response();
    };
    let now_ms = identity::now_ms();
    if !state.is_passkey_session(&id_hash, now_ms) {
        note("desktop_ticket", "not_passkey", since);
        return not_found_response();
    }
    // Only AFTER verified passkey-authenticated owner do we check method, origin, rate limit, content-type, and form fields.
    if parts.method != Method::POST || parts.uri.query().is_some()
        || !same_origin_ok(&parts.headers, &settings.main_origin, true)
    {
        return not_found_response();
    }
    if state.desktop_ticket_total_limited() {
        return reply::error(StatusCode::TOO_MANY_REQUESTS, "Too many requests", true);
    }
    if !ct_form {
        return reply::error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Form required", true);
    }
    let Some(form) = parse_desktop_ticket_form(&body_bytes) else {
        return reply::error(StatusCode::BAD_REQUEST, "Invalid request", true);
    };
    match state.mint_desktop_ticket_at(
        id_hash,
        credential_epoch,
        settings.account.clone(),
        settings.door_origin.clone(),
        form.code_challenge,
        now_ms,
    ) {
        Ok(ticket) => {
            note("desktop_ticket", "ok", since);
            let html = build_desktop_handoff_html(form.port, ticket.as_str(), &form.state);
            let csp = desktop_handoff_csp(form.port);
            let mut res = Response::new(Body::from(html));
            *res.status_mut() = StatusCode::OK;
            apply_response_security_headers(res.headers_mut(), &csp, false, "no-store");
            res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
            res
        }
        Err(_) => reply::error(StatusCode::SERVICE_UNAVAILABLE, "Unavailable", true),
    }
}

/// Door-host desktop PKCE exchange (`POST /_door/desktop/exchange`):
/// bare 404 to every stranger/failure, lockout on repeated bad attempts, atomic single-use consume
/// before cookie issuance, constant-time S256 verify, issues ONLY `__Host-fork_door` for the exact
/// same `DoorSession` object that sign-out cuts in <1 s.
pub async fn serve_desktop_exchange(
    app: &Arc<App>,
    settings: &Settings,
    state: &Arc<State>,
    rate_key: &str,
    req: Request<Body>,
) -> Response<Body> {
    let since = Instant::now();
    let bk = format!("desktop_exchange:{rate_key}");
    let now_ms = identity::now_ms();
    if state.desktop_backoff_blocked(&bk)
        || state.rate_limited(&bk, RATE_EXCHANGE_PER_MIN)
        || state.desktop_exchange_total_limited()
    {
        state.record_desktop_failure(&bk);
        note("desktop_exchange", "rate_limited", since);
        return not_found_response();
    }
    let ct_json = single_header(req.headers(), "content-type").ok().flatten()
        .is_some_and(|ct| ct.split(';').next().is_some_and(|m| m.trim().eq_ignore_ascii_case("application/json")));
    if req.method() != Method::POST
        || req.uri().query().is_some()
        || req.headers().contains_key(header::ORIGIN)
        || req.headers().contains_key("sec-fetch-site")
        || !ct_json
    {
        state.record_desktop_failure(&bk);
        note("desktop_exchange", "bad_precheck", since);
        return not_found_response();
    }
    let Ok(collected) = Limited::new(req.into_body(), MAX_DESKTOP_BODY).collect().await else {
        state.record_desktop_failure(&bk);
        note("desktop_exchange", "bad_body", since);
        return not_found_response();
    };
    let Ok(parsed) = serde_json::from_slice::<DesktopExchangeRequest>(&collected.to_bytes()) else {
        state.record_desktop_failure(&bk);
        note("desktop_exchange", "bad_json", since);
        return not_found_response();
    };
    let ticket_str = Zeroizing::new(parsed.ticket);
    let verifier_str = Zeroizing::new(parsed.code_verifier);
    if decode_canonical_b64url_32(ticket_str.as_str()).is_none() || !is_valid_pkce_verifier(verifier_str.as_str()) {
        state.record_desktop_failure(&bk);
        note("desktop_exchange", "bad_fields", since);
        return not_found_response();
    }
    let ticket = match state.consume_desktop_ticket_at(
        ticket_str.as_str(),
        verifier_str.as_str(),
        &settings.door_origin,
        &settings.account,
        now_ms,
    ) {
        Ok(t) => t,
        Err(reason) => {
            state.record_desktop_failure(&bk);
            note("desktop_exchange", reason, since);
            return not_found_response();
        }
    };
    let app_c = Arc::clone(app);
    let sid_c = ticket.main_session_id_hash.clone();
    let acc_c = ticket.account_id.clone();
    let ep = ticket.credential_epoch;
    let alive = tokio::time::timeout(
        settings.hard_cut.min(Duration::from_secs(5)),
        tokio::task::spawn_blocking(move || session_still_live_sync(&app_c, &sid_c, &acc_c, ep).unwrap_or(false)),
    ).await.is_ok_and(|r| r.unwrap_or(false));
    if !alive {
        state.record_desktop_failure(&bk);
        note("desktop_exchange", "session_dead", since);
        return not_found_response();
    }
    let door_token = match issue_door_session(
        app,
        settings,
        state,
        ticket.main_session_id_hash, // desktop_same_session
        ticket.account_id,
        ticket.credential_epoch,
        now_ms,
    ) {
        Ok(tok) => tok,
        Err(reason) => {
            state.record_desktop_failure(&bk);
            note("desktop_exchange", reason, since);
            return not_found_response();
        }
    };
    state.record_desktop_success(&bk);
    note("desktop_exchange", "ok", since);
    let mut res = Response::new(Body::from(r#"{"ok":true}"#));
    *res.status_mut() = StatusCode::OK;
    apply_plain_security_headers(res.headers_mut());
    res.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    write_cookie(&mut res, DOOR_COOKIE, door_token.as_str(), DOOR_SESSION_TTL_MS / 1000); // desktop_cookie_only
    res
}
