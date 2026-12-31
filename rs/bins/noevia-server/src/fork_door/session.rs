//! Rule 1: ONE guard per door session owning `LiveSet` (tasks + idle lines under one lock + closed
//! flag), vaulted T3 cookies, `DoorAuthClock`, and the 15 s re-check / 30 s hard-cut loop.
//! Also houses the SINGLE place that reads Noevia's session (`gate_main_session`,
//! `session_still_live_sync`) so cookie-name migrations touch only this file.

use super::headers::{classify_upstream_set_cookie, UpstreamCookieAction};
use super::settings::{
    note, sign_door_assertion, Settings, CONNECT_TIMEOUT, DOOR_AUTH_FIRST_RETRY_MS,
    DOOR_AUTH_RETRY_MS, IDLE_CONN_TTL, POOL_MAX_CONNS, T3_DOOR_SESSION_PATH, T3_SIGNOUT_TIMEOUT,
    UPSTREAM_HOST,
};
use super::wire::{open_http_conn, EofTrackBody, PooledConn};
use super::{random_token, State};
use crate::{egress, identity, App};
use axum::body::Body;
use axum::http::{header, HeaderValue, Method, Request, StatusCode};
use bytes::Bytes;
use http_body_util::Limited;
use serde_json::json;
use server_auth::{Creds, Identity};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio::time::timeout;
use zeroize::Zeroizing;

// ---------------------------------------------------------------------------
// Single place reading Noevia's session
// ---------------------------------------------------------------------------

pub fn gate_main_session(app: &Arc<App>, creds: &Creds, path: &str) -> Result<Identity, ()> {
    app.identity.gate_current_blocking(creds, path).map_err(|_| ())
}

/// Extracts `sessions.id_hash` from a newly-issued Noevia `Set-Cookie` list (passkey sign-in).
pub fn extract_issued_session_id_hash(set_cookies: &[String]) -> Option<String> {
    let mut fallback: Option<Zeroizing<String>> = None;
    for line in set_cookies {
        let pair = line.split(';').next()?.trim();
        let Some((k, v)) = pair.split_once('=') else { continue; };
        let name = k.trim();
        let val = v.trim();
        if val.is_empty() { continue; }
        if name == "__Host-noevia_session" {
            let z = Zeroizing::new(val.to_owned());
            return Some(server_auth::js::digest(z.as_str()));
        }
        if name == "cowork_session" && fallback.is_none() {
            fallback = Some(Zeroizing::new(val.to_owned()));
        }
    }
    fallback.map(|z| server_auth::js::digest(z.as_str()))
}

/// The id hashes of every sign-in `account` has now.
pub fn account_session_ids(app: &App, account: &str) -> Result<Vec<String>, ()> {
    let store = app.identity.store_blocking().map_err(|_| ())?;
    store
        .read(|r| {
            r.rows("SELECT id_hash FROM sessions WHERE user_id=?1", [account], |row| {
                row.get::<_, String>(0)
            })
        })
        .map_err(|_| ())
}

pub fn session_still_live_sync(
    app: &App,
    main_session_id_hash: &str,
    expected_account: &str,
    expected_epoch: Option<i64>,
) -> Result<bool, ()> {
    use server_auth::js;
    use server_store::rusqlite::types::Value as SqlValue;
    let store = app.identity.store_blocking().map_err(|_| ())?;
    let now = identity::now_ms() as f64;
    let found = store.read(|r| {
        r.row(
            "SELECT s.expires_at, s.last_seen_at, u.id, u.role, u.disabled_at, u.credential_epoch \
             FROM sessions s JOIN users u ON u.id=s.user_id WHERE s.id_hash=?1",
            [main_session_id_hash],
            |row| Ok((row.get::<_, SqlValue>(0)?, row.get::<_, SqlValue>(1)?, row.get::<_, SqlValue>(2)?,
                      row.get::<_, SqlValue>(3)?, row.get::<_, SqlValue>(4)?, row.get::<_, SqlValue>(5)?)),
        )
    }).map_err(|_| ())?;
    let Some((expires_at, last_seen_at, uid, role, disabled_at, epoch)) = found else { return Ok(false); };
    let epoch_val = match epoch { SqlValue::Integer(i) => Some(i), _ => None };
    Ok(js::text(&uid).is_some_and(|u| u == expected_account)
        && js::text(&role).is_some_and(|r| r == "admin")
        && !js::truthy(&disabled_at)
        && js::number(&expires_at).is_some_and(|e| e > now)
        && js::number(&last_seen_at).is_some_and(|l| l + server_auth::identity::IDLE_MS > now)
        && epoch_val == expected_epoch)
}

// ---------------------------------------------------------------------------
// DoorAuthClock: 6 s retry once per 60 s window after 401, then 60 s cooldown
// ---------------------------------------------------------------------------

pub struct DoorAuthClock {
    next_allowed_ms: AtomicI64,
    last_short_retry_ms: AtomicI64,
}

impl DoorAuthClock {
    pub fn new() -> Self {
        Self { next_allowed_ms: AtomicI64::new(0), last_short_retry_ms: AtomicI64::new(0) }
    }

    pub fn try_acquire(&self, now_ms: i64) -> bool {
        let next = self.next_allowed_ms.load(Ordering::Acquire);
        if next > now_ms { return false; }
        let lock_until = now_ms.saturating_add(DOOR_AUTH_RETRY_MS);
        self.next_allowed_ms
            .compare_exchange(next, lock_until, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub fn record_401(&self, now_ms: i64) {
        let prev = self.last_short_retry_ms.load(Ordering::Acquire);
        let delay = if (prev == 0 || now_ms.saturating_sub(prev) >= DOOR_AUTH_RETRY_MS)
            && self.last_short_retry_ms.compare_exchange(prev, now_ms, Ordering::AcqRel, Ordering::Acquire).is_ok()
        {
            DOOR_AUTH_FIRST_RETRY_MS
        } else {
            DOOR_AUTH_RETRY_MS
        };
        self.next_allowed_ms.store(now_ms.saturating_add(delay), Ordering::Release);
    }

    pub fn record_success(&self) {
        // Clears cooldown after 204; `last_short_retry_ms` stays so flapping 401s can't bypass 60 s.
        self.next_allowed_ms.store(0, Ordering::Release);
    }

    pub fn release_transient(&self) {
        // SSH/bridge connect error does NOT lock the clock for 60 s.
        self.next_allowed_ms.store(0, Ordering::Release);
    }
}

// ---------------------------------------------------------------------------
// LiveSet: single lock + `closed` flag guarding tasks, SSH drivers, & idle pool
// ---------------------------------------------------------------------------

struct LiveInner {
    closed: bool,
    next_id: u64,
    tasks: HashMap<u64, AbortHandle>,
    idle: Vec<PooledConn>,
}

pub struct LiveSet {
    inner: Mutex<LiveInner>,
}

pub struct LiveToken {
    set: Arc<LiveSet>,
    id: u64,
}

impl Drop for LiveToken {
    fn drop(&mut self) {
        if let Ok(mut inner) = self.set.inner.lock() {
            inner.tasks.remove(&self.id);
        }
    }
}

impl LiveSet {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(LiveInner {
                closed: false,
                next_id: 1,
                tasks: HashMap::new(),
                idle: Vec::new(),
            }),
        })
    }

    pub fn is_closed(&self) -> bool {
        self.inner.lock().map_or(true, |i| i.closed)
    }

    /// Registers a task under the same lock as `closed`; aborts immediately if already closed.
    pub fn register_task(self: &Arc<Self>, handle: AbortHandle) -> Option<LiveToken> {
        let Ok(mut inner) = self.inner.lock() else {
            handle.abort();
            return None;
        };
        if inner.closed {
            handle.abort();
            return None;
        }
        let id = inner.next_id;
        inner.next_id = inner.next_id.wrapping_add(1);
        inner.tasks.insert(id, handle);
        Some(LiveToken { set: Arc::clone(self), id })
    }

    /// Runs `f` while holding the `LiveSet` lock ONLY if not closed (prevents late vault inserts).
    pub fn if_open<R>(&self, f: impl FnOnce() -> R) -> Option<R> {
        let inner = self.inner.lock().ok()?;
        if inner.closed { return None; }
        Some(f())
    }

    /// Drops idle pooled connections older than `ttl`, killing their SSH children via `Drop`.
    pub fn reap_idle(&self, ttl: Duration) {
        if let Ok(mut inner) = self.inner.lock() {
            let now = Instant::now();
            inner.idle.retain(|c| !c.sender.is_closed() && now.duration_since(c.last_used) < ttl);
        }
    }

    /// Pops a fresh idle connection AND registers its SSH driver under the SAME lock (no 5 s gap).
    pub fn take_idle_registered(self: &Arc<Self>) -> Option<(PooledConn, LiveToken)> {
        let mut inner = self.inner.lock().ok()?;
        if inner.closed { return None; }
        let now = Instant::now();
        while let Some(c) = inner.idle.pop() {
            if !c.sender.is_closed() && now.duration_since(c.last_used) < IDLE_CONN_TTL {
                let id = inner.next_id;
                inner.next_id = inner.next_id.wrapping_add(1);
                inner.tasks.insert(id, c.driver_abort());
                return Some((c, LiveToken { set: Arc::clone(self), id }));
            }
        }
        None
    }

    /// Returns `conn` to the idle pool ONLY if the session is still open and under cap.
    pub fn put_idle(&self, mut conn: PooledConn) -> bool {
        let Ok(mut inner) = self.inner.lock() else { return false; };
        let now = Instant::now();
        inner.idle.retain(|c| !c.sender.is_closed() && now.duration_since(c.last_used) < IDLE_CONN_TTL);
        if inner.closed || conn.sender.is_closed() || inner.idle.len() >= POOL_MAX_CONNS {
            return false;
        }
        conn.last_used = now;
        inner.idle.push(conn);
        true
    }

    /// Atomically marks closed, drops every idle pooled connection, and drains every task handle.
    pub fn close_and_drain(&self) -> Vec<AbortHandle> {
        let Ok(mut inner) = self.inner.lock() else { return Vec::new(); };
        inner.closed = true;
        inner.idle.clear();
        inner.tasks.drain().map(|(_, h)| h).collect()
    }
}

// ---------------------------------------------------------------------------
// DoorSession: one guard task per session owning everything alive
// ---------------------------------------------------------------------------

pub struct DoorSession {
    pub token_hash: [u8; 32],
    pub main_session_id_hash: String,
    pub sid_b64: String,
    pub account_id: String,
    pub credential_epoch: Option<i64>,
    pub expires_at_ms: i64,
    pub revoked: Arc<AtomicBool>,
    revoke_tx: watch::Sender<bool>,
    pub live: Arc<LiveSet>,
    pub upstream_cookies: Mutex<HashMap<String, Zeroizing<String>>>,
    pub auth_clock: DoorAuthClock,
    signout_sent: AtomicBool,
    guard_handle: Mutex<Option<AbortHandle>>,
}

impl DoorSession {
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        app: Arc<App>,
        settings: Settings,
        state: Arc<State>,
        token_hash: [u8; 32],
        main_session_id_hash: String,
        sid_b64: String,
        account_id: String,
        credential_epoch: Option<i64>,
        expires_at_ms: i64,
    ) -> Arc<Self> {
        let (revoke_tx, revoke_rx) = watch::channel(false);
        let session = Arc::new(Self {
            token_hash,
            main_session_id_hash,
            sid_b64,
            account_id,
            credential_epoch,
            expires_at_ms,
            revoked: Arc::new(AtomicBool::new(false)),
            revoke_tx,
            live: LiveSet::new(),
            upstream_cookies: Mutex::new(HashMap::new()),
            auth_clock: DoorAuthClock::new(),
            signout_sent: AtomicBool::new(false),
            guard_handle: Mutex::new(None),
        });
        let guard = spawn_session_guard(Arc::clone(&session), app, settings, state, revoke_rx);
        if let Ok(mut slot) = session.guard_handle.lock() {
            *slot = Some(guard);
        }
        session
    }

    #[cfg(test)]
    pub(super) fn new_for_drop_test() -> Arc<Self> {
        let (revoke_tx, _rx) = watch::channel(false);
        Arc::new(Self {
            token_hash: [0u8; 32],
            main_session_id_hash: "test-main".into(),
            sid_b64: "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE".into(),
            account_id: "account-1".into(),
            credential_epoch: None,
            expires_at_ms: identity::now_ms() + 60_000,
            revoked: Arc::new(AtomicBool::new(false)),
            revoke_tx,
            live: LiveSet::new(),
            upstream_cookies: Mutex::new(HashMap::new()),
            auth_clock: DoorAuthClock::new(),
            signout_sent: AtomicBool::new(false),
            guard_handle: Mutex::new(None),
        })
    }

    /// Kill everything FIRST, wipe the cookie store, remove session, THEN call T3 DELETE (3 s cap).
    pub fn cut(&self, settings: Option<&Settings>, state: Option<&State>, reason: &'static str) {
        let first = !self.revoked.swap(true, Ordering::AcqRel);
        let _ = self.revoke_tx.send(true);
        let handles = self.live.close_and_drain();
        for h in handles { h.abort(); }
        let cookies = self.take_cookies();
        if let Some(st) = state {
            if let Ok(mut map) = st.sessions.lock() {
                map.remove(&self.token_hash);
            }
        }
        if let Some(g) = self.guard_handle.lock().ok().and_then(|mut s| s.take()) {
            g.abort();
        }
        if first { note("session", reason, Instant::now()); }
        if let Some(s) = settings {
            spawn_t3_delete(s.clone(), &self.signout_sent, cookies);
        }
    }

    pub fn vaulted_cookie_pairs(&self) -> Vec<(String, Zeroizing<String>)> {
        self.upstream_cookies.lock()
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    }

    pub fn clear_vault(&self) {
        if let Ok(mut m) = self.upstream_cookies.lock() { m.clear(); }
    }

    fn take_cookies(&self) -> Vec<(String, Zeroizing<String>)> {
        self.upstream_cookies.lock()
            .map(|mut m| m.drain().collect())
            .unwrap_or_default()
    }
}

pub(super) struct CutOnGuardExit {
    pub(super) session: Arc<DoorSession>,
    pub(super) settings: Settings,
    pub(super) state: Arc<State>,
    pub(super) reason: &'static str,
}

impl Drop for CutOnGuardExit {
    fn drop(&mut self) {
        self.session.cut(Some(&self.settings), Some(&self.state), self.reason);
    }
}

pub async fn run_guard_loop<F>(
    revoked: Arc<AtomicBool>,
    mut revoke_rx: watch::Receiver<bool>,
    recheck: Duration,
    hard_cut: Duration,
    exp_ms: i64,
    check_fn: F,
) -> &'static str
where
    F: Fn() -> tokio::task::JoinHandle<bool> + Send + 'static,
{
    let now_ms = identity::now_ms();
    let ttl = if exp_ms > now_ms { Duration::from_millis((exp_ms - now_ms) as u64) } else { Duration::ZERO };
    let ttl_deadline = tokio::time::Instant::now() + ttl;
    let mut last_ok = tokio::time::Instant::now();
    let mut hard_deadline = last_ok + hard_cut;
    let mut next_recheck = last_ok + recheck;
    let mut pending: Option<tokio::task::JoinHandle<bool>> = None;
    let reason = loop {
        if *revoke_rx.borrow() || revoked.load(Ordering::Acquire) { break "closed_signout"; }
        tokio::select! {
            _ = revoke_rx.changed() => break "closed_signout",
            _ = tokio::time::sleep_until(ttl_deadline) => break "session_expired",
            _ = tokio::time::sleep_until(hard_deadline) => break "closed_hard_cut",
            _ = tokio::time::sleep_until(next_recheck), if pending.is_none() => {
                pending = Some(check_fn());
            }
            res = async {
                match pending.as_mut() { Some(h) => h.await, None => std::future::pending().await }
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
    if let Some(h) = pending.take() { h.abort(); }
    reason
}

fn spawn_session_guard(
    session: Arc<DoorSession>,
    app: Arc<App>,
    settings: Settings,
    state: Arc<State>,
    revoke_rx: watch::Receiver<bool>,
) -> AbortHandle {
    let recheck = settings.recheck_interval;
    let hard_cut = settings.hard_cut;
    let sid = session.main_session_id_hash.clone();
    let acc = session.account_id.clone();
    let epoch = session.credential_epoch;
    let exp_ms = session.expires_at_ms;
    let live_reap = Arc::clone(&session.live);
    let task = egress::spawn_in_context(async move {
        let mut exit = CutOnGuardExit {
            session: Arc::clone(&session),
            settings,
            state,
            reason: "guard_dropped",
        };
        let reason = run_guard_loop(
            Arc::clone(&session.revoked), revoke_rx, recheck, hard_cut, exp_ms,
            move || {
                live_reap.reap_idle(IDLE_CONN_TTL);
                let (a, s, ac) = (Arc::clone(&app), sid.clone(), acc.clone());
                tokio::task::spawn_blocking(move || session_still_live_sync(&a, &s, &ac, epoch).unwrap_or(false))
            },
        ).await;
        exit.reason = reason;
    });
    task.abort_handle()
}

fn spawn_t3_delete(
    settings: Settings,
    already: &AtomicBool,
    cookies: Vec<(String, Zeroizing<String>)>,
) {
    if settings.door_auth.is_none() || cookies.is_empty() || already.swap(true, Ordering::AcqRel) {
        return;
    }
    egress::spawn_in_context(async move {
        let since = Instant::now();
        let cookie_hdr = Zeroizing::new(
            cookies.iter().map(|(k, v)| format!("{k}={}", v.as_str())).collect::<Vec<_>>().join("; "),
        );
        let res = timeout(T3_SIGNOUT_TIMEOUT, async {
            let (mut conn, _tok) = open_http_conn(&settings.line, None).await.map_err(|_| ())?;
            let (body, _done) = EofTrackBody::new(Limited::new(Body::empty(), 0));
            let mut cv = HeaderValue::from_str(cookie_hdr.as_str()).map_err(|_| ())?;
            cv.set_sensitive(true);
            let req = Request::builder()
                .method(Method::DELETE)
                .uri(T3_DOOR_SESSION_PATH)
                .header(header::HOST, UPSTREAM_HOST)
                .header(header::COOKIE, cv)
                .header(header::CONNECTION, "close")
                .body(body)
                .map_err(|_| ())?;
            let resp = conn.sender.send_request(req).await.map_err(|_| ())?;
            Ok::<StatusCode, ()>(resp.status())
        }).await;
        let word = match res {
            Ok(Ok(StatusCode::NO_CONTENT)) => "ok",
            Ok(Ok(StatusCode::UNAUTHORIZED)) => "gone_already",
            _ => "failed",
        };
        note("t3_signout", word, since);
    });
}

/// Atomically stores a T3 session cookie only while `session.live` is still open.
/// If `cut()` won the race, the cookie is NEVER stored and `DELETE` is fired immediately (3 s cap).
pub fn vault_or_delete_t3_cookie(
    settings: &Settings,
    session: &DoorSession,
    name: String,
    value: String,
) -> bool {
    let zval = Zeroizing::new(value);
    let stored = session.live.if_open(|| {
        if let Ok(mut map) = session.upstream_cookies.lock() {
            map.clear();
            map.insert(name.clone(), zval.clone());
            true
        } else { false }
    });
    if stored == Some(true) {
        true
    } else {
        let once = AtomicBool::new(false);
        spawn_t3_delete(settings.clone(), &once, vec![(name, zval)]);
        false
    }
}

/// Calls `POST /api/auth/door-session` over a fresh SSH pipe (never pooled).
/// Returns `Ok(true)` when a cookie is vaulted, `Ok(false)` while waiting on retry backoff,
/// and `Err(())` when T3 is unreachable (does NOT lock the clock 60 s and does NOT proceed unauth).
pub async fn ensure_t3_door_session(
    settings: &Settings,
    session: &DoorSession,
    after_401: bool,
) -> Result<bool, ()> {
    let Some(auth) = settings.door_auth.as_ref() else {
        return Ok(true);
    };
    if !after_401 && session.upstream_cookies.lock().is_ok_and(|m| !m.is_empty()) {
        return Ok(true);
    }
    if session.revoked.load(Ordering::Acquire) || session.live.is_closed() {
        return Err(());
    }
    let now_ms = identity::now_ms();
    if after_401 {
        session.clear_vault();
        session.auth_clock.record_401(now_ms);
        note("door_session", "retry_scheduled", Instant::now());
        return Ok(false);
    }
    if !session.auth_clock.try_acquire(now_ms) {
        return Ok(false);
    }
    let since = Instant::now();
    let jti = random_token();
    let Ok(assertion) = sign_door_assertion(&auth.signing_key, &auth.aud, &session.sid_b64, jti.as_str(), now_ms.div_euclid(1000)) else {
        session.auth_clock.release_transient();
        return Err(());
    };
    let body_bytes = Zeroizing::new(json!({ "assertion": assertion.as_str() }).to_string().into_bytes());
    let result = timeout(CONNECT_TIMEOUT, async {
        let (mut conn, _tok) = open_http_conn(&settings.line, Some(&session.live)).await.map_err(|_| None)?;
        let (body, _done) = EofTrackBody::new(Limited::new(Body::from(Bytes::copy_from_slice(&body_bytes)), body_bytes.len()));
        let req = Request::builder()
            .method(Method::POST)
            .uri(T3_DOOR_SESSION_PATH)
            .header(header::HOST, UPSTREAM_HOST)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONTENT_LENGTH, body_bytes.len().to_string())
            .header(header::CONNECTION, "close")
            .body(body)
            .map_err(|_| None)?;
        let res = conn.sender.send_request(req).await.map_err(|_| None)?;
        if res.status() != StatusCode::NO_CONTENT {
            return Err(Some(res.status()));
        }
        let cookies: Vec<&HeaderValue> = res.headers().get_all(header::SET_COOKIE).iter().collect();
        if cookies.len() != 1 { return Err(Some(StatusCode::BAD_GATEWAY)); }
        let line = cookies.first().and_then(|v| v.to_str().ok()).ok_or(Some(StatusCode::BAD_GATEWAY))?;
        match classify_upstream_set_cookie(line) {
            UpstreamCookieAction::Set { name, value } => {
                if vault_or_delete_t3_cookie(settings, session, name, value) {
                    Ok(())
                } else {
                    Err(Some(StatusCode::UNAUTHORIZED))
                }
            }
            _ => Err(Some(StatusCode::BAD_GATEWAY)),
        }
    }).await;
    match result {
        Ok(Ok(())) => {
            session.auth_clock.record_success();
            note("door_session", "ok", since);
            Ok(true)
        }
        Ok(Err(Some(StatusCode::UNAUTHORIZED))) | Ok(Err(Some(StatusCode::SERVICE_UNAVAILABLE))) => {
            session.auth_clock.record_401(identity::now_ms());
            note("door_session", "retry_scheduled", since);
            Ok(false)
        }
        _ => {
            session.auth_clock.release_transient();
            note("door_session", "unreachable", since);
            Err(())
        }
    }
}
